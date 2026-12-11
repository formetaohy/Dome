use crate::abi::{PROBE_LIMIT, ProbeRecord};
use crate::environment::{Environment, ProbeIdentity};
use crate::growing::Growing;
use crate::upload::Upload;
use dome_gpu::{
    BufferBinding, BufferUsages, Device, Queue, Sampler, SamplerTable, TableCapacity, Texture,
    TextureFormat, TextureTable, TextureUsages,
};
use dome_math::{Mat4, Vec3};
use std::mem::size_of;

const PROBE_BYTES: u64 = size_of::<ProbeRecord>() as u64;
const UNBOUNDED_REACH: f32 = 60_000.0;
const IMAGES_PER_PROBE: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Capacity(u32);

impl Capacity {
    pub(crate) fn of(tables: TableCapacity) -> Self {
        Self(
            (tables.textures / IMAGES_PER_PROBE)
                .min(tables.samplers)
                .min(PROBE_LIMIT),
        )
    }

    pub(crate) fn probes(self) -> u32 {
        self.0
    }

    fn images(self) -> u32 {
        self.0 * IMAGES_PER_PROBE
    }
}

pub(crate) struct Probes {
    capacity: Capacity,
    textures: TextureTable,
    samplers: SamplerTable,
    records: Growing,
    identities: Vec<ProbeIdentity>,
    images: Vec<Images>,
    placed: Vec<Placed>,
    staging: Vec<ProbeRecord>,
    uploaded: Upload<ProbeRecord>,
    fallback_texture: Texture,
    fallback_sampler: Sampler,
    fallback_reach: Texture,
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
        let fallback_reach = Texture::new(
            device,
            "dome probe reach",
            1,
            1,
            1,
            TextureFormat::R16Float,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        fallback_reach.write(
            &Queue::of(device),
            &half::f16::from_f32(UNBOUNDED_REACH).to_bits().to_le_bytes(),
        );
        Self {
            capacity,
            textures: TextureTable::new(device, capacity.images(), texture),
            samplers: SamplerTable::new(device, capacity.probes(), sampler),
            records: Growing::new(
                device,
                "dome probes",
                BufferUsages::STORAGE | BufferUsages::COPY_DST,
            ),
            identities: Vec::new(),
            images: Vec::new(),
            placed: Vec::new(),
            staging: Vec::new(),
            uploaded: Upload::default(),
            fallback_texture: texture.clone(),
            fallback_sampler: sampler.clone(),
            fallback_reach,
        }
    }

    pub(crate) fn prepare(
        &mut self,
        device: &Device,
        queue: &Queue,
        locals: &[(&Environment, Mat4)],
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
                .any(|((held, _), identity)| held.identity() != *identity);
        if changed {
            self.textures.reset(&self.fallback_texture);
            self.samplers.reset(&self.fallback_sampler);
            self.identities.clear();
            self.images.clear();
            for (environment, _) in locals {
                self.images.push(Images {
                    radiance: self.textures.add(&environment.radiance),
                    reach: self
                        .textures
                        .add(environment.reach.as_ref().unwrap_or(&self.fallback_reach)),
                    sampler: self.samplers.add(&environment.sampler),
                });
                self.identities.push(environment.identity());
            }
        }
        let bytes = locals.len() as u64 * PROBE_BYTES;
        let resized = self.records.fit(device, queue, bytes);
        let placed = self.placed.len() == locals.len()
            && locals
                .iter()
                .zip(&self.placed)
                .all(|((environment, transform), held)| {
                    let next = Placed::of(environment, *transform);
                    next == *held
                });
        if !placed || resized {
            self.placed.clear();
            self.placed.extend(
                locals
                    .iter()
                    .map(|(environment, transform)| Placed::of(environment, *transform)),
            );
            self.staging.clear();
            self.staging.extend(locals.iter().zip(&self.images).map(
                |((environment, transform), images)| record(environment, *transform, *images),
            ));
        }
        if !self.staging.is_empty() {
            self.uploaded
                .write(queue, self.records.buffer(), &self.staging);
        }
        (locals.len() as u32, changed)
    }

    pub(crate) fn limit(&self) -> usize {
        self.capacity.probes() as usize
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

fn record(environment: &Environment, matrix: Mat4, images: Images) -> ProbeRecord {
    assert!(
        matrix.determinant() != 0.0,
        "a local environment scales its box to nothing",
    );
    let extent = matrix.extents();
    let inverse = Mat4::from_quat(matrix.rotation().inverse());
    ProbeRecord {
        center: vector(matrix.translation(), environment.blend),
        inverse0: column(inverse, 0),
        inverse1: column(inverse, 1),
        inverse2: column(inverse, 2),
        extent: vector(extent, environment.intensity),
        levels: (environment.levels - 1) as f32,
        texture: images.radiance,
        sampler: images.sampler,
        reach: images.reach,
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

#[derive(Clone, Copy, PartialEq)]
struct Placed {
    identity: ProbeIdentity,
    transform: Mat4,
    blend: f32,
    intensity: f32,
    levels: u32,
    irradiance: [Vec3; 9],
}

impl Placed {
    fn of(environment: &Environment, transform: Mat4) -> Self {
        Self {
            identity: environment.identity(),
            transform,
            blend: environment.blend,
            intensity: environment.intensity,
            levels: environment.levels,
            irradiance: environment.irradiance,
        }
    }
}

#[derive(Clone, Copy)]
struct Images {
    radiance: u32,
    reach: u32,
    sampler: u32,
}

const _: () = assert!(
    PROBE_BYTES == size_of::<ProbeRecord>() as u64,
    "the probe record keeps the layout its shader reads",
);
