use crate::clip::{Property, Sample};
use crate::layer::AnimationLayer;
use crate::source::ClipSource;
use dome_ecs::{AuthoredTransform, Entity, World};
use dome_math::{Quat, Transform, Vec3};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub(crate) struct Pose {
    entries: Vec<Entry>,
    restoring: Vec<(Entity, Transform)>,
    output: Vec<(Entity, Transform)>,
    weights: Vec<(Entity, ([f32; 4], f32))>,
    cleared_weights: Vec<Entity>,
    held_weights: Vec<Entity>,
    emissives: Vec<(Entity, (Vec3, f32))>,
    cleared_emissives: Vec<Entity>,
    held_emissives: Vec<Entity>,
    intensities: Vec<(Entity, (f32, f32))>,
    cleared_intensities: Vec<Entity>,
    held_intensities: Vec<Entity>,
    colors: Vec<(Entity, (Vec3, f32))>,
    cleared_colors: Vec<Entity>,
    held_colors: Vec<Entity>,
    strengths: Vec<(Entity, (f32, f32))>,
    cleared_strengths: Vec<Entity>,
    held_strengths: Vec<Entity>,
    base_colors: Vec<(Entity, ([f32; 4], f32))>,
    cleared_base_colors: Vec<Entity>,
    held_base_colors: Vec<Entity>,
    metallics: Vec<(Entity, (f32, f32))>,
    cleared_metallics: Vec<Entity>,
    held_metallics: Vec<Entity>,
    roughnesses: Vec<(Entity, (f32, f32))>,
    cleared_roughnesses: Vec<Entity>,
    held_roughnesses: Vec<Entity>,
    ranges: Vec<(Entity, (f32, f32))>,
    cleared_ranges: Vec<Entity>,
    held_ranges: Vec<Entity>,
    spot_inners: Vec<(Entity, (f32, f32))>,
    cleared_spot_inners: Vec<Entity>,
    held_spot_inners: Vec<Entity>,
    spot_outers: Vec<(Entity, (f32, f32))>,
    cleared_spot_outers: Vec<Entity>,
    held_spot_outers: Vec<Entity>,
    dispersions: Vec<(Entity, (f32, f32))>,
    cleared_dispersions: Vec<Entity>,
    held_dispersions: Vec<Entity>,
    iors: Vec<(Entity, (f32, f32))>,
    cleared_iors: Vec<Entity>,
    held_iors: Vec<Entity>,
    iridescence_iors: Vec<(Entity, (f32, f32))>,
    cleared_iridescence_iors: Vec<Entity>,
    held_iridescence_iors: Vec<Entity>,
    iridescence_thickness_minimums: Vec<(Entity, (f32, f32))>,
    cleared_iridescence_thickness_minimums: Vec<Entity>,
    held_iridescence_thickness_minimums: Vec<Entity>,
    iridescence_thickness_maximums: Vec<(Entity, (f32, f32))>,
    cleared_iridescence_thickness_maximums: Vec<Entity>,
    held_iridescence_thickness_maximums: Vec<Entity>,
    transmissions: Vec<(Entity, (f32, f32))>,
    cleared_transmissions: Vec<Entity>,
    held_transmissions: Vec<Entity>,
    speculars: Vec<(Entity, (f32, f32))>,
    cleared_speculars: Vec<Entity>,
    held_speculars: Vec<Entity>,
    attenuation_colors: Vec<(Entity, (Vec3, f32))>,
    cleared_attenuation_colors: Vec<Entity>,
    held_attenuation_colors: Vec<Entity>,
    attenuation_distances: Vec<(Entity, (f32, f32))>,
    cleared_attenuation_distances: Vec<Entity>,
    held_attenuation_distances: Vec<Entity>,
    thicknesses: Vec<(Entity, (f32, f32))>,
    cleared_thicknesses: Vec<Entity>,
    held_thicknesses: Vec<Entity>,
    sheen_colors: Vec<(Entity, (Vec3, f32))>,
    cleared_sheen_colors: Vec<Entity>,
    held_sheen_colors: Vec<Entity>,
    specular_colors: Vec<(Entity, (Vec3, f32))>,
    cleared_specular_colors: Vec<Entity>,
    held_specular_colors: Vec<Entity>,
    sheen_roughnesses: Vec<(Entity, (f32, f32))>,
    cleared_sheen_roughnesses: Vec<Entity>,
    held_sheen_roughnesses: Vec<Entity>,
    clearcoats: Vec<(Entity, (f32, f32))>,
    cleared_clearcoats: Vec<Entity>,
    held_clearcoats: Vec<Entity>,
    clearcoat_roughnesses: Vec<(Entity, (f32, f32))>,
    cleared_clearcoat_roughnesses: Vec<Entity>,
    held_clearcoat_roughnesses: Vec<Entity>,
    iridescences: Vec<(Entity, (f32, f32))>,
    cleared_iridescences: Vec<Entity>,
    held_iridescences: Vec<Entity>,
    posed: Vec<Entity>,
    target: Vec<Entity>,
    slot: Vec<usize>,
    layer: Vec<LayerSlot>,
    stale: bool,
}

