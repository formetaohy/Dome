use crate::install::NodeMap;
use dome_ecs::{
    AttenuationColorOverride, AttenuationDistanceOverride, BaseColorOverride, ClearcoatOverride,
    ClearcoatRoughnessOverride, DispersionOverride, EmissiveOverride, EmissiveStrengthOverride,
    Entity, IorOverride, IridescenceIorOverride, IridescenceOverride,
    IridescenceThicknessMaximumOverride, IridescenceThicknessMinimumOverride, MetallicOverride,
    RoughnessOverride, SheenColorOverride, SheenRoughnessOverride, SpecularColorOverride,
    SpecularOverride, ThicknessOverride, TransmissionOverride, World,
};
use dome_math::Vec4;
use dome_render::{blend_distance, blend_f32, blend_vec3, blend_vec4};
use dome_scene::MaterialEntry;
use dome_scene::field::vector_toml;
use dome_toml::Toml;

pub(crate) const FIELDS: &[&str] = &[
    "id",
    "base_color",
    "alpha",
    "emissive",
    "emissive_strength",
    "metallic",
    "roughness",
    "dispersion",
    "sheen_color",
    "sheen_roughness",
    "specular",
    "specular_color",
    "clearcoat",
    "clearcoat_roughness",
    "iridescence",
    "iridescence_ior",
    "iridescence_thickness_minimum",
    "iridescence_thickness_maximum",
    "ior",
    "transmission",
    "attenuation_color",
    "attenuation_distance",
    "thickness",
];

pub fn observe_materials(world: &World) -> Toml {
    let Some(nodes) = world.resource::<NodeMap>() else {
        return Toml::array(Vec::new());
    };
    let mut materials = nodes
        .scene()
        .materials()
        .iter()
        .map(|entry| {
            let entity = nodes.material_entity(entry.id.as_str());
            (entry.id.clone(), material_toml(world, entity, entry))
        })
        .collect::<Vec<_>>();
    materials.sort_by(|left, right| left.0.cmp(&right.0));
    Toml::array(materials.into_iter().map(|(_, held)| held).collect())
}

fn material_toml(world: &World, entity: Option<Entity>, entry: &MaterialEntry) -> Toml {
    let asset = &entry.asset;
    macro_rules! scalar {
        ($component:ty, $authored:expr) => {{
            let held = entity
                .and_then(|entity| world.get::<$component>(entity))
                .map(|held| (held.value, held.weight));
            blend_f32($authored, held)
        }};
    }
    macro_rules! vector3 {
        ($component:ty, $authored:expr) => {{
            let held = entity
                .and_then(|entity| world.get::<$component>(entity))
                .map(|held| (held.value, held.weight));
            blend_vec3($authored, held)
        }};
    }
    let authored_color = Vec4::new(
        asset.base_color.x,
        asset.base_color.y,
        asset.base_color.z,
        asset.alpha,
    );
    let base_color = blend_vec4(
        authored_color,
        entity
            .and_then(|entity| world.get::<BaseColorOverride>(entity))
            .map(|held| (held.value, held.weight)),
    );
    let attenuation_distance = {
        let held = entity
            .and_then(|entity| world.get::<AttenuationDistanceOverride>(entity))
            .map(|held| (held.value, held.weight));
        blend_distance(asset.attenuation_distance, held)
    };
    let emissive = vector3!(EmissiveOverride, asset.emissive);
    let emissive_strength = scalar!(EmissiveStrengthOverride, asset.emissive_strength);
    let metallic = scalar!(MetallicOverride, asset.metallic);
    let roughness = scalar!(RoughnessOverride, asset.roughness);
    let dispersion = scalar!(DispersionOverride, asset.dispersion);
    let sheen_color = vector3!(SheenColorOverride, asset.sheen_color);
    let specular_color = vector3!(SpecularColorOverride, asset.specular_color);
    let sheen_roughness = scalar!(SheenRoughnessOverride, asset.sheen_roughness);
    let clearcoat = scalar!(ClearcoatOverride, asset.clearcoat);
    let clearcoat_roughness = scalar!(ClearcoatRoughnessOverride, asset.clearcoat_roughness);
    let iridescence = scalar!(IridescenceOverride, asset.iridescence);
    let ior = scalar!(IorOverride, asset.ior);
    let iridescence_ior = scalar!(IridescenceIorOverride, asset.iridescence_ior);
    let iridescence_thickness_minimum = scalar!(
        IridescenceThicknessMinimumOverride,
        asset.iridescence_thickness_minimum
    );
    let iridescence_thickness_maximum = scalar!(
        IridescenceThicknessMaximumOverride,
        asset.iridescence_thickness_maximum
    );
    let transmission = scalar!(TransmissionOverride, asset.transmission);
    let specular = scalar!(SpecularOverride, asset.specular);
    let attenuation_color = vector3!(AttenuationColorOverride, asset.attenuation_color);
    let thickness = scalar!(ThicknessOverride, asset.thickness);
    Toml::object([
        ("id", Toml::string(entry.id.as_str())),
        (
            "base_color",
            vector_toml([base_color.x, base_color.y, base_color.z]),
        ),
        ("alpha", Toml::from(base_color.w)),
        ("emissive", vector_toml(emissive.to_array())),
        ("emissive_strength", Toml::from(emissive_strength)),
        ("metallic", Toml::from(metallic)),
        ("roughness", Toml::from(roughness)),
        ("dispersion", Toml::from(dispersion)),
        ("sheen_color", vector_toml(sheen_color.to_array())),
        ("sheen_roughness", Toml::from(sheen_roughness)),
        ("specular", Toml::from(specular)),
        ("specular_color", vector_toml(specular_color.to_array())),
        ("clearcoat", Toml::from(clearcoat)),
        ("clearcoat_roughness", Toml::from(clearcoat_roughness)),
        ("iridescence", Toml::from(iridescence)),
        ("iridescence_ior", Toml::from(iridescence_ior)),
        (
            "iridescence_thickness_minimum",
            Toml::from(iridescence_thickness_minimum),
        ),
        (
            "iridescence_thickness_maximum",
            Toml::from(iridescence_thickness_maximum),
        ),
        ("ior", Toml::from(ior)),
        ("transmission", Toml::from(transmission)),
        (
            "attenuation_color",
            vector_toml(attenuation_color.to_array()),
        ),
        (
            "attenuation_distance",
            if attenuation_distance.is_finite() {
                Toml::from(attenuation_distance)
            } else {
                Toml::infinite()
            },
        ),
        ("thickness", Toml::from(thickness)),
    ])
}
