mod codec;
mod placeholder;
mod plan;
mod prepare;
mod residency;
mod stage;
mod work;

use crate::cache::CookStore;
use crate::cook::CookReport;
use crate::digest::Digest;
use crate::source::Sources;
use dome_animation::{Clip, Interpolation, Property, Track};
use dome_audio::Source;
use dome_image::DecodeLimit;
use dome_math::{Mat4, Vec3};
use dome_physics::TriangleMesh;
use dome_render::{
    Compression, Environment, Material, Mesh, MipFilter, Renderer, Sampler, SamplerDesc, Texture,
    TextureFormat, TextureUsages,
};
use dome_scene::Changed;
use dome_scene::MaterialEntry;
use dome_scene::NodeId;
use dome_scene::Scene;
use dome_scene::SkinData;
use dome_schema::Assets;
use residency::ResidentTextures;
use stage::Staging;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use work::Counters;
use work::Event;
use work::Job;
use work::Ledger;
use work::Window;
use work::Worker;

const WAIT_SLICE: Duration = Duration::from_millis(50);
const STALL_SLICE: Duration = Duration::from_millis(1);

pub struct Library {
    meshes: HashMap<String, MeshRecord>,
    materials: HashMap<String, MaterialRecord>,
    sounds: HashMap<String, Source>,
    environments: HashMap<String, EnvironmentRecord>,
    skins: HashMap<String, SkinData>,
    animations: HashMap<String, Arc<Clip>>,
    ledger: Ledger,
    cache: Option<Arc<CookStore>>,
    textures: HashMap<TextureKey, Texture>,
    resident: ResidentTextures,
    descriptors: HashMap<String, SamplerDesc>,
    samplers: HashMap<SamplerDesc, Sampler>,
    sources: Sources,
    worker: Worker,
    batch: Option<Staging>,
    generation: u64,
    fallback: Option<Fallback>,
    retired: Vec<Retired>,
    limit: DecodeLimit,
    compression: Compression,
}

struct MaterialRecord {
    handle: Material,
    entry: MaterialEntry,
    fingerprint: Digest,
}

enum Retired {
    Mesh(Mesh),
    Material(Material),
}

pub struct AssetError {
    pub kind: &'static str,
    pub id: String,
    pub message: String,
}

impl fmt::Display for AssetError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}: {}", self.kind, self.id, self.message)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Residency {
    pub texels: u64,
    pub bytes: u64,
    pub cap: u64,
}

pub struct Refresh {
    pub changed: Changed,
    pub errors: Vec<AssetError>,
}

pub enum WaitOutcome {
    Ready(Refresh),
    Timeout,
    Cancelled,
}

impl Refresh {
    pub fn message(&self) -> String {
        self.errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ")
    }
}

type TextureKey = work::TextureKey;

const MAX_VALIDATE_SIDE: u32 = 8192;

