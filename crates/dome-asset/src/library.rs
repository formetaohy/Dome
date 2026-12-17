mod codec;
mod dependencies;
mod placeholder;
mod plan;
mod prepare;
mod recovery;
mod residency;
mod stage;
mod stream;
mod work;

use crate::cache::CookStore;
use crate::cook::CookReport;
use crate::digest::Digest;
use crate::source::Sources;
use dependencies::DependencyGraph;
use dome_animation::{Clip, Interpolation, Property, Track};
use dome_audio::Source;
use dome_image::{DecodeLimit, Spaces};
use dome_math::{Mat4, Vec3};
use dome_physics::TriangleMesh;
use dome_render::{
    Compression, Environment, Material, Mesh, MipFilter, Renderer, Sampler, SamplerDesc, Texture,
    TextureFormat, TextureUsages,
};
use dome_scene::Changed;
use dome_scene::Folder;
use dome_scene::MaterialEntry;
use dome_scene::NodeId;
use dome_scene::ReferenceKind;
use dome_scene::Scene;
use dome_scene::SkinData;
use dome_schema::Assets;
pub use recovery::{RecoveryProgress, RecoveryState, RecoveryStats};
use residency::ResidentTextures;
use stage::Staging;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use stream::Selection;
use work::{
    Asset, AssetKey, Counters, EnvironmentSource, Event, ImageStage, ImageWork, Job, JobMode,
    Ledger, Outcome, PreparedTexture, Window, Worker,
};

const WAIT_SLICE: Duration = Duration::from_millis(50);
const STALL_SLICE: Duration = Duration::from_millis(1);

#[derive(Clone, Copy, PartialEq, Eq)]
enum BatchKind {
    Refresh,
    Stream,
}

struct PendingBatch {
    kind: BatchKind,
    staging: Staging,
}

pub struct Library {
    meshes: HashMap<String, MeshRecord>,
    materials: HashMap<String, MaterialRecord>,
    sounds: HashMap<String, Source>,
    environments: HashMap<String, EnvironmentRecord>,
    environment_sources: HashMap<String, EnvironmentSource>,
    skins: HashMap<String, SkinData>,
    animations: HashMap<String, Arc<Clip>>,
    ledger: Ledger,
    dependencies: DependencyGraph,
    scene: Option<Arc<Scene>>,
    cache: Option<Arc<CookStore>>,
    textures: HashMap<TextureKey, Texture>,
    previews: HashSet<TextureKey>,
    texture_sources: HashMap<TextureKey, PreparedTexture>,
    resident: ResidentTextures,
    demand: BTreeSet<TextureKey>,
    prefetch: BTreeSet<TextureKey>,
    footprints: HashMap<TextureKey, (u64, u64)>,
    descriptors: HashMap<String, SamplerDesc>,
    samplers: HashMap<SamplerDesc, Sampler>,
    sources: Sources,
    worker: Worker,
    batch: Option<PendingBatch>,
    generation: u64,
    fallback: Option<Fallback>,
    retired: Vec<Retired>,
    recovery: recovery::Recovery,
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
        mode: work::JobMode::Scan,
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
        mode: work::JobMode::Scan,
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
    cooked: Option<Arc<dome_render::CookedMesh>>,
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
    stream::footprint(
        texture.width(),
        texture.height(),
        texture.mip_count(),
        texture.format(),
    )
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
            dependencies: DependencyGraph::default(),
            scene: None,
            cache,
            textures: HashMap::new(),
            previews: HashSet::new(),
            texture_sources: HashMap::new(),
            environment_sources: HashMap::new(),
            resident: ResidentTextures::new(limit.resident_bytes()),
            demand: BTreeSet::new(),
            prefetch: BTreeSet::new(),
            footprints: HashMap::new(),
            descriptors: HashMap::new(),
            samplers: HashMap::new(),
            sources: Sources::new(),
            worker: Worker::new(),
            batch: None,
            generation: 0,
            fallback: None,
            retired: Vec::new(),
            recovery: recovery::Recovery::default(),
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

    pub fn has_scene(&self) -> bool {
        self.scene.is_some()
    }