#[derive(Clone, Debug)]
struct LayerSlot {
    source: Arc<ClipSource>,
    at: usize,
}

#[derive(Clone, Debug)]
struct Entry {
    entity: Entity,
    authored: Transform,
    translation: Blend<Vec3>,
    rotation: Blend<Quat>,
    scale: Blend<Vec3>,
    weights: Blend<[f32; 4]>,
    emissive: Blend<Vec3>,
    intensity: Blend<f32>,
    color: Blend<Vec3>,
    strength: Blend<f32>,
    base_color: Blend<[f32; 4]>,
    metallic: Blend<f32>,
    roughness: Blend<f32>,
    range: Blend<f32>,
    spot_inner: Blend<f32>,
    spot_outer: Blend<f32>,
    dispersion: Blend<f32>,
    ior: Blend<f32>,
    iridescence_ior: Blend<f32>,
    iridescence_thickness_minimum: Blend<f32>,
    iridescence_thickness_maximum: Blend<f32>,
    transmission: Blend<f32>,
    specular: Blend<f32>,
    attenuation_color: Blend<Vec3>,
    attenuation_distance: Blend<f32>,
    thickness: Blend<f32>,
    sheen_color: Blend<Vec3>,
    specular_color: Blend<Vec3>,
    sheen_roughness: Blend<f32>,
    clearcoat: Blend<f32>,
    clearcoat_roughness: Blend<f32>,
    iridescence: Blend<f32>,
}

#[derive(Clone, Debug)]
struct Blend<T> {
    value: Option<T>,
    weight: f32,
}

impl<T> Blend<T> {
    fn new() -> Self {
        Self {
            value: None,
            weight: 0.0,
        }
    }
}

impl Blend<Vec3> {
    fn add(&mut self, value: Vec3, weight: f32) {
        let total = self.weight + weight;
        self.value = Some(match self.value {
            Some(held) => held * (self.weight / total) + value * (weight / total),
            None => value,
        });
        self.weight = total;
    }

    fn blended(&self, authored: Vec3) -> Vec3 {
        match self.value {
            Some(value) => {
                let held = self.weight.min(1.0);
                authored * (1.0 - held) + value * held
            }
            None => authored,
        }
    }

    fn weighted(&self) -> Option<(Vec3, f32)> {
        self.value.map(|value| (value, self.weight.min(1.0)))
    }
}

impl Blend<f32> {
    fn add(&mut self, value: f32, weight: f32) {
        let total = self.weight + weight;
        self.value = Some(match self.value {
            Some(held) => held * (self.weight / total) + value * (weight / total),
            None => value,
        });
        self.weight = total;
    }

    fn weighted(&self) -> Option<(f32, f32)> {
        self.value.map(|value| (value, self.weight.min(1.0)))
    }
}

impl Blend<[f32; 4]> {
    fn add(&mut self, value: [f32; 4], weight: f32) {
        let total = self.weight + weight;
        self.value = Some(match self.value {
            Some(held) => std::array::from_fn(|index| {
                held[index] * (self.weight / total) + value[index] * (weight / total)
            }),
            None => value,
        });
        self.weight = total;
    }

    fn weighted(&self) -> Option<([f32; 4], f32)> {
        self.value.map(|value| (value, self.weight.min(1.0)))
    }
}

impl Blend<Quat> {
    fn add(&mut self, value: Quat, weight: f32) {
        let total = self.weight + weight;
        self.value = Some(match self.value {
            Some(held) => held.slerp(value, weight / total),
            None => value,
        });
        self.weight = total;
    }

    fn blended(&self, authored: Quat) -> Quat {
        match self.value {
            Some(value) => authored.slerp(value, self.weight.min(1.0)),
            None => authored,
        }
    }
}

impl Entry {
    fn new(entity: Entity, authored: Transform) -> Self {
        Self {
            entity,
            authored,
            translation: Blend::new(),
            rotation: Blend::new(),
            scale: Blend::new(),
            weights: Blend::new(),
            emissive: Blend::new(),
            intensity: Blend::new(),
            color: Blend::new(),
            strength: Blend::new(),
            base_color: Blend::new(),
            metallic: Blend::new(),
            roughness: Blend::new(),
            range: Blend::new(),
            spot_inner: Blend::new(),
            spot_outer: Blend::new(),
            dispersion: Blend::new(),
            ior: Blend::new(),
            iridescence_ior: Blend::new(),
            iridescence_thickness_minimum: Blend::new(),
            iridescence_thickness_maximum: Blend::new(),
            transmission: Blend::new(),
            specular: Blend::new(),
            attenuation_color: Blend::new(),
            attenuation_distance: Blend::new(),
            thickness: Blend::new(),
            sheen_color: Blend::new(),
            specular_color: Blend::new(),
            sheen_roughness: Blend::new(),
            clearcoat: Blend::new(),
            clearcoat_roughness: Blend::new(),
            iridescence: Blend::new(),
        }
    }
}

