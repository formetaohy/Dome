use crate::animation::{AnimationAsset, AnimationEntry};
use crate::component::{ReferenceKind, Schema};
use crate::environment::EnvironmentEntry;
use crate::graph::{GraphEntry, parse as graph};
use crate::image::{ImageEntry, address_of, filter_of};
use crate::material::{MaterialAsset, MaterialEntry, MaterialTexture};
use crate::mesh::{MeshAsset, MeshEntry};
use crate::model::ModelEntry;
use crate::node::{InstanceOverride, Node};
use crate::nodes::Nodes;
use crate::reference::{ImageId, ModelId, NodeId};
use crate::scene::{FORMAT, Scene};
use crate::shape::Shape;
use crate::sound::SoundEntry;
use crate::table::Table;
use crate::value::Value;
use dome_math::{Vec2, Vec3};
use dome_render::SamplerDesc;
use dome_render::Vertex;
use dome_render::environment::Atmosphere;
use dome_render::{AlphaMode, TextureCoordinate, TextureTransform};
use dome_toml::{Fields, Toml, floats};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

fn checked(id: String, kind: ReferenceKind) -> Result<String, String> {
    if crate::valid_id(&id) {
        Ok(id)
    } else {
        Err(format!(
            "the {} id {id} holds no letter, digit, _ or -",
            kind.name(),
        ))
    }
}

fn defaulted(fields: &mut Fields, entry: &str, name: &str) -> Toml {
    crate::asset_schema::take_or_default(fields, entry, name)
        .unwrap_or_else(|| panic!("the schema entry {entry} defaults no {name}"))
}

fn defaulted_bool(
    fields: &mut Fields,
    entry: &str,
    name: &str,
    what: &str,
) -> Result<bool, String> {
    defaulted(fields, entry, name).boolean_value(what)
}

fn defaulted_f32(fields: &mut Fields, entry: &str, name: &str, what: &str) -> Result<f32, String> {
    defaulted(fields, entry, name).f32_unbounded(what)
}

pub(crate) fn document(
    text: &str,
    root: PathBuf,
    what: &str,
    schema: Arc<dyn Schema>,
) -> Result<Scene, String> {
    let mut scene = Fields::of(Toml::parse(text, what)?, what)?;
    let format = scene
        .need("format")?
        .string_value(&format!("the format of {what}"))?;
    if format != FORMAT && format != crate::prefab::FORMAT {
        return Err(format!("{what} holds the format {format}"));
    }
    let prefab = format == crate::prefab::FORMAT;
    let models = match scene.take("models") {
        Some(value) => read_models(value, what)?,
        None => Vec::new(),
    };
    let images = images(scene.need("images")?, what)?;
    let sounds = match scene.take("sounds") {
        Some(value) => sounds(value, what)?,
        None => Vec::new(),
    };
    let environments = match scene.take("environments") {
        Some(value) => environments(value, what)?,
        None => Vec::new(),
    };
    let meshes = meshes(scene.need("meshes")?, what)?;
    let materials = materials(scene.need("materials")?, what)?;
    let animations = match scene.take("animations") {
        Some(value) => animations(value, what)?,
        None => Vec::new(),
    };
    let graphs = match scene.take("graphs") {
        Some(value) => value
            .array_items(&format!("the graphs of {what}"))?
            .into_iter()
            .enumerate()
            .map(|(index, item)| graph(item, &format!("graph {index} of {what}")))
            .collect::<Result<Vec<GraphEntry>, String>>()?,
        None => Vec::new(),
    };
    let nodes = nodes(scene.need("nodes")?, what, schema.as_ref())?;
    scene.done()?;
    Ok(Scene {
        revision: crate::revision::next(),
        root,
        schema,
        prefab,
        owners: Arc::new(crate::owner::Owners::new()),
        prefabs: Arc::new(std::collections::BTreeSet::new()),
        models: Arc::new(Table::checked(models, what, "model")?),
        images: Arc::new(Table::checked(images, what, "image")?),
        sounds: Arc::new(Table::checked(sounds, what, "sound")?),
        environments: Arc::new(Table::checked(environments, what, "environment")?),
        meshes: Arc::new(Table::checked(meshes, what, "mesh")?),
        materials: Arc::new(Table::checked(materials, what, "material")?),
        skins: Arc::new(Table::new()),
        animations: Arc::new(Table::checked(animations, what, "animation")?),
        graphs: Arc::new(Table::checked(graphs, what, "graph")?),
        nodes: Nodes::from(nodes),
    })
}

