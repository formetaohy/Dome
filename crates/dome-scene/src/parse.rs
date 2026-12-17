use crate::animation::{AnimationAsset, AnimationEntry};
use crate::component::{ReferenceKind, Schema};
use crate::environment::EnvironmentEntry;
use crate::graph::{GraphEntry, parse as graph};
use crate::image::{ImageEntry, address_of, filter_of, mip_of};
use crate::material::{MaterialAsset, MaterialEntry, MaterialTexture};
use crate::mesh::{MeshAsset, MeshEntry};
use crate::model::ModelEntry;
use crate::node::{InstanceOverride, Node};
use crate::nodes::Nodes;
use crate::object::ObjectFields;
use crate::reference::{ImageId, ModelId, NodeId};
use crate::scene::{FORMAT, Scene};
use crate::shape::Shape;
use crate::sound::SoundEntry;
use crate::table::Table;
use dome_material::{
    AlphaMode, MaterialFactors, SamplerDesc, TextureCoordinate, TextureSlot, TextureTransform,
};
use dome_math::{Vec2, Vec3};
use dome_render::Vertex;
use dome_render::environment::Atmosphere;
use dome_toml::Toml;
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
    let mut scene = crate::object::ObjectFields::of(
        crate::schema::root_spec(),
        Toml::parse(text, what)?,
        what,
    )?;
    let format = scene.take_text("format")?;
    if format != FORMAT && format != crate::prefab::FORMAT {
        return Err(format!("{what} holds the format {format}"));
    }
    let prefab = format == crate::prefab::FORMAT;
    let models = read_models(scene.take_array("models")?, what)?;
    let images = images(scene.take_array("images")?, what)?;
    let sounds = sounds(scene.take_array("sounds")?, what)?;
    let environments = environments(scene.take_array("environments")?, what)?;
    let meshes = meshes(scene.take_array("meshes")?, what)?;
    let materials = materials(scene.take_array("materials")?, what)?;
    let animations = animations(scene.take_array("animations")?, what)?;
    let graphs = scene
        .take_array("graphs")?
        .into_iter()
        .enumerate()
        .map(|(index, item)| graph(item, &format!("graph {index} of {what}")))
        .collect::<Result<Vec<GraphEntry>, String>>()?;
    let nodes = nodes(scene.take_array("nodes")?, what, schema.as_ref())?;
    let views = views(scene.take("views")?, what)?;
    scene.done()?;
    Ok(Scene {
        revision: crate::revision::next(),
        root,
        schema,
        prefab,
        owners: Arc::new(crate::owner::Owners::new()),
        prefabs: Arc::new(std::collections::BTreeSet::new()),
        catalog: Arc::new(std::collections::BTreeMap::new()),
        catalog_assets: Arc::new(std::collections::BTreeSet::new()),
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
        views,
    })
}

fn views(value: Toml, what: &str) -> Result<crate::view::ViewLayout, String> {
    let spec = crate::schema::views_spec();
    let mut fields = ObjectFields::of(spec, value, format!("the views of {what}"))?;
    let layout = fields.take_enum("layout", crate::view::ViewLayout::of_name)?;
    let separation = fields.take_optional_number("separation")?;
    fields.done()?;
    match layout {
        crate::view::ViewLayout::Stereo { .. } => {
            let separation = separation
                .ok_or_else(|| format!("the views of {what} holds no stereo separation"))?;
            let held = crate::view::ViewLayout::Stereo { separation };
            held.check(&format!("the views of {what}"))?;
            Ok(held)
        }
        held => {
            if separation.is_some() {
                return Err(format!(
                    "the views of {what} holds a stereo separation beside the {} layout",
                    held.name(),
                ));
            }
            Ok(held)
        }
    }
}

fn read_models(items: Vec<Toml>, what: &str) -> Result<Vec<ModelEntry>, String> {
    items
        .into_iter()
        .enumerate()
        .map(|(index, item)| model(item, &format!("model {index} of {what}")))
        .collect()
}