pub fn validate_assets(scene: Arc<Scene>) -> Result<(), String> {
    let generation = 1;
    let latest = AtomicU64::new(generation);
    let window = Arc::new(Window::new(u64::MAX));
    let (sender, receiver) = mpsc::channel();
    let job = Job {
        scene,
        ledger: Ledger::default(),
        textures: HashSet::new(),
        sources: Sources::new(),
        limit: DecodeLimit::of(MAX_VALIDATE_SIDE),
        compression: Compression {
            bc: true,
            astc: true,
        },
        cache: None,
        counters: Arc::new(Counters::default()),
    };
    plan::stream(generation, job, &latest, &window, &sender);
    drop(sender);
    let mut failures = Vec::new();
    while let Ok((_, event)) = receiver.recv() {
        if let Event::Fault { error, .. } = event {
            failures.push(error.to_string());
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

pub(crate) fn cook(scene: Arc<Scene>, store: Arc<CookStore>) -> Result<CookReport, String> {
    let generation = 1;
    let latest = AtomicU64::new(generation);
    let window = Arc::new(Window::new(u64::MAX));
    let (sender, receiver) = mpsc::channel::<(u64, Event)>();
    let counters = Arc::new(Counters::default());
    let job = Job {
        scene,
        ledger: Ledger::default(),
        textures: HashSet::new(),
        sources: Sources::new(),
        limit: DecodeLimit::of(u32::MAX),
        compression: Compression {
            bc: true,
            astc: true,
        },
        cache: Some(store),
        counters: Arc::clone(&counters),
    };
    plan::stream(generation, job, &latest, &window, &sender);
    drop(sender);
    let mut errors = Vec::new();
    while let Ok((_, event)) = receiver.recv() {
        match event {
            Event::Manifest(manifest) => {
                errors.extend(manifest.faults.into_iter().map(|fault| fault.to_string()));
            }
            Event::Fault { error, .. } => errors.push(error.to_string()),
            Event::Ready(_) | Event::Done { .. } => {}
        }
    }
    if errors.is_empty() {
        let (cached, built) = counters.snapshot();
        Ok(CookReport {
            assets: (cached + built) as usize,
            cached: cached as usize,
            built: built as usize,
        })
    } else {
        Err(errors.join("\n"))
    }
}

struct MeshRecord {
    mesh: Option<Mesh>,
    positions: Arc<[[f32; 3]]>,
    indices: Arc<[u32]>,
    shape: OnceLock<Arc<TriangleMesh>>,
}

struct EnvironmentRecord {
    capture: bool,
    environment: Environment,
}

struct Fallback {
    mesh: MeshRecord,
    material: Material,
    sound: Source,
    environment: Environment,
    srgb: Texture,
    linear: Texture,
}

fn texture_footprint(texture: &Texture) -> (u64, u64) {
    let mut texels = 0u64;
    let mut bytes = 0u64;
    for level in 0..texture.mip_count() {
        let width = u64::from((texture.width() >> level).max(1));
        let height = u64::from((texture.height() >> level).max(1));
        texels += width * height;
        bytes += texture.level_byte_size(level);
    }
    (texels, bytes)
}

impl Library {
    pub fn new(texel_side: u32) -> Self {
        Self::with_compression(
            texel_side,
            Compression {
                bc: true,
                astc: true,
            },
        )
    }

    pub fn with_compression(texel_side: u32, compression: Compression) -> Self {
        Self::assemble(texel_side, compression, None)
    }

    pub fn with_cache(root: &std::path::Path, texel_side: u32, compression: Compression) -> Self {
        Self::assemble(
            texel_side,
            compression,
            Some(Arc::new(CookStore::project(root))),
        )
    }

    fn assemble(texel_side: u32, compression: Compression, cache: Option<Arc<CookStore>>) -> Self {
        let limit = DecodeLimit::of(texel_side);
        Self {
            meshes: HashMap::new(),
            materials: HashMap::new(),
            sounds: HashMap::new(),
            environments: HashMap::new(),
            skins: HashMap::new(),
            animations: HashMap::new(),
            ledger: Ledger::default(),
            cache,
            textures: HashMap::new(),
            resident: ResidentTextures::new(limit.resident_texels() as u64),
            descriptors: HashMap::new(),
            samplers: HashMap::new(),
            sources: Sources::new(),
            worker: Worker::new(),
            batch: None,
            generation: 0,
            fallback: None,
            retired: Vec::new(),
            limit,
            compression,
        }
    }

    pub fn retire(&mut self, renderer: &mut Renderer) {
        for held in self.retired.drain(..) {
            match held {
                Retired::Mesh(mesh) => renderer.retire_mesh(mesh),
                Retired::Material(material) => renderer.retire_material(material),
            }
        }
    }

    pub fn request(&mut self, scene: Arc<Scene>, dirty: &[PathBuf]) -> bool {
        self.drain();
        if self.batch.is_some() {
            return false;
        }
        self.sources.invalidate(dirty);
        self.worker.start(Job {
            scene,
            ledger: self.ledger.clone(),
            textures: self.textures.keys().cloned().collect(),
            sources: self.sources.clone(),
            limit: self.limit,
            compression: self.compression,
            cache: self.cache.clone(),
            counters: Arc::new(Counters::default()),
        });
        self.generation = self.worker.generation();
        self.batch = Some(Staging::new(self));
        true
    }

    pub fn residency(&self) -> Residency {
        let mut residency = Residency {
            cap: self.resident.cap(),
            ..Residency::default()
        };
        for texture in self.textures.values() {
            let (texels, bytes) = texture_footprint(texture);
            residency.texels += texels;
            residency.bytes += bytes;
        }
        residency
    }

    pub fn poll(&mut self, renderer: &mut Renderer, budget: u64) -> Option<Refresh> {
        self.advance(renderer, budget)
    }

    fn advance(&mut self, renderer: &mut Renderer, budget: u64) -> Option<Refresh> {
        self.drain();
        self.ensure_fallback(renderer);
        let mut staging = self.batch.take()?;
        renderer.progress_mesh_uploads(budget);
        staging.run(self, renderer, budget);
        if staging.finished(renderer) {
            return Some(staging.commit(self, renderer));
        }
        self.batch = Some(staging);
        None
    }

    fn drain(&mut self) {
        while let Some((generation, event)) = self.worker.outcome() {
            if self.batch.is_some()
                && generation == self.generation
                && let Some(batch) = self.batch.as_mut()
            {
                batch.apply(event);
            }
        }
    }

    pub fn refresh(
        &mut self,
        scene: Arc<Scene>,
        renderer: &mut Renderer,
        budget: u64,
        deadline: Instant,
        cancelled: impl Fn() -> bool,
    ) -> WaitOutcome {
        let paths: Vec<PathBuf> = self.sources.paths();
        assert!(
            self.request(scene, &paths),
            "a library refreshes one scene at a time",
        );
        self.wait(renderer, budget, deadline, cancelled)
    }

    pub fn wait(
        &mut self,
        renderer: &mut Renderer,
        budget: u64,
        deadline: Instant,
        mut cancelled: impl FnMut() -> bool,
    ) -> WaitOutcome {
        assert!(self.loading(), "a library waits for the scene it loads");
        loop {
            if let Some(refresh) = self.advance(renderer, budget) {
                return WaitOutcome::Ready(refresh);
            }
            if cancelled() {
                self.cancel(renderer);
                return WaitOutcome::Cancelled;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.cancel(renderer);
                return WaitOutcome::Timeout;
            }
            if let Some((generation, event)) = self.worker.wait(remaining.min(WAIT_SLICE)) {
                if self.batch.is_some()
                    && generation == self.generation
                    && let Some(batch) = self.batch.as_mut()
                {
                    batch.apply(event);
                }
            } else {
                thread::sleep(remaining.min(STALL_SLICE));
            }
        }
    }

    pub fn loading(&self) -> bool {
        self.batch.is_some()
    }

    pub fn cancel(&mut self, renderer: &mut Renderer) {
        if let Some(staging) = self.batch.take() {
            staging.abort(renderer);
        }
        self.worker.forget();
        self.drain();
    }

    fn ensure_fallback(&mut self, renderer: &mut Renderer) {
        if self.fallback.is_some() {
            return;
        }
        let sampler = self.sampler(renderer, environment_sampler_desc());
        let radiance = empty_texture(renderer, "missing.environment");
        let panorama = empty_texture(renderer, "missing.environment.panorama");
        let srgb = placeholder_texture(renderer, "missing.material.srgb", true);
        let linear = placeholder_texture(renderer, "missing.material.linear", false);
        let data = placeholder::mesh();
        let positions = Arc::from(
            data.vertices()
                .iter()
                .map(|vertex| vertex.position)
                .collect::<Vec<_>>(),
        );
        let indices = Arc::from(data.shape_indices());
        let mesh = renderer
            .upload_mesh(&data)
            .expect("a fallback cube fits any device geometry budget");
        let mesh = MeshRecord {
            mesh: Some(mesh),
            positions,
            indices,
            shape: OnceLock::new(),
        };
        let material = renderer.material(placeholder::material_desc());
        self.fallback = Some(Fallback {
            mesh,
            material,
            sound: placeholder::sound(),
            environment: Environment::new(radiance, panorama, sampler, 1, [Vec3::ZERO; 9]),
            srgb,
            linear,
        });
    }

    fn fallback(&self) -> &Fallback {
        self.fallback
            .as_ref()
            .expect("a committed library holds its fallback assets")
    }

    fn fallback_mesh(&self) -> Mesh {
        self.fallback()
            .mesh
            .mesh
            .expect("a committed library holds its fallback mesh")
    }

    fn sampler(&mut self, renderer: &Renderer, desc: SamplerDesc) -> Sampler {
        if let Some(sampler) = self.samplers.get(&desc) {
            return sampler.clone();
        }
        let sampler = renderer.sampler(desc);
        self.samplers.insert(desc, sampler.clone());
        sampler
    }
}

fn environment_sampler_desc() -> SamplerDesc {
    SamplerDesc {
        min_filter: dome_render::FilterMode::Linear,
        mag_filter: dome_render::FilterMode::Linear,
        mip_filter: MipFilter::Linear,
        address_mode_u: dome_render::AddressMode::Repeat,
        address_mode_v: dome_render::AddressMode::ClampToEdge,
        compare: None,
    }
}

fn empty_texture(renderer: &Renderer, label: &str) -> Texture {
    const EMPTY_TEXEL: &[u8] = &[0, 0, 0, 0, 0, 0, 0x00, 0x3C];
    let texture = renderer.texture(
        label,
        1,
        1,
        1,
        TextureFormat::Rgba16Float,
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
    );
    renderer.write_texture(&texture, &[EMPTY_TEXEL]);
    texture
}

fn placeholder_texture(renderer: &Renderer, label: &str, srgb: bool) -> Texture {
    const WHITE: &[u8] = &[255, 255, 255, 255];
    let format = if srgb {
        TextureFormat::Rgba8UnormSrgb
    } else {
        TextureFormat::Rgba8Unorm
    };
    let texture = renderer.texture(
        label,
        1,
        1,
        1,
        format,
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
    );
    renderer.write_texture(&texture, &[WHITE]);
    texture
}

impl Assets for Library {
    fn mesh(&self, id: &str) -> Mesh {
        self.meshes
            .get(id)
            .and_then(|held| held.mesh)
            .unwrap_or_else(|| self.fallback_mesh())
    }

    fn material(&self, id: &str) -> Material {
        self.materials
            .get(id)
            .map(|held| held.handle)
            .unwrap_or(self.fallback().material)
    }

    fn skin(&self, id: &str, node: &str) -> SkinData {
        if let Some(held) = self.skins.get(id) {
            return held.clone();
        }
        SkinData::new([(NodeId::new(node), Mat4::IDENTITY)])
    }

    fn mesh_shape(&self, id: &str) -> Arc<TriangleMesh> {
        let fallback = &self.fallback().mesh;
        let held = self
            .meshes
            .get(id)
            .filter(|held| held.mesh.is_some())
            .unwrap_or(fallback);
        Arc::clone(
            held.shape.get_or_init(|| {
                Arc::new(TriangleMesh::from_indexed(&held.positions, &held.indices))
            }),
        )
    }

    fn animation(&self, id: &str, targets: &[NodeId]) -> Arc<Clip> {
        if let Some(held) = self.animations.get(id) {
            return Arc::clone(held);
        }
        let tracks = targets
            .iter()
            .map(|target| {
                Track::new(
                    target.as_str(),
                    Property::Translation,
                    Interpolation::Linear,
                    vec![0.0],
                    vec![0.0, 0.0, 0.0],
                )
                .expect("a missing animation holds a valid placeholder track")
            })
            .collect();
        Arc::new(Clip::new(tracks))
    }

    fn environment(&self, id: &str) -> Environment {
        self.environments.get(id).map_or_else(
            || self.fallback().environment.clone(),
            |held| held.environment.clone(),
        )
    }

    fn capture(&self, id: &str) -> Option<dome_render::CaptureProbe> {
        self.environments
            .get(id)
            .filter(|held| held.capture)
            .map(|_| dome_render::CaptureProbe::default())
    }

    fn sound(&self, id: &str) -> Source {
        self.sounds
            .get(id)
            .cloned()
            .unwrap_or_else(|| self.fallback().sound.clone())
    }
}

impl Library {
    pub fn build(scene: &Scene, renderer: &mut Renderer) -> Result<Self, String> {
        let mut library = Library::with_cache(
            scene.root(),
            renderer.max_texture_side(),
            renderer.texture_compression(),
        );
        let timeout = Duration::from_secs(30);
        let outcome = library.refresh(
            Arc::new(scene.clone()),
            renderer,
            u64::MAX,
            Instant::now() + timeout,
            || false,
        );
        let refresh = match outcome {
            WaitOutcome::Ready(refresh) => refresh,
            WaitOutcome::Timeout => {
                return Err(format!("the library loads its scene within {timeout:?}"));
            }
            WaitOutcome::Cancelled => {
                return Err(String::from(
                    "the library stops loading its scene while its device fails",
                ));
            }
        };
        if !refresh.errors.is_empty() {
            return Err(format!(
                "the scene builds its assets: {}",
                refresh.message()
            ));
        }
        Ok(library)
    }
}
