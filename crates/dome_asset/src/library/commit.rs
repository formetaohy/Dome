use super::work::{
    Charged, EnvironmentData, Event, Item, Manifest, PreparedAnimation, PreparedEnvironment,
    PreparedMaterial, PreparedMesh, PreparedSkin, PreparedSound, PreparedTexture,
};
use super::{AssetError, Library, MaterialRecord, MeshRecord, Refresh, TextureKey};
use dome_render::environment::BakeRequest;
use dome_render::{Environment, Renderer, Sampler, SamplerDesc, Texture, TextureUsages};
use dome_scene::{Changed, ReferenceKind};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::OnceLock;

const ITEM_LIMIT: usize = 64;

struct PendingEnvironment {
    id: String,
    fingerprint: crate::digest::Digest,
    request: BakeRequest,
    panorama: Texture,
    sampler: Sampler,
    atmosphere: Option<dome_render::environment::Atmosphere>,
}

struct TextureUpload {
    texture: Texture,
    level: u32,
    row: u32,
}

pub(super) struct Batch {
    materials: VecDeque<PreparedMaterial>,
    textures: VecDeque<Charged>,
    meshes: VecDeque<Charged>,
    skins: VecDeque<Charged>,
    animations: VecDeque<Charged>,
    sounds: VecDeque<Charged>,
    environments: VecDeque<Charged>,
    upload: Option<TextureUpload>,
    uploading: Vec<dome_render::Mesh>,
    samplers: HashMap<String, SamplerDesc>,
    images: HashMap<String, crate::digest::Digest>,
    live: HashSet<TextureKey>,
    removed: super::work::Removed,
    changed: Changed,
    errors: Vec<AssetError>,
    pending: Vec<PendingEnvironment>,
    done: bool,
    sources: Option<crate::source::Sources>,
    files: std::collections::BTreeSet<std::path::PathBuf>,
    spent: u64,
    items: usize,
}

impl Batch {
    pub(super) fn new() -> Self {
        Self {
            materials: VecDeque::new(),
            textures: VecDeque::new(),
            meshes: VecDeque::new(),
            skins: VecDeque::new(),
            animations: VecDeque::new(),
            sounds: VecDeque::new(),
            environments: VecDeque::new(),
            upload: None,
            uploading: Vec::new(),
            samplers: HashMap::new(),
            images: HashMap::new(),
            live: HashSet::new(),
            removed: super::work::Removed::default(),
            changed: Changed::none(),
            errors: Vec::new(),
            pending: Vec::new(),
            done: false,
            sources: None,
            files: std::collections::BTreeSet::new(),
            spent: 0,
            items: 0,
        }
    }

    pub(super) fn apply(&mut self, event: Event) {
        match event {
            Event::Manifest(manifest) => self.manifest(*manifest),
            Event::Fault(error) => self.errors.push(error),
            Event::Ready(charged) => match charged.item.kind() {
                super::work::Kind::Texture => self.textures.push_back(charged),
                super::work::Kind::Mesh => self.meshes.push_back(charged),
                super::work::Kind::Skin => self.skins.push_back(charged),
                super::work::Kind::Animation => self.animations.push_back(charged),
                super::work::Kind::Sound => self.sounds.push_back(charged),
                super::work::Kind::Environment => self.environments.push_back(charged),
            },
            Event::Done { sources, files } => {
                self.done = true;
                self.sources = Some(sources);
                self.files = files;
            }
        }
    }