    pub fn request(&mut self, scene: Arc<Scene>, dirty: &[PathBuf]) -> bool {
        self.start(scene, dirty, false)
    }

    fn start(&mut self, scene: Arc<Scene>, dirty: &[PathBuf], force_full: bool) -> bool {
        self.drain();
        if let Some(pending) = &self.batch {
            if pending.kind == BatchKind::Refresh {
                return false;
            }
            self.batch = None;
            self.worker.forget();
            self.drain();
        }
        self.sources.invalidate(dirty);
        let mode = if force_full {
            JobMode::Scan
        } else {
            self.scan_mode(&scene, dirty)
        };
        self.worker.start(Job {
            scene,
            ledger: self.ledger.clone(),
            textures: self.textures.keys().cloned().collect(),
            sources: self.sources.clone(),
            limit: self.limit,
            compression: self.compression,
            cache: self.cache.clone(),
            counters: Arc::new(Counters::default()),
            mode,
        });
        self.generation = self.worker.generation();
        self.batch = Some(PendingBatch {
            kind: BatchKind::Refresh,
            staging: Staging::new(self),
        });
        true
    }

    fn scan_mode(&self, scene: &Arc<Scene>, dirty: &[PathBuf]) -> JobMode {
        let Some(previous) = &self.scene else {
            return JobMode::Scan;
        };
        let mut scoped = Vec::new();
        for path in dirty {
            if self.dependencies.knows(path) {
                scoped.push(path.clone());
            } else if path
                .strip_prefix(scene.root())
                .is_ok_and(|relative| Folder::Asset.holds(relative))
            {
                return JobMode::Scan;
            }
        }
        let mut seeds = self.dependencies.file_assets(&scoped);
        if !Arc::ptr_eq(previous, scene) {
            let changed = previous.diff(scene.as_ref());
            for kind in [
                ReferenceKind::Image,
                ReferenceKind::Material,
                ReferenceKind::Mesh,
                ReferenceKind::Skin,
                ReferenceKind::Animation,
                ReferenceKind::Sound,
                ReferenceKind::Environment,
                ReferenceKind::Model,
                ReferenceKind::Graph,
            ] {
                for id in changed.ids(kind) {
                    if let Some(key) = AssetKey::from_kind(kind, id) {
                        seeds.insert(key);
                    }
                }
            }
        }
        JobMode::Incremental(self.dependencies.closure(seeds))
    }

    pub fn stream(
        &mut self,
        scene: Arc<Scene>,
        renderer: &mut Renderer,
        budget: u64,
    ) -> Option<Refresh> {
        if self.loading() {
            return None;
        }
        self.capture_demand(renderer);
        if self.batch.is_none() {
            let bound: HashMap<TextureKey, stream::Bound> = self
                .textures
                .iter()
                .map(|(key, texture)| {
                    (
                        key.clone(),
                        stream::Bound {
                            bytes: texture_footprint(texture).1,
                            complete: !self.previews.contains(key),
                        },
                    )
                })
                .collect();
            let failed: HashSet<TextureKey> = self
                .demand
                .iter()
                .chain(&self.prefetch)
                .filter(|key| {
                    self.ledger
                        .get(Asset::Image, &key.0)
                        .is_some_and(|held| held.outcome == Outcome::Failed)
                })
                .cloned()
                .collect();
            let Selection { preview, full } = stream::select(
                self.demand.clone(),
                self.prefetch.clone(),
                &bound,
                &failed,
                &self.footprints,
                self.resident.cap(),
            );
            let mut requests: BTreeMap<(String, ImageStage), Spaces> = BTreeMap::new();
            for (keys, stage) in [(&preview, ImageStage::Preview), (&full, ImageStage::Full)] {
                for (id, color) in keys {
                    requests
                        .entry((id.clone(), stage))
                        .and_modify(|held| *held = held.with(*color))
                        .or_insert(Spaces::of(*color));
                }
            }
            if !requests.is_empty() {
                let works: Vec<ImageWork> = requests
                    .into_iter()
                    .filter_map(|((id, stage), spaces)| {
                        let entry = self.ledger.get(Asset::Image, &id)?;
                        (entry.outcome == Outcome::Built).then_some(ImageWork {
                            id,
                            fingerprint: entry.fingerprint,
                            spaces,
                            stage,
                        })
                    })
                    .collect();
                if !works.is_empty() {
                    self.worker.start(Job {
                        scene,
                        ledger: self.ledger.clone(),
                        textures: self.textures.keys().cloned().collect(),
                        sources: self.sources.clone(),
                        limit: self.limit,
                        compression: self.compression,
                        cache: self.cache.clone(),
                        counters: Arc::new(Counters::default()),
                        mode: JobMode::Images(works),
                    });
                    self.generation = self.worker.generation();
                    self.batch = Some(PendingBatch {
                        kind: BatchKind::Stream,
                        staging: Staging::stream(self),
                    });
                }
            }
        }
        if self
            .batch
            .as_ref()
            .is_some_and(|pending| pending.kind == BatchKind::Stream)
        {
            self.advance(renderer, budget, BatchKind::Stream)
        } else {
            None
        }
    }

