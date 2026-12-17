pub(super) use super::dependencies::DependencyChanges;
use crate::cache::CookStore;
use crate::digest::Digest;
use crate::source::Sources;
use dome_animation::Clip;
use dome_audio::Source;
use dome_gltf::Model;
use dome_image::ColorSpace;
use dome_image::DecodeLimit;
use dome_image::Spaces;
use dome_render::SamplerDesc;
use dome_render::TextureFormat;
use dome_render::environment::{Atmosphere, Panorama};
use dome_scene::AnimationEntry;
use dome_scene::EnvironmentEntry;
use dome_scene::MaterialEntry;
use dome_scene::MeshEntry;
use dome_scene::ReferenceKind;
use dome_scene::Scene;
use dome_scene::SkinData;
use dome_scene::SkinEntry;
use dome_scene::SoundEntry;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

pub(super) const RESIDENT_BYTES: u64 = 64 << 20;

pub(super) struct Job {
    pub(super) scene: Arc<Scene>,
    pub(super) ledger: Ledger,
    pub(super) textures: HashSet<TextureKey>,
    pub(super) sources: Sources,
    pub(super) limit: DecodeLimit,
    pub(super) compression: dome_render::Compression,
    pub(super) cache: Option<Arc<CookStore>>,
    pub(super) counters: Arc<Counters>,
    pub(super) mode: JobMode,
}

#[derive(Clone)]
pub(super) enum JobMode {
    Scan,
    Incremental(BTreeSet<AssetKey>),
    Images(Vec<ImageWork>),
}

#[derive(Default)]
pub(super) struct Counters {
    pub(super) hits: AtomicU64,
    pub(super) misses: AtomicU64,
}

impl Counters {
    pub(super) fn hit(&self) {
        self.hits.fetch_add(1, Ordering::SeqCst);
    }

    pub(super) fn miss(&self) {
        self.misses.fetch_add(1, Ordering::SeqCst);
    }

