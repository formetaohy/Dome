use super::bounds::{posed_transform, static_bounds};
use super::*;
use crate::batches::Identity;
#[cfg(test)]
use crate::effect::effective_cone;
use crate::effect::{effective_radiance, effective_range, effective_spot_cone};
use crate::instances::{Key, Source};
use crate::point_slot::PointSlot;
use std::ops::Range;

pub(super) struct Uploads<'a> {
    pub(super) records: &'a [InstanceRecord],
    pub(super) runs: &'a [Range<u32>],
}

pub(super) struct Collection<'a> {
    pub(super) entities: &'a [Entity],
    pub(super) batches: &'a [Batch],
    pub(super) batch_records: &'a [BatchRecord],
    pub(super) batch_runs: &'a [Range<u32>],
    pub(super) slots: u32,
    pub(super) depth_batches: u32,
    pub(super) total: u32,
    pub(super) spheres: &'a [(Vec3, f32)],
    pub(super) swept: &'a [(Vec3, f32)],
    pub(super) changed: &'a [(Entity, Option<(Vec3, f32)>)],
    pub(super) highlight: u32,
    pub(super) lights: &'a [PointLightRecord],
    pub(super) spot_angles: &'a [(f32, f32)],
    pub(super) casting: &'a [(u32, PointLightRecord)],
    pub(super) uploads: Uploads<'a>,
}

