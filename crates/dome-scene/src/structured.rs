use crate::animation::AnimationEntry;
use crate::environment::{EnvironmentEntry, EnvironmentSource};
use crate::image::{ImageEntry, ImageSource, address_name, filter_name, mip_name};
use crate::material::MaterialEntry;
use crate::mesh::{Geometry, MeshEntry};
use crate::node::{InstanceOverride, Node};
use crate::object::{FieldValue, StructuredEntry};
use crate::sound::SoundEntry;
use dome_material::{FACTORS, FactorValue};
use dome_render::environment::Atmosphere;

fn factor_field_value(value: FactorValue) -> FieldValue {
    match value {
        FactorValue::Number(bits) => FieldValue::Number(f32::from_bits(bits)),
        FactorValue::Vector3(bits) => FieldValue::Vector(vec![
            f32::from_bits(bits[0]),
            f32::from_bits(bits[1]),
            f32::from_bits(bits[2]),
        ]),
        FactorValue::Bool(value) => FieldValue::Bool(value),
        FactorValue::Mode(mode) => FieldValue::Text(String::from(mode.name())),
    }
}

impl StructuredEntry for ImageEntry {
    const SCHEMA: &'static str = "images";

    fn visit_fields(&self, out: &mut Vec<(&'static str, FieldValue)>) {
        out.push(("id", FieldValue::Text(self.id.clone())));
        match &self.source {
            ImageSource::Path(path) => out.push((
                "path",
                FieldValue::Text(path.to_string_lossy().into_owned()),
            )),
            ImageSource::Model { model, image } => {
                out.push(("model", FieldValue::Text(String::from(model.as_str()))));
                out.push(("image", FieldValue::Whole(u64::from(*image))));
            }
        }
        out.push((
            "min_filter",
            FieldValue::Text(String::from(filter_name(self.sampler.min_filter))),
        ));
        out.push((
            "mag_filter",
            FieldValue::Text(String::from(filter_name(self.sampler.mag_filter))),
        ));
        out.push((
            "mip_filter",
            FieldValue::Text(String::from(mip_name(self.sampler.mip_filter))),
        ));
        out.push((
            "wrap_u",
            FieldValue::Text(String::from(address_name(self.sampler.address_mode_u))),
        ));
        out.push((
            "wrap_v",
            FieldValue::Text(String::from(address_name(self.sampler.address_mode_v))),
        ));
    }
}

impl StructuredEntry for SoundEntry {
    const SCHEMA: &'static str = "sounds";

    fn visit_fields(&self, out: &mut Vec<(&'static str, FieldValue)>) {
        out.push(("id", FieldValue::Text(self.id.clone())));
        out.push((
            "path",
            FieldValue::Text(self.path.to_string_lossy().into_owned()),
        ));
        out.push(("stream", FieldValue::Bool(self.stream)));
    }
}

impl StructuredEntry for EnvironmentEntry {
    const SCHEMA: &'static str = "environments";

    fn visit_fields(&self, out: &mut Vec<(&'static str, FieldValue)>) {
        out.push(("id", FieldValue::Text(self.id.clone())));
        match &self.source {
            EnvironmentSource::Panorama(path) => out.push((
                "path",
                FieldValue::Text(path.to_string_lossy().into_owned()),
            )),
            EnvironmentSource::Atmosphere(_) => out.push(("atmosphere", FieldValue::Object)),
            EnvironmentSource::Capture => out.push(("capture", FieldValue::Bool(true))),
        }
    }
}

impl StructuredEntry for Atmosphere {
    const SCHEMA: &'static str = "environment.atmosphere";

    fn visit_fields(&self, out: &mut Vec<(&'static str, FieldValue)>) {
        out.push(("sun_elevation", FieldValue::Number(self.sun_elevation)));
        out.push(("sun_azimuth", FieldValue::Number(self.sun_azimuth)));
        out.push(("sun_intensity", FieldValue::Number(self.sun_intensity)));
        out.push(("rayleigh", FieldValue::Number(self.rayleigh)));
        out.push(("mie", FieldValue::Number(self.mie)));
        out.push(("mie_anisotropy", FieldValue::Number(self.mie_anisotropy)));
        out.push(("ozone", FieldValue::Number(self.ozone)));
        out.push((
            "ground_albedo",
            FieldValue::Vector(self.ground_albedo.to_array().to_vec()),
        ));
        out.push(("altitude", FieldValue::Number(self.altitude)));
    }
}

impl StructuredEntry for AnimationEntry {
    const SCHEMA: &'static str = "animations";

    fn visit_fields(&self, out: &mut Vec<(&'static str, FieldValue)>) {
        out.push(("id", FieldValue::Text(self.id.clone())));
        out.push((
            "model",
            FieldValue::Text(String::from(self.asset.model_of().as_str())),
        ));
        out.push((
            "animation",
            FieldValue::Whole(u64::from(self.asset.index())),
        ));
        out.push((
            "targets",
            FieldValue::Texts(
                self.asset
                    .targets()
                    .iter()
                    .map(|target| String::from(target.as_str()))
                    .collect(),
            ),
        ));
    }
}

impl StructuredEntry for MeshEntry {
    const SCHEMA: &'static str = "meshes";