    pub(super) fn snapshot(&self) -> (u64, u64) {
        (
            self.hits.load(Ordering::SeqCst),
            self.misses.load(Ordering::SeqCst),
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Outcome {
    #[default]
    Built,
    Failed,
    Pending,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Entry {
    pub(super) fingerprint: Digest,
    pub(super) outcome: Outcome,
}

impl Entry {
    pub(super) fn built(fingerprint: Digest) -> Self {
        Self {
            fingerprint,
            outcome: Outcome::Built,
        }
    }

    pub(super) fn failed(fingerprint: Digest) -> Self {
        Self {
            fingerprint,
            outcome: Outcome::Failed,
        }
    }

    pub(super) fn pending(fingerprint: Digest) -> Self {
        Self {
            fingerprint,
            outcome: Outcome::Pending,
        }
    }

    pub(super) fn settled(self) -> bool {
        self.outcome != Outcome::Pending
    }
}

#[derive(Clone, Copy)]
pub(super) enum Asset {
    Image,
    Material,
    Mesh,
    Skin,
    Animation,
    Sound,
    Environment,
    Model,
    Graph,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum AssetKey {
    Image(String),
    Material(String),
    Mesh(String),
    Skin(String),
    Animation(String),
    Sound(String),
    Environment(String),
    Model(String),
    Graph(String),
}

impl AssetKey {
    pub(super) fn from_kind(kind: ReferenceKind, id: &str) -> Option<Self> {
        Some(match kind {
            ReferenceKind::Image => Self::Image(String::from(id)),
            ReferenceKind::Material => Self::Material(String::from(id)),
            ReferenceKind::Mesh => Self::Mesh(String::from(id)),
            ReferenceKind::Skin => Self::Skin(String::from(id)),
            ReferenceKind::Animation => Self::Animation(String::from(id)),
            ReferenceKind::Sound => Self::Sound(String::from(id)),
            ReferenceKind::Environment => Self::Environment(String::from(id)),
            ReferenceKind::Model => Self::Model(String::from(id)),
            ReferenceKind::Graph => Self::Graph(String::from(id)),
            _ => return None,
        })
    }
}

#[derive(Clone, Default)]
pub(super) struct Ledger {
    images: HashMap<String, Entry>,
    materials: HashMap<String, Entry>,
    meshes: HashMap<String, Entry>,
    skins: HashMap<String, Entry>,
    animations: HashMap<String, Entry>,
    sounds: HashMap<String, Entry>,
    environments: HashMap<String, Entry>,
    models: HashMap<String, Entry>,
    graphs: HashMap<String, Entry>,
}

impl Ledger {
    pub(super) fn get(&self, asset: Asset, id: &str) -> Option<Entry> {
        self.map(asset).get(id).copied()
    }

    pub(super) fn insert(&mut self, asset: Asset, id: String, entry: Entry) {
        self.map_mut(asset).insert(id, entry);
    }

    pub(super) fn remove(&mut self, asset: Asset, id: &str) {
        self.map_mut(asset).remove(id);
    }

    pub(super) fn ids(&self, asset: Asset) -> impl Iterator<Item = &String> {
        self.map(asset).keys()
    }

    pub(super) fn settled(&self) -> bool {
        [
            Asset::Image,
            Asset::Material,
            Asset::Mesh,
            Asset::Skin,
            Asset::Animation,
            Asset::Sound,
            Asset::Environment,
            Asset::Model,
            Asset::Graph,
        ]
        .into_iter()
        .all(|asset| self.map(asset).values().all(|entry| entry.settled()))
    }

    fn map(&self, asset: Asset) -> &HashMap<String, Entry> {
        match asset {
            Asset::Image => &self.images,
            Asset::Material => &self.materials,
            Asset::Mesh => &self.meshes,
            Asset::Skin => &self.skins,
            Asset::Animation => &self.animations,
            Asset::Sound => &self.sounds,
            Asset::Environment => &self.environments,
            Asset::Model => &self.models,
            Asset::Graph => &self.graphs,
        }
    }

    fn map_mut(&mut self, asset: Asset) -> &mut HashMap<String, Entry> {
        match asset {
            Asset::Image => &mut self.images,
            Asset::Material => &mut self.materials,
            Asset::Mesh => &mut self.meshes,
            Asset::Skin => &mut self.skins,
            Asset::Animation => &mut self.animations,
            Asset::Sound => &mut self.sounds,
            Asset::Environment => &mut self.environments,
            Asset::Model => &mut self.models,
            Asset::Graph => &mut self.graphs,
        }
    }
}

pub(super) type TextureKey = (String, ColorSpace);

pub(super) struct Manifest {
    pub(super) scene: Arc<Scene>,
    pub(super) dependencies: DependencyChanges,
    pub(super) materials: Vec<PreparedMaterial>,
    pub(super) ledger: Ledger,
    pub(super) samplers: HashMap<String, SamplerDesc>,
    pub(super) live: HashSet<TextureKey>,
    pub(super) changed_images: HashSet<String>,
    pub(super) changed_models: HashSet<String>,
    pub(super) changed_graphs: HashSet<String>,
    pub(super) removed: Removed,
    pub(super) faults: Vec<super::AssetError>,
}

#[derive(Default)]
pub(super) struct Removed {
    pub(super) images: Vec<String>,
    pub(super) materials: Vec<String>,
    pub(super) meshes: Vec<String>,
    pub(super) skins: Vec<String>,
    pub(super) animations: Vec<String>,
    pub(super) sounds: Vec<String>,
    pub(super) environments: Vec<String>,
    pub(super) models: Vec<String>,
    pub(super) graphs: Vec<String>,
}

#[derive(Clone)]
pub(super) struct PreparedMaterial {
    pub(super) entry: MaterialEntry,
    pub(super) fingerprint: Digest,
    pub(super) rebind: bool,
}

#[derive(Clone)]
pub(super) struct PreparedTexture {
    pub(super) key: TextureKey,
    pub(super) fingerprint: Digest,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) source_format: dome_image::PixelFormat,
    pub(super) format: TextureFormat,
    pub(super) data: Arc<[Vec<u8>]>,
    pub(super) mip_levels: u32,
    pub(super) generate_mips: bool,
}

impl PreparedTexture {
    pub(super) fn uploaded_levels(&self) -> u32 {
        if self.generate_mips {
            1
        } else {
            self.mip_levels.min(self.data.len() as u32)
        }
    }

    pub(super) fn level(&self, level: u32) -> &[u8] {
        &self.data[level as usize]
    }

    pub(super) fn priority_order(&self) -> Vec<u32> {
        let count = self.uploaded_levels();
        if self.generate_mips {
            (0..count).collect()
        } else {
            (0..count).rev().collect()
        }
    }
}

pub(super) struct PreparedPreview {
    pub(super) key: TextureKey,
    pub(super) fingerprint: Digest,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) format: TextureFormat,
    pub(super) data: Arc<[Vec<u8>]>,
    pub(super) mip_levels: u32,
    pub(super) generate_mips: bool,
    pub(super) full_width: u32,
    pub(super) full_height: u32,
    pub(super) full_format: TextureFormat,
    pub(super) full_mip_levels: u32,
}

impl PreparedPreview {
    pub(super) fn uploaded_levels(&self) -> u32 {
        if self.generate_mips {
            1
        } else {
            self.mip_levels.min(self.data.len() as u32)
        }
    }

    pub(super) fn level(&self, level: u32) -> &[u8] {
        &self.data[level as usize]
    }

    pub(super) fn priority_order(&self) -> Vec<u32> {
        let count = self.uploaded_levels();
        if self.generate_mips {
            (0..count).collect()
        } else {
            (0..count).rev().collect()
        }
    }
}

pub(super) struct PreparedMesh {
    pub(super) entry: MeshEntry,
    pub(super) fingerprint: Digest,
    pub(super) data: Arc<dome_render::CookedMesh>,
}

pub(super) struct PreparedSkin {
    pub(super) entry: SkinEntry,
    pub(super) fingerprint: Digest,
    pub(super) data: SkinData,
}

pub(super) struct PreparedAnimation {
    pub(super) entry: AnimationEntry,
    pub(super) fingerprint: Digest,
    pub(super) clip: Arc<Clip>,
}

pub(super) struct PreparedSound {
    pub(super) entry: SoundEntry,
    pub(super) fingerprint: Digest,
    pub(super) source: Source,
}

pub(super) struct PreparedEnvironment {
    pub(super) entry: EnvironmentEntry,
    pub(super) fingerprint: Digest,
    pub(super) data: Arc<EnvironmentData>,
}

pub(super) enum EnvironmentData {
    Empty,
    Panorama(Panorama),
    Atmosphere(Atmosphere),
}

pub(super) struct EnvironmentSource {
    pub(super) capture: bool,
    pub(super) data: Arc<EnvironmentData>,
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Texture,
    Preview,
    Mesh,
    Skin,
    Animation,
    Sound,
    Environment,
}

pub(super) enum Item {
    Texture(PreparedTexture),
    Preview(PreparedPreview),
    Mesh(PreparedMesh),
    Skin(PreparedSkin),
    Animation(PreparedAnimation),
    Sound(PreparedSound),
    Environment(PreparedEnvironment),
}

impl Item {
    pub(super) fn kind(&self) -> Kind {
        match self {
            Item::Texture(_) => Kind::Texture,
            Item::Preview(_) => Kind::Preview,
            Item::Mesh(_) => Kind::Mesh,
            Item::Skin(_) => Kind::Skin,
            Item::Animation(_) => Kind::Animation,
            Item::Sound(_) => Kind::Sound,
            Item::Environment(_) => Kind::Environment,
        }
    }
}

pub(super) struct Charged {
    pub(super) item: Item,
    guard: Guard,
}

impl Charged {
    pub(super) fn take(self) -> Item {
        let held = self;
        let item = held.item;
        drop(held.guard);
        item
    }
}

struct Guard {
    bytes: u64,
    window: Arc<Window>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.window.release(self.bytes);
    }
}

pub(super) enum Event {
    Manifest(Box<Manifest>),
    Fault {
        error: super::AssetError,
        asset: Asset,
        fingerprint: Digest,
    },
    Ready(Charged),
    Done {
        sources: Sources,
        files: BTreeSet<PathBuf>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ImageStage {
    Preview,
    Full,
}

#[derive(Clone)]
pub(super) struct ImageWork {
    pub(super) id: String,
    pub(super) fingerprint: Digest,
    pub(super) spaces: Spaces,
    pub(super) stage: ImageStage,
}

pub(super) enum Work {
    Image(ImageWork),
    Mesh {
        entry: MeshEntry,
        fingerprint: Digest,
    },
    Skin {
        entry: SkinEntry,
        fingerprint: Digest,
    },
    Animation {
        entry: AnimationEntry,
        fingerprint: Digest,
    },
    Sound {
        entry: SoundEntry,
        fingerprint: Digest,
    },
    Environment {
        entry: EnvironmentEntry,
        fingerprint: Digest,
    },
}

pub(super) struct Loaded {
    pub(super) model: Model,
    pub(super) bytes: Arc<[u8]>,
}

pub(super) fn texture_bytes(item: &PreparedTexture) -> u64 {
    item.data.iter().map(|level| level.len() as u64).sum()
}

pub(super) fn measure(item: &Item) -> u64 {
    match item {
        Item::Texture(texture) => texture_bytes(texture),
        Item::Preview(preview) => preview.data.iter().map(|level| level.len() as u64).sum(),
        Item::Mesh(mesh) => mesh.data.byte_size(),
        Item::Skin(skin) => skin
            .data
            .joints()
            .iter()
            .map(|joint| {
                (joint.node().as_str().len() + std::mem::size_of::<dome_math::Mat4>()) as u64
            })
            .sum(),
        Item::Animation(animation) => animation.clip.bytes(),
        Item::Sound(sound) => sound
            .source
            .frame_count()
            .saturating_mul(sound.source.channels().count() as u64 * 4),
        Item::Environment(environment) => environment_bytes(&environment.data),
    }
}

pub(super) fn environment_bytes(item: &EnvironmentData) -> u64 {
    match item {
        EnvironmentData::Empty => 0,
        EnvironmentData::Panorama(panorama) => {
            u64::from(panorama.width()) * u64::from(panorama.height()) * 8
        }
        EnvironmentData::Atmosphere(_) => 0,
    }
}

pub(super) fn texture_key(id: &str, color: ColorSpace) -> TextureKey {
    (String::from(id), color)
}

pub(super) fn texture_format(format: dome_image::PixelFormat) -> TextureFormat {
    use dome_image::AstcBlock as SourceBlock;
    use dome_image::PixelFormat as Source;
    use dome_render::{AstcBlock, AstcChannel};
    match format {
        Source::Rgba8 { srgb: false } => TextureFormat::Rgba8Unorm,
        Source::Rgba8 { srgb: true } => TextureFormat::Rgba8UnormSrgb,
        Source::Bc1 { srgb: false } => TextureFormat::Bc1RgbaUnorm,
        Source::Bc1 { srgb: true } => TextureFormat::Bc1RgbaUnormSrgb,
        Source::Bc2 { srgb: false } => TextureFormat::Bc2RgbaUnorm,
        Source::Bc2 { srgb: true } => TextureFormat::Bc2RgbaUnormSrgb,
        Source::Bc3 { srgb: false } => TextureFormat::Bc3RgbaUnorm,
        Source::Bc3 { srgb: true } => TextureFormat::Bc3RgbaUnormSrgb,
        Source::Bc4 { signed: false } => TextureFormat::Bc4RUnorm,
        Source::Bc4 { signed: true } => TextureFormat::Bc4RSnorm,
        Source::Bc5 { signed: false } => TextureFormat::Bc5RgUnorm,
        Source::Bc5 { signed: true } => TextureFormat::Bc5RgSnorm,
        Source::Bc6h { signed: false } => TextureFormat::Bc6hRgbUfloat,
        Source::Bc6h { signed: true } => TextureFormat::Bc6hRgbFloat,
        Source::Bc7 { srgb: false } => TextureFormat::Bc7RgbaUnorm,
        Source::Bc7 { srgb: true } => TextureFormat::Bc7RgbaUnormSrgb,
        Source::Astc { block, srgb } => TextureFormat::Astc {
            block: match block {
                SourceBlock::B4x4 => AstcBlock::B4x4,
                SourceBlock::B5x4 => AstcBlock::B5x4,
                SourceBlock::B5x5 => AstcBlock::B5x5,
                SourceBlock::B6x5 => AstcBlock::B6x5,
                SourceBlock::B6x6 => AstcBlock::B6x6,
                SourceBlock::B8x5 => AstcBlock::B8x5,
                SourceBlock::B8x6 => AstcBlock::B8x6,
                SourceBlock::B8x8 => AstcBlock::B8x8,
                SourceBlock::B10x5 => AstcBlock::B10x5,
                SourceBlock::B10x6 => AstcBlock::B10x6,
                SourceBlock::B10x8 => AstcBlock::B10x8,
                SourceBlock::B10x10 => AstcBlock::B10x10,
                SourceBlock::B12x10 => AstcBlock::B12x10,
                SourceBlock::B12x12 => AstcBlock::B12x12,
            },
            channel: if srgb {
                AstcChannel::UnormSrgb
            } else {
                AstcChannel::Unorm
            },
        },
    }
}

const _: () = assert!(
    std::mem::size_of::<[Option<dome_gltf::TextureSlot>; dome_scene::TEXTURE_SLOTS]>()
        == std::mem::size_of::<[Option<dome_gltf::TextureSlot>; 17]>()
);

pub(super) fn image_modes(
    entry: &MaterialEntry,
) -> [(Option<&str>, ColorSpace); dome_scene::TEXTURE_SLOTS] {
    let textures = entry.asset.textures();
    std::array::from_fn(|at| {
        let slot = dome_material::TextureSlot::ALL[at];
        (
            textures[at].as_ref().map(|held| held.image.as_str()),
            slot.color_space(),
        )
    })
}

struct Gate {
    usage: Mutex<u64>,
    free: Condvar,
    closed: Mutex<bool>,
}

pub(super) struct Window {
    limit: u64,
    gate: Gate,
}

impl Window {
    pub(super) fn new(limit: u64) -> Self {
        Self {
            limit,
            gate: Gate {
                usage: Mutex::new(0),
                free: Condvar::new(),
                closed: Mutex::new(false),
            },
        }
    }

    pub(super) fn acquire(&self, bytes: u64, generation: u64, latest: &AtomicU64) -> bool {
        if bytes == 0 {
            return true;
        }
        let mut usage = self
            .gate
            .usage
            .lock()
            .expect("the resident window of the asset worker is not poisoned");
        loop {
            if generation != latest.load(Ordering::SeqCst) {
                return false;
            }
            if *self
                .gate
                .closed
                .lock()
                .expect("the resident window of the asset worker is not poisoned")
            {
                return false;
            }
            if *usage == 0 || usage.saturating_add(bytes) <= self.limit {
                *usage = usage.saturating_add(bytes);
                return true;
            }
            let (held, _) = self
                .gate
                .free
                .wait_timeout(usage, Duration::from_millis(2))
                .expect("the resident window of the asset worker is not poisoned");
            usage = held;
        }
    }

    pub(super) fn charge(
        self: &Arc<Self>,
        bytes: u64,
        item: Item,
        generation: u64,
        latest: &AtomicU64,
    ) -> Option<Charged> {
        if !self.acquire(bytes, generation, latest) {
            return None;
        }
        Some(Charged {
            item,
            guard: Guard {
                bytes,
                window: Arc::clone(self),
            },
        })
    }

    pub(super) fn release(&self, bytes: u64) {
        if bytes == 0 {
            return;
        }
        let mut usage = self
            .gate
            .usage
            .lock()
            .expect("the resident window of the asset worker is not poisoned");
        *usage = usage.saturating_sub(bytes);
        drop(usage);
        self.gate.free.notify_all();
    }

    fn wake(&self) {
        self.gate.free.notify_all();
    }

    fn close(&self) {
        *self
            .gate
            .closed
            .lock()
            .expect("the resident window of the asset worker is not poisoned") = true;
        self.gate.free.notify_all();
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let usage = *self
            .gate
            .usage
            .lock()
            .expect("the resident window of the asset worker is not poisoned");
        debug_assert_eq!(usage, 0, "the resident window drains before it closes");
    }
}

pub(super) struct Worker {
    jobs: Sender<(u64, Job)>,
    results: Receiver<(u64, Event)>,
    generation: u64,
    latest: Arc<AtomicU64>,
    window: Arc<Window>,
}

impl Worker {
    pub(super) fn new() -> Self {
        let (jobs, held) = mpsc::channel::<(u64, Job)>();
        let (events, results) = mpsc::channel::<(u64, Event)>();
        let latest = Arc::new(AtomicU64::new(0));
        let window = Arc::new(Window::new(RESIDENT_BYTES));
        let worker_latest = Arc::clone(&latest);
        let worker_window = Arc::clone(&window);
        thread::Builder::new()
            .name(String::from("dome assets"))
            .spawn(move || {
                while let Ok((generation, job)) = held.recv() {
                    super::plan::stream(generation, job, &worker_latest, &worker_window, &events);
                }
                worker_window.close();
            })
            .expect("the asset worker starts");
        Self {
            jobs,
            results,
            generation: 0,
            latest,
            window,
        }
    }

    pub(super) fn start(&mut self, job: Job) {
        self.generation = self.generation.wrapping_add(1);
        self.latest.store(self.generation, Ordering::SeqCst);
        self.window.wake();
        self.jobs
            .send((self.generation, job))
            .expect("the asset worker accepts the scene it loads");
    }

    pub(super) fn forget(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.latest.store(self.generation, Ordering::SeqCst);
        self.window.wake();
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    pub(super) fn outcome(&self) -> Option<(u64, Event)> {
        match self.results.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                panic!("the asset worker stops before it loads the scene")
            }
        }
    }

    pub(super) fn wait(&self, timeout: Duration) -> Option<(u64, Event)> {
        match self.results.recv_timeout(timeout) {
            Ok(outcome) => Some(outcome),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                panic!("the asset worker stops before it loads the scene")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_scene::{ImageId, MaterialAsset, MaterialTexture};

    fn every_pixel_format() -> Vec<dome_image::PixelFormat> {
        use dome_image::{AstcBlock, PixelFormat};
        let mut formats = vec![
            PixelFormat::Rgba8 { srgb: false },
            PixelFormat::Rgba8 { srgb: true },
            PixelFormat::Bc1 { srgb: false },
            PixelFormat::Bc1 { srgb: true },
            PixelFormat::Bc2 { srgb: false },
            PixelFormat::Bc2 { srgb: true },
            PixelFormat::Bc3 { srgb: false },
            PixelFormat::Bc3 { srgb: true },
            PixelFormat::Bc4 { signed: false },
            PixelFormat::Bc4 { signed: true },
            PixelFormat::Bc5 { signed: false },
            PixelFormat::Bc5 { signed: true },
            PixelFormat::Bc6h { signed: false },
            PixelFormat::Bc6h { signed: true },
            PixelFormat::Bc7 { srgb: false },
            PixelFormat::Bc7 { srgb: true },
        ];
        for block in AstcBlock::ALL {
            formats.push(PixelFormat::Astc { block, srgb: false });
            formats.push(PixelFormat::Astc { block, srgb: true });
        }
        formats
    }

    #[test]
    fn every_pixel_format_maps_to_one_device_format() {
        use dome_render::TextureFormatExt;
        let mut codes = Vec::new();
        for format in every_pixel_format() {
            let code = texture_format(format).stable_code();
            assert!(
                !codes.contains(&code),
                "{format:?} maps to a repeated device format code {code}",
            );
            codes.push(code);
        }
        assert_eq!(codes.len(), 16 + dome_image::AstcBlock::ALL.len() * 2);
        assert_eq!(
            texture_format(dome_image::PixelFormat::Bc7 { srgb: true }),
            dome_render::TextureFormat::Bc7RgbaUnormSrgb,
        );
        assert_eq!(
            texture_format(dome_image::PixelFormat::Astc {
                block: dome_image::AstcBlock::B8x6,
                srgb: false,
            }),
            dome_render::TextureFormat::Astc {
                block: dome_render::AstcBlock::B8x6,
                channel: dome_render::AstcChannel::Unorm,
            },
        );
    }

    #[test]
    fn image_modes_align_with_asset_textures() {
        let mut asset = MaterialAsset::default();
        for (at, held) in dome_material::TextureSlot::ALL.into_iter().enumerate() {
            asset.textures[held.index()] =
                Some(MaterialTexture::new(ImageId::new(format!("slot{at}"))));
        }
        let entry = MaterialEntry::new("m", asset);
        let modes = image_modes(&entry);
        assert_eq!(modes.len(), entry.asset.textures().len());
        for (at, (mode, texture)) in modes.iter().zip(entry.asset.textures()).enumerate() {
            assert_eq!(
                mode.0,
                texture.as_ref().map(|held| held.image.as_str()),
                "slot {at}",
            );
            assert_eq!(mode.0, Some(format!("slot{at}").as_str()), "slot {at}");
        }
        let slot_names = entry
            .asset
            .textures()
            .into_iter()
            .zip(dome_scene::TEXTURE_SLOT_NAMES)
            .map(|(texture, name)| {
                (
                    name,
                    texture
                        .as_ref()
                        .expect("every slot holds its texture")
                        .image
                        .as_str(),
                )
            })
            .collect::<Vec<_>>();
        for (at, (name, image)) in slot_names.into_iter().enumerate() {
            assert_eq!(
                image,
                format!("slot{at}"),
                "the {name} slot keeps its order"
            );
        }
        let expected = [
            ColorSpace::Srgb,
            ColorSpace::Linear,
            ColorSpace::Linear,
            ColorSpace::Linear,
            ColorSpace::Srgb,
            ColorSpace::Linear,
            ColorSpace::Linear,
            ColorSpace::Linear,
            ColorSpace::Linear,
            ColorSpace::Srgb,
            ColorSpace::Linear,
            ColorSpace::Linear,
            ColorSpace::Linear,
            ColorSpace::Linear,
            ColorSpace::Linear,
            ColorSpace::Linear,
            ColorSpace::Srgb,
        ];
        for (at, (mode, want)) in modes.iter().zip(expected).enumerate() {
            assert_eq!(mode.1, want, "slot {at} colorspace");
        }
    }
}
