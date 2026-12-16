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
}

impl Ledger {
    pub(super) fn get(&self, asset: Asset, id: &str) -> Option<Entry> {
        self.map(asset).get(id).copied()
    }

    pub(super) fn insert(&mut self, asset: Asset, id: String, entry: Entry) {
        self.map_mut(asset).insert(id, entry);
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
        }
    }
}

pub(super) type TextureKey = (String, TextureFormat, ColorSpace);

pub(super) struct Manifest {
    pub(super) materials: Vec<PreparedMaterial>,
    pub(super) ledger: Ledger,
    pub(super) samplers: HashMap<String, SamplerDesc>,
    pub(super) live: HashSet<TextureKey>,
    pub(super) changed_images: HashSet<String>,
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
}

pub(super) struct PreparedMaterial {
    pub(super) entry: MaterialEntry,
    pub(super) fingerprint: Digest,
}

pub(super) struct PreparedTexture {
    pub(super) key: TextureKey,
    pub(super) fingerprint: Digest,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) base: Arc<[u8]>,
    pub(super) mips: Vec<Vec<u8>>,
}

impl PreparedTexture {
    pub(super) fn levels(&self) -> u32 {
        1 + self.mips.len() as u32
    }

    pub(super) fn level(&self, level: u32) -> &[u8] {
        match level {
            0 => self.base.as_ref(),
            held => &self.mips[held as usize - 1],
        }
    }
}

pub(super) struct PreparedMesh {
    pub(super) entry: MeshEntry,
    pub(super) fingerprint: Digest,
    pub(super) data: super::prepare::MeshData,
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
    pub(super) data: EnvironmentData,
}

pub(super) enum EnvironmentData {
    Empty,
    Panorama(Panorama),
    Atmosphere(Atmosphere),
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Texture,
    Mesh,
    Skin,
    Animation,
    Sound,
    Environment,
}

pub(super) enum Item {
    Texture(PreparedTexture),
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

pub(super) struct ImageWork {
    pub(super) id: String,
    pub(super) fingerprint: Digest,
    pub(super) spaces: Spaces,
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

pub(super) struct Decode<'scene> {
    pub(super) models: super::prepare::Models<'scene>,
    pub(super) sources: Sources,
    pub(super) files: BTreeSet<PathBuf>,
    pub(super) scene: &'scene Scene,
    pub(super) limit: DecodeLimit,
}

pub(super) fn texture_bytes(item: &PreparedTexture) -> u64 {
    item.base.len() as u64
        + item
            .mips
            .iter()
            .map(|level| level.len() as u64)
            .sum::<u64>()
}

pub(super) fn mesh_bytes(data: &super::prepare::MeshData) -> u64 {
    (data.vertices.len() * std::mem::size_of::<dome_render::Vertex>()
        + data.indices.len() * std::mem::size_of::<u32>()
        + data.positions.len() * std::mem::size_of::<[f32; 3]>()
        + data.skin.as_ref().map_or(0, |skin| {
            skin.len() * std::mem::size_of::<dome_render::SkinVertexRecord>()
        })) as u64
}

pub(super) fn measure(item: &Item) -> u64 {
    match item {
        Item::Texture(texture) => texture_bytes(texture),
        Item::Mesh(mesh) => mesh_bytes(&mesh.data),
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

pub(super) fn format_of(color: ColorSpace) -> TextureFormat {
    match color {
        ColorSpace::Srgb => TextureFormat::Rgba8UnormSrgb,
        ColorSpace::Linear => TextureFormat::Rgba8Unorm,
    }
}

pub(super) fn texture_key(id: &str, color: ColorSpace) -> TextureKey {
    (String::from(id), format_of(color), color)
}

const _: () = assert!(
    std::mem::size_of::<[Option<dome_gltf::TextureSlot>; dome_scene::TEXTURE_SLOTS]>()
        == std::mem::size_of::<[Option<dome_gltf::TextureSlot>; 17]>()
);

pub(super) fn image_modes(
    entry: &MaterialEntry,
) -> [(Option<&str>, ColorSpace); dome_scene::TEXTURE_SLOTS] {
    let asset = &entry.asset;
    [
        (
            asset
                .base_color_image
                .as_ref()
                .map(|held| held.image.as_str()),
            ColorSpace::Srgb,
        ),
        (
            asset
                .metallic_roughness_image
                .as_ref()
                .map(|held| held.image.as_str()),
            ColorSpace::Linear,
        ),
        (
            asset.normal_image.as_ref().map(|held| held.image.as_str()),
            ColorSpace::Linear,
        ),
        (
            asset
                .occlusion_image
                .as_ref()
                .map(|held| held.image.as_str()),
            ColorSpace::Linear,
        ),
        (
            asset
                .emissive_image
                .as_ref()
                .map(|held| held.image.as_str()),
            ColorSpace::Srgb,
        ),
        (
            asset
                .specular_image
                .as_ref()
                .map(|held| held.image.as_str()),
            ColorSpace::Linear,
        ),
        (
            asset
                .clearcoat_image
                .as_ref()
                .map(|held| held.image.as_str()),
            ColorSpace::Linear,
        ),
        (
            asset
                .clearcoat_roughness_image
                .as_ref()
                .map(|held| held.image.as_str()),
            ColorSpace::Linear,
        ),
        (
            asset
                .clearcoat_normal_image
                .as_ref()
                .map(|held| held.image.as_str()),
            ColorSpace::Linear,
        ),
        (
            asset
                .sheen_color_image
                .as_ref()
                .map(|held| held.image.as_str()),
            ColorSpace::Srgb,
        ),
        (
            asset
                .sheen_roughness_image
                .as_ref()
                .map(|held| held.image.as_str()),
            ColorSpace::Linear,
        ),
        (
            asset
                .anisotropy_image
                .as_ref()
                .map(|held| held.image.as_str()),
            ColorSpace::Linear,
        ),
        (
            asset
                .transmission_image
                .as_ref()
                .map(|held| held.image.as_str()),
            ColorSpace::Linear,
        ),
        (
            asset
                .thickness_image
                .as_ref()
                .map(|held| held.image.as_str()),
            ColorSpace::Linear,
        ),
        (
            asset
                .iridescence_image
                .as_ref()
                .map(|held| held.image.as_str()),
            ColorSpace::Linear,
        ),
        (
            asset
                .iridescence_thickness_image
                .as_ref()
                .map(|held| held.image.as_str()),
            ColorSpace::Linear,
        ),
        (
            asset
                .specular_color_image
                .as_ref()
                .map(|held| held.image.as_str()),
            ColorSpace::Srgb,
        ),
    ]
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

    #[test]
    fn image_modes_align_with_asset_textures() {
        let mut asset = MaterialAsset::grey();
        let slot = |at: usize| Some(MaterialTexture::new(ImageId::new(format!("slot{at}"))));
        asset.base_color_image = slot(0);
        asset.metallic_roughness_image = slot(1);
        asset.normal_image = slot(2);
        asset.occlusion_image = slot(3);
        asset.emissive_image = slot(4);
        asset.specular_image = slot(5);
        asset.clearcoat_image = slot(6);
        asset.clearcoat_roughness_image = slot(7);
        asset.clearcoat_normal_image = slot(8);
        asset.sheen_color_image = slot(9);
        asset.sheen_roughness_image = slot(10);
        asset.anisotropy_image = slot(11);
        asset.transmission_image = slot(12);
        asset.thickness_image = slot(13);
        asset.iridescence_image = slot(14);
        asset.iridescence_thickness_image = slot(15);
        asset.specular_color_image = slot(16);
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