impl Pose {
    pub(crate) fn new() -> Self {
        Self {
            entries: Vec::new(),
            restoring: Vec::new(),
            output: Vec::new(),
            weights: Vec::new(),
            cleared_weights: Vec::new(),
            held_weights: Vec::new(),
            emissives: Vec::new(),
            cleared_emissives: Vec::new(),
            held_emissives: Vec::new(),
            intensities: Vec::new(),
            cleared_intensities: Vec::new(),
            held_intensities: Vec::new(),
            colors: Vec::new(),
            cleared_colors: Vec::new(),
            held_colors: Vec::new(),
            strengths: Vec::new(),
            cleared_strengths: Vec::new(),
            held_strengths: Vec::new(),
            base_colors: Vec::new(),
            cleared_base_colors: Vec::new(),
            held_base_colors: Vec::new(),
            metallics: Vec::new(),
            cleared_metallics: Vec::new(),
            held_metallics: Vec::new(),
            roughnesses: Vec::new(),
            cleared_roughnesses: Vec::new(),
            held_roughnesses: Vec::new(),
            ranges: Vec::new(),
            cleared_ranges: Vec::new(),
            held_ranges: Vec::new(),
            spot_inners: Vec::new(),
            cleared_spot_inners: Vec::new(),
            held_spot_inners: Vec::new(),
            spot_outers: Vec::new(),
            cleared_spot_outers: Vec::new(),
            held_spot_outers: Vec::new(),
            dispersions: Vec::new(),
            cleared_dispersions: Vec::new(),
            held_dispersions: Vec::new(),
            iors: Vec::new(),
            cleared_iors: Vec::new(),
            held_iors: Vec::new(),
            iridescence_iors: Vec::new(),
            cleared_iridescence_iors: Vec::new(),
            held_iridescence_iors: Vec::new(),
            iridescence_thickness_minimums: Vec::new(),
            cleared_iridescence_thickness_minimums: Vec::new(),
            held_iridescence_thickness_minimums: Vec::new(),
            iridescence_thickness_maximums: Vec::new(),
            cleared_iridescence_thickness_maximums: Vec::new(),
            held_iridescence_thickness_maximums: Vec::new(),
            transmissions: Vec::new(),
            cleared_transmissions: Vec::new(),
            held_transmissions: Vec::new(),
            speculars: Vec::new(),
            cleared_speculars: Vec::new(),
            held_speculars: Vec::new(),
            attenuation_colors: Vec::new(),
            cleared_attenuation_colors: Vec::new(),
            held_attenuation_colors: Vec::new(),
            attenuation_distances: Vec::new(),
            cleared_attenuation_distances: Vec::new(),
            held_attenuation_distances: Vec::new(),
            thicknesses: Vec::new(),
            cleared_thicknesses: Vec::new(),
            held_thicknesses: Vec::new(),
            sheen_colors: Vec::new(),
            cleared_sheen_colors: Vec::new(),
            held_sheen_colors: Vec::new(),
            specular_colors: Vec::new(),
            cleared_specular_colors: Vec::new(),
            held_specular_colors: Vec::new(),
            sheen_roughnesses: Vec::new(),
            cleared_sheen_roughnesses: Vec::new(),
            held_sheen_roughnesses: Vec::new(),
            clearcoats: Vec::new(),
            cleared_clearcoats: Vec::new(),
            held_clearcoats: Vec::new(),
            clearcoat_roughnesses: Vec::new(),
            cleared_clearcoat_roughnesses: Vec::new(),
            held_clearcoat_roughnesses: Vec::new(),
            iridescences: Vec::new(),
            cleared_iridescences: Vec::new(),
            held_iridescences: Vec::new(),
            posed: Vec::new(),
            target: Vec::new(),
            slot: Vec::new(),
            layer: Vec::new(),
            stale: true,
        }
    }

    pub(crate) fn invalidate(&mut self) {
        self.stale = true;
    }

    pub(crate) fn stale(&self) -> bool {
        self.stale
    }

    pub(crate) fn posed(&self) -> &[Entity] {
        &self.posed
    }

    pub(crate) fn posed_weights(&self) -> &[(Entity, ([f32; 4], f32))] {
        &self.weights
    }

    pub(crate) fn cleared_weights(&self) -> &[Entity] {
        &self.cleared_weights
    }

    pub(crate) fn posed_emissives(&self) -> &[(Entity, (Vec3, f32))] {
        &self.emissives
    }

    pub(crate) fn cleared_emissives(&self) -> &[Entity] {
        &self.cleared_emissives
    }

    pub(crate) fn posed_intensities(&self) -> &[(Entity, (f32, f32))] {
        &self.intensities
    }

    pub(crate) fn cleared_intensities(&self) -> &[Entity] {
        &self.cleared_intensities
    }

    pub(crate) fn posed_colors(&self) -> &[(Entity, (Vec3, f32))] {
        &self.colors
    }