    fn capture_demand(&mut self, renderer: &Renderer) {
        let demand = renderer.material_demand();
        let required = self.demand_keys(demand.visible());
        let prefetch = self
            .demand_keys(demand.prefetch())
            .into_iter()
            .filter(|key| !required.contains(key))
            .collect();
        for key in &required {
            self.resident.touch(key);
        }
        self.demand = required;
        self.prefetch = prefetch;
    }

    fn demand_keys(&self, handles: &[Material]) -> BTreeSet<TextureKey> {
        let handles: HashSet<Material> = handles.iter().copied().collect();
        let mut keys = BTreeSet::new();
        for record in self.materials.values() {
            if !handles.contains(&record.handle) {
                continue;
            }
            for (image, color) in work::image_modes(&record.entry) {
                if let Some(image) = image {
                    keys.insert(work::texture_key(image, color));
                }
            }
        }
        keys
    }

    fn live_textures(&self) -> HashSet<TextureKey> {
        let mut live = HashSet::new();
        for record in self.materials.values() {
            for (image, color) in work::image_modes(&record.entry) {
                if let Some(image) = image {
                    live.insert(work::texture_key(image, color));
                }
            }
        }
        live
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
        if !self.loading() {
            return None;
        }
        self.advance(renderer, budget, BatchKind::Refresh)
    }

    fn advance(
        &mut self,
        renderer: &mut Renderer,
        budget: u64,
        kind: BatchKind,
    ) -> Option<Refresh> {
        self.drain();
        self.ensure_fallback(renderer);
        let mut pending = self.batch.take()?;
        if pending.kind != kind {
            self.batch = Some(pending);
            return None;
        }
        if renderer.progress_mesh_uploads(budget).is_err() {
            self.batch = Some(pending);
            return None;
        }
        if pending.staging.run(self, renderer, budget).is_err() {
            self.batch = Some(pending);
            return None;
        }
        if pending.staging.finished(renderer) {
            return Some(pending.staging.commit(self, renderer));
        }
        self.batch = Some(pending);
        None
    }

    fn drain(&mut self) {
        while let Some((generation, event)) = self.worker.outcome() {
            if generation == self.generation
                && let Some(pending) = self.batch.as_mut()
            {
                pending.staging.apply(event);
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
            self.start(scene, &paths, true),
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
            if let Some(refresh) = self.advance(renderer, budget, BatchKind::Refresh) {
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
                if generation == self.generation
                    && let Some(pending) = self.batch.as_mut()
                {
                    pending.staging.apply(event);
                }
            } else {
                thread::sleep(remaining.min(STALL_SLICE));
            }
        }
    }

    pub fn loading(&self) -> bool {
        self.batch
            .as_ref()
            .is_some_and(|pending| pending.kind == BatchKind::Refresh)
    }

    pub fn cancel(&mut self, renderer: &mut Renderer) {
        if let Some(pending) = self.batch.take() {
            pending.staging.abort(renderer);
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
            cooked: None,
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
