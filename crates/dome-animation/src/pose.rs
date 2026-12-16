use crate::clip::{Property, Sample};
use crate::layer::AnimationLayer;
use dome_ecs::{AuthoredTransform, Column, Entity};
use dome_material::{MATERIAL_PROPERTY_COUNT, MaterialOverride, MaterialProperty};
use dome_math::{Quat, Transform, Vec3};

#[derive(Clone, Debug)]
pub(crate) struct Pose {
    output: Vec<(Entity, Transform)>,
    weights: Vec<(Entity, ([f32; 4], f32))>,
    cleared_weights: Vec<Entity>,
    held_weights: Vec<Entity>,
    intensities: Vec<(Entity, (f32, f32))>,
    cleared_intensities: Vec<Entity>,
    held_intensities: Vec<Entity>,
    colors: Vec<(Entity, (Vec3, f32))>,
    cleared_colors: Vec<Entity>,
    held_colors: Vec<Entity>,
    ranges: Vec<(Entity, (f32, f32))>,
    cleared_ranges: Vec<Entity>,
    held_ranges: Vec<Entity>,
    spot_inners: Vec<(Entity, (f32, f32))>,
    cleared_spot_inners: Vec<Entity>,
    held_spot_inners: Vec<Entity>,
    spot_outers: Vec<(Entity, (f32, f32))>,
    cleared_spot_outers: Vec<Entity>,
    held_spot_outers: Vec<Entity>,
    material: Vec<(Entity, MaterialOverride)>,
    cleared_material: Vec<Entity>,
    held_material: Vec<Entity>,
    posed: Vec<Entity>,
    targets: Vec<Entity>,
    restoring: Vec<(Entity, Transform)>,
    entries: Vec<Entry>,
    stale: bool,
}

#[derive(Clone, Debug)]
struct Entry {
    entity: Entity,
    authored: Transform,
    translation: Blend<Vec3>,
    rotation: Blend<Quat>,
    scale: Blend<Vec3>,
    weights: Blend<[f32; 4]>,
    intensity: Blend<f32>,
    color: Blend<Vec3>,
    range: Blend<f32>,
    spot_inner: Blend<f32>,
    spot_outer: Blend<f32>,
    material: [Blend<[f32; 4]>; MATERIAL_PROPERTY_COUNT],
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
            intensity: Blend::new(),
            color: Blend::new(),
            range: Blend::new(),
            spot_inner: Blend::new(),
            spot_outer: Blend::new(),
            material: std::array::from_fn(|_| Blend::new()),
        }
    }
}