    pub(crate) fn cleared_colors(&self) -> &[Entity] {
        &self.cleared_colors
    }

    pub(crate) fn posed_strengths(&self) -> &[(Entity, (f32, f32))] {
        &self.strengths
    }

    pub(crate) fn cleared_strengths(&self) -> &[Entity] {
        &self.cleared_strengths
    }

    pub(crate) fn posed_base_colors(&self) -> &[(Entity, ([f32; 4], f32))] {
        &self.base_colors
    }

    pub(crate) fn cleared_base_colors(&self) -> &[Entity] {
        &self.cleared_base_colors
    }

    pub(crate) fn posed_metallics(&self) -> &[(Entity, (f32, f32))] {
        &self.metallics
    }

    pub(crate) fn cleared_metallics(&self) -> &[Entity] {
        &self.cleared_metallics
    }

    pub(crate) fn posed_roughnesses(&self) -> &[(Entity, (f32, f32))] {
        &self.roughnesses
    }

    pub(crate) fn cleared_roughnesses(&self) -> &[Entity] {
        &self.cleared_roughnesses
    }

    pub(crate) fn posed_ranges(&self) -> &[(Entity, (f32, f32))] {
        &self.ranges
    }

    pub(crate) fn cleared_ranges(&self) -> &[Entity] {
        &self.cleared_ranges
    }

    pub(crate) fn posed_spot_inners(&self) -> &[(Entity, (f32, f32))] {
        &self.spot_inners
    }

    pub(crate) fn cleared_spot_inners(&self) -> &[Entity] {
        &self.cleared_spot_inners
    }

    pub(crate) fn posed_spot_outers(&self) -> &[(Entity, (f32, f32))] {
        &self.spot_outers
    }

    pub(crate) fn cleared_spot_outers(&self) -> &[Entity] {
        &self.cleared_spot_outers
    }

    pub(crate) fn posed_dispersions(&self) -> &[(Entity, (f32, f32))] {
        &self.dispersions
    }

    pub(crate) fn cleared_dispersions(&self) -> &[Entity] {
        &self.cleared_dispersions
    }

    pub(crate) fn posed_iors(&self) -> &[(Entity, (f32, f32))] {
        &self.iors
    }

    pub(crate) fn cleared_iors(&self) -> &[Entity] {
        &self.cleared_iors
    }

    pub(crate) fn posed_iridescence_iors(&self) -> &[(Entity, (f32, f32))] {
        &self.iridescence_iors
    }

    pub(crate) fn cleared_iridescence_iors(&self) -> &[Entity] {
        &self.cleared_iridescence_iors
    }

    pub(crate) fn posed_iridescence_thickness_minimums(&self) -> &[(Entity, (f32, f32))] {
        &self.iridescence_thickness_minimums
    }

    pub(crate) fn cleared_iridescence_thickness_minimums(&self) -> &[Entity] {
        &self.cleared_iridescence_thickness_minimums
    }

    pub(crate) fn posed_iridescence_thickness_maximums(&self) -> &[(Entity, (f32, f32))] {
        &self.iridescence_thickness_maximums
    }

    pub(crate) fn cleared_iridescence_thickness_maximums(&self) -> &[Entity] {
        &self.cleared_iridescence_thickness_maximums
    }

    pub(crate) fn posed_transmissions(&self) -> &[(Entity, (f32, f32))] {
        &self.transmissions
    }

    pub(crate) fn cleared_transmissions(&self) -> &[Entity] {
        &self.cleared_transmissions
    }

    pub(crate) fn posed_speculars(&self) -> &[(Entity, (f32, f32))] {
        &self.speculars
    }

    pub(crate) fn cleared_speculars(&self) -> &[Entity] {
        &self.cleared_speculars
    }

    pub(crate) fn posed_attenuation_colors(&self) -> &[(Entity, (Vec3, f32))] {
        &self.attenuation_colors
    }

    pub(crate) fn cleared_attenuation_colors(&self) -> &[Entity] {
        &self.cleared_attenuation_colors
    }

    pub(crate) fn posed_attenuation_distances(&self) -> &[(Entity, (f32, f32))] {
        &self.attenuation_distances
    }

    pub(crate) fn cleared_attenuation_distances(&self) -> &[Entity] {
        &self.cleared_attenuation_distances
    }

    pub(crate) fn posed_thicknesses(&self) -> &[(Entity, (f32, f32))] {
        &self.thicknesses
    }

    pub(crate) fn cleared_thicknesses(&self) -> &[Entity] {
        &self.cleared_thicknesses
    }

    pub(crate) fn posed_sheen_colors(&self) -> &[(Entity, (Vec3, f32))] {
        &self.sheen_colors
    }

    pub(crate) fn cleared_sheen_colors(&self) -> &[Entity] {
        &self.cleared_sheen_colors
    }

    pub(crate) fn posed_specular_colors(&self) -> &[(Entity, (Vec3, f32))] {
        &self.specular_colors
    }

