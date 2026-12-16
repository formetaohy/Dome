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
    crate::asset_schema::check_entry("models", &value, what)?;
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
    crate::asset_schema::check_entry("sounds", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let id = fields
        .need("id")?
        .string_value(&format!("the id of {what}"))?;
    let path = fields
        .need("path")?
        .string_value(&format!("the path of {what}"))?;
    let stream = match fields.take("stream") {
        Some(stream) => stream.boolean_value(&format!("the stream of {what}"))?,
        None => false,
    };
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
    crate::asset_schema::check_entry("environments", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let id = fields
        .need("id")?
        .string_value(&format!("the id of {what}"))?;
    let path = fields.take("path");
    let atmosphere = fields.take("atmosphere");
    let capture = match fields.take("capture") {
        Some(value) => value.boolean_value(&format!("the capture of {what}"))?,
        None => false,
    };
    fields.done()?;
    match (path, atmosphere, capture) {
        (Some(path), None, false) => {
            let path = path.string_value(&format!("the path of {what}"))?;
            Ok(EnvironmentEntry::new(
                id,
                crate::folder::relative_path(&path),
            ))
        }
        (None, Some(value), false) => {
            let what = format!("the atmosphere of {what}");
            Ok(EnvironmentEntry::with_atmosphere(
                id,
                atmosphere_asset(value, &what)?,
            ))
        }
        (None, None, true) => Ok(EnvironmentEntry::captured(id)),
        (Some(_), Some(_), _) => Err(format!("{what} holds a panorama and an atmosphere")),
        (Some(_), None, true) => Err(format!("{what} holds a panorama and a capture")),
        (None, Some(_), true) => Err(format!("{what} holds an atmosphere and a capture")),
        (None, None, false) => Err(format!("{what} holds no panorama, atmosphere or capture")),
    }
}

fn atmosphere_asset(value: Toml, what: &str) -> Result<Atmosphere, String> {
    crate::asset_schema::check_entry("environment.atmosphere", &value, what)?;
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
    crate::asset_schema::check_entry("images", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let id = fields
        .need("id")?
        .string_value(&format!("the id of {what}"))?;
    let path = fields.take("path");
    let model = fields.take("model");
    let index = fields.take("image");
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
    fields.done()?;
    let sampler = SamplerDesc {
        min_filter,
        mag_filter,
        mip_filter,
        address_mode_u: wrap_u,
        address_mode_v: wrap_v,
        compare: None,
    };
    let entry = match (path, model, index) {
        (Some(path), None, None) => ImageEntry::new(
            id,
            crate::folder::relative_path(&path.string_value(&format!("the path of {what}"))?),
        ),
        (None, Some(model), Some(index)) => ImageEntry::embedded(
            id,
            ModelId::new(crate::asset_schema::parse_reference(
                "images",
                "model",
                model,
                &format!("the model of {what}"),
            )?),
            index_count(index, &format!("the image of {what}"))?,
        ),
        _ => return Err(format!("{what} holds no single source")),
    };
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
    crate::asset_schema::check_entry("meshes", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let id = fields
        .need("id")?
        .string_value(&format!("the id of {what}"))?;
    let shape = fields.take("shape");
    let vertices = fields.take("vertices");
    let model = fields.take("model");
    let mesh = fields.take("mesh");
    let primitive = fields.take("primitive");
    fields.done()?;
    let asset = match (shape, vertices, model, mesh, primitive) {
        (Some(shape), None, None, None, None) => {
            let shape = crate::asset_schema::parse_enum(
                "meshes",
                "shape",
                shape,
                &format!("the shape of {what}"),
                Shape::from_name,
            )?;
            MeshAsset::shape(shape)
        }
        (None, Some(vertices), None, None, None) => {
            let items = vertices.array_items(&format!("the vertices of {what}"))?;
            MeshAsset::vertices(
                items
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| vertex(item, &format!("vertex {index} of {what}")))
                    .collect::<Result<Vec<Vertex>, String>>()?,
            )
        }
        (None, None, Some(model), Some(mesh), Some(primitive)) => MeshAsset::model(
            ModelId::new(crate::asset_schema::parse_reference(
                "meshes",
                "model",
                model,
                &format!("the model of {what}"),
            )?),
            index_count(mesh, &format!("the mesh of {what}"))?,
            index_count(primitive, &format!("the primitive of {what}"))?,
        ),
        _ => return Err(format!("{what} holds no single geometry")),
    };
    Ok(MeshEntry::new(id, asset))
}

fn index_count(value: Toml, what: &str) -> Result<u32, String> {
    let count = value.u64_value(what)?;
    u32::try_from(count).map_err(|_| format!("{what} holds {count}"))
}

fn vertex(value: Toml, what: &str) -> Result<Vertex, String> {
    crate::asset_schema::check_entry("mesh.vertex", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let position = floats(fields.need("position")?, &format!("the position of {what}"))?;
    let normal = floats(fields.need("normal")?, &format!("the normal of {what}"))?;
    let uv = floats(fields.need("uv")?, &format!("the uv of {what}"))?;
    let uv1 = match fields.take("uv1") {
        Some(value) => floats(value, &format!("the second uv of {what}"))?,
        None => [0.0; 2],
    };
    let color = match fields.take("color") {
        Some(value) => floats(value, &format!("the color of {what}"))?,
        None => [1.0, 1.0, 1.0, 1.0],
    };
    let tangent = match fields.take("tangent") {
        Some(value) => floats(value, &format!("the tangent of {what}"))?,
        None => [0.0; 4],
    };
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
    crate::asset_schema::check_entry("animations", &value, what)?;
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
    crate::asset_schema::check_entry("materials", &value, what)?;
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
    let double_sided = match fields.take("double_sided") {
        Some(value) => value.boolean_value(&format!("the double sided flag of {what}"))?,
        None => false,
    };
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
    let emissive_strength = match fields.take("emissive_strength") {
        Some(value) => value.f32_value(&format!("the emissive strength of {what}"))?,
        None => 1.0,
    };
    let dielectric = match fields.take("dielectric") {
        Some(value) => value.f32_value(&format!("the dielectric reflectance of {what}"))?,
        None => 0.04,
    };
    let unlit = match fields.take("unlit") {
        Some(value) => value.boolean_value(&format!("the unlit flag of {what}"))?,
        None => false,
    };
    let clearcoat = match fields.take("clearcoat") {
        Some(value) => value.f32_value(&format!("the clearcoat factor of {what}"))?,
        None => 0.0,
    };
    let clearcoat_roughness = match fields.take("clearcoat_roughness") {
        Some(value) => value.f32_value(&format!("the clearcoat roughness factor of {what}"))?,
        None => 0.0,
    };
    let specular = match fields.take("specular") {
        Some(value) => value.f32_value(&format!("the specular factor of {what}"))?,
        None => 1.0,
    };
    let specular_color = match fields.take("specular_color") {
        Some(value) => vec3(value, &format!("the specular color of {what}"))?,
        None => dome_math::Vec3::ONE,
    };
    let specular_image = material_texture(&mut fields, "specular", what)?;
    let specular_color_image = material_texture(&mut fields, "specular_color", what)?;
    let clearcoat_image = material_texture(&mut fields, "clearcoat", what)?;
    let clearcoat_roughness_image = material_texture(&mut fields, "clearcoat_roughness", what)?;
    let clearcoat_normal_image = material_texture(&mut fields, "clearcoat_normal", what)?;
    let clearcoat_normal_scale = match fields.take("clearcoat_normal_scale") {
        Some(value) => value.f32_value(&format!("the clearcoat normal scale of {what}"))?,
        None => 1.0,
    };
    let sheen_color = match fields.take("sheen_color") {
        Some(value) => vec3(value, &format!("the sheen color of {what}"))?,
        None => dome_math::Vec3::ZERO,
    };
    let sheen_roughness = match fields.take("sheen_roughness") {
        Some(value) => value.f32_value(&format!("the sheen roughness factor of {what}"))?,
        None => 0.0,
    };
    let sheen_color_image = material_texture(&mut fields, "sheen_color", what)?;
    let sheen_roughness_image = material_texture(&mut fields, "sheen_roughness", what)?;
    let anisotropy = match fields.take("anisotropy") {
        Some(value) => value.f32_value(&format!("the anisotropy strength of {what}"))?,
        None => 0.0,
    };
    let anisotropy_rotation = match fields.take("anisotropy_rotation") {
        Some(value) => value.f32_value(&format!("the anisotropy rotation of {what}"))?,
        None => 0.0,
    };
    let anisotropy_image = material_texture(&mut fields, "anisotropy", what)?;
    let ior = match fields.take("ior") {
        Some(value) => value.f32_value(&format!("the index of refraction of {what}"))?,
        None => 1.5,
    };
    let transmission = match fields.take("transmission") {
        Some(value) => value.f32_value(&format!("the transmission factor of {what}"))?,
        None => 0.0,
    };
    let transmission_image = material_texture(&mut fields, "transmission", what)?;
    let thickness = match fields.take("thickness") {
        Some(value) => value.f32_value(&format!("the thickness factor of {what}"))?,
        None => 0.0,
    };
    let thickness_image = material_texture(&mut fields, "thickness", what)?;
    let attenuation_color = match fields.take("attenuation_color") {
        Some(value) => vec3(value, &format!("the attenuation color of {what}"))?,
        None => dome_math::Vec3::ONE,
    };
    let attenuation_distance = match fields.take("attenuation_distance") {
        Some(value) => value.f32_value(&format!("the attenuation distance of {what}"))?,
        None => f32::INFINITY,
    };
    let iridescence = match fields.take("iridescence") {
        Some(value) => value.f32_value(&format!("the iridescence factor of {what}"))?,
        None => 0.0,
    };
    let iridescence_image = material_texture(&mut fields, "iridescence", what)?;
    let iridescence_ior = match fields.take("iridescence_ior") {
        Some(value) => {
            value.f32_value(&format!("the iridescence index of refraction of {what}"))?
        }
        None => 1.3,
    };
    let iridescence_thickness_minimum = match fields.take("iridescence_thickness_minimum") {
        Some(value) => value.f32_value(&format!("the iridescence thickness minimum of {what}"))?,
        None => 100.0,
    };
    let iridescence_thickness_maximum = match fields.take("iridescence_thickness_maximum") {
        Some(value) => value.f32_value(&format!("the iridescence thickness maximum of {what}"))?,
        None => 400.0,
    };
    let iridescence_thickness_image = material_texture(&mut fields, "iridescence_thickness", what)?;
    let dispersion = match fields.take("dispersion") {
        Some(value) => value.f32_value(&format!("the dispersion of {what}"))?,
        None => 0.0,
    };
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
    let coordinate = match coordinate {
        Some(value) => texture_coordinate(
            value,
            &format!("{slot}_coordinate"),
            &format!("the {slot} coordinate of {what}"),
        )?,
        None => TextureCoordinate::First,
    };
    let transform = match transform {
        Some(value) => texture_transform(value, &format!("the {slot} transform of {what}"))?,
        None => TextureTransform::IDENTITY,
    };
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
    crate::asset_schema::check_entry("material.texture_transform", &value, what)?;
    let mut fields = Fields::of(value, what)?;
    let offset = match fields.take("offset") {
        Some(value) => Vec2::from_array(floats(value, &format!("the offset of {what}"))?),
        None => Vec2::ZERO,
    };
    let rotation = match fields.take("rotation") {
        Some(value) => value.f32_value(&format!("the rotation of {what}"))?,
        None => 0.0,
    };
    let scale = match fields.take("scale") {
        Some(value) => Vec2::from_array(floats(value, &format!("the scale of {what}"))?),
        None => Vec2::ONE,
    };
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
}