fn model(value: Toml, what: &str) -> Result<ModelEntry, String> {
    let mut fields = ObjectFields::of(crate::asset_schema::spec("models"), value, what)?;
    let id = fields.take_text("id")?;
    let path = fields.take_text("path")?;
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

fn sounds(items: Vec<Toml>, what: &str) -> Result<Vec<SoundEntry>, String> {
    items
        .into_iter()
        .enumerate()
        .map(|(index, item)| sound(item, &format!("sound {index} of {what}")))
        .collect()
}

fn sound(value: Toml, what: &str) -> Result<SoundEntry, String> {
    let mut fields = ObjectFields::of(crate::asset_schema::spec("sounds"), value, what)?;
    let id = fields.take_text("id")?;
    let path = fields.take_text("path")?;
    let stream = fields.take_bool("stream")?;
    fields.done()?;
    let mut entry = SoundEntry::new(id, crate::folder::relative_path(&path));
    entry.stream = stream;
    Ok(entry)
}

fn environments(items: Vec<Toml>, what: &str) -> Result<Vec<EnvironmentEntry>, String> {
    items
        .into_iter()
        .enumerate()
        .map(|(index, item)| environment(item, &format!("environment {index} of {what}")))
        .collect()
}

fn environment(value: Toml, what: &str) -> Result<EnvironmentEntry, String> {
    let spec = crate::asset_schema::spec("environments");
    let source = spec.choose_one_of(&value, what)?;
    let mut fields = ObjectFields::of(spec, value, what)?;
    let id = fields.take_text("id")?;
    let path = fields.take_optional_text("path")?;
    let atmosphere = fields.take_optional("atmosphere")?;
    let capture = fields.take_bool("capture")?;
    fields.done()?;
    let entry = match source {
        0 => {
            let path = path.expect("the selected environment holds its path");
            EnvironmentEntry::new(id, crate::folder::relative_path(&path))
        }
        1 => {
            let value = atmosphere.expect("the selected environment holds its atmosphere");
            let what = format!("the atmosphere of {what}");
            EnvironmentEntry::with_atmosphere(id, atmosphere_asset(value, &what)?)
        }
        2 => {
            assert!(capture, "the capture of {what} is true");
            EnvironmentEntry::captured(id)
        }
        _ => unreachable!("the environments schema holds its alternatives"),
    };
    Ok(entry)
}

pub(crate) fn atmosphere_asset(value: Toml, what: &str) -> Result<Atmosphere, String> {
    let mut fields = ObjectFields::of(
        crate::asset_schema::spec("environment.atmosphere"),
        value,
        what,
    )?;
    let held = Atmosphere {
        sun_elevation: fields.take_number("sun_elevation")?,
        sun_azimuth: fields.take_number("sun_azimuth")?,
        sun_intensity: fields.take_number("sun_intensity")?,
        rayleigh: fields.take_number("rayleigh")?,
        mie: fields.take_number("mie")?,
        mie_anisotropy: fields.take_number("mie_anisotropy")?,
        ozone: fields.take_number("ozone")?,
        ground_albedo: Vec3::from_array(fields.take_vector::<3>("ground_albedo")?),
        altitude: fields.take_number("altitude")?,
    };
    fields.done()?;
    held.validate().map_err(|error| format!("{what} {error}"))?;
    Ok(held)
}

fn images(items: Vec<Toml>, what: &str) -> Result<Vec<ImageEntry>, String> {
    items
        .into_iter()
        .enumerate()
        .map(|(index, item)| image(item, &format!("image {index} of {what}")))
        .collect()
}

fn image(value: Toml, what: &str) -> Result<ImageEntry, String> {
    let spec = crate::asset_schema::spec("images");
    let source = spec.choose_one_of(&value, what)?;
    let mut fields = ObjectFields::of(spec, value, what)?;
    let id = fields.take_text("id")?;
    let min_filter = fields.take_enum("min_filter", filter_of)?;
    let mag_filter = fields.take_enum("mag_filter", filter_of)?;
    let mip_filter = fields.take_enum("mip_filter", mip_of)?;
    let wrap_u = fields.take_enum("wrap_u", address_of)?;
    let wrap_v = fields.take_enum("wrap_v", address_of)?;
    let path = fields.take_optional_text("path")?;
    let model = fields.take_optional_reference("model")?;
    let image = fields.take_optional_whole("image")?;
    fields.done()?;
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
            let path = path.expect("the selected image holds its path");
            ImageEntry::new(id, crate::folder::relative_path(&path))
        }
        1 => {
            let model = model.expect("the selected image holds its model");
            let index = index_count(
                image.expect("the selected image holds its index"),
                &format!("the image of {what}"),
            )?;
            ImageEntry::embedded(id, ModelId::new(model), index)
        }
        _ => unreachable!("the images schema holds its alternatives"),
    };
    Ok(entry.with_sampler(sampler))
}