    pub(crate) fn cleared_specular_colors(&self) -> &[Entity] {
        &self.cleared_specular_colors
    }

    pub(crate) fn posed_sheen_roughnesses(&self) -> &[(Entity, (f32, f32))] {
        &self.sheen_roughnesses
    }

    pub(crate) fn cleared_sheen_roughnesses(&self) -> &[Entity] {
        &self.cleared_sheen_roughnesses
    }

    pub(crate) fn posed_clearcoats(&self) -> &[(Entity, (f32, f32))] {
        &self.clearcoats
    }

    pub(crate) fn cleared_clearcoats(&self) -> &[Entity] {
        &self.cleared_clearcoats
    }

    pub(crate) fn posed_clearcoat_roughnesses(&self) -> &[(Entity, (f32, f32))] {
        &self.clearcoat_roughnesses
    }

    pub(crate) fn cleared_clearcoat_roughnesses(&self) -> &[Entity] {
        &self.cleared_clearcoat_roughnesses
    }

    pub(crate) fn posed_iridescences(&self) -> &[(Entity, (f32, f32))] {
        &self.iridescences
    }

    pub(crate) fn cleared_iridescences(&self) -> &[Entity] {
        &self.cleared_iridescences
    }

    pub(crate) fn resolve(
        &mut self,
        world: &World,
        layers: &[AnimationLayer],
    ) -> &[(Entity, Transform)] {
        if self.stale {
            self.rebuild(world, layers);
        }
        self.refresh(world);
        self.reset();
        self.sample(layers);
        self.compose();
        &self.output
    }

    fn rebuild(&mut self, world: &World, layers: &[AnimationLayer]) {
        let authored = world.column::<AuthoredTransform>();
        self.target.clear();
        for layer in layers.iter().filter(|layer| layer.active()) {
            self.target.extend_from_slice(layer.source().targets());
        }
        self.target.sort_unstable();
        self.target.dedup();
        self.restoring.clear();
        for entity in &self.posed {
            if self.target.binary_search(entity).is_ok() {
                continue;
            }
            if let Some(held) = authored.and_then(|column| column.get(*entity)) {
                self.restoring.push((*entity, held.0));
            }
        }
        self.entries.clear();
        for entity in &self.target {
            let held = authored
                .and_then(|column| column.get(*entity))
                .unwrap_or_else(|| {
                    panic!(
                        "an animation targets entity {}, which holds no authored transform",
                        entity.index(),
                    )
                });
            self.entries.push(Entry::new(*entity, held.0));
        }
        self.slot.clear();
        self.layer.clear();
        for layer in layers.iter().filter(|layer| layer.active()) {
            let at = self.slot.len();
            let source = layer.source();
            for entity in source.targets() {
                let entry = self
                    .entries
                    .binary_search_by_key(entity, |entry| entry.entity)
                    .expect("a pose holds an entry for every target its layers name");
                self.slot.push(entry);
            }
            self.layer.push(LayerSlot {
                source: Arc::clone(layer.source_arc()),
                at,
            });
        }
        std::mem::swap(&mut self.posed, &mut self.target);
        self.target.clear();
        self.stale = false;
    }

    fn refresh(&mut self, world: &World) {
        let authored = world.column::<AuthoredTransform>();
        for entry in &mut self.entries {
            entry.authored = authored
                .and_then(|column| column.get(entry.entity))
                .unwrap_or_else(|| {
                    panic!(
                        "an animation targets entity {}, which holds no authored transform",
                        entry.entity.index(),
                    )
                })
                .0;
        }
    }

    fn reset(&mut self) {
        for entry in &mut self.entries {
            entry.translation = Blend::new();
            entry.rotation = Blend::new();
            entry.scale = Blend::new();
            entry.weights = Blend::new();
            entry.emissive = Blend::new();
            entry.intensity = Blend::new();
            entry.color = Blend::new();
            entry.strength = Blend::new();
            entry.base_color = Blend::new();
            entry.metallic = Blend::new();
            entry.roughness = Blend::new();
            entry.range = Blend::new();
            entry.spot_inner = Blend::new();
            entry.spot_outer = Blend::new();
            entry.dispersion = Blend::new();
            entry.ior = Blend::new();
            entry.iridescence_ior = Blend::new();
            entry.iridescence_thickness_minimum = Blend::new();
            entry.iridescence_thickness_maximum = Blend::new();
            entry.transmission = Blend::new();
            entry.specular = Blend::new();
            entry.attenuation_color = Blend::new();
            entry.attenuation_distance = Blend::new();
            entry.thickness = Blend::new();
            entry.sheen_color = Blend::new();
            entry.specular_color = Blend::new();
            entry.sheen_roughness = Blend::new();
            entry.clearcoat = Blend::new();
            entry.clearcoat_roughness = Blend::new();
            entry.iridescence = Blend::new();
        }
    }

