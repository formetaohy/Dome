use super::bounds::{joint_transform, skinned_bounds, static_bounds};
use super::*;
use crate::instances::{Key, Source};
use crate::palette::Stamp;
use crate::point_shadow::POINT_SHADOW_NONE;
use crate::point_slot::PointSlot;
use std::ops::Range;

pub(super) struct Uploads<'a> {
    pub(super) records: &'a [InstanceRecord],
    pub(super) runs: &'a [Range<u32>],
}

pub(super) struct Collection<'a> {
    pub(super) entities: &'a [Entity],
    pub(super) batches: &'a [Batch],
    pub(super) bases: &'a [u32],
    pub(super) fresh: &'a [u32],
    pub(super) slots: u32,
    pub(super) depth_batches: u32,
    pub(super) total: u32,
    pub(super) spheres: &'a [(Vec3, f32)],
    pub(super) swept: &'a [(Vec3, f32)],
    pub(super) changed: &'a [(Entity, Option<(Vec3, f32)>)],
    pub(super) highlight: u32,
    pub(super) lights: &'a [PointLightRecord],
    pub(super) casting: &'a [(u32, PointLightRecord)],
    pub(super) adopted: &'a [u32],
    pub(super) uploads: Uploads<'a>,
}

impl Renderer {
    pub(super) fn collect<'a>(
        &mut self,
        world: &World,
        highlight: Option<Entity>,
        phase: f32,
        eye: Vec3,
        scratch: &'a mut Scratch,
    ) -> Collection<'a> {
        let material_shadow = std::mem::take(&mut self.material_shadow);
        let Renderer {
            instances,
            meshes,
            materials,
            palettes,
            point_slot,
            batches,
            ..
        } = self;
        let Scratch {
            gathered,
            entities,
            spheres,
            swept,
            damaged,
            changed,
            records,
            runs,
            batches: held_batches,
            bases,
            fresh,
            lights,
            gathered_lights,
            light_entities,
            casting,
            adopted,
            dirty,
            erased,
            palette,
            joints,
        } = scratch;
        gathered.clear();
        world.for_each_pair::<Transform, MeshInstance>(|entity, transform, instance| {
            if world.contains::<Hidden>(entity) {
                return;
            }
            if !meshes.published(instance.mesh) {
                return;
            }
            let transform = pose_of(world, entity, phase).unwrap_or(*transform);
            let blended = materials.mode(instance.material) == AlphaMode::Blend;
            let two_sided =
                materials.double_sided(instance.material) || transform.matrix().determinant() < 0.0;
            gathered.push((entity, transform, *instance, blended, two_sided));
        });
        instances.begin();
        for (entity, ..) in gathered.iter() {
            instances.claim(*entity);
        }
        instances.settle();
        for (entity, transform, instance, blended, two_sided) in gathered.iter() {
            let index = instances
                .slot_of(*entity)
                .expect("a claimed slot answers the entity that claimed it");
            instances.at_mut(index as usize).staged = Some(Source {
                transform: *transform,
                mesh: instance.mesh,
                material: instance.material,
                tint: instance.tint,
                blended: *blended,
                two_sided: *two_sided,
            });
        }
        palettes.begin();
        for index in 0..instances.len() {
            let slot = instances.at_mut(index);
            let entity = slot.entity;
            let source = slot.source();
            slot.skinning = crate::palette::NONE;
            slot.bounds = None;
            let Some(skin) = world.get::<Skin>(entity) else {
                continue;
            };
            let geometry = meshes.geometry(source.mesh);
            assert!(
                geometry.skin_count > 0,
                "a skinned instance renders a mesh without skin weights",
            );
            assert!(
                geometry.joint_bound as usize <= skin.joints().len(),
                "the skinned instance of entity {} weights joint {} where its skin holds {}",
                entity.index(),
                geometry.joint_bound.saturating_sub(1),
                skin.joints().len(),
            );
            assert_eq!(
                skin.joints().len(),
                skin.inverse_binds().len(),
                "a skin holds {} joints for {} inverse bind matrices",
                skin.joints().len(),
                skin.inverse_binds().len(),
            );
            joints.clear();
            let mut stamp = Stamp::new()
                .transform(source.transform)
                .point(geometry.center)
                .reach(geometry.radius);
            for (joint, bind) in skin.joints().iter().zip(skin.inverse_binds()) {
                let held = joint_transform(world, *joint, phase);
                stamp = stamp.transform(held).matrix(*bind);
                joints.push(held);
            }
            let (skinning, bounds) = match palettes.try_reuse(entity, joints.len() as u32, stamp) {
                Some(posed) => (posed.skinning, posed.bounds),
                None => {
                    let inverse = source.transform.matrix().inverse();
                    palette.clear();
                    for (held, bind) in joints.iter().zip(skin.inverse_binds()) {
                        palette.push(inverse * held.matrix() * *bind);
                    }
                    let bounds = skinned_bounds(geometry, source.transform, palette);
                    (palettes.store(entity, palette, stamp, bounds), bounds)
                }
            };
            let slot = instances.at_mut(index);
            slot.skinning = skinning;
            slot.bounds = Some(bounds);
        }
        palettes.commit(&self.device, &self.queue);
        let alignment = self.device.binding_alignment().max(WORD_BYTES);
        let blocks = span::blocks(alignment, INDEX_BYTES);
        batches.begin();
        for (_, _, instance, blended, two_sided) in gathered.iter() {
            batches.claim(
                instance.mesh,
                *blended,
                *two_sided,
                materials.page(instance.material),
            );
        }
        batches.settle(blocks);
        let total = instances.len() as u32;
        self.instance_buffer
            .fit(&self.device, &self.queue, u64::from(total) * INSTANCE_BYTES);
        swept.clear();
        damaged.clear();
        swept.extend_from_slice(instances.removed_bounds());
        for index in 0..instances.len() {
            let slot = instances.at(index);
            let source = slot.source();
            let batch = batches.batch_of(
                source.mesh,
                source.blended,
                source.two_sided,
                materials.page(source.material),
            );
            let placement = Placement {
                batch,
                skinning: slot.skinning,
            };
            let bounds = slot
                .bounds
                .unwrap_or_else(|| static_bounds(meshes.geometry(source.mesh), source.transform));
            if material_shadow
                .binary_search(&source.material.index())
                .is_ok()
            {
                swept.push(bounds);
            }
            let key = Key {
                source,
                bounds,
                batch: placement.batch,
                skinning: placement.skinning,
            };
            if slot.key == Some(key) {
                continue;
            }
            let held = slot.key.is_none_or(|held| {
                held.source != source
                    || held.bounds != bounds
                    || held.skinning != placement.skinning
            });
            if held {
                if let Some(record) = slot.record {
                    swept.push((
                        Vec3::new(record.bounds.x, record.bounds.y, record.bounds.z),
                        record.bounds.w,
                    ));
                }
                swept.push(bounds);
                damaged.push(index as u32);
            }
            let model = source.transform.matrix();
            let previous = slot.model.unwrap_or(model);
            let record = record_of(
                slot.entity,
                source.transform,
                previous,
                &MeshInstance {
                    mesh: source.mesh,
                    material: source.material,
                    tint: source.tint,
                },
                bounds,
                placement,
            );
            let slot = instances.at_mut(index);
            slot.record = Some(record);
            slot.key = Some(key);
            slot.model = Some(model);
            instances.mark(index);
        }
        dirty.clear();
        dirty.extend_from_slice(instances.dirty());
        dirty.sort_unstable();
        dirty.dedup();
        records.clear();
        runs.clear();
        runs_of(dirty, runs);
        for run in runs.iter() {
            for index in run.clone() {
                records.push(
                    instances
                        .at(index as usize)
                        .record
                        .expect("a changed slot holds the record it uploads"),
                );
            }
        }
        spheres.clear();
        spheres.extend(instances.slots().iter().map(|slot| {
            let record = slot.record.expect("a collected slot holds its record");
            (
                Vec3::new(record.bounds.x, record.bounds.y, record.bounds.z),
                record.bounds.w,
            )
        }));
        erased.clear();
        erased.extend(instances.removed().iter().copied());
        changed.clear();
        changed.extend(erased.iter().map(|entity| (*entity, None)));
        for index in damaged.iter() {
            let slot = instances.at(*index as usize);
            let record = slot.record.expect("a damaged slot holds its record");
            changed.push((
                slot.entity,
                Some((
                    Vec3::new(record.bounds.x, record.bounds.y, record.bounds.z),
                    record.bounds.w,
                )),
            ));
        }
        entities.clear();
        entities.extend(instances.slots().iter().map(|slot| slot.entity));
        held_batches.clear();
        held_batches.extend_from_slice(batches.table());
        bases.clear();
        bases.extend_from_slice(batches.bases());
        fresh.clear();
        fresh.extend_from_slice(batches.fresh());
        fill_lights(
            world,
            phase,
            eye,
            point_slot,
            Lights {
                gathered: gathered_lights,
                entities: light_entities,
                records: lights,
                casting,
                adopted,
            },
        );
        Collection {
            entities,
            batches: held_batches,
            bases,
            fresh,
            slots: batches.slots(),
            depth_batches: batches.depth(),
            total,
            spheres,
            swept,
            changed,
            highlight: highlight
                .and_then(|held| instances.slot_of(held))
                .unwrap_or(NO_HIGHLIGHT),
            lights,
            casting,
            adopted,
            uploads: Uploads { records, runs },
        }
    }
}

