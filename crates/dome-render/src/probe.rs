use crate::abi::{
    PROBE_ATLAS_HEIGHT, PROBE_ATLAS_WIDTH, PROBE_GRID_CELLS, PROBE_TILE, ProbeGridRecord,
};
use crate::capture::CaptureProbe;
use crate::environment::{Environment, ProbeIdentity};
use crate::failure::{RenderFailure, SubmitPoint, submission_failure};
use crate::program;
use dome_ecs::{Entity, LocalTransform, World, propagate_from};
use dome_gpu::{
    Binding, BufferBinding, BufferUsages, ColorTarget, ComputePipeline, Device, Draw, GpuBuffer,
    GraphicsPipeline, Pass, PipelineState, Queue, Submission, Texture, TextureFormat,
    TextureUsages,
};
use dome_math::{Transform, Vec3};
use std::collections::{HashMap, HashSet};
use std::mem::size_of;

const TILE: u32 = PROBE_TILE;
const ATLAS_COLS: u32 = PROBE_ATLAS_WIDTH / TILE;
const GRID_DIMS: [[u32; 3]; 3] = [[4, 3, 4], [4, 3, 4], [4, 3, 4]];
const GRID_CELLS: [f32; 3] = [4.0, 8.0, 16.0];
const BAKES_PER_FRAME: usize = 4;
const INVALID: u32 = u32::MAX;
const GRID_BYTES: u64 = size_of::<ProbeGridRecord>() as u64;
const CLEAR: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const BLEND_BYTES: u64 = size_of::<BlendParams>() as u64;