    fn sample(&mut self, layers: &[AnimationLayer]) {
        let mut active = 0;
        for layer in layers {
            if !layer.active() {
                continue;
            }
            let weight = layer.weight();
            let held = self
                .layer
                .get(active)
                .unwrap_or_else(|| panic!("an animation pose samples the layers it rebuilds on"));
            assert!(
                Arc::ptr_eq(&held.source, layer.source_arc()),
                "an animation pose samples the layers it rebuilds on",
            );
            let at = held.at;
            let tracks = &self.slot[at..at + layer.source().targets().len()];
            for (track, entry) in layer.source().clip().tracks().iter().zip(tracks) {
                let entry = &mut self.entries[*entry];
                match track.sample(layer.time()) {
                    Sample::Vector(vector) => match track.property() {
                        Property::Translation => entry.translation.add(vector, weight),
                        Property::Scale => entry.scale.add(vector, weight),
                        Property::Emissive => entry.emissive.add(vector, weight),
                        Property::Color => entry.color.add(vector, weight),
                        Property::SheenColor => entry.sheen_color.add(vector, weight),
                        Property::SpecularColor => entry.specular_color.add(vector, weight),
                        Property::AttenuationColor => entry.attenuation_color.add(vector, weight),
                        Property::Rotation
                        | Property::Weights
                        | Property::Intensity
                        | Property::EmissiveStrength
                        | Property::Metallic
                        | Property::Roughness
                        | Property::Range
                        | Property::SpotInner
                        | Property::SpotOuter
                        | Property::Dispersion
                        | Property::SheenRoughness
                        | Property::Clearcoat
                        | Property::ClearcoatRoughness
                        | Property::Iridescence
                        | Property::Ior
                        | Property::IridescenceIor
                        | Property::IridescenceThicknessMinimum
                        | Property::IridescenceThicknessMaximum
                        | Property::Transmission
                        | Property::Specular
                        | Property::AttenuationDistance
                        | Property::Thickness
                        | Property::BaseColor => {
                            unreachable!(
                                "a rotation, weights, intensity, strength, metallic, roughness or base color track samples a vector"
                            )
                        }
                    },
                    Sample::Scalar(value) => match track.property() {
                        Property::Intensity => entry.intensity.add(value, weight),
                        Property::EmissiveStrength => entry.strength.add(value, weight),
                        Property::Metallic => entry.metallic.add(value, weight),
                        Property::Roughness => entry.roughness.add(value, weight),
                        Property::Range => entry.range.add(value, weight),
                        Property::SpotInner => entry.spot_inner.add(value, weight),
                        Property::SpotOuter => entry.spot_outer.add(value, weight),
                        Property::Dispersion => entry.dispersion.add(value, weight),
                        Property::Ior => entry.ior.add(value, weight),
                        Property::IridescenceIor => entry.iridescence_ior.add(value, weight),
                        Property::IridescenceThicknessMinimum => {
                            entry.iridescence_thickness_minimum.add(value, weight)
                        }
                        Property::IridescenceThicknessMaximum => {
                            entry.iridescence_thickness_maximum.add(value, weight)
                        }
                        Property::Transmission => entry.transmission.add(value, weight),
                        Property::Specular => entry.specular.add(value, weight),
                        Property::AttenuationDistance => {
                            entry.attenuation_distance.add(value, weight)
                        }
                        Property::Thickness => entry.thickness.add(value, weight),
                        Property::SheenRoughness => entry.sheen_roughness.add(value, weight),
                        Property::Clearcoat => entry.clearcoat.add(value, weight),
                        Property::ClearcoatRoughness => {
                            entry.clearcoat_roughness.add(value, weight)
                        }
                        Property::Iridescence => entry.iridescence.add(value, weight),
                        _ => unreachable!("the track of {} samples a scalar", track.target()),
                    },
                    Sample::Vector4(values) => {
                        assert_eq!(
                            track.property(),
                            Property::BaseColor,
                            "the track of {} samples a base color",
                            track.target(),
                        );
                        entry.base_color.add(values, weight);
                    }
                    Sample::Weights(values) => {
                        assert_eq!(
                            track.property(),
                            Property::Weights,
                            "the track of {} samples morph weights",
                            track.target(),
                        );
                        entry.weights.add(values, weight);
                    }
                    Sample::Rotation(rotation) => {
                        assert_eq!(
                            track.property(),
                            Property::Rotation,
                            "the track of {} samples a rotation",
                            track.target(),
                        );
                        entry.rotation.add(rotation, weight);
                    }
                }
            }
            active += 1;
        }
        assert_eq!(
            active,
            self.layer.len(),
            "an animation pose samples the layers it rebuilds on",
        );
    }