    fn visit_fields(&self, out: &mut Vec<(&'static str, FieldValue)>) {
        out.push(("id", FieldValue::Text(self.id.clone())));
        match self.asset.geometry() {
            Geometry::Shape(shape) => {
                out.push(("shape", FieldValue::Text(String::from(shape.name()))));
            }
            Geometry::Vertices(vertices) => {
                out.push(("vertices", FieldValue::Objects(vertices.len())));
            }
            Geometry::Model {
                model,
                mesh,
                primitive,
            } => {
                out.push(("model", FieldValue::Text(String::from(model.as_str()))));
                out.push(("mesh", FieldValue::Whole(u64::from(*mesh))));
                out.push(("primitive", FieldValue::Whole(u64::from(*primitive))));
            }
        }
    }
}

impl StructuredEntry for InstanceOverride {
    const SCHEMA: &'static str = "scene.override";

    fn visit_fields(&self, out: &mut Vec<(&'static str, FieldValue)>) {
        out.push(("node", FieldValue::Text(self.node.clone())));
        out.push(("path", FieldValue::Text(self.path.clone())));
        out.push(("value", FieldValue::Value(self.value.clone())));
    }
}

impl StructuredEntry for Node {
    const SCHEMA: &'static str = "scene.node";

    fn visit_fields(&self, out: &mut Vec<(&'static str, FieldValue)>) {
        out.push(("id", FieldValue::Text(self.id.clone())));
        if let Some(parent) = &self.parent {
            out.push(("parent", FieldValue::Text(parent.clone())));
        }
        out.push(("transform", FieldValue::Object));
        if let Some(prefab) = self.prefab() {
            out.push((
                "prefab",
                FieldValue::Text(prefab.to_string_lossy().into_owned()),
            ));
        }
        if let Some(model) = self.model() {
            out.push(("model", FieldValue::Text(String::from(model.as_str()))));
        }
        out.push(("overrides", FieldValue::Objects(self.overrides().len())));
        out.push(("additions", FieldValue::Objects(self.additions().len())));
        out.push(("removals", FieldValue::Texts(self.removals().to_vec())));
    }
}

impl StructuredEntry for MaterialEntry {
    const SCHEMA: &'static str = "materials";

    fn visit_fields(&self, out: &mut Vec<(&'static str, FieldValue)>) {
        out.push(("id", FieldValue::Text(self.id.clone())));
        for spec in FACTORS {
            let value = self.asset.factors.factor(spec.field);
            out.push((spec.field.name(), factor_field_value(value)));
        }
        for slot in dome_material::TextureSlot::ALL {
            let Some(texture) = self.asset.texture(slot) else {
                continue;
            };
            out.push((
                IMAGE_NAMES[slot.index()],
                FieldValue::Text(String::from(texture.image.as_str())),
            ));
            out.push((
                COORDINATE_NAMES[slot.index()],
                FieldValue::Text(String::from(texture.coordinate.name())),
            ));
            out.push((TRANSFORM_NAMES[slot.index()], FieldValue::Object));
        }
    }
}

fn texture_names(suffix: &str) -> [&'static str; dome_material::TextureSlot::COUNT] {
    std::array::from_fn(|at| {
        let name = format!("{}_{suffix}", dome_material::TextureSlot::NAMES[at]);
        &*Box::leak(name.into_boxed_str())
    })
}

static IMAGE_NAMES: std::sync::LazyLock<[&'static str; dome_material::TextureSlot::COUNT]> =
    std::sync::LazyLock::new(|| texture_names("image"));
static COORDINATE_NAMES: std::sync::LazyLock<[&'static str; dome_material::TextureSlot::COUNT]> =
    std::sync::LazyLock::new(|| texture_names("coordinate"));
static TRANSFORM_NAMES: std::sync::LazyLock<[&'static str; dome_material::TextureSlot::COUNT]> =
    std::sync::LazyLock::new(|| texture_names("transform"));

impl StructuredEntry for dome_material::TextureTransform {
    const SCHEMA: &'static str = "material.texture_transform";

    fn visit_fields(&self, out: &mut Vec<(&'static str, FieldValue)>) {
        out.push((
            "offset",
            FieldValue::Vector(self.offset.to_array().to_vec()),
        ));
        out.push(("rotation", FieldValue::Number(self.rotation)));
        out.push(("scale", FieldValue::Vector(self.scale.to_array().to_vec())));
    }
}

impl StructuredEntry for dome_render::Vertex {
    const SCHEMA: &'static str = "mesh.vertex";

    fn visit_fields(&self, out: &mut Vec<(&'static str, FieldValue)>) {
        out.push(("position", FieldValue::Vector(self.position.to_vec())));
        out.push(("normal", FieldValue::Vector(self.normal.to_vec())));
        out.push(("uv", FieldValue::Vector(self.uv.to_vec())));
        out.push(("uv1", FieldValue::Vector(self.uv1.to_vec())));
        out.push(("color", FieldValue::Vector(self.color.to_vec())));
        out.push(("tangent", FieldValue::Vector(self.tangent.to_vec())));
    }
}