impl Renderer {
    pub(super) fn collect<'a>(
        &mut self,
        world: &mut World,
        highlight: Option<Entity>,
        phase: f32,
        eye: Vec3,
        materials_changed: bool,
        scratch: &'a mut Scratch,
    ) -> Collection<'a> {
        if let Some(bindings) = world.column::<MaterialBinding>() {
            let overrides = world.column::<EmissiveOverride>();
            let strengths = world.column::<EmissiveStrengthOverride>();
            let base_colors = world.column::<BaseColorOverride>();
            let metallics = world.column::<MetallicOverride>();
            let roughnesses = world.column::<RoughnessOverride>();
            let dispersions = world.column::<DispersionOverride>();
            let sheen_colors = world.column::<SheenColorOverride>();
            let specular_colors = world.column::<SpecularColorOverride>();
            let sheen_roughnesses = world.column::<SheenRoughnessOverride>();
            let clearcoats = world.column::<ClearcoatOverride>();
            let clearcoat_roughnesses = world.column::<ClearcoatRoughnessOverride>();
            let iridescences = world.column::<IridescenceOverride>();
            let iors = world.column::<IorOverride>();
            let iridescence_iors = world.column::<IridescenceIorOverride>();
            let iridescence_thickness_minimums =
                world.column::<IridescenceThicknessMinimumOverride>();
            let iridescence_thickness_maximums =
                world.column::<IridescenceThicknessMaximumOverride>();
            let transmissions = world.column::<TransmissionOverride>();
            let speculars = world.column::<SpecularOverride>();
            let attenuation_colors = world.column::<AttenuationColorOverride>();
            let attenuation_distances = world.column::<AttenuationDistanceOverride>();
            let thicknesses = world.column::<ThicknessOverride>();
            for (entity, binding) in bindings.iter() {
                let value = overrides
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_emissive_override(binding.0, value);
                let strength = strengths
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_emissive_strength_override(binding.0, strength);
                let base = base_colors
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_base_color_override(binding.0, base);
                let metallic = metallics
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_metallic_override(binding.0, metallic);
                let roughness = roughnesses
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_roughness_override(binding.0, roughness);
                let dispersion = dispersions
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_dispersion_override(binding.0, dispersion);
                let sheen_color = sheen_colors
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_sheen_color_override(binding.0, sheen_color);
                let specular_color = specular_colors
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_specular_color_override(binding.0, specular_color);
                let sheen_roughness = sheen_roughnesses
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_sheen_roughness_override(binding.0, sheen_roughness);
                let clearcoat = clearcoats
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_clearcoat_override(binding.0, clearcoat);
                let clearcoat_roughness = clearcoat_roughnesses
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_clearcoat_roughness_override(binding.0, clearcoat_roughness);
                let iridescence = iridescences
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_iridescence_override(binding.0, iridescence);
                let ior = iors
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_ior_override(binding.0, ior);
                let iridescence_ior = iridescence_iors
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_iridescence_ior_override(binding.0, iridescence_ior);
                let iridescence_thickness_minimum = iridescence_thickness_minimums
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_iridescence_thickness_minimum_override(
                    binding.0,
                    iridescence_thickness_minimum,
                );
                let iridescence_thickness_maximum = iridescence_thickness_maximums
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_iridescence_thickness_maximum_override(
                    binding.0,
                    iridescence_thickness_maximum,
                );
                let transmission = transmissions
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_transmission_override(binding.0, transmission);
                let specular = speculars
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_specular_override(binding.0, specular);
                let attenuation_color = attenuation_colors
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_attenuation_color_override(binding.0, attenuation_color);
                let attenuation_distance = attenuation_distances
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_attenuation_distance_override(binding.0, attenuation_distance);
                let thickness = thicknesses
                    .and_then(|column| column.get(entity))
                    .map(|held| (held.value, held.weight));
                self.set_thickness_override(binding.0, thickness);
            }
        }
        let Renderer {
            instances,
            meshes,
            materials,
            palettes,
            point_slot,
            light_cache,
            batches,
            material_shadow,
            journal_reader,
            mesh_generation,
            skin_generation,
            skin_joints,
            ..
        } = self;
        let Scratch {
            entities,
            spheres,
            swept,
            damaged,
            changed,
            records,
            runs,
            batches: held_batches,
            batch_records,
            batch_runs,
            lights,
            gathered_lights,
            light_entities,
            casting,
            spot_angles,
            dirty,
            erased,
            joints,
            candidates,
        } = scratch;
        let (reader, fresh_reader) = match *journal_reader {
            Some(reader) => (reader, false),
            None => {
                let reader = world.journal_reader();
                *journal_reader = Some(reader);
                (reader, true)
            }
        };
        world.mutations_since(reader, candidates);
        let skin_generation_now = world.generation::<Skin>();
        let skins_changed = skin_generation_now != *skin_generation;
        if skins_changed {
            *skin_generation = skin_generation_now;
            skin_joints.clear();
            if let Some(skins) = world.column::<Skin>() {
                for (entity, skin) in skins.iter() {
                    for joint in skin.joints() {
                        skin_joints.entry(joint.entity()).or_default().push(entity);
                    }
                }
                candidates.extend(skins.entities());
            }
        }
        let journaled = candidates.len();
        for at in 0..journaled {
            let entity = candidates[at];
            if let Some(meshes) = skin_joints.get(&entity) {
                candidates.extend(meshes.iter().copied());
            }
        }
        let mesh_generation_now = meshes.generation();
        let full = fresh_reader
            || materials_changed
            || skins_changed
            || mesh_generation_now != *mesh_generation;
        *mesh_generation = mesh_generation_now;
        if full {
            if let Some(column) = world.column::<MeshInstance>() {
                candidates.extend(column.entities());
            }
            candidates.sort_unstable();
            candidates.dedup();
        }
        let (transforms, previous_transforms, hidden, skins, mesh_instances) = world.columns::<(
            WorldTransform,
            PreviousTransform,
            EffectiveHidden,
            Skin,
            MeshInstance,
        )>();
        let morph_column = world.column::<MorphWeights>();
        instances.begin();
        swept.clear();
        damaged.clear();
        for &entity in candidates.iter() {
            let Some(instance) = mesh_instances
                .and_then(|column| column.get(entity))
                .copied()
            else {
                if let Some(old) = instances.remove(entity) {
                    palettes.forget(entity);
                    if let Some(template) = old.batch_identity {
                        adjust_group(batches, template, old.lod_counts, -1);
                    }
                }
                continue;
            };
            let hidden_hit = hidden.is_some_and(|column| column.contains(entity));
            let posed = posed_transform(transforms, previous_transforms, entity, phase);
            if hidden_hit || posed.is_none() || !meshes.published(instance.mesh) {
                if let Some(old) = instances.remove(entity) {
                    palettes.forget(entity);
                    if let Some(template) = old.batch_identity {
                        adjust_group(batches, template, old.lod_counts, -1);
                    }
                }
                continue;
            }
            let model = posed.expect("a present instance holds its posed transform");
            let blended = materials.mode(instance.material) == AlphaMode::Blend;
            let mirrored = model.determinant() < 0.0;
            let two_sided = materials.double_sided(instance.material) || mirrored;
            let source = Source {
                model,
                mirrored,
                mesh: instance.mesh,
                material: instance.material,
                tint: instance.tint,
                blended,
                two_sided,
            };
            let index = match instances.slot_of(entity) {
                Some(at) => at as usize,
                None => instances.insert(entity),
            };
            let geometry = meshes.geometry(source.mesh);
            let morph_weights = morph_blend(
                geometry.morph_weights,
                morph_column.and_then(|column| column.get(entity)),
            );
            let (skinning, pose_stamp, skin_bounds) = match skins
                .and_then(|column| column.get(entity))
            {
                Some(skin) => {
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
                    let lift = world
                        .column::<SkinAnchor>()
                        .and_then(|column| column.get(entity))
                        .and_then(|anchor| {
                            let mine =
                                posed_transform(transforms, previous_transforms, entity, phase)?;
                            let host =
                                posed_transform(transforms, previous_transforms, anchor.0, phase)?;
                            Some(mine * host.inverse())
                        })
                        .unwrap_or(Mat4::IDENTITY);
                    joints.clear();
                    for joint in skin.joints() {
                        let held = posed_transform(
                            transforms,
                            previous_transforms,
                            joint.entity(),
                            phase,
                        )
                        .unwrap_or_else(|| {
                            panic!(
                                "a skin joint names entity {}, which holds no world transform",
                                joint.entity().index(),
                            )
                        });
                        joints.push((lift * held, joint.inverse_bind()));
                    }
                    let posed = palettes
                        .try_reuse(entity, joints, geometry.center, geometry.radius)
                        .unwrap_or_else(|| {
                            palettes.store(entity, joints, geometry.center, geometry.radius)
                        });
                    (posed.skinning, Some(posed.stamp), Some(posed.bounds))
                }
                None => {
                    if instances.at(index).pose.is_some() {
                        palettes.forget(entity);
                    }
                    (crate::palette::NONE, None, None)
                }
            };
            let page = materials.page(source.material);
            let transmissive = !blended && materials.transmissive(source.material);
            let reflective = !blended && materials.reflective(source.material);
            let template = Identity {
                blended,
                transmissive,
                reflective,
                page,
                mesh: source.mesh,
                two_sided,
                lod: 0,
                cluster: 0,
            };
            let kept = {
                let slot = instances.at(index);
                (slot.batch_identity == Some(template)).then_some((
                    slot.batch,
                    slot.lod_batches,
                    slot.lod_counts,
                ))
            };
            let (batch, lod_batches, lod_counts) = match kept {
                Some(kept) => kept,
                None => {
                    let old = {
                        let slot = instances.at(index);
                        slot.batch_identity.map(|held| (held, slot.lod_counts))
                    };
                    if let Some((held, counts)) = old {
                        adjust_group(batches, held, counts, -1);
                    }
                    {
                        let all = meshes.clusters(source.mesh);
                        let mut heads = [0u32; 4];
                        let mut counts = [0u32; 4];
                        let mut offset = 0usize;
                        for level in 0..4usize {
                            let count = geometry.lod_clusters[level] as usize;
                            counts[level] = count as u32;
                            let slice = &all[offset..offset + count];
                            offset += count;
                            let mut head = if level == 0 { 0 } else { heads[0] };
                            for (at, cluster) in slice.iter().enumerate() {
                                let identity = Identity {
                                    lod: level as u32,
                                    cluster: at as u32,
                                    ..template
                                };
                                let id = batches.ensure(identity, cluster, geometry);
                                batches.adjust(identity, 1);
                                if at == 0 {
                                    head = id;
                                }
                            }
                            heads[level] = head;
                        }
                        (heads[0], heads, counts)
                    }
                }
            };
            let slot = instances.at_mut(index);
            slot.skinning = skinning;
            slot.pose = pose_stamp;
            slot.batch = batch;
            slot.lod_batches = lod_batches;
            slot.batch_identity = Some(template);
            slot.lod_counts = lod_counts;
            let reusable = !full
                && slot.bounds.is_some()
                && slot.key.is_some_and(|held| {
                    held.source.model == source.model && held.source.mesh == source.mesh
                });
            let bounds = match skin_bounds {
                Some(bounds) => bounds,
                None if reusable => slot.bounds.expect("a reusable slot holds its bounds"),
                None => static_bounds(geometry, source.model),
            };
            slot.bounds = Some(bounds);
            if material_shadow
                .binary_search(&source.material.index())
                .is_ok()
            {
                swept.push(bounds);
            }
            let placement = Placement {
                batch,
                lod_batches,
                lod_errors: geometry.lod_error,
                skinning,
                blended: source.blended,
                vertex: geometry.first,
                skin: geometry.skin_first,
                morph_bases: geometry.morph_firsts,
                morph_count: geometry.morph_count,
                morph_weights,
                lod_firsts: geometry.lod_first,
                lod_counts: geometry.lod_count,
                lod_skins: geometry.lod_skin_first,
            };
            let key = Key {
                source,
                bounds,
                batch: placement.batch,
                lod_batches: placement.lod_batches,
                skinning: placement.skinning,
                pose: pose_stamp,
                vertex: placement.vertex,
                skin: placement.skin,
                morph_weights: placement.morph_weights,
            };
            let previous = slot.previous.unwrap_or(model);
            if slot.key == Some(key) && slot.sampled == Some(previous) {
                continue;
            }
            let held_changed = slot.key.is_none_or(|held| {
                held.source != source
                    || held.bounds != bounds
                    || held.skinning != skinning
                    || held.pose != pose_stamp
            });
            if held_changed {
                if let Some(record) = slot.record {
                    swept.push((
                        Vec3::new(record.bounds.x, record.bounds.y, record.bounds.z),
                        record.bounds.w,
                    ));
                }
                swept.push(bounds);
                damaged.push(index as u32);
            }
            let record = record_of(entity, &source, previous, bounds, placement);
            let slot = instances.at_mut(index);
            slot.record = Some(record);
            slot.key = Some(key);
            slot.previous = Some(model);
            slot.sampled = Some(previous);
            instances.mark(index);
            instances.set_sphere(index, bounds);
        }
        palettes.commit(&self.device, &self.queue);
        let alignment = self.device.binding_alignment().max(WORD_BYTES);
        let blocks = span::blocks(alignment, INDEX_BYTES);
        let batches_changed = batches.settle(blocks);
        let total = instances.len() as u32;
        self.instance_buffer
            .fit(&self.device, &self.queue, u64::from(total) * INSTANCE_BYTES);
        self.lod_state.fit(
            &self.device,
            &self.queue,
            u64::from(batches.slots().max(1)) * 4,
        );
        swept.extend_from_slice(instances.removed_bounds());
        dirty.clear();
        dirty.extend(instances.dirty().iter().copied());
        records.clear();
        runs.clear();
        crate::runs::of(dirty, runs);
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
        erased.clear();
        erased.extend(instances.removed().iter().copied());
        changed.clear();
        changed.extend(erased.iter().map(|entity| (*entity, None)));
        for &index in damaged.iter() {
            let slot = instances.at(index as usize);
            let record = slot.record.expect("a damaged slot holds its record");
            changed.push((
                slot.entity,
                Some((
                    Vec3::new(record.bounds.x, record.bounds.y, record.bounds.z),
                    record.bounds.w,
                )),
            ));
        }
        if instances.structure_changed() {
            entities.clear();
            entities.extend(instances.slots().iter().map(|slot| slot.entity));
            spheres.clear();
            spheres.extend(instances.spheres().iter().copied());
        } else if instances.bounds_changed() {
            spheres.clear();
            spheres.extend(instances.spheres().iter().copied());
        }
        if batches_changed {
            held_batches.clear();
            held_batches.extend_from_slice(batches.table());
            batch_records.clear();
            batch_records.extend_from_slice(batches.records());
            batch_runs.clear();
            batch_runs.extend_from_slice(batches.record_runs());
        }
        if light_cache.stale(world, candidates, eye, phase) {
            let moving = fill_lights(
                world,
                phase,
                eye,
                point_slot,
                Lights {
                    gathered: gathered_lights,
                    entities: light_entities,
                    records: lights,
                    casting,
                    angles: spot_angles,
                },
            );
            light_cache.store(
                world,
                phase,
                eye,
                moving,
                Stored {
                    entities: light_entities,
                    lights,
                    casting,
                    angles: spot_angles,
                },
            );
        } else {
            light_cache.restore(lights, casting, spot_angles);
        }
        Collection {
            entities,
            batches: held_batches,
            batch_records,
            batch_runs,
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
            spot_angles,
            uploads: Uploads { records, runs },
        }
    }
}