fn meshes(items: Vec<Toml>, what: &str) -> Result<Vec<MeshEntry>, String> {
    items
        .into_iter()
        .enumerate()
        .map(|(index, item)| mesh(item, &format!("mesh {index} of {what}")))
        .collect()
}

fn mesh(value: Toml, what: &str) -> Result<MeshEntry, String> {
    let spec = crate::asset_schema::spec("meshes");
    let source = spec.choose_one_of(&value, what)?;
    let mut fields = ObjectFields::of(spec, value, what)?;
    let id = fields.take_text("id")?;
    let shape = fields.take_optional_enum("shape", Shape::from_name)?;
    let vertices = fields.take_optional_array("vertices")?;
    let model = fields.take_optional_reference("model")?;
    let mesh = fields.take_optional_whole("mesh")?;
    let primitive = fields.take_optional_whole("primitive")?;
    fields.done()?;
    let asset = match source {
        0 => MeshAsset::shape(shape.expect("the selected mesh holds its shape")),
        1 => MeshAsset::vertices(
            vertices
                .expect("the selected mesh holds its vertices")
                .into_iter()
                .enumerate()
                .map(|(index, item)| vertex(item, &format!("vertex {index} of {what}")))
                .collect::<Result<Vec<Vertex>, String>>()?,
        ),
        2 => MeshAsset::model(
            ModelId::new(model.expect("the selected mesh holds its model")),
            index_count(
                mesh.expect("the selected mesh holds its mesh index"),
                &format!("the mesh of {what}"),
            )?,
            index_count(
                primitive.expect("the selected mesh holds its primitive index"),
                &format!("the primitive of {what}"),
            )?,
        ),
        _ => unreachable!("the meshes schema holds its alternatives"),
    };
    Ok(MeshEntry::new(id, asset))
}

fn index_count(count: u64, what: &str) -> Result<u32, String> {
    u32::try_from(count).map_err(|_| format!("{what} holds {count}"))
}

