use crate::abi::ProbeRecord;
use crate::environment::Environment;
use crate::growing::Growing;
use dome_gpu::{
    BufferBinding, BufferUsages, Device, Queue, ResourceId, Sampler, SamplerTable, TableCapacity,
    Texture, TextureTable,
};
use dome_math::{Mat4, Transform, Vec3};
use std::mem::size_of;

const PROBE_BYTES: u64 = size_of::<ProbeRecord>() as u64;
pub(crate) const PROBE_LIMIT: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Capacity(u32);

impl Capacity {
    pub(crate) fn of(tables: TableCapacity) -> Self {
        Self(tables.textures.min(tables.samplers).min(PROBE_LIMIT as u32))
    }

    pub(crate) fn probes(self) -> u32 {
        self.0
    }
}

pub(crate) struct Probes {
    capacity: Capacity,
    textures: TextureTable,
    samplers: SamplerTable,
    records: Growing,
    identities: Vec<(ResourceId, ResourceId)>,
    staging: Vec<ProbeRecord>,
    fallback_texture: Texture,
    fallback_sampler: Sampler,
}

impl Probes {
    pub(crate) fn new(
        device: &Device,
        tables: TableCapacity,
        texture: &Texture,
        sampler: &Sampler,
    ) -> Self {
        let capacity = Capacity::of(tables);
        assert!(
            capacity.probes() > 0,
            "an adapter of {} images and {} samplers binds no probe",
            tables.textures,
            tables.samplers,
        );
        Self {
            capacity,
            textures: TextureTable::new(device, capacity.probes(), texture),
            samplers: SamplerTable::new(device, capacity.probes(), sampler),
            records: Growing::new(
                device,
                "dome probes",
                BufferUsages::STORAGE | BufferUsages::COPY_DST,
            ),
            identities: Vec::new(),
            staging: Vec::new(),
            fallback_texture: texture.clone(),
            fallback_sampler: sampler.clone(),
        }
    }

    pub(crate) fn prepare(
        &mut self,
        device: &Device,
        queue: &Queue,
        locals: &[(&Environment, Transform)],
    ) -> (u32, bool) {
        assert!(
            locals.len() as u32 <= self.capacity.probes(),
            "a frame of {} local environments outruns the {} probes its adapter binds",
            locals.len(),
            self.capacity.probes(),
        );
        let changed = locals.len() != self.identities.len()
            || locals
                .iter()
                .zip(&self.identities)
                .any(|((held, _), identity)| {
                    held.radiance.identity() != identity.0 || held.sampler.identity() != identity.1
                });
        if changed {
            self.textures.reset(&self.fallback_texture);
            self.samplers.reset(&self.fallback_sampler);
            self.identities.clear();
            for (environment, _) in locals {
                self.textures.add(&environment.radiance);
                self.samplers.add(&environment.sampler);
                self.identities.push((
                    environment.radiance.identity(),
                    environment.sampler.identity(),
                ));
            }
        }
        let bytes = locals.len() as u64 * PROBE_BYTES;
        self.records.fit(device, queue, bytes);
        self.staging.clear();
        self.staging.extend(
            locals
                .iter()
                .enumerate()
                .map(|(index, (environment, transform))| {
                    record(environment, *transform, index as u32, index as u32)
                }),
        );
        if !self.staging.is_empty() {
            self.records
                .buffer()
                .write(queue, bytemuck::cast_slice(&self.staging));
        }
        (locals.len() as u32, changed)
    }

    pub(crate) fn textures(&self) -> &TextureTable {
        &self.textures
    }

    pub(crate) fn samplers(&self) -> &SamplerTable {
        &self.samplers
    }

    pub(crate) fn record(&self, count: u32) -> BufferBinding<'_> {
        self.records
            .buffer()
            .binding(0, u64::from(count.max(1)) * PROBE_BYTES)
    }
}

fn record(
    environment: &Environment,
    transform: Transform,
    texture: u32,
    sampler: u32,
) -> ProbeRecord {
    let extent = transform.scale;
    assert!(
        extent.x > 0.0 && extent.y > 0.0 && extent.z > 0.0,
        "a local environment scales its box by {extent:?}",
    );
    let inverse = Mat4::from_quat(transform.rotation.normalize().inverse());
    ProbeRecord {
        center: vector(transform.translation, environment.blend),
        inverse0: column(inverse, 0),
        inverse1: column(inverse, 1),
        inverse2: column(inverse, 2),
        extent: vector(extent, environment.intensity),
        levels: (environment.levels - 1) as f32,
        texture,
        sampler,
        pad0: 0,
        irradiance0: vector(environment.irradiance[0], 0.0),
        irradiance1: vector(environment.irradiance[1], 0.0),
        irradiance2: vector(environment.irradiance[2], 0.0),
        irradiance3: vector(environment.irradiance[3], 0.0),
        irradiance4: vector(environment.irradiance[4], 0.0),
        irradiance5: vector(environment.irradiance[5], 0.0),
        irradiance6: vector(environment.irradiance[6], 0.0),
        irradiance7: vector(environment.irradiance[7], 0.0),
        irradiance8: vector(environment.irradiance[8], 0.0),
    }
}

fn vector(value: Vec3, w: f32) -> crate::abi::Fvec4 {
    crate::abi::Fvec4 {
        x: value.x,
        y: value.y,
        z: value.z,
        w,
    }
}

fn column(matrix: Mat4, index: usize) -> crate::abi::Fvec4 {
    let held = matrix.col(index);
    crate::abi::Fvec4 {
        x: held.x,
        y: held.y,
        z: held.z,
        w: held.w,
    }
}

const _: () = assert!(
    PROBE_BYTES == size_of::<ProbeRecord>() as u64,
    "the probe record keeps the layout its shader reads",
);
