mod commit;
mod placeholder;
mod plan;
mod prepare;
mod work;

use crate::digest::Digest;
use crate::source::Sources;
use dome_animation::{Clip, Interpolation, Property, Track};
use dome_audio::Source;
use dome_image::ColorSpace;
use dome_math::{Mat4, Vec3};
use dome_physics::TriangleMesh;
use dome_render::{
    Environment, Material, MaterialDesc, MaterialImage, Mesh, MipFilter, Renderer, Sampler,
    SamplerDesc, Texture, TextureFormat, TextureUsages,
};
use dome_scene::Changed;
use dome_scene::MaterialEntry;
use dome_scene::MaterialTexture;
use dome_scene::NodeId;
use dome_scene::Scene;
use dome_scene::SkinData;
use dome_schema::Assets;
use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};
use work::Fingerprints;
use work::Job;
use work::Worker;

const WAIT_SLICE: Duration = Duration::from_millis(50);
const STALL_SLICE: Duration = Duration::from_millis(1);

pub struct Library {
    meshes: HashMap<String, MeshRecord>,
    materials: HashMap<String, MaterialRecord>,
    images: HashMap<String, Digest>,
    sounds: HashMap<String, SoundRecord>,
    environments: HashMap<String, EnvironmentRecord>,
    skins: HashMap<String, SkinRecord>,
    animations: HashMap<String, AnimationRecord>,
    textures: HashMap<TextureKey, Texture>,
    samplers: HashMap<SamplerDesc, Sampler>,
    sources: Sources,
    worker: Worker,
    batch: Option<commit::Batch>,
    generation: u64,
    fallback: Option<Fallback>,
    retired: Vec<Retired>,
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

pub struct Refresh {
    pub applied: bool,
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

struct MeshRecord {
    fingerprint: Digest,
    mesh: Option<Mesh>,
    positions: Arc<[[f32; 3]]>,
    indices: Arc<[u32]>,
    shape: OnceLock<Arc<TriangleMesh>>,
}

struct MaterialRecord {
    fingerprint: Digest,
    material: Material,
}

struct SoundRecord {
    fingerprint: Digest,
    source: Source,
}

struct EnvironmentRecord {
    fingerprint: Digest,
    capture: bool,
    environment: Environment,
}

struct SkinRecord {
    fingerprint: Digest,
    data: SkinData,
}

struct AnimationRecord {
    fingerprint: Digest,
    clip: Arc<Clip>,
}

struct Fallback {
    mesh: MeshRecord,
    material: Material,
    sound: Source,
    environment: Environment,
}

impl Default for Library {
    fn default() -> Self {
        Self::new()
    }
}

impl Library {
    pub fn new() -> Self {
        Self {
            meshes: HashMap::new(),
            materials: HashMap::new(),
            images: HashMap::new(),
            sounds: HashMap::new(),
            environments: HashMap::new(),
            skins: HashMap::new(),
            animations: HashMap::new(),
            textures: HashMap::new(),
            samplers: HashMap::new(),
            sources: Sources::new(),
            worker: Worker::new(),
            batch: None,
            generation: 0,
            fallback: None,
            retired: Vec::new(),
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
            fingerprints: self.fingerprints(),
            textures: self.textures.keys().cloned().collect(),
            sources: self.sources.clone(),
        });
        self.generation = self.worker.generation();
        self.batch = Some(commit::Batch::new());
        true
    }

    pub fn poll(&mut self, renderer: &mut Renderer, budget: u64) -> Option<Refresh> {
        self.advance(renderer, budget)
    }