fn vertex(value: Toml, what: &str) -> Result<Vertex, String> {
    let mut fields = ObjectFields::of(crate::asset_schema::spec("mesh.vertex"), value, what)?;
    let position = fields.take_vector::<3>("position")?;
    let normal = fields.take_vector::<3>("normal")?;
    let uv = fields.take_vector::<2>("uv")?;
    let uv1 = fields.take_vector::<2>("uv1")?;
    let color = fields.take_vector::<4>("color")?;
    let tangent = fields.take_vector::<4>("tangent")?;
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

fn animations(items: Vec<Toml>, what: &str) -> Result<Vec<AnimationEntry>, String> {
    items
        .into_iter()
        .enumerate()
        .map(|(index, item)| animation(item, &format!("animation {index} of {what}")))
        .collect()
}

fn animation(value: Toml, what: &str) -> Result<AnimationEntry, String> {
    let mut fields = ObjectFields::of(crate::asset_schema::spec("animations"), value, what)?;
    let id = fields.take_text("id")?;
    let model = ModelId::new(fields.take_reference("model")?);
    let index = index_count(
        fields.take_whole("animation")?,
        &format!("the animation of {what}"),
    )?;
    let targets = fields
        .take_references("targets")?
        .into_iter()
        .map(NodeId::new)
        .collect::<Vec<NodeId>>();
    fields.done()?;
    Ok(AnimationEntry::new(
        id,
        AnimationAsset::model(model, index, targets),
    ))
}

fn materials(items: Vec<Toml>, what: &str) -> Result<Vec<MaterialEntry>, String> {
    items
        .into_iter()
        .enumerate()
        .map(|(index, item)| material(item, &format!("material {index} of {what}")))
        .collect()
}

fn material(value: Toml, what: &str) -> Result<MaterialEntry, String> {
    let mut fields = ObjectFields::of(crate::asset_schema::spec("materials"), value, what)?;
    let id = fields.take_text("id")?;
    let mut factors = MaterialFactors::default();
    for spec in dome_material::FACTORS {
        let name = spec.field.name();
        let parsed = match spec.kind {
            dome_material::FactorKind::Number => {
                dome_material::FactorValue::number(fields.take_number(name)?)
            }
            dome_material::FactorKind::Vector3 => dome_material::FactorValue::vector3(
                Vec3::from_array(fields.take_vector::<3>(name)?),
            ),
            dome_material::FactorKind::Bool => {
                dome_material::FactorValue::Bool(fields.take_bool(name)?)
            }
            dome_material::FactorKind::Mode => {
                dome_material::FactorValue::Mode(fields.take_enum(name, AlphaMode::of)?)
            }
        };
        factors.set_factor(spec.field, parsed);
    }
    let mut textures = std::array::from_fn(|_| None);
    for slot in TextureSlot::ALL {
        textures[slot.index()] = material_texture(&mut fields, slot.name(), what)?;
    }
    fields.done()?;
    Ok(MaterialEntry::new(id, MaterialAsset { factors, textures }))
}

fn material_texture(
    fields: &mut ObjectFields,
    slot: &str,
    what: &str,
) -> Result<Option<MaterialTexture>, String> {
    let image_name = format!("{slot}_image");
    let coordinate_name = format!("{slot}_coordinate");
    let transform_name = format!("{slot}_transform");
    let coordinate_explicit = fields.holds(&coordinate_name);
    let transform_explicit = fields.holds(&transform_name);
    let image = fields.take_optional_reference(&image_name)?;
    let coordinate = fields.take_enum(&coordinate_name, TextureCoordinate::of)?;
    let transform = texture_transform(
        fields.take(&transform_name)?,
        &format!("the {slot} transform of {what}"),
    )?;
    let Some(image) = image else {
        if coordinate_explicit || transform_explicit {
            return Err(format!(
                "{what} places the {slot} texture it holds no image"
            ));
        }
        return Ok(None);
    };
    Ok(Some(
        MaterialTexture::new(ImageId::new(image))
            .coordinate(coordinate)
            .transform(transform),
    ))
}

fn texture_transform(value: Toml, what: &str) -> Result<TextureTransform, String> {
    let mut fields = ObjectFields::of(
        crate::asset_schema::spec("material.texture_transform"),
        value,
        what,
    )?;
    let offset = Vec2::from_array(fields.take_vector::<2>("offset")?);
    let rotation = fields.take_number("rotation")?;
    let scale = Vec2::from_array(fields.take_vector::<2>("scale")?);
    fields.done()?;
    Ok(TextureTransform {
        offset,
        rotation,
        scale,
    })
}

fn nodes(items: Vec<Toml>, what: &str, schema: &dyn Schema) -> Result<Vec<Node>, String> {
    items
        .into_iter()
        .enumerate()
        .map(|(index, item)| node(item, &format!("node {index} of {what}"), schema))
        .collect()
}

fn node(value: Toml, what: &str, schema: &dyn Schema) -> Result<Node, String> {
    let mut fields = ObjectFields::of(crate::schema::node_spec(), value, what)?;
    let id = fields.take_text("id")?;
    let parent = fields.take_optional_reference("parent")?;
    let transform = crate::transform::parse(
        fields.take("transform")?,
        &format!("the transform of {what}"),
    )?;
    let prefab = fields
        .take_optional_text("prefab")?
        .map(|path| crate::folder::relative_path(&path));
    let model = fields.take_optional_reference("model")?.map(ModelId::new);
    let overrides = instance_overrides(
        fields.take_array("overrides")?,
        &format!("the overrides of {what}"),
    )?;
    let additions = nodes(
        fields.take_array("additions")?,
        &format!("the additions of {what}"),
        schema,
    )?;
    let removals = fields.take_texts("removals")?;
    let mut components = BTreeMap::new();
    for (name, value) in fields.into_extensions()? {
        let component = schema.parse(&name, value, &format!("the {name} of {what}"))?;
        components.insert(component.name(), component);
    }
    let id = checked(id, ReferenceKind::Node)?;
    Ok(Node {
        id,
        parent,
        transform,
        prefab,
        model,
        owner: None,
        overrides,
        additions,
        removals,
        components,
    })
}

fn instance_overrides(items: Vec<Toml>, what: &str) -> Result<Vec<InstanceOverride>, String> {
    items
        .into_iter()
        .enumerate()
        .map(|(index, item)| {
            let what = format!("override {index} of {what}");
            let mut fields = ObjectFields::of(crate::schema::override_spec(), item, &what)?;
            let node = fields.take_reference("node")?;
            let path = fields.take_text("path")?;
            let value = fields.take_value("value")?;
            fields.done()?;
            Ok(InstanceOverride { node, path, value })
        })
        .collect()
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
        assert!(asset.texture_of("specular_color").is_some());
        assert!(asset.texture_of("specular").is_some());
        assert_eq!(asset.clearcoat, 0.8);
        assert!(asset.texture_of("clearcoat").is_some());
        assert_eq!(asset.clearcoat_normal_scale, 2.0);
        assert_eq!(asset.sheen_color.y, 0.8);
        assert_eq!(asset.sheen_roughness, 0.4);
        assert_eq!(asset.anisotropy, 0.6);
        assert_eq!(asset.anisotropy_rotation, 1.5);
        assert!(asset.texture_of("anisotropy").is_some());
        assert_eq!(asset.ior, 1.33);
        assert_eq!(asset.transmission, 0.9);
        assert!(asset.texture_of("transmission").is_some());
        assert_eq!(asset.thickness, 0.25);
        assert!(asset.texture_of("thickness").is_some());
        assert_eq!(asset.attenuation_color.y, 0.5);
        assert_eq!(asset.attenuation_distance, 0.5);
        assert_eq!(asset.iridescence, 0.9);
        assert!(asset.texture_of("iridescence").is_some());
        assert_eq!(asset.iridescence_ior, 1.6);
        assert_eq!(asset.iridescence_thickness_minimum, 200.0);
        assert_eq!(asset.iridescence_thickness_maximum, 800.0);
        assert!(asset.texture_of("iridescence_thickness").is_some());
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

    #[test]
    fn every_asset_parser_reads_its_whole_schema() {
        let model = model(
            Toml::object([
                ("id", Toml::string("m")),
                ("path", Toml::string("assets/models/a.glb")),
            ]),
            "the model",
        )
        .unwrap();
        assert_eq!(model.id, "m");
        let sound = sound(
            Toml::object([
                ("id", Toml::string("s")),
                ("path", Toml::string("assets/a.wav")),
                ("stream", Toml::boolean(true)),
            ]),
            "the sound",
        )
        .unwrap();
        assert!(sound.stream);
        let panorama = environment(
            Toml::object([
                ("id", Toml::string("sky")),
                ("path", Toml::string("assets/sky.hdr")),
            ]),
            "the environment",
        )
        .unwrap();
        assert!(panorama.panorama().is_some());
        let atmosphere = environment(
            Toml::parse(
                "id = \"air\"\n[atmosphere]\nsun_elevation = 10\nsun_azimuth = 20\nsun_intensity = 2\nrayleigh = 1\nmie = 1\nmie_anisotropy = 0.5\nozone = 1\nground_albedo = [0.1, 0.2, 0.3]\naltitude = 100\n",
                "the environment",
            )
            .unwrap(),
            "the environment",
        )
        .unwrap();
        let held = atmosphere.atmosphere().unwrap();
        assert_eq!(held.sun_elevation, 10.0);
        assert_eq!(held.altitude, 100.0);
        let captured = environment(
            Toml::object([
                ("id", Toml::string("shot")),
                ("capture", Toml::boolean(true)),
            ]),
            "the environment",
        )
        .unwrap();
        assert!(captured.capture());
        let path_image = image(
            Toml::object([
                ("id", Toml::string("i")),
                ("path", Toml::string("assets/a.png")),
                ("min_filter", Toml::string("linear")),
                ("mag_filter", Toml::string("nearest")),
                ("mip_filter", Toml::string("linear")),
                ("wrap_u", Toml::string("repeat")),
                ("wrap_v", Toml::string("clamp")),
            ]),
            "the image",
        )
        .unwrap();
        assert!(path_image.source.path().is_some());
        let embedded = image(
            Toml::object([
                ("id", Toml::string("i")),
                ("model", Toml::string("m")),
                ("image", Toml::whole(1)),
                ("min_filter", Toml::string("linear")),
                ("mag_filter", Toml::string("linear")),
                ("mip_filter", Toml::string("linear")),
                ("wrap_u", Toml::string("repeat")),
                ("wrap_v", Toml::string("repeat")),
            ]),
            "the image",
        )
        .unwrap();
        assert_eq!(embedded.source.model().unwrap().1, 1);
        let shaped = mesh(
            Toml::object([("id", Toml::string("m")), ("shape", Toml::string("cube"))]),
            "the mesh",
        )
        .unwrap();
        assert_eq!(shaped.asset.shape_of(), Some(Shape::Cube));
        let vertex_toml = || {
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
            ])
        };
        let vertices = mesh(
            Toml::object([
                ("id", Toml::string("v")),
                (
                    "vertices",
                    Toml::array(vec![vertex_toml(), vertex_toml(), vertex_toml()]),
                ),
            ]),
            "the mesh",
        )
        .unwrap();
        assert_eq!(vertices.asset.vertex_count(), 3);
        let imported = mesh(
            Toml::object([
                ("id", Toml::string("i")),
                ("model", Toml::string("m")),
                ("mesh", Toml::whole(0)),
                ("primitive", Toml::whole(2)),
            ]),
            "the mesh",
        )
        .unwrap();
        assert_eq!(imported.asset.model_of().unwrap().2, 2);
        let clip = animation(
            Toml::object([
                ("id", Toml::string("walk")),
                ("model", Toml::string("m")),
                ("animation", Toml::whole(0)),
                ("targets", Toml::array(vec![Toml::string("joint")])),
            ]),
            "the animation",
        )
        .unwrap();
        assert_eq!(clip.asset.targets()[0].as_str(), "joint");
        let material_entry = material(
            Toml::parse(
                "id = \"m\"\nmetallic = 0.5\nbase_color_image = \"i\"\nbase_color_coordinate = \"second\"\nbase_color_transform = { offset = [0.25, 0.5], rotation = 0.5, scale = [2, 3] }\n",
                "the material",
            )
            .unwrap(),
            "the material",
        )
        .unwrap();
        let texture = material_entry.asset.texture_of("base_color").unwrap();
        assert_eq!(texture.coordinate, TextureCoordinate::Second);
        assert_eq!(texture.transform.offset, Vec2::new(0.25, 0.5));
        let graph_entry = graph(
            Toml::parse(
                "id = \"g\"\nentry = \"idle\"\nparameters = [{ name = \"speed\", number = 1.0 }, { name = \"run\", boolean = true }]\nstates = [{ id = \"idle\", clip = \"walk\", speed = 1.0, looped = true }, { id = \"run\", clip = \"walk\", speed = 2.0, looped = false }]\ntransitions = [{ from = \"idle\", to = \"run\", fade = 0.2, exit = 0.5, conditions = [{ parameter = \"speed\", comparison = \"above\", number = 0.5 }, { parameter = \"run\", comparison = \"equal\", boolean = true }] }]\n",
                "the graph",
            )
            .unwrap(),
            "the graph",
        )
        .unwrap();
        assert_eq!(graph_entry.asset.parameters().len(), 2);
        assert_eq!(graph_entry.asset.states().len(), 2);
        assert_eq!(graph_entry.asset.transitions()[0].conditions().len(), 2);
    }
}