    fn compose(&mut self) {
        self.output.clear();
        self.weights.clear();
        self.cleared_weights.clear();
        self.emissives.clear();
        self.cleared_emissives.clear();
        self.intensities.clear();
        self.cleared_intensities.clear();
        self.colors.clear();
        self.cleared_colors.clear();
        self.strengths.clear();
        self.cleared_strengths.clear();
        self.base_colors.clear();
        self.cleared_base_colors.clear();
        self.metallics.clear();
        self.cleared_metallics.clear();
        self.roughnesses.clear();
        self.cleared_roughnesses.clear();
        self.ranges.clear();
        self.cleared_ranges.clear();
        self.spot_inners.clear();
        self.cleared_spot_inners.clear();
        self.spot_outers.clear();
        self.cleared_spot_outers.clear();
        self.dispersions.clear();
        self.cleared_dispersions.clear();
        self.iors.clear();
        self.cleared_iors.clear();
        self.iridescence_iors.clear();
        self.cleared_iridescence_iors.clear();
        self.iridescence_thickness_minimums.clear();
        self.cleared_iridescence_thickness_minimums.clear();
        self.iridescence_thickness_maximums.clear();
        self.cleared_iridescence_thickness_maximums.clear();
        self.transmissions.clear();
        self.cleared_transmissions.clear();
        self.speculars.clear();
        self.cleared_speculars.clear();
        self.attenuation_colors.clear();
        self.cleared_attenuation_colors.clear();
        self.attenuation_distances.clear();
        self.cleared_attenuation_distances.clear();
        self.thicknesses.clear();
        self.cleared_thicknesses.clear();
        self.sheen_colors.clear();
        self.cleared_sheen_colors.clear();
        self.specular_colors.clear();
        self.cleared_specular_colors.clear();
        self.sheen_roughnesses.clear();
        self.cleared_sheen_roughnesses.clear();
        self.clearcoats.clear();
        self.cleared_clearcoats.clear();
        self.clearcoat_roughnesses.clear();
        self.cleared_clearcoat_roughnesses.clear();
        self.iridescences.clear();
        self.cleared_iridescences.clear();
        let mut restoring = self.restoring.iter().peekable();
        for entry in &self.entries {
            while let Some(held) = restoring.peek() {
                if held.0 > entry.entity {
                    break;
                }
                self.output.push(**held);
                restoring.next();
            }
            self.output.push((
                entry.entity,
                Transform {
                    translation: entry.translation.blended(entry.authored.translation),
                    rotation: entry.rotation.blended(entry.authored.rotation),
                    scale: entry.scale.blended(entry.authored.scale),
                },
            ));
            if let Some(values) = entry.weights.weighted() {
                self.weights.push((entry.entity, values));
            }
            if let Some(value) = entry.emissive.weighted() {
                self.emissives.push((entry.entity, value));
            }
            if let Some(value) = entry.intensity.weighted() {
                self.intensities.push((entry.entity, value));
            }
            if let Some(value) = entry.color.weighted() {
                self.colors.push((entry.entity, value));
            }
            if let Some(value) = entry.strength.weighted() {
                self.strengths.push((entry.entity, value));
            }
            if let Some(values) = entry.base_color.weighted() {
                self.base_colors.push((entry.entity, values));
            }
            if let Some(value) = entry.metallic.weighted() {
                self.metallics.push((entry.entity, value));
            }
            if let Some(value) = entry.roughness.weighted() {
                self.roughnesses.push((entry.entity, value));
            }
            if let Some(value) = entry.range.weighted() {
                self.ranges.push((entry.entity, value));
            }
            if let Some(value) = entry.spot_inner.weighted() {
                self.spot_inners.push((entry.entity, value));
            }
            if let Some(value) = entry.spot_outer.weighted() {
                self.spot_outers.push((entry.entity, value));
            }
            if let Some(value) = entry.dispersion.weighted() {
                self.dispersions.push((entry.entity, value));
            }
            if let Some(value) = entry.ior.weighted() {
                self.iors.push((entry.entity, value));
            }
            if let Some(value) = entry.iridescence_ior.weighted() {
                self.iridescence_iors.push((entry.entity, value));
            }
            if let Some(value) = entry.iridescence_thickness_minimum.weighted() {
                self.iridescence_thickness_minimums
                    .push((entry.entity, value));
            }
            if let Some(value) = entry.iridescence_thickness_maximum.weighted() {
                self.iridescence_thickness_maximums
                    .push((entry.entity, value));
            }
            if let Some(value) = entry.transmission.weighted() {
                self.transmissions.push((entry.entity, value));
            }
            if let Some(value) = entry.specular.weighted() {
                self.speculars.push((entry.entity, value));
            }
            if let Some(value) = entry.attenuation_color.weighted() {
                self.attenuation_colors.push((entry.entity, value));
            }
            if let Some(value) = entry.attenuation_distance.weighted() {
                self.attenuation_distances.push((entry.entity, value));
            }
            if let Some(value) = entry.thickness.weighted() {
                self.thicknesses.push((entry.entity, value));
            }
            if let Some(value) = entry.sheen_color.weighted() {
                self.sheen_colors.push((entry.entity, value));
            }
            if let Some(value) = entry.specular_color.weighted() {
                self.specular_colors.push((entry.entity, value));
            }
            if let Some(value) = entry.sheen_roughness.weighted() {
                self.sheen_roughnesses.push((entry.entity, value));
            }
            if let Some(value) = entry.clearcoat.weighted() {
                self.clearcoats.push((entry.entity, value));
            }
            if let Some(value) = entry.clearcoat_roughness.weighted() {
                self.clearcoat_roughnesses.push((entry.entity, value));
            }
            if let Some(value) = entry.iridescence.weighted() {
                self.iridescences.push((entry.entity, value));
            }
        }
        self.output.extend(restoring.copied());
        self.restoring.clear();
        settle(
            &mut self.held_weights,
            &self.weights,
            &mut self.cleared_weights,
        );
        settle(
            &mut self.held_emissives,
            &self.emissives,
            &mut self.cleared_emissives,
        );
        settle(
            &mut self.held_intensities,
            &self.intensities,
            &mut self.cleared_intensities,
        );
        settle(
            &mut self.held_colors,
            &self.colors,
            &mut self.cleared_colors,
        );
        settle(
            &mut self.held_strengths,
            &self.strengths,
            &mut self.cleared_strengths,
        );
        settle(
            &mut self.held_base_colors,
            &self.base_colors,
            &mut self.cleared_base_colors,
        );
        settle(
            &mut self.held_metallics,
            &self.metallics,
            &mut self.cleared_metallics,
        );
        settle(
            &mut self.held_roughnesses,
            &self.roughnesses,
            &mut self.cleared_roughnesses,
        );
        settle(
            &mut self.held_ranges,
            &self.ranges,
            &mut self.cleared_ranges,
        );
        settle(
            &mut self.held_spot_inners,
            &self.spot_inners,
            &mut self.cleared_spot_inners,
        );
        settle(
            &mut self.held_spot_outers,
            &self.spot_outers,
            &mut self.cleared_spot_outers,
        );
        settle(
            &mut self.held_dispersions,
            &self.dispersions,
            &mut self.cleared_dispersions,
        );
        settle(&mut self.held_iors, &self.iors, &mut self.cleared_iors);
        settle(
            &mut self.held_iridescence_iors,
            &self.iridescence_iors,
            &mut self.cleared_iridescence_iors,
        );
        settle(
            &mut self.held_iridescence_thickness_minimums,
            &self.iridescence_thickness_minimums,
            &mut self.cleared_iridescence_thickness_minimums,
        );
        settle(
            &mut self.held_iridescence_thickness_maximums,
            &self.iridescence_thickness_maximums,
            &mut self.cleared_iridescence_thickness_maximums,
        );
        settle(
            &mut self.held_transmissions,
            &self.transmissions,
            &mut self.cleared_transmissions,
        );
        settle(
            &mut self.held_speculars,
            &self.speculars,
            &mut self.cleared_speculars,
        );
        settle(
            &mut self.held_attenuation_colors,
            &self.attenuation_colors,
            &mut self.cleared_attenuation_colors,
        );
        settle(
            &mut self.held_attenuation_distances,
            &self.attenuation_distances,
            &mut self.cleared_attenuation_distances,
        );
        settle(
            &mut self.held_thicknesses,
            &self.thicknesses,
            &mut self.cleared_thicknesses,
        );
        settle(
            &mut self.held_sheen_colors,
            &self.sheen_colors,
            &mut self.cleared_sheen_colors,
        );
        settle(
            &mut self.held_specular_colors,
            &self.specular_colors,
            &mut self.cleared_specular_colors,
        );
        settle(
            &mut self.held_sheen_roughnesses,
            &self.sheen_roughnesses,
            &mut self.cleared_sheen_roughnesses,
        );
        settle(
            &mut self.held_clearcoats,
            &self.clearcoats,
            &mut self.cleared_clearcoats,
        );
        settle(
            &mut self.held_clearcoat_roughnesses,
            &self.clearcoat_roughnesses,
            &mut self.cleared_clearcoat_roughnesses,
        );
        settle(
            &mut self.held_iridescences,
            &self.iridescences,
            &mut self.cleared_iridescences,
        );
    }
}

fn settle<T>(held: &mut Vec<Entity>, values: &[(Entity, T)], cleared: &mut Vec<Entity>) {
    let mut retained = std::mem::take(held);
    retained.retain(|entity| {
        if values.iter().any(|(held, _)| held == entity) {
            true
        } else {
            cleared.push(*entity);
            false
        }
    });
    retained.extend(values.iter().map(|(entity, _)| *entity));
    retained.sort_unstable();
    retained.dedup();
    *held = retained;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weighted_reports_the_raw_value_and_capped_weight() {
        let mut blend: Blend<f32> = Blend::new();
        assert_eq!(blend.weighted(), None);
        blend.add(10.0, 0.25);
        assert_eq!(blend.weighted(), Some((10.0, 0.25)));
        blend.add(20.0, 0.25);
        assert_eq!(blend.weighted(), Some((15.0, 0.5)));
        blend.add(30.0, 2.0);
        let (value, weight) = blend.weighted().expect("a blended track weights");
        assert_eq!(weight, 1.0);
        assert!((value - 27.0).abs() < 1e-6, "{value}");
    }
}