const LIGHT_EYE_SPAN_SQUARED: f32 = 1.0;

struct Stored<'a> {
    entities: &'a [Entity],
    lights: &'a [PointLightRecord],
    casting: &'a [(u32, PointLightRecord)],
    angles: &'a [(f32, f32)],
}

#[derive(Default)]
pub(super) struct LightCache {
    lights: Vec<PointLightRecord>,
    angles: Vec<(f32, f32)>,
    casting: Vec<(u32, PointLightRecord)>,
    entities: std::collections::HashSet<Entity>,
    point_generation: u64,
    spot_generation: u64,
    hidden_generation: u64,
    intensity_generation: u64,
    color_generation: u64,
    range_generation: u64,
    spot_inner_generation: u64,
    spot_outer_generation: u64,
    eye: Vec3,
    phase: f32,
    moving: bool,
    ready: bool,
}

impl LightCache {
    fn stale(&self, world: &World, candidates: &[Entity], eye: Vec3, phase: f32) -> bool {
        !self.ready
            || self.point_generation != world.generation::<PointLight>()
            || self.spot_generation != world.generation::<SpotLight>()
            || self.hidden_generation != world.generation::<EffectiveHidden>()
            || self.intensity_generation != world.generation::<IntensityOverride>()
            || self.color_generation != world.generation::<ColorOverride>()
            || self.range_generation != world.generation::<RangeOverride>()
            || self.spot_inner_generation != world.generation::<SpotInnerOverride>()
            || self.spot_outer_generation != world.generation::<SpotOuterOverride>()
            || (self.moving && phase != self.phase)
            || (eye - self.eye).length_squared() > LIGHT_EYE_SPAN_SQUARED
            || candidates
                .iter()
                .any(|entity| self.entities.contains(entity))
    }