impl Pose {
    pub(crate) fn new() -> Self {
        Self {
            output: Vec::new(),
            weights: Vec::new(),
            cleared_weights: Vec::new(),
            held_weights: Vec::new(),
            intensities: Vec::new(),
            cleared_intensities: Vec::new(),
            held_intensities: Vec::new(),
            colors: Vec::new(),
            cleared_colors: Vec::new(),
            held_colors: Vec::new(),
            ranges: Vec::new(),
            cleared_ranges: Vec::new(),
            held_ranges: Vec::new(),
            spot_inners: Vec::new(),
            cleared_spot_inners: Vec::new(),
            held_spot_inners: Vec::new(),
            spot_outers: Vec::new(),
            cleared_spot_outers: Vec::new(),
            held_spot_outers: Vec::new(),
            material: Vec::new(),
            cleared_material: Vec::new(),
            held_material: Vec::new(),
            posed: Vec::new(),
            targets: Vec::new(),
            restoring: Vec::new(),
            entries: Vec::new(),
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

    pub(crate) fn transforms(&self) -> &[(Entity, Transform)] {
        &self.output
    }

    pub(crate) fn posed_weights(&self) -> &[(Entity, ([f32; 4], f32))] {
        &self.weights
    }

    pub(crate) fn cleared_weights(&self) -> &[Entity] {
        &self.cleared_weights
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

    pub(crate) fn posed_material(&self) -> &[(Entity, MaterialOverride)] {
        &self.material
    }

    pub(crate) fn cleared_material(&self) -> &[Entity] {
        &self.cleared_material
    }

    pub(crate) fn resolve(
        &mut self,
        authored: Option<&Column<AuthoredTransform>>,
        layers: &[AnimationLayer],
    ) -> &[(Entity, Transform)] {
        self.stale = false;
        let mut targets = std::mem::take(&mut self.targets);
        targets.clear();
        for layer in layers.iter().filter(|layer| layer.active()) {
            targets.extend_from_slice(layer.source().targets());
        }
        targets.sort_unstable();
        targets.dedup();
        let previous = std::mem::take(&mut self.posed);
        let mut restoring = std::mem::take(&mut self.restoring);
        restoring.clear();
        for entity in &previous {
            if targets.binary_search(entity).is_ok() {
                continue;
            }
            if let Some(held) = authored.and_then(|column| column.get(*entity)) {
                restoring.push((*entity, held.0));
            }
        }
        let mut entries = std::mem::take(&mut self.entries);
        entries.clear();
        entries.reserve(targets.len());
        for entity in &targets {
            let held = authored
                .and_then(|column| column.get(*entity))
                .unwrap_or_else(|| {
                    panic!(
                        "an animation targets entity {}, which holds no authored transform",
                        entity.index(),
                    )
                });
            entries.push(Entry::new(*entity, held.0));
        }
        Self::sample(layers, &targets, &mut entries);
        self.compose(&entries, &restoring);
        self.posed = targets;
        self.targets = previous;
        self.restoring = restoring;
        self.entries = entries;
        &self.output
    }

    fn sample(layers: &[AnimationLayer], targets: &[Entity], entries: &mut [Entry]) {
        for layer in layers.iter().filter(|layer| layer.active()) {
            let weight = layer.weight();
            let source = layer.source();
            for (track, entity) in source.clip().tracks().iter().zip(source.targets()) {
                let at = targets
                    .binary_search(entity)
                    .expect("a pose holds an entry for every target its layers name");
                let entry = &mut entries[at];
                let property = track.property();
                let material = property.material();
                match (track.sample(layer.time()), material) {
                    (Sample::Vector(vector), Some(material)) => {
                        assert_eq!(
                            material.components(),
                            3,
                            "the material property {} samples a vector",
                            material.gltf_name(),
                        );
                        entry.material[material.index()]
                            .add([vector.x, vector.y, vector.z, 0.0], weight);
                    }
                    (Sample::Vector(vector), None) => match property {
                        Property::Translation => entry.translation.add(vector, weight),
                        Property::Scale => entry.scale.add(vector, weight),
                        Property::Color => entry.color.add(vector, weight),
                        _ => unreachable!(
                            "the property {} samples a vector outside its kind",
                            property.name()
                        ),
                    },
                    (Sample::Scalar(value), Some(material)) => {
                        assert_eq!(
                            material.components(),
                            1,
                            "the material property {} samples a scalar",
                            material.gltf_name(),
                        );
                        entry.material[material.index()].add([value, 0.0, 0.0, 0.0], weight);
                    }
                    (Sample::Scalar(value), None) => match property {
                        Property::Intensity => entry.intensity.add(value, weight),
                        Property::Range => entry.range.add(value, weight),
                        Property::SpotInner => entry.spot_inner.add(value, weight),
                        Property::SpotOuter => entry.spot_outer.add(value, weight),
                        _ => unreachable!(
                            "the property {} samples a scalar outside its kind",
                            property.name()
                        ),
                    },
                    (Sample::Vector4(values), Some(material)) => {
                        assert_eq!(
                            material.components(),
                            4,
                            "the material property {} samples four lanes",
                            material.gltf_name(),
                        );
                        entry.material[material.index()].add(values, weight);
                    }
                    (Sample::Vector4(_), None) => unreachable!(
                        "the property {} samples four lanes outside its kind",
                        property.name()
                    ),
                    (Sample::Weights(values), None) => entry.weights.add(values, weight),
                    (Sample::Weights(_), Some(_)) => {
                        unreachable!("a material property samples no morph weights")
                    }
                    (Sample::Rotation(rotation), None) => entry.rotation.add(rotation, weight),
                    (Sample::Rotation(_), Some(_)) => {
                        unreachable!("a material property samples no rotation")
                    }
                }
            }
        }
    }

    fn compose(&mut self, entries: &[Entry], restoring: &[(Entity, Transform)]) {
        self.output.clear();
        self.weights.clear();
        self.cleared_weights.clear();
        self.intensities.clear();
        self.cleared_intensities.clear();
        self.colors.clear();
        self.cleared_colors.clear();
        self.ranges.clear();
        self.cleared_ranges.clear();
        self.spot_inners.clear();
        self.cleared_spot_inners.clear();
        self.spot_outers.clear();
        self.cleared_spot_outers.clear();
        self.material.clear();
        self.cleared_material.clear();
        let mut restoring = restoring.iter().peekable();
        for entry in entries {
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
            if let Some(value) = entry.intensity.weighted() {
                self.intensities.push((entry.entity, value));
            }
            if let Some(value) = entry.color.weighted() {
                self.colors.push((entry.entity, value));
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
            let mut material = MaterialOverride::new();
            for property in MaterialProperty::ALL {
                if let Some((value, weight)) = entry.material[property.index()].weighted() {
                    material.set(*property, value, weight);
                }
            }
            if !material.is_empty() {
                self.material.push((entry.entity, material));
            }
        }
        self.output.extend(restoring.copied());
        settle(
            &mut self.held_weights,
            &self.weights,
            &mut self.cleared_weights,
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
            &mut self.held_material,
            &self.material,
            &mut self.cleared_material,
        );
    }

    pub(crate) fn feed(&self, state: &mut dome_ecs::StateHasher) {
        state.feed_bool(self.stale);
        feed_entities(&self.posed, state);
        state.feed_u64(self.output.len() as u64);
        for (entity, transform) in &self.output {
            state.feed_entity(*entity);
            dome_ecs::State::feed_state(transform, state);
        }
        state.feed_u64(self.weights.len() as u64);
        for (entity, (values, weight)) in &self.weights {
            state.feed_entity(*entity);
            for lane in values {
                state.feed_f32(*lane);
            }
            state.feed_f32(*weight);
        }
        feed_entities(&self.cleared_weights, state);
        feed_entities(&self.held_weights, state);
        feed_pairs(&self.intensities, state);
        feed_entities(&self.cleared_intensities, state);
        feed_entities(&self.held_intensities, state);
        state.feed_u64(self.colors.len() as u64);
        for (entity, (color, weight)) in &self.colors {
            state.feed_entity(*entity);
            state.feed_vec3(*color);
            state.feed_f32(*weight);
        }
        feed_entities(&self.cleared_colors, state);
        feed_entities(&self.held_colors, state);
        feed_pairs(&self.ranges, state);
        feed_entities(&self.cleared_ranges, state);
        feed_entities(&self.held_ranges, state);
        feed_pairs(&self.spot_inners, state);
        feed_entities(&self.cleared_spot_inners, state);
        feed_entities(&self.held_spot_inners, state);
        feed_pairs(&self.spot_outers, state);
        feed_entities(&self.cleared_spot_outers, state);
        feed_entities(&self.held_spot_outers, state);
        state.feed_u64(self.material.len() as u64);
        for (entity, material) in &self.material {
            state.feed_entity(*entity);
            dome_ecs::State::feed_state(material, state);
        }
        feed_entities(&self.cleared_material, state);
        feed_entities(&self.held_material, state);
    }
}

fn feed_entities(entities: &[Entity], state: &mut dome_ecs::StateHasher) {
    state.feed_u64(entities.len() as u64);
    for entity in entities {
        state.feed_entity(*entity);
    }
}

fn feed_pairs(values: &[(Entity, (f32, f32))], state: &mut dome_ecs::StateHasher) {
    state.feed_u64(values.len() as u64);
    for (entity, (value, weight)) in values {
        state.feed_entity(*entity);
        state.feed_f32(*value);
        state.feed_f32(*weight);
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
    use dome_ecs::StateHasher;
    use dome_ecs::World;
    use dome_material::MaterialProperty;

    fn digest(pose: &Pose) -> u64 {
        let mut state = StateHasher::new();
        pose.feed(&mut state);
        state.finish()
    }

    fn entity() -> Entity {
        let mut world = World::new();
        world.spawn()
    }

    #[test]
    fn every_pose_field_reaches_the_digest() {
        let base = Pose::new();
        let rest = digest(&base);
        let mut held = Pose::new();
        held.stale = false;
        assert_ne!(rest, digest(&held), "stale");
        let mut held = Pose::new();
        held.posed.push(entity());
        assert_ne!(rest, digest(&held), "posed");
        let mut held = Pose::new();
        held.output.push((entity(), Transform::IDENTITY));
        assert_ne!(rest, digest(&held), "output");
        let mut held = Pose::new();
        held.weights.push((entity(), ([1.0; 4], 1.0)));
        assert_ne!(rest, digest(&held), "weights");
        let mut held = Pose::new();
        held.cleared_weights.push(entity());
        assert_ne!(rest, digest(&held), "cleared_weights");
        let mut held = Pose::new();
        held.held_weights.push(entity());
        assert_ne!(rest, digest(&held), "held_weights");
        let mut held = Pose::new();
        held.intensities.push((entity(), (1.0, 1.0)));
        assert_ne!(rest, digest(&held), "intensities");
        let mut held = Pose::new();
        held.cleared_intensities.push(entity());
        assert_ne!(rest, digest(&held), "cleared_intensities");
        let mut held = Pose::new();
        held.held_intensities.push(entity());
        assert_ne!(rest, digest(&held), "held_intensities");
        let mut held = Pose::new();
        held.colors.push((entity(), (Vec3::X, 1.0)));
        assert_ne!(rest, digest(&held), "colors");
        let mut held = Pose::new();
        held.cleared_colors.push(entity());
        assert_ne!(rest, digest(&held), "cleared_colors");
        let mut held = Pose::new();
        held.held_colors.push(entity());
        assert_ne!(rest, digest(&held), "held_colors");
        let mut held = Pose::new();
        held.ranges.push((entity(), (1.0, 1.0)));
        assert_ne!(rest, digest(&held), "ranges");
        let mut held = Pose::new();
        held.cleared_ranges.push(entity());
        assert_ne!(rest, digest(&held), "cleared_ranges");
        let mut held = Pose::new();
        held.held_ranges.push(entity());
        assert_ne!(rest, digest(&held), "held_ranges");
        let mut held = Pose::new();
        held.spot_inners.push((entity(), (1.0, 1.0)));
        assert_ne!(rest, digest(&held), "spot_inners");
        let mut held = Pose::new();
        held.cleared_spot_inners.push(entity());
        assert_ne!(rest, digest(&held), "cleared_spot_inners");
        let mut held = Pose::new();
        held.held_spot_inners.push(entity());
        assert_ne!(rest, digest(&held), "held_spot_inners");
        let mut held = Pose::new();
        held.spot_outers.push((entity(), (1.0, 1.0)));
        assert_ne!(rest, digest(&held), "spot_outers");
        let mut held = Pose::new();
        held.cleared_spot_outers.push(entity());
        assert_ne!(rest, digest(&held), "cleared_spot_outers");
        let mut held = Pose::new();
        held.held_spot_outers.push(entity());
        assert_ne!(rest, digest(&held), "held_spot_outers");
        let mut held = Pose::new();
        held.material.push((
            entity(),
            MaterialOverride::new().with_scalar(MaterialProperty::Metallic, 0.5, 1.0),
        ));
        assert_ne!(rest, digest(&held), "material");
        let mut held = Pose::new();
        held.cleared_material.push(entity());
        assert_ne!(rest, digest(&held), "cleared_material");
        let mut held = Pose::new();
        held.held_material.push(entity());
        assert_ne!(rest, digest(&held), "held_material");
    }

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
