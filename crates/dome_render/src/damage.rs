use crate::capture::CaptureProbe;
use crate::environment::Environment;
use crate::hidden::Hidden;
use dome_ecs::{Entity, World};
use dome_math::{Transform, Vec3};
use std::collections::{HashMap, HashSet};

pub struct SceneDamage {
    stamp: u64,
    nodes: Vec<Entity>,
    sky: bool,
}

impl SceneDamage {
    pub fn new(stamp: u64, nodes: Vec<Entity>, sky: bool) -> Self {
        assert!(
            !nodes.is_empty() || sky,
            "a scene damage names the nodes or the sky it changed",
        );
        Self { stamp, nodes, sky }
    }

    pub fn absorb(&mut self, nodes: impl IntoIterator<Item = Entity>, sky: bool) {
        let nodes = nodes.into_iter().collect::<Vec<_>>();
        assert!(
            !nodes.is_empty() || sky,
            "a scene damage names the nodes or the sky it changed",
        );
        self.stamp = self.stamp.wrapping_add(1);
        self.sky |= sky;
        self.nodes.extend(nodes);
        let mut known = HashSet::with_capacity(self.nodes.len());
        self.nodes.retain(|node| known.insert(*node));
    }

    pub fn stamp(&self) -> u64 {
        self.stamp
    }

    pub fn nodes(&self) -> &[Entity] {
        &self.nodes
    }

    pub fn sky(&self) -> bool {
        self.sky
    }
}

#[derive(Default)]
pub(crate) struct Damage {
    pending: HashMap<Entity, Pending>,
    serial: u64,
    probes: Vec<(Entity, Transform, f32)>,
    current: HashMap<Entity, (Vec3, f32)>,
    previous: HashMap<Entity, (Vec3, f32)>,
}

#[derive(Default, Clone, Copy)]
struct Pending {
    all: bool,
    changed: bool,
    absorbed: u64,
}

impl Damage {
    pub(crate) fn absorb(
        &mut self,
        world: &mut World,
        changed: &[(Entity, Option<(Vec3, f32)>)],
        current: (&[Entity], &[(Vec3, f32)]),
        previous: &[(Entity, (Vec3, f32))],
    ) {
        self.pending.retain(|probe, _| world.is_alive(*probe));
        let damage = world.remove_resource::<SceneDamage>();
        if damage.is_none() && changed.is_empty() {
            return;
        }
        self.serial = self.serial.wrapping_add(1);
        let serial = self.serial;
        self.probes.clear();
        self.probes.extend(
            world
                .iter::<CaptureProbe>()
                .filter(|(entity, _)| !world.contains::<Hidden>(*entity))
                .filter_map(|(entity, _)| {
                    let transform = *world.get::<Transform>(entity)?;
                    let blend = world.get::<Environment>(entity)?.blend;
                    Some((entity, transform, blend))
                }),
        );
        let sky = damage.as_ref().is_some_and(SceneDamage::sky);
        if sky {
            for (probe, _, _) in &self.probes {
                let held = self.pending.entry(*probe).or_default();
                held.all = true;
                held.absorbed = serial;
            }
            return;
        }
        let nodes = damage.as_ref().map_or(&[][..], SceneDamage::nodes);
        if self.probes.is_empty() || (changed.is_empty() && nodes.is_empty()) {
            return;
        }
        let (entities, spheres) = current;
        self.current.clear();
        self.current
            .extend(entities.iter().copied().zip(spheres.iter().copied()));
        self.previous.clear();
        self.previous.extend(previous.iter().copied());
        for (entity, sphere) in changed {
            if let Some((center, radius)) = sphere {
                mark(&mut self.pending, &self.probes, serial, *center, *radius);
            }
            if let Some((center, radius)) = self.previous.get(entity) {
                mark(&mut self.pending, &self.probes, serial, *center, *radius);
            }
        }
        for node in nodes {
            for (center, radius) in [
                self.current.get(node).copied(),
                self.previous.get(node).copied(),
            ]
            .into_iter()
            .flatten()
            {
                mark(&mut self.pending, &self.probes, serial, center, radius);
            }
        }
    }

    pub(crate) fn pending(&self, probe: Entity) -> bool {
        self.pending
            .get(&probe)
            .is_some_and(|held| held.all || held.changed)
    }

    pub(crate) fn covered(&mut self, probe: Entity) {
        self.pending.remove(&probe);
    }

    pub(crate) fn absorbed(&self, probe: Entity) -> u64 {
        self.pending.get(&probe).map_or(0, |held| held.absorbed)
    }
}

fn mark(
    pending: &mut HashMap<Entity, Pending>,
    probes: &[(Entity, Transform, f32)],
    serial: u64,
    center: Vec3,
    radius: f32,
) {
    for (probe, transform, blend) in probes {
        if reaches(*transform, *blend, center, radius) {
            let held = pending.entry(*probe).or_default();
            held.changed = true;
            held.absorbed = serial;
        }
    }
}

fn reaches(probe: Transform, blend: f32, center: Vec3, radius: f32) -> bool {
    let extent = probe.scale.abs();
    let local = probe
        .rotation
        .normalize()
        .inverse()
        .rotate_vec3(center - probe.translation)
        .abs();
    let outside = (local - extent).max(Vec3::ZERO);
    outside.x.max(outside.y).max(outside.z) <= radius + blend
}