    fn manifest(&mut self, manifest: Manifest) {
        for item in manifest.materials {
            self.changed.insert(ReferenceKind::Material, &item.entry.id);
            self.materials.push_back(item);
        }
        self.images = manifest.images;
        self.samplers = manifest.samplers;
        self.live = manifest.live;
        for id in &manifest.changed_images {
            self.changed.insert(ReferenceKind::Image, id);
        }
        for id in &manifest.removed.images {
            self.changed.insert(ReferenceKind::Image, id);
        }
        for id in &manifest.removed.materials {
            self.changed.insert(ReferenceKind::Material, id);
        }
        for id in &manifest.removed.meshes {
            self.changed.insert(ReferenceKind::Mesh, id);
        }
        for id in &manifest.removed.skins {
            self.changed.insert(ReferenceKind::Skin, id);
        }
        for id in &manifest.removed.animations {
            self.changed.insert(ReferenceKind::Animation, id);
        }
        for id in &manifest.removed.sounds {
            self.changed.insert(ReferenceKind::Sound, id);
        }
        for id in &manifest.removed.environments {
            self.changed.insert(ReferenceKind::Environment, id);
        }
        self.removed = manifest.removed;
        self.errors.extend(manifest.faults);
    }

    pub(super) fn run(&mut self, library: &mut Library, renderer: &mut Renderer, budget: u64) {
        library.ensure_fallback(renderer);
        renderer.progress_mesh_uploads(budget);
        self.spent = 0;
        self.items = 0;
        loop {
            if self.items >= ITEM_LIMIT {
                break;
            }
            if !self.progress(library, renderer, budget) {
                break;
            }
        }
        debug_assert!(
            !self.done
                || !self.textures.is_empty()
                || self.upload.is_some()
                || self
                    .materials
                    .iter()
                    .all(|item| material_ready(library, item)),
            "the worker emits every texture its materials sample",
        );
    }

    pub(super) fn finished(&self, renderer: &Renderer) -> bool {
        self.done
            && self.textures.is_empty()
            && self.upload.is_none()
            && self.materials.is_empty()
            && self.meshes.is_empty()
            && self.skins.is_empty()
            && self.animations.is_empty()
            && self.sounds.is_empty()
            && self.environments.is_empty()
            && self.pending.is_empty()
            && self
                .uploading
                .iter()
                .all(|mesh| renderer.mesh_uploaded(*mesh))
    }

    pub(super) fn finish(mut self, library: &mut Library) -> Refresh {
        for id in &self.removed.materials {
            if let Some(record) = library.materials.remove(id) {
                library
                    .retired
                    .push(super::Retired::Material(record.material));
            }
        }
        for id in &self.removed.meshes {
            if let Some(record) = library.meshes.remove(id)
                && let Some(mesh) = record.mesh
            {
                library.retired.push(super::Retired::Mesh(mesh));
            }
        }
        for id in &self.removed.skins {
            library.skins.remove(id);
        }
        for id in &self.removed.animations {
            library.animations.remove(id);
        }
        for id in &self.removed.sounds {
            library.sounds.remove(id);
        }
        for id in &self.removed.environments {
            library.environments.remove(id);
        }
        let mut sources = self.sources.take().unwrap_or_default();
        sources.retain(&self.files);
        library.sources = sources;
        library.images = std::mem::take(&mut self.images);
        let live = std::mem::take(&mut self.live);
        library.textures.retain(|key, _| live.contains(key));
        Refresh {
            applied: true,
            changed: std::mem::take(&mut self.changed),
            errors: std::mem::take(&mut self.errors),
        }
    }

    fn progress(&mut self, library: &mut Library, renderer: &mut Renderer, budget: u64) -> bool {
        self.settle_environments(library, renderer);
        if self.progress_texture(library, renderer, budget) {
            return true;
        }
        if self.progress_mesh(library, renderer) {
            return true;
        }
        if self.progress_environment(library, renderer, budget) {
            return true;
        }
        if let Some(item) = self
            .materials
            .pop_front_if(|item| material_ready(library, item))
        {
            let id = item.entry.id.clone();
            let committed = library.commit_material(renderer, &item, &self.samplers);
            if let Some(message) = committed {
                self.errors.push(AssetError {
                    kind: "material",
                    id,
                    message,
                });
            }
            self.items += 1;
            return true;
        }
        if let Some(charged) = self.skins.pop_front() {
            let Item::Skin(item) = charged.take() else {
                unreachable!("the skin queue of a batch holds skins")
            };
            library.commit_skin(&item);
            self.changed.insert(ReferenceKind::Skin, &item.entry.id);
            self.items += 1;
            return true;
        }
        if let Some(charged) = self.animations.pop_front() {
            let Item::Animation(item) = charged.take() else {
                unreachable!("the animation queue of a batch holds animations")
            };
            library.commit_animation(&item);
            self.changed
                .insert(ReferenceKind::Animation, &item.entry.id);
            self.items += 1;
            return true;
        }
        if let Some(charged) = self.sounds.pop_front() {
            let Item::Sound(item) = charged.take() else {
                unreachable!("the sound queue of a batch holds sounds")
            };
            library.commit_sound(&item);
            self.changed.insert(ReferenceKind::Sound, &item.entry.id);
            self.items += 1;
            return true;
        }
        false
    }