#[cfg(test)]
mod node_tests {
    use super::*;
    use crate::component::{Component, ComponentSpec};
    use crate::field::Axis;
    use crate::scene::Scene;
    use crate::value::Value;
    use std::any::Any;

    struct TestSchema;

    impl Schema for TestSchema {
        fn specs(&self) -> &[&'static ComponentSpec] {
            &[]
        }

        fn spec(&self, _name: &str) -> Option<&'static ComponentSpec> {
            None
        }

        fn parse(&self, name: &str, value: Toml, what: &str) -> Result<Box<dyn Component>, String> {
            if name != "probe" {
                return Err(format!("{what} holds the unknown component {name}"));
            }
            let mut fields = dome_toml::Fields::of(value, what)?;
            let text = fields.need("value")?.string_value(what)?;
            fields.done()?;
            Ok(Box::new(Probe(text)))
        }

        fn create(&self, _scene: &Scene, _name: &str) -> Result<Box<dyn Component>, String> {
            Ok(Box::new(Probe(String::new())))
        }
    }

    #[derive(Clone, Debug, PartialEq)]
    struct Probe(String);

    impl Component for Probe {
        fn name(&self) -> &'static str {
            "probe"
        }

        fn clone_box(&self) -> Box<dyn Component> {
            Box::new(self.clone())
        }

        fn equals(&self, other: &dyn Component) -> bool {
            other
                .as_any()
                .downcast_ref::<Self>()
                .is_some_and(|other| self == other)
        }

        fn read(&self, field: &str) -> Option<Value> {
            (field == "value").then(|| Value::Text(self.0.clone()))
        }

        fn write(
            &mut self,
            field: &str,
            _axis: Option<Axis>,
            _value: &Value,
        ) -> Result<crate::Effect, String> {
            Err(format!("the probe holds no property {field}"))
        }

        fn observed(&self) -> Toml {
            Toml::object([("value", Toml::string(self.0.as_str()))])
        }

        fn runtime(&self) -> Toml {
            self.observed()
        }

        fn validate(&self, _scene: &Scene, _node: &str) -> Result<(), String> {
            Ok(())
        }

        fn as_any(&self) -> &dyn Any {
            self
        }

        fn as_any_mut(&mut self) -> &mut dyn Any {
            self
        }

        fn references(&self, _kind: ReferenceKind, _id: &str) -> bool {
            false
        }

        fn remap(&mut self, _prefix: &str) {}
    }

    #[test]
    fn node_parsing_reads_the_whole_node_spec_and_keeps_components() {
        let text = "\
id = \"hero\"
parent = \"root\"
transform = { translation = [1.0, 2.0, 3.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [2.0, 2.0, 2.0] }
prefab = \"prefabs/hero.toml\"
model = \"model\"
overrides = [{ node = \"child\", path = \"transform.translation\", value = [1.0, 0.0, 0.0] }]
additions = [{ id = \"extra\" }]
removals = [\"old\"]
probe = { value = \"held\" }
";
        let parsed = node(
            Toml::parse(text, "the node").unwrap(),
            "the node",
            &TestSchema,
        )
        .unwrap();
        assert_eq!(parsed.id, "hero");
        assert_eq!(parsed.parent.as_deref(), Some("root"));
        assert_eq!(parsed.transform().translation, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(
            parsed.prefab(),
            Some(std::path::Path::new("prefabs/hero.toml"))
        );
        assert_eq!(parsed.model().unwrap().as_str(), "model");
        assert_eq!(parsed.overrides().len(), 1);
        assert_eq!(parsed.overrides()[0].node, "child");
        assert_eq!(parsed.overrides()[0].path, "transform.translation");
        assert_eq!(
            parsed.overrides()[0].value,
            Value::Vector(Vec3::new(1.0, 0.0, 0.0))
        );
        assert_eq!(parsed.additions().len(), 1);
        assert_eq!(parsed.additions()[0].id, "extra");
        assert_eq!(parsed.removals(), ["old"]);
        let probe = parsed
            .component_by_name("probe")
            .expect("the extension stays");
        assert_eq!(probe.read("value"), Some(Value::Text(String::from("held"))));

        let minimal = node(
            Toml::object([("id", Toml::string("solo"))]),
            "the node",
            &TestSchema,
        )
        .unwrap();
        assert_eq!(minimal.transform(), dome_math::Transform::IDENTITY);
        assert!(minimal.overrides().is_empty());
        assert!(minimal.additions().is_empty());
        assert!(minimal.removals().is_empty());
        assert_eq!(minimal.components().count(), 0);

        let unknown = Toml::object([
            ("id", Toml::string("solo")),
            ("ghost", Toml::object(std::iter::empty::<(&str, Toml)>())),
        ]);
        let error = node(unknown, "the node", &TestSchema).unwrap_err();
        assert!(error.contains("ghost"), "{error}");
    }

    #[test]
    fn views_parsing_reads_layouts_and_rejects_bad_stereo() {
        let parse = |text: &str| views(Toml::parse(text, "the views").unwrap(), "the views");
        assert_eq!(parse("").unwrap(), crate::ViewLayout::Single);
        assert_eq!(
            parse("layout = \"single\"").unwrap(),
            crate::ViewLayout::Single
        );
        assert_eq!(
            parse("layout = \"columns\"").unwrap(),
            crate::ViewLayout::Columns
        );
        assert_eq!(parse("layout = \"rows\"").unwrap(), crate::ViewLayout::Rows);
        let stereo = parse("layout = \"stereo\"\nseparation = 0.064").unwrap();
        assert!(matches!(
            stereo,
            crate::ViewLayout::Stereo { separation } if (separation - 0.064).abs() < 1e-6,
        ));
        assert!(parse("layout = \"stereo\"").is_err());
        assert!(parse("layout = \"stereo\"\nseparation = 0.0").is_err());
        assert!(parse("layout = \"columns\"\nseparation = 0.064").is_err());
        assert!(parse("layout = \"panorama\"").is_err());
        let scene = Scene::parse(
            "format = \"dome_prefab\"\nimages = []\nmeshes = []\nmaterials = []\nnodes = []\n[views]\nlayout = \"rows\"\n",
            ".",
            "the views scene",
            Arc::new(TestSchema),
        )
        .expect("the scene reads its views");
        assert_eq!(scene.views(), crate::ViewLayout::Rows);
        let changed = scene.diff(
            &Scene::parse(
                "format = \"dome_prefab\"\nimages = []\nmeshes = []\nmaterials = []\nnodes = []\n",
                ".",
                "the default views scene",
                Arc::new(TestSchema),
            )
            .expect("the default scene parses"),
        );
        assert!(changed.any());
        assert!(changed.views());
    }

    #[test]
    fn override_parsing_uses_the_override_spec() {
        let value = Toml::parse(
            "node = \"child\"\npath = \"camera.near\"\nvalue = 0.1\n",
            "the override",
        )
        .unwrap();
        let parsed = instance_overrides(vec![value], "the overrides").unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].node, "child");
        assert_eq!(parsed[0].path, "camera.near");
        assert_eq!(parsed[0].value, Value::Number(0.1));
        let missing = Toml::parse("node = \"child\"\nvalue = 0.1\n", "the override").unwrap();
        let error = instance_overrides(vec![missing], "the overrides").unwrap_err();
        assert!(error.contains("path"), "{error}");
        let extra = Toml::parse(
            "node = \"child\"\npath = \"camera.near\"\nvalue = 0.1\nextra = 1\n",
            "the override",
        )
        .unwrap();
        let error = instance_overrides(vec![extra], "the overrides").unwrap_err();
        assert!(error.contains("extra"), "{error}");
        let bad = Toml::parse(
            "node = \"bad id\"\npath = \"camera.near\"\nvalue = 0.1\n",
            "the override",
        )
        .unwrap();
        let error = instance_overrides(vec![bad], "the overrides").unwrap_err();
        assert!(error.contains("node"), "{error}");
    }
}