    fn store(&mut self, world: &World, phase: f32, eye: Vec3, moving: bool, held: Stored<'_>) {
        self.lights.clear();
        self.lights.extend_from_slice(held.lights);
        self.casting.clear();
        self.casting.extend_from_slice(held.casting);
        self.angles.clear();
        self.angles.extend_from_slice(held.angles);
        self.entities.clear();
        self.entities.extend(held.entities.iter().copied());
        self.point_generation = world.generation::<PointLight>();
        self.spot_generation = world.generation::<SpotLight>();
        self.hidden_generation = world.generation::<EffectiveHidden>();
        self.intensity_generation = world.generation::<IntensityOverride>();
        self.color_generation = world.generation::<ColorOverride>();
        self.range_generation = world.generation::<RangeOverride>();
        self.spot_inner_generation = world.generation::<SpotInnerOverride>();
        self.spot_outer_generation = world.generation::<SpotOuterOverride>();
        self.eye = eye;
        self.phase = phase;
        self.moving = moving;
        self.ready = true;
    }

    fn restore(
        &self,
        lights: &mut Vec<PointLightRecord>,
        casting: &mut Vec<(u32, PointLightRecord)>,
        angles: &mut Vec<(f32, f32)>,
    ) {
        lights.clear();
        lights.extend_from_slice(&self.lights);
        casting.clear();
        casting.extend_from_slice(&self.casting);
        angles.clear();
        angles.extend_from_slice(&self.angles);
    }
}