    fn progress_mesh(&mut self, library: &mut Library, renderer: &mut Renderer) -> bool {
        let Some(charged) = self.meshes.pop_front() else {
            return false;
        };
        let Item::Mesh(item) = charged.take() else {
            unreachable!("the mesh queue of a batch holds meshes")
        };
        let id = item.entry.id.clone();
        if let Some(message) = library.commit_mesh(renderer, &item) {
            self.errors.push(AssetError {
                kind: "mesh",
                id,
                message,
            });
        } else if let Some(mesh) = library
            .meshes
            .get(&item.entry.id)
            .and_then(|held| held.mesh)
        {
            self.uploading.push(mesh);
        }
        self.changed.insert(ReferenceKind::Mesh, &item.entry.id);
        self.items += 1;
        true
    }

    fn progress_environment(
        &mut self,
        library: &mut Library,
        renderer: &mut Renderer,
        budget: u64,
    ) -> bool {
        let Some(charged) = self.environments.front() else {
            return false;
        };
        let Item::Environment(item) = &charged.item else {
            unreachable!("the environment queue of a batch holds environments")
        };
        let cost = super::work::environment_bytes(&item.data);
        if !self.allows(cost, budget) {
            return false;
        }
        let charged = self
            .environments
            .pop_front()
            .expect("a measured environment queue holds its environment");
        let Item::Environment(item) = charged.take() else {
            unreachable!("the environment queue of a batch holds environments")
        };
        self.changed
            .insert(ReferenceKind::Environment, &item.entry.id);
        self.submit_environment(library, renderer, item);
        self.charge(cost);
        true
    }

    fn progress_texture(
        &mut self,
        library: &mut Library,
        renderer: &mut Renderer,
        budget: u64,
    ) -> bool {
        if self.upload.is_none() {
            let Some(charged) = self.textures.front_mut() else {
                return false;
            };
            let Item::Texture(item) = &mut charged.item else {
                unreachable!("the texture queue of a batch holds textures")
            };
            fit_texture(&mut self.errors, item, renderer.max_texture_side());
            self.upload = Some(TextureUpload {
                texture: renderer.texture(
                    &item.key.0,
                    item.width,
                    item.height,
                    item.levels.len() as u32,
                    item.key.1,
                    TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                ),
                level: 0,
                row: 0,
            });
        }
        let mut done = false;
        {
            let upload = self
                .upload
                .as_mut()
                .expect("an uploading texture holds its upload");
            let Some(charged) = self.textures.front_mut() else {
                unreachable!("an upload in flight holds its texture item")
            };
            let Item::Texture(item) = &mut charged.item else {
                unreachable!("the texture queue of a batch holds textures")
            };
            loop {
                if upload.level as usize >= item.levels.len() {
                    done = true;
                    break;
                }
                let (_, height) = upload.texture.level_extent(upload.level);
                let row = upload.texture.level_row_bytes(upload.level);
                let rows = (budget.saturating_sub(self.spent) / row)
                    .max(1)
                    .min(u64::from(height - upload.row)) as u32;
                let start = (u64::from(upload.row) * row) as usize;
                let end = start + (u64::from(rows) * row) as usize;
                renderer.write_texture_rows(
                    &upload.texture,
                    upload.level,
                    upload.row,
                    rows,
                    &item.levels[upload.level as usize][start..end],
                );
                self.spent = self.spent.saturating_add(u64::from(rows) * row);
                upload.row += rows;
                if upload.row == height {
                    upload.level += 1;
                    upload.row = 0;
                }
                if upload.level as usize >= item.levels.len() {
                    done = true;
                    break;
                }
                if self.spent >= budget {
                    break;
                }
            }
        }
        if !done {
            return false;
        }
        let upload = self
            .upload
            .take()
            .expect("a completed texture holds its upload");
        let charged = self
            .textures
            .pop_front()
            .expect("a completed texture holds its item");
        let Item::Texture(item) = charged.take() else {
            unreachable!("the texture queue of a batch holds textures")
        };
        library.install_texture(item.key.clone(), upload.texture);
        self.items += 1;
        true
    }

