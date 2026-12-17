use super::work::{
    Asset, Charged, DependencyChanges, Entry, EnvironmentData, EnvironmentSource, Event, Item,
    Kind, Ledger, Manifest, Outcome, PreparedEnvironment, PreparedMaterial, PreparedMesh,
    PreparedTexture, Removed, TextureKey, image_modes,
};
use super::{
    AssetError, EnvironmentRecord, Library, MaterialRecord, MeshRecord, Refresh, Retired, Sources,
    texture_footprint,
};
use crate::digest::Digest;
use dome_animation::Clip;
use dome_audio::Source;
use dome_image::ColorSpace;
use dome_render::environment::BakeRequest;
use dome_render::{
    Environment, MaterialDesc, MaterialImage, Mesh, RenderFailure, Renderer, Sampler, SamplerDesc,
    Texture, TextureUsages,
};
use dome_scene::{Changed, MaterialEntry, ReferenceKind, SkinData};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::OnceLock;

const ITEM_LIMIT: usize = 64;
const TEXTURE_CHUNK_ROWS: u32 = 64;
const TEXTURE_UPLOAD_LIMIT: usize = 8;

struct ReadyMaterial {
    desc: MaterialDesc,
    entry: MaterialEntry,
    fingerprint: Digest,
}

struct PendingEnvironment {
    id: String,
    fingerprint: Digest,
    request: BakeRequest,
    panorama: Texture,
    sampler: Sampler,
    atmosphere: Option<dome_render::environment::Atmosphere>,
    capture: bool,
    source: Arc<EnvironmentData>,
}

struct TextureUpload {
    charged: Charged,
    texture: Texture,
    order: Vec<u32>,
    order_at: usize,
    row: u32,
}

pub(super) struct Staging {
    materials: BTreeMap<String, ReadyMaterial>,
    meshes: BTreeMap<String, MeshRecord>,
    skins: BTreeMap<String, SkinData>,
    animations: BTreeMap<String, Arc<Clip>>,
    sounds: BTreeMap<String, Source>,
    environments: BTreeMap<String, EnvironmentRecord>,
    environment_sources: BTreeMap<String, EnvironmentSource>,
    textures: HashMap<TextureKey, Texture>,
    previews: HashSet<TextureKey>,
    preview_footprints: HashMap<TextureKey, (u64, u64)>,
    texture_sources: HashMap<TextureKey, PreparedTexture>,
    samplers: HashMap<SamplerDesc, Sampler>,
    descriptors: HashMap<String, SamplerDesc>,
    queued_materials: VecDeque<PreparedMaterial>,
    queued_textures: VecDeque<Charged>,
    queued_meshes: VecDeque<Charged>,
    queued_skins: VecDeque<Charged>,
    queued_animations: VecDeque<Charged>,
    queued_sounds: VecDeque<Charged>,
    queued_environments: VecDeque<Charged>,
    uploads: VecDeque<TextureUpload>,
    uploading: Vec<Mesh>,
    pending: Vec<PendingEnvironment>,
    ledger: Ledger,
    dependencies: DependencyChanges,
    scene: Option<Arc<dome_scene::Scene>>,
    faulted: BTreeMap<String, String>,
    live: HashSet<TextureKey>,
    removed: Removed,
    changed: Changed,
    errors: Vec<AssetError>,
    sources: Option<Sources>,
    files: BTreeSet<PathBuf>,
    spent: u64,
    items: usize,
    done: bool,
}

impl Staging {
    pub(super) fn new(library: &Library) -> Self {
        Self {
            materials: BTreeMap::new(),
            meshes: BTreeMap::new(),
            skins: BTreeMap::new(),
            animations: BTreeMap::new(),
            sounds: BTreeMap::new(),
            environments: BTreeMap::new(),
            environment_sources: BTreeMap::new(),
            textures: HashMap::new(),
            previews: HashSet::new(),
            preview_footprints: HashMap::new(),
            texture_sources: HashMap::new(),
            samplers: library.samplers.clone(),
            descriptors: HashMap::new(),
            queued_materials: VecDeque::new(),
            queued_textures: VecDeque::new(),
            queued_meshes: VecDeque::new(),
            queued_skins: VecDeque::new(),
            queued_animations: VecDeque::new(),
            queued_sounds: VecDeque::new(),
            queued_environments: VecDeque::new(),
            uploads: VecDeque::new(),
            uploading: Vec::new(),
            pending: Vec::new(),
            ledger: Ledger::default(),
            dependencies: DependencyChanges::default(),
            scene: None,
            faulted: BTreeMap::new(),
            live: HashSet::new(),
            removed: Removed::default(),
            changed: Changed::none(),
            errors: Vec::new(),
            sources: None,
            files: BTreeSet::new(),
            spent: 0,
            items: 0,
            done: false,
        }
    }