fn read_models(value: Toml, what: &str) -> Result<Vec<ModelEntry>, String> {
    value
        .array_items(&format!("the models of {what}"))?
        .into_iter()
        .enumerate()
        .map(|(index, item)| model(item, &format!("model {index} of {what}")))
        .collect()
}

fn model(value: Toml, what: &str) -> Result<ModelEntry, String> {
    crate::asset_schema::check_entry_complete("models", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let id = fields
        .need("id")?
        .string_value(&format!("the id of {what}"))?;
    let path = fields
        .need("path")?
        .string_value(&format!("the path of {what}"))?;
    fields.done()?;
    let path = crate::folder::relative_path(&path);
    if !crate::folder::Folder::Asset.holds(&path) {
        return Err(format!(
            "the model {id} holds the path {} outside the assets folder",
            path.display(),
        ));
    }
    Ok(ModelEntry::new(id, path))
}

fn sounds(value: Toml, what: &str) -> Result<Vec<SoundEntry>, String> {
    value
        .array_items(&format!("the sounds of {what}"))?
        .into_iter()
        .enumerate()
        .map(|(index, item)| sound(item, &format!("sound {index} of {what}")))
        .collect()
}

fn sound(value: Toml, what: &str) -> Result<SoundEntry, String> {
    crate::asset_schema::check_entry_complete("sounds", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let id = fields
        .need("id")?
        .string_value(&format!("the id of {what}"))?;
    let path = fields
        .need("path")?
        .string_value(&format!("the path of {what}"))?;
    let stream = defaulted_bool(
        &mut fields,
        "sounds",
        "stream",
        &format!("the stream of {what}"),
    )?;
    fields.done()?;
    let mut entry = SoundEntry::new(id, crate::folder::relative_path(&path));
    entry.stream = stream;
    Ok(entry)
}

fn environments(value: Toml, what: &str) -> Result<Vec<EnvironmentEntry>, String> {
    value
        .array_items(&format!("the environments of {what}"))?
        .into_iter()
        .enumerate()
        .map(|(index, item)| environment(item, &format!("environment {index} of {what}")))
        .collect()
}

fn environment(value: Toml, what: &str) -> Result<EnvironmentEntry, String> {
    crate::asset_schema::check_entry_complete("environments", &value, what)?;
    let source = crate::asset_schema::choose_one_of("environments", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let id = fields
        .need("id")?
        .string_value(&format!("the id of {what}"))?;
    let capture = defaulted_bool(
        &mut fields,
        "environments",
        "capture",
        &format!("the capture of {what}"),
    )?;
    let entry = match source {
        0 => {
            let path = fields
                .need("path")?
                .string_value(&format!("the path of {what}"))?;
            EnvironmentEntry::new(id, crate::folder::relative_path(&path))
        }
        1 => {
            let value = fields.need("atmosphere")?;
            let what = format!("the atmosphere of {what}");
            EnvironmentEntry::with_atmosphere(id, atmosphere_asset(value, &what)?)
        }
        2 => {
            assert!(capture, "the capture of {what} is true");
            EnvironmentEntry::captured(id)
        }
        _ => unreachable!("the environments schema holds its alternatives"),
    };
    fields.done()?;
    Ok(entry)
}

fn atmosphere_asset(value: Toml, what: &str) -> Result<Atmosphere, String> {
    crate::asset_schema::check_entry_complete("environment.atmosphere", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let sun_elevation = fields
        .need("sun_elevation")?
        .f32_value(&format!("the sun elevation of {what}"))?;
    let sun_azimuth = fields
        .need("sun_azimuth")?
        .f32_value(&format!("the sun azimuth of {what}"))?;
    let sun_intensity = fields
        .need("sun_intensity")?
        .f32_value(&format!("the sun intensity of {what}"))?;
    let rayleigh = fields
        .need("rayleigh")?
        .f32_value(&format!("the Rayleigh scale of {what}"))?;
    let mie = fields
        .need("mie")?
        .f32_value(&format!("the Mie scale of {what}"))?;
    let mie_anisotropy = fields
        .need("mie_anisotropy")?
        .f32_value(&format!("the Mie anisotropy of {what}"))?;
    let ozone = fields
        .need("ozone")?
        .f32_value(&format!("the ozone scale of {what}"))?;
    let ground_albedo = Vec3::from_array(floats::<3>(
        fields.need("ground_albedo")?,
        &format!("the ground albedo of {what}"),
    )?);
    let altitude = fields
        .need("altitude")?
        .f32_value(&format!("the altitude of {what}"))?;
    fields.done()?;
    let held = Atmosphere {
        sun_elevation,
        sun_azimuth,
        sun_intensity,
        rayleigh,
        mie,
        mie_anisotropy,
        ozone,
        ground_albedo,
        altitude,
    };
    held.validate().map_err(|error| format!("{what} {error}"))?;
    Ok(held)
}

fn images(value: Toml, what: &str) -> Result<Vec<ImageEntry>, String> {
    value
        .array_items(&format!("the images of {what}"))?
        .into_iter()
        .enumerate()
        .map(|(index, item)| image(item, &format!("image {index} of {what}")))
        .collect()
}

fn image(value: Toml, what: &str) -> Result<ImageEntry, String> {
    crate::asset_schema::check_entry_complete("images", &value, what)?;
    let source = crate::asset_schema::choose_one_of("images", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let id = fields
        .need("id")?
        .string_value(&format!("the id of {what}"))?;
    let min_filter = filter(
        fields.need("min_filter")?,
        "min_filter",
        &format!("the min filter of {what}"),
    )?;
    let mag_filter = filter(
        fields.need("mag_filter")?,
        "mag_filter",
        &format!("the mag filter of {what}"),
    )?;
    let mip_filter = mip(
        fields.need("mip_filter")?,
        "mip_filter",
        &format!("the mip filter of {what}"),
    )?;
    let wrap_u = address(
        fields.need("wrap_u")?,
        "wrap_u",
        &format!("the wrap u of {what}"),
    )?;
    let wrap_v = address(
        fields.need("wrap_v")?,
        "wrap_v",
        &format!("the wrap v of {what}"),
    )?;
    let sampler = SamplerDesc {
        min_filter,
        mag_filter,
        mip_filter,
        address_mode_u: wrap_u,
        address_mode_v: wrap_v,
        compare: None,
    };
    let entry = match source {
        0 => {
            let path = fields
                .need("path")?
                .string_value(&format!("the path of {what}"))?;
            ImageEntry::new(id, crate::folder::relative_path(&path))
        }
        1 => {
            let model = ModelId::new(crate::asset_schema::parse_reference(
                "images",
                "model",
                fields.need("model")?,
                &format!("the model of {what}"),
            )?);
            let index = index_count(fields.need("image")?, &format!("the image of {what}"))?;
            ImageEntry::embedded(id, model, index)
        }
        _ => unreachable!("the images schema holds its alternatives"),
    };
    fields.done()?;
    Ok(entry.with_sampler(sampler))
}

fn meshes(value: Toml, what: &str) -> Result<Vec<MeshEntry>, String> {
    value
        .array_items(&format!("the meshes of {what}"))?
        .into_iter()
        .enumerate()
        .map(|(index, item)| mesh(item, &format!("mesh {index} of {what}")))
        .collect()
}

fn mesh(value: Toml, what: &str) -> Result<MeshEntry, String> {
    crate::asset_schema::check_entry_complete("meshes", &value, what)?;
    let source = crate::asset_schema::choose_one_of("meshes", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let id = fields
        .need("id")?
        .string_value(&format!("the id of {what}"))?;
    let asset = match source {
        0 => {
            let shape = crate::asset_schema::parse_enum(
                "meshes",
                "shape",
                fields.need("shape")?,
                &format!("the shape of {what}"),
                Shape::from_name,
            )?;
            MeshAsset::shape(shape)
        }
        1 => {
            let vertices = fields.need("vertices")?;
            let items = vertices.array_items(&format!("the vertices of {what}"))?;
            MeshAsset::vertices(
                items
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| vertex(item, &format!("vertex {index} of {what}")))
                    .collect::<Result<Vec<Vertex>, String>>()?,
            )
        }
        2 => MeshAsset::model(
            ModelId::new(crate::asset_schema::parse_reference(
                "meshes",
                "model",
                fields.need("model")?,
                &format!("the model of {what}"),
            )?),
            index_count(fields.need("mesh")?, &format!("the mesh of {what}"))?,
            index_count(
                fields.need("primitive")?,
                &format!("the primitive of {what}"),
            )?,
        ),
        _ => unreachable!("the meshes schema holds its alternatives"),
    };
    fields.done()?;
    Ok(MeshEntry::new(id, asset))
}

fn index_count(value: Toml, what: &str) -> Result<u32, String> {
    let count = value.u64_value(what)?;
    u32::try_from(count).map_err(|_| format!("{what} holds {count}"))
}

fn vertex(value: Toml, what: &str) -> Result<Vertex, String> {
    crate::asset_schema::check_entry_complete("mesh.vertex", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let position = floats(fields.need("position")?, &format!("the position of {what}"))?;
    let normal = floats(fields.need("normal")?, &format!("the normal of {what}"))?;
    let uv = floats(fields.need("uv")?, &format!("the uv of {what}"))?;
    let uv1 = floats(
        defaulted(&mut fields, "mesh.vertex", "uv1"),
        &format!("the second uv of {what}"),
    )?;
    let color = floats(
        defaulted(&mut fields, "mesh.vertex", "color"),
        &format!("the color of {what}"),
    )?;
    let tangent = floats(
        defaulted(&mut fields, "mesh.vertex", "tangent"),
        &format!("the tangent of {what}"),
    )?;
    fields.done()?;
    Ok(Vertex {
        position,
        normal,
        uv,
        uv1,
        color,
        tangent,
    })
}

fn animations(value: Toml, what: &str) -> Result<Vec<AnimationEntry>, String> {
    value
        .array_items(&format!("the animations of {what}"))?
        .into_iter()
        .enumerate()
        .map(|(index, item)| animation(item, &format!("animation {index} of {what}")))
        .collect()
}

fn animation(value: Toml, what: &str) -> Result<AnimationEntry, String> {
    crate::asset_schema::check_entry_complete("animations", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let id = fields
        .need("id")?
        .string_value(&format!("the id of {what}"))?;
    let model = ModelId::new(crate::asset_schema::parse_reference(
        "animations",
        "model",
        fields.need("model")?,
        &format!("the model of {what}"),
    )?);
    let index = index_count(
        fields.need("animation")?,
        &format!("the animation of {what}"),
    )?;
    let targets = fields
        .need("targets")?
        .array_items(&format!("the targets of {what}"))?
        .into_iter()
        .enumerate()
        .map(|(at, target)| {
            Ok(NodeId::new(crate::asset_schema::parse_reference(
                "animations",
                "targets",
                target,
                &format!("target {at} of {what}"),
            )?))
        })
        .collect::<Result<Vec<NodeId>, String>>()?;
    fields.done()?;
    Ok(AnimationEntry::new(
        id,
        AnimationAsset::model(model, index, targets),
    ))
}

fn materials(value: Toml, what: &str) -> Result<Vec<MaterialEntry>, String> {
    value
        .array_items(&format!("the materials of {what}"))?
        .into_iter()
        .enumerate()
        .map(|(index, item)| material(item, &format!("material {index} of {what}")))
        .collect()
}

fn material(value: Toml, what: &str) -> Result<MaterialEntry, String> {
    crate::asset_schema::check_entry_complete("materials", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let id = fields
        .need("id")?
        .string_value(&format!("the id of {what}"))?;
    let base_color = vec3(
        fields.need("base_color")?,
        &format!("the base color of {what}"),
    )?;
    let alpha = fields
        .need("alpha")?
        .f32_value(&format!("the alpha of {what}"))?;
    let alpha_mode = alpha_mode(
        fields.need("alpha_mode")?,
        &format!("the alpha mode of {what}"),
    )?;
    let alpha_cutoff = fields
        .need("alpha_cutoff")?
        .f32_value(&format!("the alpha cutoff of {what}"))?;
    let double_sided = defaulted_bool(
        &mut fields,
        "materials",
        "double_sided",
        &format!("the double sided flag of {what}"),
    )?;
    let base_color_image = material_texture(&mut fields, "base_color", what)?;
    let metallic = fields
        .need("metallic")?
        .f32_value(&format!("the metallic of {what}"))?;
    let roughness = fields
        .need("roughness")?
        .f32_value(&format!("the roughness of {what}"))?;
    let metallic_roughness_image = material_texture(&mut fields, "metallic_roughness", what)?;
    let normal_image = material_texture(&mut fields, "normal", what)?;
    let normal_scale = fields
        .need("normal_scale")?
        .f32_value(&format!("the normal scale of {what}"))?;
    let occlusion_image = material_texture(&mut fields, "occlusion", what)?;
    let occlusion_strength = fields
        .need("occlusion_strength")?
        .f32_value(&format!("the occlusion strength of {what}"))?;
    let emissive = vec3(fields.need("emissive")?, &format!("the emissive of {what}"))?;
    let emissive_image = material_texture(&mut fields, "emissive", what)?;
    let emissive_strength = defaulted_f32(
        &mut fields,
        "materials",
        "emissive_strength",
        &format!("the emissive strength of {what}"),
    )?;
    let dielectric = defaulted_f32(
        &mut fields,
        "materials",
        "dielectric",
        &format!("the dielectric reflectance of {what}"),
    )?;
    let unlit = defaulted_bool(
        &mut fields,
        "materials",
        "unlit",
        &format!("the unlit flag of {what}"),
    )?;
    let clearcoat = defaulted_f32(
        &mut fields,
        "materials",
        "clearcoat",
        &format!("the clearcoat factor of {what}"),
    )?;
    let clearcoat_roughness = defaulted_f32(
        &mut fields,
        "materials",
        "clearcoat_roughness",
        &format!("the clearcoat roughness factor of {what}"),
    )?;
    let specular = defaulted_f32(
        &mut fields,
        "materials",
        "specular",
        &format!("the specular factor of {what}"),
    )?;
    let specular_color = vec3(
        defaulted(&mut fields, "materials", "specular_color"),
        &format!("the specular color of {what}"),
    )?;
    let specular_image = material_texture(&mut fields, "specular", what)?;
    let specular_color_image = material_texture(&mut fields, "specular_color", what)?;
    let clearcoat_image = material_texture(&mut fields, "clearcoat", what)?;
    let clearcoat_roughness_image = material_texture(&mut fields, "clearcoat_roughness", what)?;
    let clearcoat_normal_image = material_texture(&mut fields, "clearcoat_normal", what)?;
    let clearcoat_normal_scale = defaulted_f32(
        &mut fields,
        "materials",
        "clearcoat_normal_scale",
        &format!("the clearcoat normal scale of {what}"),
    )?;
    let sheen_color = vec3(
        defaulted(&mut fields, "materials", "sheen_color"),
        &format!("the sheen color of {what}"),
    )?;
    let sheen_roughness = defaulted_f32(
        &mut fields,
        "materials",
        "sheen_roughness",
        &format!("the sheen roughness factor of {what}"),
    )?;
    let sheen_color_image = material_texture(&mut fields, "sheen_color", what)?;
    let sheen_roughness_image = material_texture(&mut fields, "sheen_roughness", what)?;
    let anisotropy = defaulted_f32(
        &mut fields,
        "materials",
        "anisotropy",
        &format!("the anisotropy strength of {what}"),
    )?;
    let anisotropy_rotation = defaulted_f32(
        &mut fields,
        "materials",
        "anisotropy_rotation",
        &format!("the anisotropy rotation of {what}"),
    )?;
    let anisotropy_image = material_texture(&mut fields, "anisotropy", what)?;
    let ior = defaulted_f32(
        &mut fields,
        "materials",
        "ior",
        &format!("the index of refraction of {what}"),
    )?;
    let transmission = defaulted_f32(
        &mut fields,
        "materials",
        "transmission",
        &format!("the transmission factor of {what}"),
    )?;
    let transmission_image = material_texture(&mut fields, "transmission", what)?;
    let thickness = defaulted_f32(
        &mut fields,
        "materials",
        "thickness",
        &format!("the thickness factor of {what}"),
    )?;
    let thickness_image = material_texture(&mut fields, "thickness", what)?;
    let attenuation_color = vec3(
        defaulted(&mut fields, "materials", "attenuation_color"),
        &format!("the attenuation color of {what}"),
    )?;
    let attenuation_distance = defaulted_f32(
        &mut fields,
        "materials",
        "attenuation_distance",
        &format!("the attenuation distance of {what}"),
    )?;
    let iridescence = defaulted_f32(
        &mut fields,
        "materials",
        "iridescence",
        &format!("the iridescence factor of {what}"),
    )?;
    let iridescence_image = material_texture(&mut fields, "iridescence", what)?;
    let iridescence_ior = defaulted_f32(
        &mut fields,
        "materials",
        "iridescence_ior",
        &format!("the iridescence index of refraction of {what}"),
    )?;
    let iridescence_thickness_minimum = defaulted_f32(
        &mut fields,
        "materials",
        "iridescence_thickness_minimum",
        &format!("the iridescence thickness minimum of {what}"),
    )?;
    let iridescence_thickness_maximum = defaulted_f32(
        &mut fields,
        "materials",
        "iridescence_thickness_maximum",
        &format!("the iridescence thickness maximum of {what}"),
    )?;
    let iridescence_thickness_image = material_texture(&mut fields, "iridescence_thickness", what)?;
    let dispersion = defaulted_f32(
        &mut fields,
        "materials",
        "dispersion",
        &format!("the dispersion of {what}"),
    )?;
    fields.done()?;
    Ok(MaterialEntry::new(
        id,
        MaterialAsset {
            base_color,
            alpha,
            alpha_mode,
            alpha_cutoff,
            double_sided,
            base_color_image,
            metallic,
            roughness,
            metallic_roughness_image,
            normal_image,
            normal_scale,
            occlusion_image,
            occlusion_strength,
            emissive,
            emissive_image,
            emissive_strength,
            dielectric,
            specular,
            specular_color,
            specular_color_image,
            specular_image,
            unlit,
            clearcoat,
            clearcoat_roughness,
            clearcoat_image,
            clearcoat_roughness_image,
            clearcoat_normal_image,
            clearcoat_normal_scale,
            sheen_color,
            sheen_roughness,
            sheen_color_image,
            sheen_roughness_image,
            anisotropy,
            anisotropy_rotation,
            anisotropy_image,
            ior,
            transmission,
            transmission_image,
            thickness,
            thickness_image,
            attenuation_color,
            attenuation_distance,
            iridescence,
            iridescence_ior,
            iridescence_thickness_minimum,
            iridescence_thickness_maximum,
            iridescence_image,
            iridescence_thickness_image,
            dispersion,
        },
    ))
}

fn material_texture(
    fields: &mut Fields,
    slot: &str,
    what: &str,
) -> Result<Option<MaterialTexture>, String> {
    let image = image_field(
        fields.take(&format!("{slot}_image")),
        &format!("{slot}_image"),
        what,
    )?;
    let coordinate = fields.take(&format!("{slot}_coordinate"));
    let transform = fields.take(&format!("{slot}_transform"));
    let Some(image) = image else {
        if coordinate.is_some() || transform.is_some() {
            return Err(format!(
                "{what} places the {slot} texture it holds no image"
            ));
        }
        return Ok(None);
    };
    let coordinate = texture_coordinate(
        coordinate.unwrap_or_else(|| defaulted(fields, "materials", &format!("{slot}_coordinate"))),
        &format!("{slot}_coordinate"),
        &format!("the {slot} coordinate of {what}"),
    )?;
    let transform = texture_transform(
        transform.unwrap_or_else(|| defaulted(fields, "materials", &format!("{slot}_transform"))),
        &format!("the {slot} transform of {what}"),
    )?;
    Ok(Some(
        MaterialTexture::new(image)
            .coordinate(coordinate)
            .transform(transform),
    ))
}

fn texture_coordinate(value: Toml, field: &str, what: &str) -> Result<TextureCoordinate, String> {
    crate::asset_schema::parse_enum("materials", field, value, what, TextureCoordinate::of)
}

fn texture_transform(value: Toml, what: &str) -> Result<TextureTransform, String> {
    crate::asset_schema::check_entry_complete("material.texture_transform", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let offset = Vec2::from_array(floats(
        defaulted(&mut fields, "material.texture_transform", "offset"),
        &format!("the offset of {what}"),
    )?);
    let rotation = defaulted_f32(
        &mut fields,
        "material.texture_transform",
        "rotation",
        &format!("the rotation of {what}"),
    )?;
    let scale = Vec2::from_array(floats(
        defaulted(&mut fields, "material.texture_transform", "scale"),
        &format!("the scale of {what}"),
    )?);
    fields.done()?;
    Ok(TextureTransform {
        offset,
        rotation,
        scale,
    })
}

fn image_field(value: Option<Toml>, field: &str, what: &str) -> Result<Option<ImageId>, String> {
    match value {
        Some(value) => Ok(Some(ImageId::new(crate::asset_schema::parse_reference(
            "materials",
            field,
            value,
            what,
        )?))),
        None => Ok(None),
    }
}

fn alpha_mode(value: Toml, what: &str) -> Result<AlphaMode, String> {
    crate::asset_schema::parse_enum("materials", "alpha_mode", value, what, AlphaMode::of)
}

fn filter(value: Toml, field: &str, what: &str) -> Result<dome_render::FilterMode, String> {
    crate::asset_schema::parse_enum("images", field, value, what, filter_of)
}

fn mip(value: Toml, field: &str, what: &str) -> Result<dome_render::MipFilter, String> {
    crate::asset_schema::parse_enum("images", field, value, what, crate::image::mip_of)
}

fn address(value: Toml, field: &str, what: &str) -> Result<dome_render::AddressMode, String> {
    crate::asset_schema::parse_enum("images", field, value, what, address_of)
}

fn nodes(value: Toml, what: &str, schema: &dyn Schema) -> Result<Vec<Node>, String> {
    value
        .array_items(&format!("the nodes of {what}"))?
        .into_iter()
        .enumerate()
        .map(|(index, item)| node(item, &format!("node {index} of {what}"), schema))
        .collect()
}

fn node(value: Toml, what: &str, schema: &dyn Schema) -> Result<Node, String> {
    crate::schema::check_object("scene.node", &value, what)?;
    let mut id = None;
    let mut parent = None;
    let mut transform = None;
    let mut prefab = None;
    let mut model = None;
    let mut overrides = Vec::new();
    let mut additions = Vec::new();
    let mut removals = Vec::new();
    let mut components = BTreeMap::new();
    for (key, value) in value.object_fields(what)? {
        match key.as_str() {
            "id" => id = Some(value.string_value(&format!("the id of {what}"))?),
            "parent" => {
                parent = Some(crate::schema::parse_reference(
                    "scene.node",
                    "parent",
                    value,
                    &format!("the parent of {what}"),
                )?);
            }
            "transform" => {
                transform = Some(crate::transform::parse(
                    value,
                    &format!("the transform of {what}"),
                )?);
            }
            "prefab" => {
                prefab = Some(crate::folder::relative_path(
                    &value.string_value(&format!("the prefab of {what}"))?,
                ));
            }
            "model" => {
                model = Some(ModelId::new(crate::schema::parse_reference(
                    "scene.node",
                    "model",
                    value,
                    &format!("the model of {what}"),
                )?));
            }
            "overrides" => {
                overrides = instance_overrides(value, &format!("the overrides of {what}"))?;
            }
            "additions" => {
                additions = nodes(value, &format!("the additions of {what}"), schema)?;
            }
            "removals" => {
                removals = value
                    .array_items(&format!("the removals of {what}"))?
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| item.string_value(&format!("removal {index} of {what}")))
                    .collect::<Result<Vec<_>, String>>()?;
            }
            other => {
                let component = schema.parse(other, value, &format!("the {other} of {what}"))?;
                components.insert(component.name(), component);
            }
        }
    }
    let id = id.ok_or_else(|| format!("{what} holds no id"))?;
    if id.is_empty() {
        return Err(format!("{what} holds no id"));
    }
    let id = checked(id, ReferenceKind::Node)?;
    Ok(Node {
        id,
        parent,
        transform: transform.unwrap_or(dome_math::Transform::IDENTITY),
        prefab,
        model,
        owner: None,
        overrides,
        additions,
        removals,
        components,
    })
}

fn instance_overrides(value: Toml, what: &str) -> Result<Vec<InstanceOverride>, String> {
    value
        .array_items(what)?
        .into_iter()
        .enumerate()
        .map(|(index, item)| {
            let what = format!("override {index} of {what}");
            crate::schema::check_object("scene.override", &item, &what)?;
            let mut node = None;
            let mut path = None;
            let mut value = None;
            for (key, held) in item.object_fields(&what)? {
                match key.as_str() {
                    "node" => {
                        node = Some(crate::schema::parse_reference(
                            "scene.override",
                            "node",
                            held,
                            &format!("the node of {what}"),
                        )?);
                    }
                    "path" => path = Some(held.string_value(&format!("the path of {what}"))?),
                    "value" => value = Some(Value::parse(held, &format!("the value of {what}"))?),
                    other => return Err(format!("{what} holds the unknown field {other}")),
                }
            }
            Ok(InstanceOverride {
                node: node.ok_or_else(|| format!("{what} names no node"))?,
                path: path.ok_or_else(|| format!("{what} names no path"))?,
                value: value.ok_or_else(|| format!("{what} holds no value"))?,
            })
        })
        .collect()
}

fn vec3(value: Toml, what: &str) -> Result<Vec3, String> {
    Ok(Vec3::from_array(floats(value, what)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extended_material_fields_parse() {
        let text = "id = \"m\"\nbase_color = [1, 1, 1]\nalpha = 1\nalpha_mode = \"opaque\"\nalpha_cutoff = 0.5\nmetallic = 0\nroughness = 0.5\nnormal_scale = 1\nocclusion_strength = 1\nemissive = [0, 0, 0]\nspecular = 0.5\nspecular_color = [1.2, 0.6, 0.3]\nspecular_color_image = \"img\"\nspecular_image = \"img\"\nclearcoat = 0.8\nclearcoat_image = \"img\"\nclearcoat_normal_scale = 2\nsheen_color = [0.9, 0.8, 0.7]\nsheen_roughness = 0.4\nanisotropy = 0.6\nanisotropy_rotation = 1.5\nanisotropy_image = \"img\"\nior = 1.33\ntransmission = 0.9\ntransmission_image = \"img\"\nthickness = 0.25\nthickness_image = \"img\"\nattenuation_color = [0.2, 0.5, 0.8]\nattenuation_distance = 0.5\niridescence = 0.9\niridescence_image = \"img\"\niridescence_ior = 1.6\niridescence_thickness_minimum = 200\niridescence_thickness_maximum = 800\niridescence_thickness_image = \"img\"\ndispersion = 0.5\n";
        let entry = material(Toml::parse(text, "the material").unwrap(), "the material").unwrap();
        let asset = &entry.asset;
        assert_eq!(asset.specular, 0.5);
        assert_eq!(asset.specular_color.x, 1.2);
        assert_eq!(asset.specular_color.y, 0.6);
        assert_eq!(asset.specular_color.z, 0.3);
        assert!(asset.specular_color_image.is_some());
        assert!(asset.specular_image.is_some());
        assert_eq!(asset.clearcoat, 0.8);
        assert!(asset.clearcoat_image.is_some());
        assert_eq!(asset.clearcoat_normal_scale, 2.0);
        assert_eq!(asset.sheen_color.y, 0.8);
        assert_eq!(asset.sheen_roughness, 0.4);
        assert_eq!(asset.anisotropy, 0.6);
        assert_eq!(asset.anisotropy_rotation, 1.5);
        assert!(asset.anisotropy_image.is_some());
        assert_eq!(asset.ior, 1.33);
        assert_eq!(asset.transmission, 0.9);
        assert!(asset.transmission_image.is_some());
        assert_eq!(asset.thickness, 0.25);
        assert!(asset.thickness_image.is_some());
        assert_eq!(asset.attenuation_color.y, 0.5);
        assert_eq!(asset.attenuation_distance, 0.5);
        assert_eq!(asset.iridescence, 0.9);
        assert!(asset.iridescence_image.is_some());
        assert_eq!(asset.iridescence_ior, 1.6);
        assert_eq!(asset.iridescence_thickness_minimum, 200.0);
        assert_eq!(asset.iridescence_thickness_maximum, 800.0);
        assert!(asset.iridescence_thickness_image.is_some());
        assert_eq!(asset.dispersion, 0.5);
    }

    #[test]
    fn asset_parsing_reads_required_and_one_of_metadata() {
        let missing = Toml::object([("id", Toml::string("s"))]);
        let error = sound(missing, "the sound").unwrap_err();
        assert!(error.contains("path"), "{error}");
        let panorama = Toml::object([
            ("id", Toml::string("sky")),
            ("path", Toml::string("assets/sky.hdr")),
            ("capture", Toml::boolean(false)),
        ]);
        let entry = environment(panorama, "the environment").unwrap();
        assert!(!entry.capture());
        let both = Toml::object([
            ("id", Toml::string("sky")),
            ("path", Toml::string("assets/sky.hdr")),
            ("capture", Toml::boolean(true)),
        ]);
        let error = environment(both, "the environment").unwrap_err();
        assert!(error.contains("alternative"), "{error}");
        let malformed = Toml::object([
            (
                "position",
                Toml::array(vec![Toml::from(0.0), Toml::from(1.0)]),
            ),
            (
                "normal",
                Toml::array(vec![Toml::from(0.0), Toml::from(0.0), Toml::from(1.0)]),
            ),
            ("uv", Toml::array(vec![Toml::from(0.0), Toml::from(0.0)])),
        ]);
        assert!(vertex(malformed, "the vertex").is_err());
        let vertex = vertex(
            Toml::object([
                (
                    "position",
                    Toml::array(vec![Toml::from(0.0), Toml::from(1.0), Toml::from(2.0)]),
                ),
                (
                    "normal",
                    Toml::array(vec![Toml::from(0.0), Toml::from(0.0), Toml::from(1.0)]),
                ),
                ("uv", Toml::array(vec![Toml::from(0.0), Toml::from(0.0)])),
            ]),
            "the vertex",
        )
        .unwrap();
        assert_eq!(vertex.uv1, [0.0, 0.0]);
        assert_eq!(vertex.color, [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(vertex.tangent, [0.0, 0.0, 0.0, 0.0]);
    }
}