    fn submit_environment(
        &mut self,
        library: &mut Library,
        renderer: &mut Renderer,
        item: PreparedEnvironment,
    ) {
        let side = renderer.max_texture_side();
        let oversized = match &item.data {
            EnvironmentData::Panorama(panorama) => (panorama.width() > side
                || panorama.height() > side)
                .then(|| (panorama.width(), panorama.height())),
            EnvironmentData::Empty | EnvironmentData::Atmosphere(_) => None,
        };
        if let Some((width, height)) = oversized {
            self.errors.push(AssetError {
                kind: "environment",
                id: item.entry.id.clone(),
                message: format!(
                    "spans a {width} by {height} panorama where the device holds {side} texels a side",
                ),
            });
            return;
        }
        let sampler = library.sampler(renderer, super::environment_sampler_desc());
        let (panorama, background, atmosphere) = match &item.data {
            EnvironmentData::Empty => {
                let radiance = super::empty_texture(renderer, &item.entry.id);
                let panorama =
                    super::empty_texture(renderer, &format!("{}.panorama", item.entry.id));
                library.environments.insert(
                    item.entry.id.clone(),
                    super::EnvironmentRecord {
                        fingerprint: item.fingerprint,
                        capture: item.entry.capture(),
                        environment: Environment::new(
                            radiance,
                            panorama,
                            sampler,
                            1,
                            [dome_math::Vec3::ZERO; 9],
                        ),
                    },
                );
                return;
            }
            EnvironmentData::Panorama(panorama) => {
                let texture = panorama.texture(renderer, &item.entry.id);
                (texture.clone(), texture, None)
            }
            EnvironmentData::Atmosphere(held) => {
                let panoramas = renderer.atmosphere(held);
                (panoramas.radiance, panoramas.background, Some(*held))
            }
        };
        let request = renderer.bake(&panorama, &sampler);
        self.pending.push(PendingEnvironment {
            id: item.entry.id.clone(),
            fingerprint: item.fingerprint,
            request,
            panorama: background,
            sampler,
            atmosphere,
        });
    }

    fn settle_environments(&mut self, library: &mut Library, renderer: &mut Renderer) {
        let mut held = Vec::with_capacity(self.pending.len());
        for mut pending in std::mem::take(&mut self.pending) {
            let Some(baked) = renderer.take_baked(&mut pending.request) else {
                held.push(pending);
                continue;
            };
            let mut environment = Environment::new(
                baked.radiance,
                pending.panorama,
                pending.sampler,
                baked.levels,
                baked.irradiance,
            );
            if let Some(atmosphere) = pending.atmosphere {
                environment = environment
                    .lit(atmosphere.sun_intensity, true)
                    .air(atmosphere);
            }
            library.environments.insert(
                pending.id,
                super::EnvironmentRecord {
                    fingerprint: pending.fingerprint,
                    capture: false,
                    environment,
                },
            );
        }
        self.pending = held;
    }

    fn allows(&self, cost: u64, budget: u64) -> bool {
        if self.items >= ITEM_LIMIT {
            return false;
        }
        self.items == 0 || self.spent.saturating_add(cost) <= budget
    }

    fn charge(&mut self, cost: u64) {
        self.spent = self.spent.saturating_add(cost);
        self.items += 1;
    }
}