    pub(super) fn stream(library: &Library) -> Self {
        let mut staging = Self::new(library);
        staging.ledger = library.ledger.clone();
        staging.descriptors = library.descriptors.clone();
        staging.live = library.live_textures();
        staging
    }

    pub(super) fn apply(&mut self, event: Event) {
        match event {
            Event::Manifest(manifest) => self.manifest(*manifest),
            Event::Fault {
                error,
                asset,
                fingerprint,
            } => {
                if error.kind == "image" {
                    self.faulted.insert(error.id.clone(), error.message.clone());
                }
                self.ledger
                    .insert(asset, error.id.clone(), Entry::failed(fingerprint));
                self.errors.push(error);
            }
            Event::Ready(charged) => match charged.item.kind() {
                Kind::Texture | Kind::Preview => self.queued_textures.push_back(charged),
                Kind::Mesh => self.queued_meshes.push_back(charged),
                Kind::Skin => self.queued_skins.push_back(charged),
                Kind::Animation => self.queued_animations.push_back(charged),
                Kind::Sound => self.queued_sounds.push_back(charged),
                Kind::Environment => self.queued_environments.push_back(charged),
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
            if !item.rebind {
                self.changed.insert(ReferenceKind::Material, &item.entry.id);
            }
            self.queued_materials.push_back(item);
        }
        self.ledger = manifest.ledger;
        self.dependencies = manifest.dependencies;
        self.scene = Some(manifest.scene);
        self.descriptors = manifest.samplers;
        self.live = manifest.live;
        for id in &manifest.changed_images {
            self.changed.insert(ReferenceKind::Image, id);
        }
        for id in &manifest.changed_models {
            self.changed.insert(ReferenceKind::Model, id);
        }
        for id in &manifest.changed_graphs {
            self.changed.insert(ReferenceKind::Graph, id);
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

    pub(super) fn run(
        &mut self,
        library: &Library,
        renderer: &mut Renderer,
        budget: u64,
    ) -> Result<(), RenderFailure> {
        self.spent = 0;
        self.items = 0;
        loop {
            if self.items >= ITEM_LIMIT {
                break;
            }
            if !self.progress(library, renderer, budget)? {
                break;
            }
        }
        Ok(())
    }

    pub(super) fn finished(&self, renderer: &Renderer) -> bool {
        self.done
            && self.queued_textures.is_empty()
            && self.uploads.is_empty()
            && self.queued_materials.is_empty()
            && self.queued_meshes.is_empty()
            && self.queued_skins.is_empty()
            && self.queued_animations.is_empty()
            && self.queued_sounds.is_empty()
            && self.queued_environments.is_empty()
            && self.pending.is_empty()
            && self
                .uploading
                .iter()
                .all(|mesh| renderer.mesh_uploaded(*mesh))
    }

    pub(super) fn commit(mut self, library: &mut Library, renderer: &mut Renderer) -> Refresh {
        assert!(
            self.ledger.settled(),
            "a committed batch settles every ledger entry it scanned",
        );
        let mut retired = Vec::new();
        for id in &self.removed.materials {
            if let Some(record) = library.materials.remove(id) {
                retired.push(Retired::Material(record.handle));
            }
        }
        for id in &self.removed.meshes {
            if let Some(record) = library.meshes.remove(id)
                && let Some(mesh) = record.mesh
            {
                retired.push(Retired::Mesh(mesh));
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
            library.environment_sources.remove(id);
        }
        for asset in [
            Asset::Material,
            Asset::Mesh,
            Asset::Skin,
            Asset::Animation,
            Asset::Sound,
            Asset::Environment,
            Asset::Image,
            Asset::Model,
            Asset::Graph,
        ] {
            let kind = match asset {
                Asset::Image => ReferenceKind::Image,
                Asset::Material => ReferenceKind::Material,
                Asset::Mesh => ReferenceKind::Mesh,
                Asset::Skin => ReferenceKind::Skin,
                Asset::Animation => ReferenceKind::Animation,
                Asset::Sound => ReferenceKind::Sound,
                Asset::Environment => ReferenceKind::Environment,
                Asset::Model => ReferenceKind::Model,
                Asset::Graph => ReferenceKind::Graph,
            };
            let failed: Vec<String> = self
                .ledger
                .ids(asset)
                .filter(|id| {
                    self.ledger
                        .get(asset, id)
                        .is_some_and(|entry| entry.outcome == Outcome::Failed)
                })
                .cloned()
                .collect();
            for id in failed {
                self.changed.insert(kind, &id);
                match asset {
                    Asset::Material => {
                        if let Some(record) = library.materials.remove(&id) {
                            retired.push(Retired::Material(record.handle));
                        }
                    }
                    Asset::Mesh => {
                        if let Some(record) = library.meshes.remove(&id)
                            && let Some(mesh) = record.mesh
                        {
                            retired.push(Retired::Mesh(mesh));
                        }
                    }
                    Asset::Skin => {
                        library.skins.remove(&id);
                    }
                    Asset::Animation => {
                        library.animations.remove(&id);
                    }
                    Asset::Sound => {
                        library.sounds.remove(&id);
                    }
                    Asset::Environment => {
                        library.environments.remove(&id);
                        library.environment_sources.remove(&id);
                    }
                    Asset::Image | Asset::Model | Asset::Graph => {}
                }
            }
        }
        let mut changed_keys = HashSet::new();
        let removed_textures: Vec<TextureKey> = library
            .textures
            .keys()
            .filter(|key| !self.live.contains(*key))
            .cloned()
            .collect();
        for key in removed_textures {
            library.textures.remove(&key);
            library.previews.remove(&key);
            library.footprints.remove(&key);
            library.texture_sources.remove(&key);
            changed_keys.insert(key);
        }
        library.resident.retain(&self.live);
        for (key, texture) in self.textures {
            let footprint = texture_footprint(&texture);
            let canonical = self.preview_footprints.remove(&key).unwrap_or(footprint);
            library.footprints.insert(key.clone(), canonical);
            library.textures.insert(key.clone(), texture);
            if self.previews.contains(&key) {
                library.previews.insert(key.clone());
            } else {
                library.previews.remove(&key);
            }
            library.resident.admit(key.clone(), footprint.1);
            changed_keys.insert(key);
        }
        library
            .previews
            .retain(|key| library.textures.contains_key(key));
        library.texture_sources.extend(self.texture_sources);
        library.environment_sources.extend(self.environment_sources);
        library.descriptors = self.descriptors;
        library.samplers.extend(self.samplers);
        for (id, ready) in self.materials {
            if let Some(record) = library.materials.get_mut(&id) {
                if record.fingerprint == ready.fingerprint {
                    renderer.rebind_material(record.handle, ready.desc);
                    record.entry = ready.entry;
                } else {
                    let handle = renderer.update_material(record.handle, ready.desc);
                    record.handle = handle;
                    record.entry = ready.entry;
                    record.fingerprint = ready.fingerprint;
                }
            } else {
                let handle = renderer.material(ready.desc);
                library.materials.insert(
                    id,
                    MaterialRecord {
                        handle,
                        entry: ready.entry,
                        fingerprint: ready.fingerprint,
                    },
                );
            }
        }
        let required = library.demand.clone();
        let preferred = library.prefetch.clone();
        for key in library.resident.evict_over_budget(&required, &preferred) {
            library.textures.remove(&key);
            library.previews.remove(&key);
            library.texture_sources.remove(&key);
            changed_keys.insert(key);
        }
        let affected: Vec<String> = library
            .materials
            .iter()
            .filter(|(_, record)| {
                image_modes(&record.entry)
                    .into_iter()
                    .any(|(image, color)| {
                        image.is_some_and(|image| {
                            changed_keys.contains(&super::work::texture_key(image, color))
                        })
                    })
            })
            .map(|(id, _)| id.clone())
            .collect();
        if !affected.is_empty() {
            let descriptors = library.descriptors.clone();
            let textures = library.textures.clone();
            let fallback = library.fallback();
            let srgb = fallback.srgb.clone();
            let linear = fallback.linear.clone();
            let mut samplers = std::mem::take(&mut library.samplers);
            for id in affected {
                let record = library
                    .materials
                    .get(&id)
                    .expect("an affected material stays held by the library");
                let desc = describe_material(
                    &record.entry,
                    &descriptors,
                    |image, color| {
                        textures
                            .get(&super::work::texture_key(image, color))
                            .cloned()
                    },
                    (&srgb, &linear),
                    |described| match samplers.get(&described) {
                        Some(sampler) => sampler.clone(),
                        None => {
                            let sampler = renderer.sampler(described);
                            samplers.insert(described, sampler.clone());
                            sampler
                        }
                    },
                )
                .expect("a committed material describes its textures from the library");
                renderer.rebind_material(record.handle, desc);
            }
            library.samplers = samplers;
        }
        for (id, record) in self.meshes {
            if let Some(previous) = library.meshes.insert(id, record)
                && let Some(mesh) = previous.mesh
            {
                retired.push(Retired::Mesh(mesh));
            }
        }
        library.skins.extend(self.skins);
        library.animations.extend(self.animations);
        library.sounds.extend(self.sounds);
        library.environments.extend(self.environments);
        library.ledger = self.ledger;
        library
            .dependencies
            .apply(std::mem::take(&mut self.dependencies));
        if let Some(scene) = self.scene.take() {
            library.scene = Some(scene);
        }
        let mut sources = self.sources.unwrap_or_default();
        sources.retain(&library.dependencies.file_set());
        library.sources = sources;
        library.retired.extend(retired);
        Refresh {
            changed: self.changed,
            errors: self.errors,
        }
    }

    pub(super) fn abort(self, renderer: &mut Renderer) {
        for (_, record) in self.meshes {
            if let Some(mesh) = record.mesh {
                renderer.retire_mesh(mesh);
            }
        }
    }

    fn progress(
        &mut self,
        library: &Library,
        renderer: &mut Renderer,
        budget: u64,
    ) -> Result<bool, RenderFailure> {
        self.settle_environments(renderer);
        if self.progress_texture(renderer, budget)? {
            return Ok(true);
        }
        if self.progress_mesh(renderer) {
            return Ok(true);
        }
        if self.progress_environment(renderer, budget) {
            return Ok(true);
        }
        let drained = self.queued_textures.is_empty() && self.uploads.is_empty();
        let item = if drained {
            let textures = &self.textures;
            let ledger = &self.ledger;
            self.queued_materials
                .pop_front_if(|item| ready(textures, library, ledger, item))
        } else {
            None
        };
        if let Some(item) = item {
            self.commit_material(library, renderer, item);
            self.items += 1;
            return Ok(true);
        }
        if drained
            && self.done
            && let Some(item) = self.queued_materials.pop_front()
        {
            let message = absent_texture(&self.faulted, &item.entry);
            self.changed.insert(ReferenceKind::Material, &item.entry.id);
            self.ledger.insert(
                Asset::Material,
                item.entry.id.clone(),
                Entry::failed(item.fingerprint),
            );
            self.errors.push(AssetError {
                kind: "material",
                id: item.entry.id,
                message,
            });
            self.items += 1;
            return Ok(true);
        }
        if let Some(charged) = self.queued_skins.pop_front() {
            let Item::Skin(item) = charged.take() else {
                unreachable!("the skin queue of a batch holds skins")
            };
            self.ledger.insert(
                Asset::Skin,
                item.entry.id.clone(),
                Entry::built(item.fingerprint),
            );
            self.skins.insert(item.entry.id.clone(), item.data);
            self.changed.insert(ReferenceKind::Skin, &item.entry.id);
            self.items += 1;
            return Ok(true);
        }
        if let Some(charged) = self.queued_animations.pop_front() {
            let Item::Animation(item) = charged.take() else {
                unreachable!("the animation queue of a batch holds animations")
            };
            self.ledger.insert(
                Asset::Animation,
                item.entry.id.clone(),
                Entry::built(item.fingerprint),
            );
            self.animations
                .insert(item.entry.id.clone(), Arc::clone(&item.clip));
            self.changed
                .insert(ReferenceKind::Animation, &item.entry.id);
            self.items += 1;
            return Ok(true);
        }
        if let Some(charged) = self.queued_sounds.pop_front() {
            let Item::Sound(item) = charged.take() else {
                unreachable!("the sound queue of a batch holds sounds")
            };
            self.ledger.insert(
                Asset::Sound,
                item.entry.id.clone(),
                Entry::built(item.fingerprint),
            );
            self.sounds.insert(item.entry.id.clone(), item.source);
            self.changed.insert(ReferenceKind::Sound, &item.entry.id);
            self.items += 1;
            return Ok(true);
        }
        Ok(false)
    }

    fn progress_mesh(&mut self, renderer: &mut Renderer) -> bool {
        let Some(charged) = self.queued_meshes.pop_front() else {
            return false;
        };
        let Item::Mesh(item) = charged.take() else {
            unreachable!("the mesh queue of a batch holds meshes")
        };
        self.commit_mesh(renderer, item);
        self.items += 1;
        true
    }

    fn progress_environment(&mut self, renderer: &mut Renderer, budget: u64) -> bool {
        let Some(charged) = self.queued_environments.front() else {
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
            .queued_environments
            .pop_front()
            .expect("a measured environment queue holds its environment");
        let Item::Environment(item) = charged.take() else {
            unreachable!("the environment queue of a batch holds environments")
        };
        self.changed
            .insert(ReferenceKind::Environment, &item.entry.id);
        self.submit_environment(renderer, item);
        self.charge(cost);
        true
    }

    fn start_texture_uploads(&mut self, renderer: &Renderer) {
        while self.uploads.len() < TEXTURE_UPLOAD_LIMIT {
            let Some(charged) = self.queued_textures.pop_front() else {
                break;
            };
            let (label, width, height, mip_levels, format, usages, order) = match &charged.item {
                Item::Preview(item) => {
                    let mut usages = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST;
                    if item.generate_mips {
                        usages |= TextureUsages::RENDER_ATTACHMENT;
                    }
                    (
                        item.key.0.clone(),
                        item.width,
                        item.height,
                        item.mip_levels,
                        item.format,
                        usages,
                        item.priority_order(),
                    )
                }
                Item::Texture(item) => {
                    let mut usages = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST;
                    if item.generate_mips {
                        usages |= TextureUsages::RENDER_ATTACHMENT;
                    }
                    (
                        item.key.0.clone(),
                        item.width,
                        item.height,
                        item.mip_levels,
                        item.format,
                        usages,
                        item.priority_order(),
                    )
                }
                _ => unreachable!("the texture queue of a batch holds textures"),
            };
            let texture = renderer.texture(&label, width, height, mip_levels, format, usages);
            self.uploads.push_back(TextureUpload {
                charged,
                texture,
                order,
                order_at: 0,
                row: 0,
            });
        }
    }

    fn progress_texture(
        &mut self,
        renderer: &mut Renderer,
        budget: u64,
    ) -> Result<bool, RenderFailure> {
        self.start_texture_uploads(renderer);
        loop {
            let count = self.uploads.len();
            if count == 0 {
                break;
            }
            let mut wrote = false;
            for _ in 0..count {
                let mut upload = self
                    .uploads
                    .pop_front()
                    .expect("a nonempty upload queue holds its upload");
                let generate_mips = match &upload.charged.item {
                    Item::Preview(item) => item.generate_mips,
                    Item::Texture(item) => item.generate_mips,
                    _ => unreachable!("the texture queue of a batch holds textures"),
                };
                if upload.order_at < upload.order.len() {
                    let level = upload.order[upload.order_at];
                    let held_rows = upload.texture.level_row_count(level);
                    let row_bytes = upload.texture.level_row_bytes(level);
                    let remaining = budget.saturating_sub(self.spent);
                    let rows = (remaining / row_bytes.max(1))
                        .max(1)
                        .min(u64::from(held_rows - upload.row))
                        .min(u64::from(TEXTURE_CHUNK_ROWS)) as u32;
                    let start = (u64::from(upload.row) * row_bytes) as usize;
                    let end = start + (u64::from(rows) * row_bytes) as usize;
                    let data = match &upload.charged.item {
                        Item::Preview(item) => item.level(level),
                        Item::Texture(item) => item.level(level),
                        _ => unreachable!("the texture queue of a batch holds textures"),
                    };
                    renderer.write_texture_rows(
                        &upload.texture,
                        level,
                        upload.row,
                        rows,
                        &data[start..end],
                    );
                    self.spent = self.spent.saturating_add(u64::from(rows) * row_bytes);
                    upload.row += rows;
                    if upload.row == held_rows {
                        upload.order_at += 1;
                        upload.row = 0;
                    }
                    wrote = true;
                }
                if upload.order_at >= upload.order.len() {
                    self.finish_texture(renderer, upload, generate_mips)?;
                    return Ok(true);
                }
                self.uploads.push_back(upload);
            }
            if !wrote || self.spent >= budget {
                break;
            }
        }
        Ok(false)
    }

    fn finish_texture(
        &mut self,
        renderer: &mut Renderer,
        upload: TextureUpload,
        generate_mips: bool,
    ) -> Result<(), RenderFailure> {
        let texture = upload.texture;
        if generate_mips {
            renderer.generate_mips(&texture)?;
        }
        match upload.charged.take() {
            Item::Preview(item) => {
                self.ledger.insert(
                    Asset::Image,
                    item.key.0.clone(),
                    Entry::built(item.fingerprint),
                );
                let footprint = super::stream::footprint(
                    item.full_width,
                    item.full_height,
                    item.full_mip_levels,
                    item.full_format,
                );
                self.preview_footprints.insert(item.key.clone(), footprint);
                self.previews.insert(item.key.clone());
                self.textures.insert(item.key, texture);
            }
            Item::Texture(item) => {
                self.ledger.insert(
                    Asset::Image,
                    item.key.0.clone(),
                    Entry::built(item.fingerprint),
                );
                self.previews.remove(&item.key);
                self.preview_footprints.remove(&item.key);
                self.texture_sources.insert(item.key.clone(), item.clone());
                self.textures.insert(item.key, texture);
            }
            _ => unreachable!("the texture queue of a batch holds textures"),
        }
        self.items += 1;
        Ok(())
    }

    fn submit_environment(&mut self, renderer: &mut Renderer, item: PreparedEnvironment) {
        let sampler = self.sampler(renderer, super::environment_sampler_desc());
        let (panorama, background, atmosphere) = match item.data.as_ref() {
            EnvironmentData::Empty => {
                let radiance = super::empty_texture(renderer, &item.entry.id);
                let panorama =
                    super::empty_texture(renderer, &format!("{}.panorama", item.entry.id));
                self.ledger.insert(
                    Asset::Environment,
                    item.entry.id.clone(),
                    Entry::built(item.fingerprint),
                );
                self.environment_sources.insert(
                    item.entry.id.clone(),
                    EnvironmentSource {
                        capture: item.entry.capture(),
                        data: Arc::clone(&item.data),
                    },
                );
                self.environments.insert(
                    item.entry.id.clone(),
                    EnvironmentRecord {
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
            EnvironmentData::Atmosphere(held) => match renderer.atmosphere(held) {
                Ok(panoramas) => (panoramas.radiance, panoramas.background, Some(*held)),
                Err(failure) => {
                    self.ledger.insert(
                        Asset::Environment,
                        item.entry.id.clone(),
                        Entry::failed(item.fingerprint),
                    );
                    self.errors.push(AssetError {
                        kind: "environment",
                        id: item.entry.id,
                        message: failure.to_string(),
                    });
                    return;
                }
            },
        };
        let request = renderer.bake(&panorama, &sampler);
        self.pending.push(PendingEnvironment {
            id: item.entry.id.clone(),
            fingerprint: item.fingerprint,
            request,
            panorama: background,
            sampler,
            atmosphere,
            capture: item.entry.capture(),
            source: Arc::clone(&item.data),
        });
    }

    fn settle_environments(&mut self, renderer: &mut Renderer) {
        let mut held = Vec::with_capacity(self.pending.len());
        for mut pending in std::mem::take(&mut self.pending) {
            let baked = match renderer.take_baked(&mut pending.request) {
                Ok(Some(baked)) => baked,
                Ok(None) => {
                    held.push(pending);
                    continue;
                }
                Err(failure) => {
                    self.ledger.insert(
                        Asset::Environment,
                        pending.id.clone(),
                        Entry::failed(pending.fingerprint),
                    );
                    self.errors.push(AssetError {
                        kind: "environment",
                        id: pending.id,
                        message: failure.to_string(),
                    });
                    continue;
                }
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
            self.ledger.insert(
                Asset::Environment,
                pending.id.clone(),
                Entry::built(pending.fingerprint),
            );
            self.environment_sources.insert(
                pending.id.clone(),
                EnvironmentSource {
                    capture: pending.capture,
                    data: Arc::clone(&pending.source),
                },
            );
            self.environments.insert(
                pending.id,
                EnvironmentRecord {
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

    fn commit_material(&mut self, library: &Library, renderer: &Renderer, item: PreparedMaterial) {
        let id = item.entry.id.clone();
        match self.material_desc(library, renderer, &item.entry) {
            Ok(desc) => {
                self.ledger
                    .insert(Asset::Material, id.clone(), Entry::built(item.fingerprint));
                self.materials.insert(
                    id,
                    ReadyMaterial {
                        desc,
                        entry: item.entry,
                        fingerprint: item.fingerprint,
                    },
                );
            }
            Err(message) => {
                self.ledger
                    .insert(Asset::Material, id.clone(), Entry::failed(item.fingerprint));
                self.errors.push(AssetError {
                    kind: "material",
                    id,
                    message,
                });
            }
        }
    }

    fn commit_mesh(&mut self, renderer: &mut Renderer, item: PreparedMesh) {
        let positions = Arc::from(
            item.data
                .vertices()
                .iter()
                .map(|vertex| vertex.position)
                .collect::<Vec<_>>(),
        );
        let indices = Arc::from(item.data.shape_indices());
        let mesh = renderer.upload_mesh(&item.data);
        let id = item.entry.id;
        match mesh {
            Ok(mesh) => {
                self.uploading.push(mesh);
                self.ledger
                    .insert(Asset::Mesh, id.clone(), Entry::built(item.fingerprint));
                self.meshes.insert(
                    id.clone(),
                    MeshRecord {
                        mesh: Some(mesh),
                        positions,
                        indices,
                        cooked: Some(Arc::clone(&item.data)),
                        shape: OnceLock::new(),
                    },
                );
            }
            Err(error) => {
                self.ledger
                    .insert(Asset::Mesh, id.clone(), Entry::failed(item.fingerprint));
                self.errors.push(AssetError {
                    kind: "mesh",
                    id: id.clone(),
                    message: error.to_string(),
                });
            }
        }
        self.changed.insert(ReferenceKind::Mesh, &id);
    }

    fn material_desc(
        &mut self,
        library: &Library,
        renderer: &Renderer,
        entry: &MaterialEntry,
    ) -> Result<MaterialDesc, String> {
        let descriptors = &self.descriptors;
        let staged = &self.textures;
        let resident = &library.textures;
        let fallback = library.fallback();
        let srgb = fallback.srgb.clone();
        let linear = fallback.linear.clone();
        let samplers = &mut self.samplers;
        describe_material(
            entry,
            descriptors,
            |id, color| {
                let key = super::work::texture_key(id, color);
                staged.get(&key).or_else(|| resident.get(&key)).cloned()
            },
            (&srgb, &linear),
            |described| match samplers.get(&described) {
                Some(sampler) => sampler.clone(),
                None => {
                    let sampler = renderer.sampler(described);
                    samplers.insert(described, sampler.clone());
                    sampler
                }
            },
        )
    }

    fn sampler(&mut self, renderer: &Renderer, desc: SamplerDesc) -> Sampler {
        if let Some(sampler) = self.samplers.get(&desc) {
            return sampler.clone();
        }
        let sampler = renderer.sampler(desc);
        self.samplers.insert(desc, sampler.clone());
        sampler
    }

    pub(super) fn salvage(mut self) -> Salvaged {
        let mut salvaged = Salvaged::default();
        let mut texture_keys = HashSet::new();
        for charged in self
            .uploads
            .drain(..)
            .map(|upload| upload.charged)
            .chain(self.queued_textures.drain(..))
        {
            let Item::Texture(item) = charged.take() else {
                continue;
            };
            if texture_keys.insert(item.key.clone()) {
                salvaged.textures.push(SalvagedTexture {
                    key: item.key.clone(),
                    source: item,
                });
            }
        }
        for key in std::mem::take(&mut self.textures).into_keys() {
            if let Some(source) = self.texture_sources.remove(&key)
                && texture_keys.insert(key.clone())
            {
                salvaged.textures.push(SalvagedTexture { key, source });
            }
        }
        let mut mesh_ids = HashSet::new();
        for charged in self.queued_meshes.drain(..) {
            let Item::Mesh(item) = charged.take() else {
                unreachable!("the mesh queue of a batch holds meshes")
            };
            if mesh_ids.insert(item.entry.id.clone()) {
                salvaged.meshes.push(SalvagedMesh {
                    id: item.entry.id,
                    fingerprint: item.fingerprint,
                    cooked: item.data,
                });
            }
        }
        for (id, mut record) in std::mem::take(&mut self.meshes) {
            let Some(cooked) = record.cooked.take() else {
                continue;
            };
            let fingerprint = self
                .ledger
                .get(Asset::Mesh, &id)
                .map_or_else(Digest::default, |entry| entry.fingerprint);
            if mesh_ids.insert(id.clone()) {
                salvaged.meshes.push(SalvagedMesh {
                    id,
                    fingerprint,
                    cooked,
                });
            }
        }
        let mut environment_ids = HashSet::new();
        for charged in self.queued_environments.drain(..) {
            let Item::Environment(item) = charged.take() else {
                unreachable!("the environment queue of a batch holds environments")
            };
            if environment_ids.insert(item.entry.id.clone()) {
                salvaged.environments.push(SalvagedEnvironment {
                    id: item.entry.id.clone(),
                    fingerprint: item.fingerprint,
                    capture: item.entry.capture(),
                    source: item.data,
                });
            }
        }
        for pending in std::mem::take(&mut self.pending) {
            if environment_ids.insert(pending.id.clone()) {
                salvaged.environments.push(SalvagedEnvironment {
                    id: pending.id,
                    fingerprint: pending.fingerprint,
                    capture: pending.capture,
                    source: pending.source,
                });
            }
        }
        for id in std::mem::take(&mut self.environments).into_keys() {
            let Some(source) = self.environment_sources.remove(&id) else {
                continue;
            };
            if environment_ids.insert(id.clone()) {
                let fingerprint = self
                    .ledger
                    .get(Asset::Environment, &id)
                    .map_or_else(Digest::default, |entry| entry.fingerprint);
                salvaged.environments.push(SalvagedEnvironment {
                    id,
                    fingerprint,
                    capture: source.capture,
                    source: source.data,
                });
            }
        }
        salvaged
    }
}

#[derive(Default)]
pub(super) struct Salvaged {
    pub(super) textures: Vec<SalvagedTexture>,
    pub(super) meshes: Vec<SalvagedMesh>,
    pub(super) environments: Vec<SalvagedEnvironment>,
}

pub(super) struct SalvagedTexture {
    pub(super) key: TextureKey,
    pub(super) source: PreparedTexture,
}

pub(super) struct SalvagedMesh {
    pub(super) id: String,
    pub(super) fingerprint: Digest,
    pub(super) cooked: Arc<dome_render::CookedMesh>,
}

pub(super) struct SalvagedEnvironment {
    pub(super) id: String,
    pub(super) fingerprint: Digest,
    pub(super) capture: bool,
    pub(super) source: Arc<EnvironmentData>,
}

pub(super) fn describe_material(
    entry: &MaterialEntry,
    descriptors: &HashMap<String, SamplerDesc>,
    mut texture: impl FnMut(&str, ColorSpace) -> Option<Texture>,
    placeholders: (&Texture, &Texture),
    mut sampler: impl FnMut(SamplerDesc) -> Sampler,
) -> Result<MaterialDesc, String> {
    let asset = &entry.asset;
    let mut desc = MaterialDesc::from_factors(asset.factors);
    for (slot, held) in dome_material::TextureSlot::ALL
        .into_iter()
        .zip(asset.textures())
    {
        let Some(held) = held else {
            continue;
        };
        let id = held.image.as_str();
        let described = descriptors.get(id).copied().ok_or_else(|| {
            format!("the material samples the image {id}, which the scene holds no sampler of")
        })?;
        let color = slot.color_space();
        let held_texture = texture(id, color).unwrap_or_else(|| match color {
            ColorSpace::Srgb => placeholders.0.clone(),
            ColorSpace::Linear => placeholders.1.clone(),
        });
        let image = MaterialImage::new(held_texture, sampler(described))
            .coordinate(held.coordinate)
            .transform(held.transform);
        desc = desc.image(slot, image);
    }
    Ok(desc)
}

fn ready(
    textures: &HashMap<TextureKey, Texture>,
    library: &Library,
    ledger: &Ledger,
    item: &PreparedMaterial,
) -> bool {
    image_modes(&item.entry).into_iter().all(|(id, color)| {
        id.is_none_or(|id| {
            let key = super::work::texture_key(id, color);
            textures.contains_key(&key)
                || (ledger
                    .get(Asset::Image, id)
                    .is_some_and(|held| held.outcome == Outcome::Built)
                    && library.textures.contains_key(&key))
        })
    })
}

fn absent_texture(faults: &BTreeMap<String, String>, entry: &MaterialEntry) -> String {
    let failed = image_modes(entry)
        .into_iter()
        .filter_map(|(id, _)| id)
        .find_map(|id| faults.get(id).map(|reason| (id, reason)));
    match failed {
        Some((id, reason)) => format!("samples the image {id}, which {reason}"),
        None => String::from("samples an image the batch installs no texture of"),
    }
}