fn runs_of(dirty: &[u32], runs: &mut Vec<Range<u32>>) {
    let mut start = 0;
    while start < dirty.len() {
        let mut end = start + 1;
        while end < dirty.len() && dirty[end] == dirty[end - 1] + 1 {
            end += 1;
        }
        runs.push(dirty[start]..dirty[end - 1] + 1);
        start = end;
    }
}

struct Lights<'a> {
    gathered: &'a mut Vec<(Entity, PointLightRecord)>,
    entities: &'a mut Vec<Entity>,
    records: &'a mut Vec<PointLightRecord>,
    casting: &'a mut Vec<(u32, PointLightRecord)>,
    adopted: &'a mut Vec<u32>,
}

fn fill_lights(world: &World, phase: f32, eye: Vec3, slot: &mut PointSlot, out: Lights<'_>) {
    let Lights {
        gathered,
        entities,
        records: lights,
        casting,
        adopted,
    } = out;
    gathered.clear();
    world.for_each_pair::<Transform, PointLight>(|entity, transform, light| {
        if world.contains::<Hidden>(entity) {
            return;
        }
        let transform = pose_of(world, entity, phase).unwrap_or(*transform);
        gathered.push((
            entity,
            PointLightRecord {
                position: Fvec4 {
                    x: transform.translation.x,
                    y: transform.translation.y,
                    z: transform.translation.z,
                    w: light.range,
                },
                radiance: Fvec4 {
                    x: light.color.x * light.intensity,
                    y: light.color.y * light.intensity,
                    z: light.color.z * light.intensity,
                    w: 0.0,
                },
                shadow: Fvec4 {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    w: 0.0,
                },
            },
        ));
    });
    gathered.sort_by(|first, second| {
        let distance = |record: &PointLightRecord| {
            let dx = record.position.x - eye.x;
            let dy = record.position.y - eye.y;
            let dz = record.position.z - eye.z;
            dx * dx + dy * dy + dz * dz
        };
        distance(&first.1).total_cmp(&distance(&second.1))
    });
    entities.clear();
    entities.extend(gathered.iter().map(|(entity, _)| *entity));
    let assigned = slot.adopt(entities);
    adopted.clear();
    adopted.extend_from_slice(slot.adopted());
    let span = 1.0 / slot.capacity() as f32;
    lights.clear();
    casting.clear();
    for ((_, record), held) in gathered.iter_mut().zip(assigned) {
        let near = crate::light::shadow_near(record.position.w);
        record.shadow = match held {
            Some(slot) => {
                let shadow = Fvec4 {
                    x: slot as f32 * span,
                    y: span,
                    z: near,
                    w: record.position.w,
                };
                casting.push((slot, PointLightRecord { shadow, ..*record }));
                shadow
            }
            None => Fvec4 {
                x: POINT_SHADOW_NONE,
                y: 0.0,
                z: near,
                w: record.position.w,
            },
        };
        lights.push(*record);
    }
    casting.sort_unstable_by_key(|(slot, _)| *slot);
}
