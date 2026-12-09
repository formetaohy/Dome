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
        }
    }
}

impl Pose {
    pub(crate) fn new() -> Self {
        Self {
            entries: Vec::new(),
            restoring: Vec::new(),
            output: Vec::new(),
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
                        Property::Rotation => {
                            unreachable!("a rotation track samples a vector")
                        }
                    },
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
        }
        self.output.extend(restoring.copied());
        self.restoring.clear();
    }
}