fn grid_origin(eye: Vec3, dims: [u32; 3], cell: f32) -> Vec3 {
    let extent = Vec3::new(
        dims[0] as f32 * cell,
        dims[1] as f32 * cell,
        dims[2] as f32 * cell,
    );
    Vec3::new(
        ((eye.x - extent.x * 0.5) / cell).floor() * cell,
        ((eye.y - extent.y * 0.5) / cell).floor() * cell,
        ((eye.z - extent.z * 0.5) / cell).floor() * cell,
    )
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BlendParams {
    origin: [u32; 2],
    factor: f32,
    pad: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct CellKey {
    cascade: u32,
    x: i32,
    y: i32,
    z: i32,
}

pub(crate) struct Probes {
    device: Device,
    atlas: Texture,
    wide_atlas: Texture,
    staging: Texture,
    wide_staging: Texture,
    blended: Texture,
    blend_params: GpuBuffer,
    grid_buffer: GpuBuffer,
    slots_buffer: GpuBuffer,
    bake: GraphicsPipeline,
    blend: ComputePipeline,
    wide_blur: ComputePipeline,
    pool: Vec<Entity>,
    cell_of_slot: Vec<Option<CellKey>>,
    slot_of_cell: HashMap<CellKey, u32>,
    baked: Vec<Option<ProbeIdentity>>,
    fresh: Vec<bool>,
    last_used: Vec<u64>,
    frame: u64,
    bake_cursor: usize,
    origins: [Vec3; 3],
    template: Option<Environment>,
}

impl Probes {
    pub(crate) fn new(device: &Device) -> Self {
        let storage = BufferUsages::STORAGE | BufferUsages::COPY_DST;
        Self {
            device: device.clone(),
            atlas: Texture::new(
                device,
                "dome probe atlas",
                PROBE_ATLAS_WIDTH,
                PROBE_ATLAS_HEIGHT,
                1,
                TextureFormat::Rgba16Float,
                TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            ),
            wide_atlas: Texture::new(
                device,
                "dome probe wide atlas",
                PROBE_ATLAS_WIDTH,
                PROBE_ATLAS_HEIGHT,
                1,
                TextureFormat::Rgba16Float,
                TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            ),
            staging: Texture::new(
                device,
                "dome probe tile",
                TILE,
                TILE,
                1,
                TextureFormat::Rgba16Float,
                TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            ),
            wide_staging: Texture::new(
                device,
                "dome probe wide tile",
                TILE,
                TILE,
                1,
                TextureFormat::Rgba16Float,
                TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING,
            ),
            blended: Texture::new(
                device,
                "dome probe blended",
                TILE,
                TILE,
                1,
                TextureFormat::Rgba16Float,
                TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC,
            ),
            blend_params: GpuBuffer::new(device, "dome probe blend", BLEND_BYTES, storage),
            grid_buffer: GpuBuffer::new(device, "dome probe grid", 3 * GRID_BYTES, storage),
            slots_buffer: GpuBuffer::new(
                device,
                "dome probe slots",
                u64::from(PROBE_GRID_CELLS) * 4,
                storage,
            ),
            bake: GraphicsPipeline::new(
                device,
                program::octa_baking(),
                &[ColorTarget::opaque(TextureFormat::Rgba16Float)],
                PipelineState::SCREEN,
            ),
            blend: ComputePipeline::new(device, program::octa_blending()),
            wide_blur: ComputePipeline::new(device, program::probe_wide_blur()),
            pool: Vec::new(),
            cell_of_slot: Vec::new(),
            slot_of_cell: HashMap::new(),
            baked: Vec::new(),
            fresh: Vec::new(),
            last_used: Vec::new(),
            frame: 0,
            bake_cursor: 0,
            origins: [Vec3::ZERO; 3],
            template: None,
        }
    }

    pub(crate) fn prepare(
        &mut self,
        queue: &Queue,
        world: &mut World,
        eye: Vec3,
        template: Option<Environment>,
    ) -> Result<bool, RenderFailure> {
        if template.is_some() {
            self.template = template;
        }
        self.frame = self.frame.wrapping_add(1);
        let mut desired: Vec<(CellKey, Vec3, u32)> = Vec::new();
        let mut origins = [Vec3::ZERO; 3];
        for cascade in 0..3usize {
            let dims = GRID_DIMS[cascade];
            let cell = GRID_CELLS[cascade];
            let origin = grid_origin(eye, dims, cell);
            origins[cascade] = origin;
            let base_local = cascade as u32 * (dims[0] * dims[1] * dims[2]);
            for cz in 0..dims[2] {
                for cy in 0..dims[1] {
                    for cx in 0..dims[0] {
                        let key = CellKey {
                            cascade: cascade as u32,
                            x: (origin.x / cell) as i32 + cx as i32,
                            y: (origin.y / cell) as i32 + cy as i32,
                            z: (origin.z / cell) as i32 + cz as i32,
                        };
                        let center = origin
                            + Vec3::new(
                                (cx as f32 + 0.5) * cell,
                                (cy as f32 + 0.5) * cell,
                                (cz as f32 + 0.5) * cell,
                            );
                        let local = base_local + (cz * dims[1] + cy) * dims[0] + cx;
                        desired.push((key, center, local));
                    }
                }
            }
        }
        let changed_grid = origins != self.origins;
        self.origins = origins;
        let wanted: HashSet<CellKey> = desired.iter().map(|(key, _, _)| *key).collect();
        for slot in 0..self.cell_of_slot.len() {
            if let Some(key) = self.cell_of_slot[slot]
                && !wanted.contains(&key)
            {
                self.slot_of_cell.remove(&key);
                self.cell_of_slot[slot] = None;
                self.baked[slot] = None;
                self.fresh[slot] = true;
                let entity = self.pool[slot];
                world.remove::<CaptureProbe>(entity);
                world.remove::<Environment>(entity);
                world.insert(
                    entity,
                    LocalTransform(Transform::from_translation(Vec3::new(0.0, -10000.0, 0.0))),
                );
                propagate_from(world, entity);
            }
        }
        let mut slots = vec![INVALID; PROBE_GRID_CELLS as usize];
        for (key, center, local) in &desired {
            let slot = match self.slot_of_cell.get(key) {
                Some(slot) => *slot,
                None => {
                    let slot = self.free_slot(&wanted);
                    self.bind(slot, *key, *center, world);
                    slot
                }
            };
            self.last_used[slot as usize] = self.frame;
            slots[*local as usize] = slot;
            let entity = self.pool[slot as usize];
            if world.get::<Environment>(entity).is_none()
                && let Some(template) = &self.template
            {
                let mut seeded = template.clone();
                seeded.local = true;
                world.insert(entity, seeded);
                self.baked[slot as usize] = None;
                self.fresh[slot as usize] = true;
            }
        }
        self.slots_buffer.write(queue, bytemuck::cast_slice(&slots));
        let records: [ProbeGridRecord; 3] = std::array::from_fn(|cascade| ProbeGridRecord {
            origin: crate::abi::Fvec4 {
                x: origins[cascade].x,
                y: origins[cascade].y,
                z: origins[cascade].z,
                w: GRID_CELLS[cascade],
            },
            dims: crate::abi::Fvec4 {
                x: GRID_DIMS[cascade][0] as f32,
                y: GRID_DIMS[cascade][1] as f32,
                z: GRID_DIMS[cascade][2] as f32,
                w: (cascade as f32
                    * (GRID_DIMS[cascade][0] * GRID_DIMS[cascade][1] * GRID_DIMS[cascade][2])
                        as f32),
            },
        });
        self.grid_buffer
            .write(queue, bytemuck::cast_slice(&records));
        let mut changed = changed_grid;
        let mut baked_count = 0usize;
        while baked_count < BAKES_PER_FRAME {
            let Some(slot) = self.next_bake_slot(world) else {
                break;
            };
            self.bake_slot(queue, world, slot)?;
            baked_count += 1;
            changed = true;
        }
        Ok(changed)
    }

    fn free_slot(&self, wanted: &HashSet<CellKey>) -> u32 {
        if let Some(slot) = self.cell_of_slot.iter().position(|held| held.is_none()) {
            return slot as u32;
        }
        if self.pool.len() < PROBE_GRID_CELLS as usize {
            return self.pool.len() as u32;
        }
        let mut best: Option<(u64, u32)> = None;
        for (slot, key) in self.cell_of_slot.iter().enumerate() {
            if let Some(key) = key
                && !wanted.contains(key)
                && best.is_none_or(|(used, _)| self.last_used[slot] < used)
            {
                best = Some((self.last_used[slot], slot as u32));
            }
        }
        best.expect("a full probe grid evicts a probe outside the desired cells")
            .1
    }

    fn bind(&mut self, slot: u32, key: CellKey, center: Vec3, world: &mut World) {
        let at = slot as usize;
        if at >= self.pool.len() {
            let entity = world.spawn();
            self.pool.push(entity);
            self.cell_of_slot.push(None);
            self.baked.push(None);
            self.fresh.push(true);
            self.last_used.push(0);
        }
        if let Some(old) = self.cell_of_slot[at].take() {
            self.slot_of_cell.remove(&old);
        }
        let entity = self.pool[at];
        world.insert(entity, LocalTransform(Transform::from_translation(center)));
        propagate_from(world, entity);
        world.insert(entity, CaptureProbe::default());
        if let Some(mut probe) = world.get_mut::<CaptureProbe>(entity) {
            probe.forget();
        }
        if let Some(template) = &self.template {
            let mut seeded = template.clone();
            seeded.local = true;
            world.insert(entity, seeded);
        } else {
            world.remove::<Environment>(entity);
        }
        self.cell_of_slot[at] = Some(key);
        self.slot_of_cell.insert(key, slot);
        self.baked[at] = None;
        self.fresh[at] = true;
    }

    fn next_bake_slot(&mut self, world: &World) -> Option<u32> {
        if self.pool.is_empty() {
            return None;
        }
        for step in 0..self.pool.len() {
            let slot = (self.bake_cursor + step) % self.pool.len();
            let entity = self.pool[slot];
            if self.cell_of_slot[slot].is_some()
                && let Some(environment) = world.get::<Environment>(entity)
                && self.baked[slot].as_ref() != Some(&environment.identity())
            {
                self.bake_cursor = slot + 1;
                return Some(slot as u32);
            }
        }
        None
    }

    fn bake_slot(&mut self, queue: &Queue, world: &World, slot: u32) -> Result<(), RenderFailure> {
        let at = slot as usize;
        let entity = self.pool[at];
        let environment = world
            .get::<Environment>(entity)
            .expect("a baked probe holds its environment")
            .clone();
        let mut submission = Submission::new(&self.device, "dome probe bake");
        let group = self.bake.bind_group(
            0,
            &[
                Binding::texture(program::OCTA_PANORAMA, &environment.panorama),
                Binding::sampler(program::OCTA_SAMPLER, &environment.sampler),
            ],
        );
        submission.render(Pass::new("probe bake", &self.staging, CLEAR), |render| {
            render.draw(Draw::new(&self.bake, &[group], 3));
        });
        let factor = if self.fresh[at] { 1.0 } else { 0.5 };
        let origin_x = (slot % ATLAS_COLS) * TILE;
        let origin_y = (slot / ATLAS_COLS) * TILE;
        self.blend_params.write(
            queue,
            bytemuck::bytes_of(&BlendParams {
                origin: [origin_x, origin_y],
                factor,
                pad: 0,
            }),
        );
        let blend_group = self.blend.bind_group(
            0,
            &[
                Binding::texture(program::OCTBLEND_SOURCE, &self.staging),
                Binding::texture(program::OCTBLEND_ATLAS, &self.atlas),
                Binding::texture(program::OCTBLEND_DEST, &self.blended),
                Binding::buffer(
                    program::OCTBLEND_PARAMS,
                    self.blend_params.binding(0, BLEND_BYTES),
                ),
            ],
        );
        submission.dispatch(&self.blend, &blend_group, [TILE / 8, TILE / 8, 1]);
        submission.copy_texture_region(
            &self.blended,
            dome_gpu::TextureRegion::new(0, 0, TILE, TILE),
            &self.atlas,
            origin_x,
            origin_y,
        );
        let wide_group = self.wide_blur.bind_group(
            0,
            &[
                Binding::texture(program::PROBEWIDE_SOURCE, &self.staging),
                Binding::texture(program::PROBEWIDE_DEST, &self.wide_staging),
            ],
        );
        submission.dispatch(&self.wide_blur, &wide_group, [TILE / 8, TILE / 8, 1]);
        let wide_blend_group = self.blend.bind_group(
            0,
            &[
                Binding::texture(program::OCTBLEND_SOURCE, &self.wide_staging),
                Binding::texture(program::OCTBLEND_ATLAS, &self.wide_atlas),
                Binding::texture(program::OCTBLEND_DEST, &self.blended),
                Binding::buffer(
                    program::OCTBLEND_PARAMS,
                    self.blend_params.binding(0, BLEND_BYTES),
                ),
            ],
        );
        submission.dispatch(&self.blend, &wide_blend_group, [TILE / 8, TILE / 8, 1]);
        submission.copy_texture_region(
            &self.blended,
            dome_gpu::TextureRegion::new(0, 0, TILE, TILE),
            &self.wide_atlas,
            origin_x,
            origin_y,
        );
        submission
            .submit(queue)
            .map_err(|failure| submission_failure(&self.device, SubmitPoint::Probe, failure))?;
        self.baked[at] = Some(environment.identity());
        self.fresh[at] = false;
        Ok(())
    }

    pub(crate) fn atlas(&self) -> &Texture {
        &self.atlas
    }

    pub(crate) fn wide_atlas(&self) -> &Texture {
        &self.wide_atlas
    }

    pub(crate) fn grid_binding(&self) -> BufferBinding<'_> {
        self.grid_buffer.binding(0, 3 * GRID_BYTES)
    }

    pub(crate) fn slots_binding(&self) -> BufferBinding<'_> {
        self.slots_buffer
            .binding(0, u64::from(PROBE_GRID_CELLS) * 4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_origin_is_stable_inside_a_cell() {
        let dims = GRID_DIMS[0];
        let cell = GRID_CELLS[0];
        let first = grid_origin(Vec3::new(0.0, 0.0, 0.0), dims, cell);
        let second = grid_origin(Vec3::new(1.0, 0.5, 0.25), dims, cell);
        assert_eq!(first, second);
    }

    #[test]
    fn grid_origin_snaps_at_cell_boundaries() {
        let dims = GRID_DIMS[0];
        let cell = GRID_CELLS[0];
        let inside = grid_origin(Vec3::new(3.9, 0.0, 0.0), dims, cell);
        let crossed = grid_origin(Vec3::new(4.1, 0.0, 0.0), dims, cell);
        assert_eq!(crossed.x - inside.x, cell);
    }

    #[test]
    fn grid_dims_span_at_least_two_probes() {
        assert!(
            GRID_DIMS
                .iter()
                .all(|dims| dims.iter().all(|dim| *dim >= 2))
        );
    }

    #[test]
    fn grid_cells_fit_the_budget() {
        let total: u32 = GRID_DIMS
            .iter()
            .map(|dims| dims[0] * dims[1] * dims[2])
            .sum();
        assert_eq!(total, PROBE_GRID_CELLS);
    }

    #[test]
    fn probe_bake_reports_validation_failure() {
        use dome_gpu::{Gpu, GpuRequest, GpuUnavailable};
        let gpu = match Gpu::open(&GpuRequest::default()) {
            Ok(gpu) => gpu,
            Err(GpuUnavailable::NoAdapter(_) | GpuUnavailable::NoDevice(_)) => return,
            Err(error) => panic!("{error}"),
        };
        let device = gpu.device();
        let queue = gpu.queue();
        let texture = |label| {
            Texture::new(
                device,
                label,
                1,
                1,
                1,
                TextureFormat::Rgba16Float,
                TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            )
        };
        let radiance = texture("dome probe radiance test");
        let panorama = texture("dome probe panorama test");
        let sampler = dome_gpu::Sampler::new(
            device,
            dome_gpu::SamplerDesc {
                min_filter: dome_gpu::FilterMode::Linear,
                mag_filter: dome_gpu::FilterMode::Linear,
                mip_filter: dome_gpu::MipFilter::Linear,
                address_mode_u: dome_gpu::AddressMode::Repeat,
                address_mode_v: dome_gpu::AddressMode::ClampToEdge,
                compare: None,
            },
        );
        let environment = Environment::new(radiance, panorama, sampler, 1, [Vec3::ZERO; 9]);
        let mut world = World::new();
        let mut probes = Probes::new(device);
        device.inject_validation_failure("injected probe failure");
        let failure = probes
            .prepare(&queue, &mut world, Vec3::ZERO, Some(environment))
            .expect_err("probe baking reports its submit failure");
        assert_eq!(failure.point(), SubmitPoint::Probe);
        assert!(!failure.device_lost());
        assert!(failure.message().contains("injected probe failure"));
    }
}