    fn advance(&mut self, renderer: &mut Renderer, budget: u64) -> Option<Refresh> {
        self.drain();
        let mut batch = self.batch.take()?;
        batch.run(self, renderer, budget);
        if batch.finished(renderer) {
            return Some(batch.finish(self));
        }
        self.batch = Some(batch);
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
        assert!(
            self.request(scene, &[]),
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
                self.cancel();
                return WaitOutcome::Cancelled;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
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

    pub fn cancel(&mut self) {
        self.batch = None;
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
        let mut data = placeholder::mesh();
        let skin = data
            .skin
            .take()
            .expect("a placeholder mesh holds its skin weights");
        let mesh = renderer
            .skinned_mesh(&data.vertices, &data.indices, &skin)
            .expect("a fallback cube fits any device geometry budget");
        let mesh = MeshRecord {
            fingerprint: Digest::default(),
            mesh: Some(mesh),
            positions: data.positions,
            indices: data.indices,
            shape: OnceLock::new(),
        };
        let material = renderer.material(placeholder::material_desc());
        self.fallback = Some(Fallback {
            mesh,
            material,
            sound: placeholder::sound(),
            environment: Environment::new(radiance, panorama, sampler, 1, [Vec3::ZERO; 9]),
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

    fn fingerprints(&self) -> Fingerprints {
        Fingerprints {
            images: self.images.clone(),
            materials: self
                .materials
                .iter()
                .map(|(id, held)| (id.clone(), held.fingerprint))
                .collect(),
            meshes: self
                .meshes
                .iter()
                .map(|(id, held)| (id.clone(), held.fingerprint))
                .collect(),
            skins: self
                .skins
                .iter()
                .map(|(id, held)| (id.clone(), held.fingerprint))
                .collect(),
            animations: self
                .animations
                .iter()
                .map(|(id, held)| (id.clone(), held.fingerprint))
                .collect(),
            sounds: self
                .sounds
                .iter()
                .map(|(id, held)| (id.clone(), held.fingerprint))
                .collect(),
            environments: self
                .environments
                .iter()
                .map(|(id, held)| (id.clone(), held.fingerprint))
                .collect(),
        }
    }

    fn sampler(&mut self, renderer: &Renderer, desc: SamplerDesc) -> Sampler {
        if let Some(sampler) = self.samplers.get(&desc) {
            return sampler.clone();
        }
        let sampler = renderer.sampler(desc);
        self.samplers.insert(desc, sampler.clone());
        sampler
    }

    fn texture(&self, key: &TextureKey) -> Result<Texture, String> {
        self.textures.get(key).cloned().ok_or_else(|| {
            format!(
                "the material samples the image {}, which the library holds no texture of",
                key.0,
            )
        })
    }

    fn material_desc(
        &mut self,
        renderer: &Renderer,
        entry: &MaterialEntry,
        samplers: &HashMap<String, SamplerDesc>,
    ) -> Result<MaterialDesc, String> {
        let asset = &entry.asset;
        let mut desc = MaterialDesc::new(asset.base_color)
            .alpha(asset.alpha)
            .alpha_mode(asset.alpha_mode)
            .alpha_cutoff(asset.alpha_cutoff)
            .double_sided(asset.double_sided)
            .metallic(asset.metallic)
            .roughness(asset.roughness)
            .normal_scale(asset.normal_scale)
            .occlusion_strength(asset.occlusion_strength)
            .emissive(asset.emissive);
        if let Some(image) = self.material_texture(
            renderer,
            asset.base_color_image.as_ref(),
            ColorSpace::Srgb,
            samplers,
        )? {
            desc = desc.base_color_image(image);
        }
        if let Some(image) = self.material_texture(
            renderer,
            asset.metallic_roughness_image.as_ref(),
            ColorSpace::Linear,
            samplers,
        )? {
            desc = desc.metallic_roughness_image(image);
        }
        if let Some(image) = self.material_texture(
            renderer,
            asset.normal_image.as_ref(),
            ColorSpace::Linear,
            samplers,
        )? {
            desc = desc.normal_image(image);
        }
        if let Some(image) = self.material_texture(
            renderer,
            asset.occlusion_image.as_ref(),
            ColorSpace::Linear,
            samplers,
        )? {
            desc = desc.occlusion_image(image);
        }
        if let Some(image) = self.material_texture(
            renderer,
            asset.emissive_image.as_ref(),
            ColorSpace::Srgb,
            samplers,
        )? {
            desc = desc.emissive_image(image);
        }
        Ok(desc)
    }

    fn material_texture(
        &mut self,
        renderer: &Renderer,
        held: Option<&MaterialTexture>,
        color: ColorSpace,
        samplers: &HashMap<String, SamplerDesc>,
    ) -> Result<Option<MaterialImage>, String> {
        let Some(held) = held else {
            return Ok(None);
        };
        let image = self.material_image(renderer, held.image.as_str(), color, samplers)?;
        Ok(Some(
            image.coordinate(held.coordinate).transform(held.transform),
        ))
    }

    fn material_image(
        &mut self,
        renderer: &Renderer,
        id: &str,
        color: ColorSpace,
        samplers: &HashMap<String, SamplerDesc>,
    ) -> Result<MaterialImage, String> {
        let sampler = samplers.get(id).copied().ok_or_else(|| {
            format!("the material samples the image {id}, which the scene holds no sampler of")
        })?;
        let sampler = self.sampler(renderer, sampler);
        let texture = self.texture(&work::texture_key(id, color))?;
        Ok(MaterialImage::new(texture, sampler))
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
            .map_or(self.fallback().material, |held| held.material)
    }

    fn skin(&self, id: &str, node: &str) -> SkinData {
        if let Some(held) = self.skins.get(id) {
            return held.data.clone();
        }
        SkinData::new(vec![NodeId::new(node)], Arc::from([Mat4::IDENTITY]))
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
            return Arc::clone(&held.clip);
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
            .map_or_else(|| self.fallback().sound.clone(), |held| held.source.clone())
    }
}

impl Library {
    pub fn build(scene: &Scene, renderer: &mut Renderer) -> Library {
        let mut library = Library::new();
        let outcome = library.refresh(
            Arc::new(scene.clone()),
            renderer,
            u64::MAX,
            Instant::now() + Duration::from_secs(30),
            || false,
        );
        let refresh = match outcome {
            WaitOutcome::Ready(refresh) => refresh,
            WaitOutcome::Timeout => panic!("the library loads its scene within its deadline"),
            WaitOutcome::Cancelled => unreachable!("an uncancelled library load is not cancelled"),
        };
        assert!(
            refresh.applied,
            "the library adopts the assets of its scene: {}",
            refresh.message(),
        );
        assert!(
            refresh.errors.is_empty(),
            "the scene builds its assets: {}",
            refresh.message(),
        );
        library
    }
}