fn material_ready(library: &Library, item: &PreparedMaterial) -> bool {
    super::work::image_modes(&item.entry)
        .into_iter()
        .all(|(id, color)| {
            id.is_none_or(|id| {
                library
                    .textures
                    .contains_key(&super::work::texture_key(id, color))
            })
        })
}

fn fit_texture(errors: &mut Vec<AssetError>, item: &mut PreparedTexture, side: u32) {
    if item.width <= side && item.height <= side {
        return;
    }
    let (width, height) = (item.width, item.height);
    errors.push(AssetError {
        kind: "image",
        id: item.key.0.clone(),
        message: format!(
            "spans a {width} by {height} picture where the device holds {side} texels a side",
        ),
    });
    item.width = 1;
    item.height = 1;
    item.levels = vec![super::placeholder::texel()];
}

impl Library {
    fn install_texture(&mut self, key: TextureKey, texture: Texture) {
        self.textures.insert(key, texture);
    }

    fn commit_material(
        &mut self,
        renderer: &mut Renderer,
        item: &PreparedMaterial,
        samplers: &HashMap<String, SamplerDesc>,
    ) -> Option<String> {
        let (desc, failure) = match self.material_desc(renderer, &item.entry, samplers) {
            Ok(desc) => (desc, None),
            Err(message) => (super::placeholder::material_desc(), Some(message)),
        };
        let material = match self.materials.get(&item.entry.id) {
            Some(previous) => {
                renderer.update_material(previous.material, desc);
                previous.material
            }
            None => renderer.material(desc),
        };
        self.materials.insert(
            item.entry.id.clone(),
            MaterialRecord {
                fingerprint: item.fingerprint,
                material,
            },
        );
        failure
    }

    fn commit_mesh(&mut self, renderer: &mut Renderer, item: &PreparedMesh) -> Option<String> {
        let previous = self.meshes.get(&item.entry.id).and_then(|held| held.mesh);
        let mesh = match (previous, item.data.skin.as_deref()) {
            (Some(mesh), Some(skin)) => renderer
                .update_skinned_mesh(mesh, &item.data.vertices, &item.data.indices, skin)
                .map(|()| Some(mesh)),
            (Some(mesh), None) => renderer
                .update_mesh(mesh, &item.data.vertices, &item.data.indices)
                .map(|()| Some(mesh)),
            (None, Some(skin)) => renderer
                .skinned_mesh(&item.data.vertices, &item.data.indices, skin)
                .map(Some),
            (None, None) => renderer
                .mesh(&item.data.vertices, &item.data.indices)
                .map(Some),
        };
        let (mesh, failure) = match mesh {
            Ok(mesh) => (mesh, None),
            Err(error) => match self.meshes.get_mut(&item.entry.id) {
                Some(held) => {
                    held.fingerprint = item.fingerprint;
                    return Some(error.to_string());
                }
                None => (None, Some(error.to_string())),
            },
        };
        self.meshes.insert(
            item.entry.id.clone(),
            MeshRecord {
                fingerprint: item.fingerprint,
                mesh,
                positions: Arc::clone(&item.data.positions),
                indices: Arc::clone(&item.data.indices),
                shape: OnceLock::new(),
            },
        );
        failure
    }

    fn commit_skin(&mut self, item: &PreparedSkin) {
        self.skins.insert(
            item.entry.id.clone(),
            super::SkinRecord {
                fingerprint: item.fingerprint,
                data: item.data.clone(),
            },
        );
    }

    fn commit_animation(&mut self, item: &PreparedAnimation) {
        self.animations.insert(
            item.entry.id.clone(),
            super::AnimationRecord {
                fingerprint: item.fingerprint,
                clip: Arc::clone(&item.clip),
            },
        );
    }

    fn commit_sound(&mut self, item: &PreparedSound) {
        self.sounds.insert(
            item.entry.id.clone(),
            super::SoundRecord {
                fingerprint: item.fingerprint,
                source: item.source.clone(),
            },
        );
    }
}
