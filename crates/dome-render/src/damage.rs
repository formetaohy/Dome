use crate::capture::CaptureProbe;
use crate::environment::Environment;
use dome_ecs::{EffectiveHidden, Entity, World, WorldTransform};
use dome_ecs::{State, StateHasher};
use dome_math::{Quat, Vec3};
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
    probes: Vec<ProbeSite>,
    current: Vec<SphereSlot>,
    previous: Vec<SphereSlot>,
}

struct ProbeSite {
    entity: Entity,
    translation: Vec3,
    inverse: Quat,
    extent: Vec3,
    reach: f32,
    blend: f32,
}

#[derive(Default, Clone, Copy)]
struct SphereSlot {
    generation: u64,
    epoch: u64,
    center: Vec3,
    radius: f32,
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
                .filter(|(entity, _)| !world.contains::<EffectiveHidden>(*entity))
                .filter_map(|(entity, _)| {
                    let matrix = world.get::<WorldTransform>(entity)?.0;
                    let blend = world.get::<Environment>(entity)?.blend;
                    let extent = matrix.extents();
                    Some(ProbeSite {
                        entity,
                        translation: matrix.translation(),
                        inverse: matrix.rotation().inverse(),
                        reach: extent.length(),
                        extent,
                        blend,
                    })
                }),
        );
        let sky = damage.as_ref().is_some_and(SceneDamage::sky);
        if sky {
            for site in &self.probes {
                let held = self.pending.entry(site.entity).or_default();
                held.all = true;
                held.absorbed = serial;
            }
            return;
        }
        let nodes = damage.as_ref().map_or(&[][..], SceneDamage::nodes);
        if self.probes.is_empty() || (changed.is_empty() && nodes.is_empty()) {
            return;
        }
        for (entity, sphere) in previous {
            store(&mut self.previous, serial, *entity, *sphere);
        }
        for (entity, sphere) in changed {
            if let Some((center, radius)) = sphere {
                mark(&mut self.pending, &self.probes, serial, *center, *radius);
            }
            if let Some((center, radius)) = read(&self.previous, serial, entity) {
                mark(&mut self.pending, &self.probes, serial, center, radius);
            }
        }
        if nodes.is_empty() {
            return;
        }
        let (entities, spheres) = current;
        for (entity, sphere) in entities.iter().copied().zip(spheres.iter().copied()) {
            store(&mut self.current, serial, entity, sphere);
        }
        for node in nodes {
            for (center, radius) in [
                read(&self.current, serial, node),
                read(&self.previous, serial, node),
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

fn store(table: &mut Vec<SphereSlot>, epoch: u64, entity: Entity, sphere: (Vec3, f32)) {
    let at = entity.index() as usize;
    if table.len() <= at {
        table.resize(at + 1, SphereSlot::default());
    }
    table[at] = SphereSlot {
        generation: entity.generation(),
        epoch,
        center: sphere.0,
        radius: sphere.1,
    };
}

fn read(table: &[SphereSlot], epoch: u64, entity: &Entity) -> Option<(Vec3, f32)> {
    let held = table.get(entity.index() as usize)?;
    if held.epoch == epoch && held.generation == entity.generation() {
        Some((held.center, held.radius))
    } else {
        None
    }
}

fn mark(
    pending: &mut HashMap<Entity, Pending>,
    probes: &[ProbeSite],
    serial: u64,
    center: Vec3,
    radius: f32,
) {
    for site in probes {
        let delta = center - site.translation;
        let bound = site.reach + 1.7320509 * (radius + site.blend);
        if delta.length_squared() > bound * bound {
            continue;
        }
        if reaches(site, delta, radius) {
            let held = pending.entry(site.entity).or_default();
            held.changed = true;
            held.absorbed = serial;
        }
    }
}

fn reaches(site: &ProbeSite, delta: Vec3, radius: f32) -> bool {
    let local = site.inverse.rotate_vec3(delta).abs();
    let outside = (local - site.extent).max(Vec3::ZERO);
    outside.x.max(outside.y).max(outside.z) <= radius + site.blend
}

impl State for SceneDamage {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.stamp);
        self.nodes.feed_state(state);
        state.feed_bool(self.sky);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(damage: &SceneDamage) -> u64 {
        let mut state = StateHasher::new();
        damage.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn every_scene_damage_field_reaches_the_digest() {
        let mut world = World::new();
        let one = world.spawn();
        let two = world.spawn();
        let base = SceneDamage::new(1, vec![one], false);
        let rest = digest(&base);
        assert_ne!(rest, digest(&SceneDamage::new(2, vec![one], false)));
        assert_ne!(rest, digest(&SceneDamage::new(1, vec![two], false)));
        assert_ne!(rest, digest(&SceneDamage::new(1, vec![one], true)));
        assert_ne!(rest, digest(&SceneDamage::new(1, vec![one, two], false)));
    }
}