struct Lights<'a> {
    gathered: &'a mut Vec<(Entity, PointLightRecord)>,
    entities: &'a mut Vec<Entity>,
    records: &'a mut Vec<PointLightRecord>,
    casting: &'a mut Vec<(u32, PointLightRecord)>,
    angles: &'a mut Vec<(f32, f32)>,
}

fn fill_lights(
    world: &World,
    phase: f32,
    eye: Vec3,
    slot: &mut PointSlot,
    out: Lights<'_>,
) -> bool {
    let Lights {
        gathered,
        entities,
        records: lights,
        casting,
        angles,
    } = out;
    gathered.clear();
    angles.clear();
    let mut moving = false;
    let (transforms, previous_transforms, light_column, hidden) = world.columns::<(
        WorldTransform,
        PreviousTransform,
        PointLight,
        EffectiveHidden,
    )>();
    if let (Some(transforms), Some(light_column)) = (transforms, light_column) {
        for (entity, light) in light_column.iter() {
            if hidden.is_some_and(|column| column.contains(entity)) {
                continue;
            }
            let Some(transform) =
                posed_transform(Some(transforms), previous_transforms, entity, phase)
            else {
                continue;
            };
            let current = transforms.get(entity).map(|held| held.0);
            let previous = previous_transforms
                .and_then(|column| column.get(entity))
                .map(|held| held.0);
            if let (Some(current), Some(previous)) = (current, previous)
                && current != previous
            {
                moving = true;
            }
            let (color, intensity) =
                effective_radiance(world, entity, light.color, light.intensity);
            let range = effective_range(world, entity, light.range);
            gathered.push((
                entity,
                PointLightRecord {
                    position: Fvec4 {
                        x: transform.translation().x,
                        y: transform.translation().y,
                        z: transform.translation().z,
                        w: range,
                    },
                    radiance: Fvec4 {
                        x: color.x * intensity,
                        y: color.y * intensity,
                        z: color.z * intensity,
                        w: 0.0,
                    },
                    shadow: Fvec4 {
                        x: 0.0,
                        y: 0.0,
                        z: 0.0,
                        w: 0.0,
                    },
                    spot: Fvec4 {
                        x: 0.0,
                        y: 0.0,
                        z: 0.0,
                        w: -1.0,
                    },
                    spot_right: Fvec4 {
                        x: 0.0,
                        y: 0.0,
                        z: 0.0,
                        w: 0.0,
                    },
                    spot_up: Fvec4 {
                        x: 0.0,
                        y: 0.0,
                        z: 0.0,
                        w: 0.0,
                    },
                },
            ));
        }
    }
    if let (Some(transforms), Some(spot_column)) = (transforms, world.column::<SpotLight>()) {
        for (entity, light) in spot_column.iter() {
            if hidden.is_some_and(|column| column.contains(entity)) {
                continue;
            }
            let Some(transform) =
                posed_transform(Some(transforms), previous_transforms, entity, phase)
            else {
                continue;
            };
            let current = transforms.get(entity).map(|held| held.0);
            let previous = previous_transforms
                .and_then(|column| column.get(entity))
                .map(|held| held.0);
            if let (Some(current), Some(previous)) = (current, previous)
                && current != previous
            {
                moving = true;
            }
            let rotated = transform * dome_math::Vec4::new(0.0, 0.0, -1.0, 0.0);
            let forward = Vec3::new(rotated.x, rotated.y, rotated.z).normalize();
            let (right, up) = crate::light::spot_basis(forward);
            let (color, intensity) =
                effective_radiance(world, entity, light.color, light.intensity);
            let range = effective_range(world, entity, light.range);
            let (inner, outer) = effective_spot_cone(world, entity, light.inner, light.outer);
            angles.push((inner, outer));
            gathered.push((
                entity,
                PointLightRecord {
                    position: Fvec4 {
                        x: transform.translation().x,
                        y: transform.translation().y,
                        z: transform.translation().z,
                        w: range,
                    },
                    radiance: Fvec4 {
                        x: color.x * intensity,
                        y: color.y * intensity,
                        z: color.z * intensity,
                        w: inner.cos(),
                    },
                    shadow: Fvec4 {
                        x: 0.0,
                        y: 0.0,
                        z: 0.0,
                        w: 0.0,
                    },
                    spot: Fvec4 {
                        x: forward.x,
                        y: forward.y,
                        z: forward.z,
                        w: outer.cos(),
                    },
                    spot_right: Fvec4 {
                        x: right.x,
                        y: right.y,
                        z: right.z,
                        w: 0.0,
                    },
                    spot_up: Fvec4 {
                        x: up.x,
                        y: up.y,
                        z: up.z,
                        w: 0.0,
                    },
                },
            ));
        }
    }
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
    lights.clear();
    casting.clear();
    for ((_, record), held) in gathered.iter_mut().zip(assigned) {
        let near = crate::light::shadow_near(record.position.w);
        record.shadow = match held {
            Some(slot) => {
                let shadow = Fvec4 {
                    x: point_base(slot) as f32,
                    y: point_generation(record) as f32,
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
    moving
}

fn morph_blend(authored: [f32; 4], held: Option<&MorphWeights>) -> [f32; 4] {
    match held {
        Some(held) => std::array::from_fn(|channel| {
            authored[channel] + (held.value[channel] - authored[channel]) * held.weight
        }),
        None => authored,
    }
}

fn adjust_group(
    batches: &mut crate::batches::Batches,
    template: Identity,
    lod_counts: [u32; 4],
    delta: i32,
) {
    for level in 0..4u32 {
        for cluster in 0..lod_counts[level as usize] {
            batches.adjust(
                Identity {
                    lod: level,
                    cluster,
                    ..template
                },
                delta,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_math::Vec3 as MathVec3;

    fn world_with_light() -> (World, Entity) {
        let mut world = World::new();
        let entity = world.spawn();
        world.insert(entity, PointLight::new(MathVec3::ONE, 1.0, 10.0));
        (world, entity)
    }

    fn stored(world: &World, entity: Entity, moving: bool) -> LightCache {
        let mut cache = LightCache::default();
        cache.store(
            world,
            0.5,
            Vec3::ZERO,
            moving,
            Stored {
                entities: &[entity],
                lights: &[],
                casting: &[],
                angles: &[],
            },
        );
        cache
    }

    #[test]
    fn light_cache_carries_spot_angles() {
        let (world, entity) = world_with_light();
        let mut cache = LightCache::default();
        cache.store(
            &world,
            0.5,
            Vec3::ZERO,
            false,
            Stored {
                entities: &[entity],
                lights: &[],
                casting: &[],
                angles: &[(0.1, 0.5), (0.3, 0.8)],
            },
        );
        assert_eq!(cache.angles, [(0.1, 0.5), (0.3, 0.8)]);
        cache.store(
            &world,
            0.5,
            Vec3::ZERO,
            false,
            Stored {
                entities: &[entity],
                lights: &[],
                casting: &[],
                angles: &[],
            },
        );
        assert!(cache.angles.is_empty());
    }

    #[test]
    fn cache_restore_roundtrips_records_and_angles() {
        let (world, entity) = world_with_light();
        let record = |w: f32| PointLightRecord {
            position: Fvec4 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w,
            },
            radiance: Fvec4 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w,
            },
            shadow: Fvec4 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 0.0,
            },
            spot: Fvec4 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w,
            },
            spot_right: Fvec4 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 0.0,
            },
            spot_up: Fvec4 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 0.0,
            },
        };
        let first = record(1.0);
        let second = record(2.0);
        let mut cache = LightCache::default();
        cache.store(
            &world,
            0.5,
            Vec3::ZERO,
            false,
            Stored {
                entities: &[entity],
                lights: &[first, second],
                casting: &[(3, first)],
                angles: &[(0.1, 0.5), (0.3, 0.8)],
            },
        );
        let mut lights = vec![second];
        let mut casting = vec![(9, second)];
        let mut angles = vec![(9.0, 9.0)];
        cache.restore(&mut lights, &mut casting, &mut angles);
        assert_eq!(lights, [first, second]);
        assert_eq!(casting, [(3, first)]);
        assert_eq!(angles, [(0.1, 0.5), (0.3, 0.8)]);
    }

    #[test]
    fn morph_blend_runs_from_authored_to_override() {
        let authored = [1.0, 0.5, 0.0, 0.25];
        assert_eq!(morph_blend(authored, None), authored);
        let full = MorphWeights {
            value: [0.0; 4],
            weight: 1.0,
        };
        assert_eq!(morph_blend(authored, Some(&full)), [0.0; 4]);
        let half = MorphWeights {
            value: [0.0; 4],
            weight: 0.5,
        };
        assert_eq!(morph_blend(authored, Some(&half)), [0.5, 0.25, 0.0, 0.125]);
        let none_weight = MorphWeights {
            value: [0.0; 4],
            weight: 0.0,
        };
        assert_eq!(morph_blend(authored, Some(&none_weight)), authored);
    }

    #[test]
    fn fresh_cache_is_stale() {
        let (world, entity) = world_with_light();
        let cache = LightCache::default();
        assert!(cache.stale(&world, &[], Vec3::ZERO, 0.5));
        let cache = stored(&world, entity, false);
        assert!(!cache.stale(&world, &[], Vec3::ZERO, 0.5));
    }

    #[test]
    fn light_column_change_is_stale() {
        let (mut world, entity) = world_with_light();
        let cache = stored(&world, entity, false);
        let other = world.spawn();
        world.insert(other, PointLight::new(MathVec3::ONE, 2.0, 10.0));
        assert!(cache.stale(&world, &[], Vec3::ZERO, 0.5));
    }

    #[test]
    fn spot_and_hidden_changes_are_stale() {
        let (mut world, entity) = world_with_light();
        let cache = stored(&world, entity, false);
        let spot = world.spawn();
        world.insert(spot, SpotLight::new(MathVec3::ONE, 1.0, 10.0, 0.1, 0.5));
        assert!(cache.stale(&world, &[], Vec3::ZERO, 0.5));
        let (mut world, entity) = world_with_light();
        let cache = stored(&world, entity, false);
        world.insert(entity, EffectiveHidden);
        assert!(cache.stale(&world, &[], Vec3::ZERO, 0.5));
    }

    #[test]
    fn range_and_spot_overrides_are_stale() {
        let (mut world, entity) = world_with_light();
        let cache = stored(&world, entity, false);
        world.insert(
            entity,
            RangeOverride {
                value: 4.0,
                weight: 1.0,
            },
        );
        assert!(cache.stale(&world, &[], Vec3::ZERO, 0.5));
        let (mut world, entity) = world_with_light();
        let cache = stored(&world, entity, false);
        world.insert(
            entity,
            SpotInnerOverride {
                value: 0.2,
                weight: 1.0,
            },
        );
        assert!(cache.stale(&world, &[], Vec3::ZERO, 0.5));
        let (mut world, entity) = world_with_light();
        let cache = stored(&world, entity, false);
        world.insert(
            entity,
            SpotOuterOverride {
                value: 0.4,
                weight: 1.0,
            },
        );
        assert!(cache.stale(&world, &[], Vec3::ZERO, 0.5));
    }

    #[test]
    fn effective_cone_blends_and_clamps() {
        assert_eq!(effective_cone(0.2, 0.5, None, None), (0.2, 0.5));
        let (inner, outer) = effective_cone(0.2, 0.5, None, None);
        assert!(
            (outer - inner - 0.3).abs() < 1e-6,
            "authored gap {inner} {outer}"
        );
        assert_eq!(
            effective_cone(0.2, 0.5, Some((0.49, 1.0)), None),
            (0.49, 0.5)
        );
        assert_eq!(effective_cone(0.2, 0.5, Some((0.8, 1.0)), None), (0.5, 0.5));
        let (inner, outer) = effective_cone(0.2, 0.5, Some((0.49, 0.5)), None);
        assert!(
            (inner - 0.345).abs() < 1e-6 && outer == 0.5,
            "{inner} {outer}"
        );
        assert_eq!(
            effective_cone(0.45, 0.5, Some((0.49, 1.0)), Some((0.3, 0.5))),
            (0.4, 0.4),
        );
        assert_eq!(
            effective_cone(0.2, 0.5, None, Some((0.0, 1.0))),
            (0.0001, 0.0001)
        );
        let (inner, outer) = effective_cone(0.2, 0.9, None, Some((0.21, 1.0)));
        assert!(
            inner == 0.2 && (outer - 0.21).abs() < 1e-6,
            "{inner} {outer}"
        );
        let (inner, outer) = effective_cone(0.2, 0.9, None, Some((0.21, 0.5)));
        assert!(
            inner == 0.2 && (outer - 0.555).abs() < 1e-6,
            "{inner} {outer}"
        );
        let (inner, outer) = effective_cone(0.49, 0.9, None, Some((0.21, 1.0)));
        assert!(
            (inner - outer).abs() < 1e-6 && (outer - 0.21).abs() < 1e-6,
            "{inner} {outer}"
        );
    }

    #[test]
    fn mutated_light_entity_is_stale() {
        let (mut world, entity) = world_with_light();
        let cache = stored(&world, entity, false);
        let other = world.spawn();
        assert!(!cache.stale(&world, &[other], Vec3::ZERO, 0.5));
        assert!(cache.stale(&world, &[entity], Vec3::ZERO, 0.5));
    }

    #[test]
    fn eye_displacement_past_the_span_is_stale() {
        let (world, entity) = world_with_light();
        let cache = stored(&world, entity, false);
        assert!(!cache.stale(&world, &[], Vec3::new(0.5, 0.0, 0.0), 0.5));
        assert!(cache.stale(&world, &[], Vec3::new(2.0, 0.0, 0.0), 0.5));
    }

    fn select_lod(
        current: u32,
        lod_errors: [f32; 4],
        available: [bool; 4],
        view_height: f32,
        tan_vertical: f32,
        distance: f32,
        skinned: bool,
    ) -> u32 {
        if tan_vertical <= 0.0 || view_height <= 0.0 {
            return 0;
        }
        if distance < crate::abi::LOD_MIN_DISTANCE {
            return 0;
        }
        let level_pixels =
            |level: u32| lod_errors[level as usize] * view_height / (2.0 * distance * tan_vertical);
        let enter = if skinned {
            crate::abi::LOD_SKIN_ENTER_PIXELS
        } else {
            crate::abi::LOD_ENTER_PIXELS
        };
        let exit = if skinned {
            crate::abi::LOD_SKIN_EXIT_PIXELS
        } else {
            crate::abi::LOD_EXIT_PIXELS
        };
        let mut desired = 0u32;
        for level in 1..4u32 {
            if available[level as usize] && level_pixels(level) < enter {
                desired = level;
            }
        }
        if desired > current {
            desired
        } else if desired < current && level_pixels(current) >= exit {
            current - 1
        } else {
            current
        }
    }

    #[test]
    fn approaching_trajectory_selects_lods_monotonically() {
        let lod_errors = [0.0, 0.5, 1.0, 2.0];
        let available = [true; 4];
        for skinned in [false, true] {
            let mut current = 0u32;
            let mut distances = Vec::new();
            let mut level = 1000;
            while level > 0 {
                distances.push(level as f32 * 4.0);
                level -= 1;
            }
            let mut previous = u32::MAX;
            let mut reached = false;
            for distance in distances {
                current = select_lod(
                    current, lod_errors, available, 1080.0, 0.5, distance, skinned,
                );
                if previous == u32::MAX {
                    assert!(current > 0, "a distant instance selects a coarse lod");
                }
                assert!(current <= previous, "lod regresses at distance {distance}");
                previous = current;
                reached |= current == 0;
            }
            assert!(reached);
            assert_eq!(previous, 0);
            assert!(current == 0);
        }
        let coarse = select_lod(0, lod_errors, available, 1080.0, 0.5, 3000.0, false);
        assert!(coarse > 0);
        assert_eq!(
            select_lod(coarse, lod_errors, available, 1080.0, 0.5, 3000.0, false),
            coarse,
        );
    }

    #[test]
    fn moving_lights_depend_on_the_phase() {
        let (world, entity) = world_with_light();
        let still = stored(&world, entity, false);
        assert!(!still.stale(&world, &[], Vec3::ZERO, 0.9));
        let moving = stored(&world, entity, true);
        assert!(!moving.stale(&world, &[], Vec3::ZERO, 0.5));
        assert!(moving.stale(&world, &[], Vec3::ZERO, 0.9));
    }
}
