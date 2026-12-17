use super::AssetError;
use super::codec::{
    decode_image as decode_cached_image, decode_panorama, decode_sound, encode_image,
    encode_panorama, encode_sound, environment_key, image_key, mesh_key, sound_key,
};
use super::prepare::{
    Models, SharedModels, animation_data, animation_fingerprint, decode_image, environment_data,
    environment_fingerprint, image_fingerprint, image_source, material_fingerprint, mesh_data,
    mesh_fingerprint, skin_data, skin_fingerprint, sound_data, sound_fingerprint,
};
use super::work::{
    Asset, AssetKey, Counters, DependencyChanges, Entry, EnvironmentData, Event, ImageWork, Item,
    Job, JobMode, Ledger, Manifest, Outcome, PreparedAnimation, PreparedEnvironment,
    PreparedMaterial, PreparedMesh, PreparedSkin, PreparedSound, PreparedTexture, Removed, Window,
    Work, image_modes, measure, texture_format, texture_key,
};
use crate::cache::CookStore;
use crate::digest::Digest;
use crate::source::Sources;
use dome_audio::Source;
use dome_image::Spaces;
use dome_render::CookedMesh;
use dome_scene::EnvironmentSource;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, mpsc};
use std::thread;

pub(super) fn stream(
    generation: u64,
    job: Job,
    latest: &AtomicU64,
    window: &Arc<Window>,
    events: &Sender<(u64, Event)>,
) {
    let (work, sources, files) = match job.mode.clone() {
        JobMode::Scan => {
            let (manifest, work, sources, files) = scan(&job);
            if !alive(generation, latest) {
                return;
            }
            if events
                .send((generation, Event::Manifest(Box::new(manifest))))
                .is_err()
            {
                return;
            }
            (work, sources, files)
        }
        JobMode::Incremental(affected) => {
            let (manifest, work, sources, files) = scan_incremental(&job, &affected);
            if !alive(generation, latest) {
                return;
            }
            if events
                .send((generation, Event::Manifest(Box::new(manifest))))
                .is_err()
            {
                return;
            }
            (work, sources, files)
        }
        JobMode::Images(images) => {
            let files = job.sources.paths().into_iter().collect::<BTreeSet<_>>();
            (
                images.into_iter().map(Work::Image).collect::<Vec<_>>(),
                job.sources.clone(),
                files,
            )
        }
    };
    let session = Session {
        scene: job.scene.as_ref(),
        sources,
        models: Arc::new(SharedModels::new()),
        limit: job.limit,
        compression: job.compression,
        cache: job.cache.clone(),
        counters: Arc::clone(&job.counters),
    };
    if !execute(generation, &work, &session, latest, window, events) {
        return;
    }
    let _ = events.send((
        generation,
        Event::Done {
            sources: session.sources,
            files,
        },
    ));
}

struct Session<'a> {
    scene: &'a dome_scene::Scene,
    sources: Sources,
    models: Arc<SharedModels>,
    limit: dome_image::DecodeLimit,
    compression: dome_render::Compression,
    cache: Option<Arc<CookStore>>,
    counters: Arc<Counters>,
}

enum TaskResult {
    Fault(Box<Event>),
    Items(Vec<Item>),
}

fn execute(
    generation: u64,
    work: &[Work],
    session: &Session<'_>,
    latest: &AtomicU64,
    window: &Arc<Window>,
    events: &Sender<(u64, Event)>,
) -> bool {
    if work.is_empty() {
        return true;
    }
    let count = thread::available_parallelism()
        .map_or(1, |held| held.get())
        .min(work.len())
        .max(1);
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let (sender, receiver) = mpsc::channel::<(usize, TaskResult)>();
    let mut ordered: Vec<Option<TaskResult>> = (0..work.len()).map(|_| None).collect();
    let mut next_emit = 0usize;
    let mut ok = true;
    thread::scope(|scope| {
        for _ in 0..count {
            let sender = sender.clone();
            let next = &next;
            let stop = &stop;
            scope.spawn(move || {
                loop {
                    if stop.load(Ordering::SeqCst) || !alive(generation, latest) {
                        break;
                    }
                    let at = next.fetch_add(1, Ordering::SeqCst);
                    if at >= work.len() {
                        break;
                    }
                    let result = decode_work(&work[at], session);
                    if sender.send((at, result)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(sender);
        while next_emit < work.len() && ok {
            if !alive(generation, latest) {
                ok = false;
                break;
            }
            let (at, result) = match receiver.recv() {
                Ok(held) => held,
                Err(_) => {
                    ok = false;
                    break;
                }
            };
            ordered[at] = Some(result);
            while next_emit < work.len() {
                let Some(result) = ordered[next_emit].take() else {
                    break;
                };
                if !deliver(generation, result, latest, window, events) {
                    ok = false;
                    break;
                }
                next_emit += 1;
            }
        }
        stop.store(true, Ordering::SeqCst);
    });
    ok && next_emit == work.len()
}

fn deliver(
    generation: u64,
    result: TaskResult,
    latest: &AtomicU64,
    window: &Arc<Window>,
    events: &Sender<(u64, Event)>,
) -> bool {
    match result {
        TaskResult::Fault(event) => emit(generation, *event, events),
        TaskResult::Items(items) => items
            .into_iter()
            .all(|item| ready(generation, item, latest, window, events)),
    }
}

fn decode_work(work: &Work, session: &Session<'_>) -> TaskResult {
    let mut sources = session.sources.clone();
    let mut models = Models::shared(session.scene, Arc::clone(&session.models));
    match work {
        Work::Image(image) => decode_image_work(image, session, &mut models, &mut sources),
        Work::Mesh { entry, fingerprint } => {
            let key = mesh_key(*fingerprint);
            let cached = session
                .cache
                .as_ref()
                .and_then(|cache| cache.load(key))
                .and_then(|bytes| CookedMesh::from_bytes(&bytes).ok());
            let data = if let Some(data) = cached {
                session.counters.hit();
                data
            } else {
                session.counters.miss();
                let data = match mesh_data(entry, &mut models, &mut sources) {
                    Ok(data) => data,
                    Err(message) => {
                        return TaskResult::Fault(Box::new(fault(
                            "mesh",
                            &entry.id,
                            message,
                            Asset::Mesh,
                            *fingerprint,
                        )));
                    }
                };
                if let Some(error) = save_cache(
                    session,
                    key,
                    &data.to_bytes(),
                    "mesh",
                    &entry.id,
                    Asset::Mesh,
                    *fingerprint,
                ) {
                    return error;
                }
                data
            };
            TaskResult::Items(vec![Item::Mesh(PreparedMesh {
                entry: entry.clone(),
                fingerprint: *fingerprint,
                data: Arc::new(data),
            })])
        }
        Work::Skin { entry, fingerprint } => {
            session.counters.miss();
            let prepared = match models.load(entry.asset.model_of().as_str(), &mut sources) {
                Ok(model) => skin_data(entry, model),
                Err(message) => Err(message),
            };
            let data = match prepared {
                Ok(data) => data,
                Err(message) => {
                    return TaskResult::Fault(Box::new(fault(
                        "skin",
                        &entry.id,
                        message,
                        Asset::Skin,
                        *fingerprint,
                    )));
                }
            };
            TaskResult::Items(vec![Item::Skin(PreparedSkin {
                entry: entry.clone(),
                fingerprint: *fingerprint,
                data,
            })])
        }
        Work::Animation { entry, fingerprint } => {
            session.counters.miss();
            let prepared = match models.load(entry.asset.model_of().as_str(), &mut sources) {
                Ok(model) => animation_data(entry, model),
                Err(message) => Err(message),
            };
            let clip = match prepared {
                Ok(clip) => clip,
                Err(message) => {
                    return TaskResult::Fault(Box::new(fault(
                        "animation",
                        &entry.id,
                        message,
                        Asset::Animation,
                        *fingerprint,
                    )));
                }
            };
            TaskResult::Items(vec![Item::Animation(PreparedAnimation {
                entry: entry.clone(),
                fingerprint: *fingerprint,
                clip,
            })])
        }
        Work::Sound { entry, fingerprint } => {
            let cacheable = !entry.stream;
            let key = sound_key(*fingerprint);
            let cached = cacheable
                .then(|| {
                    session
                        .cache
                        .as_ref()
                        .and_then(|cache| cache.load(key))
                        .and_then(|bytes| decode_sound(&bytes))
                })
                .flatten();
            let source = if let Some(source) = cached {
                session.counters.hit();
                source
            } else {
                session.counters.miss();
                let source = match sound_data(session.scene, entry, &mut sources) {
                    Ok(source) => source,
                    Err(message) => {
                        return TaskResult::Fault(Box::new(fault(
                            "sound",
                            &entry.id,
                            message,
                            Asset::Sound,
                            *fingerprint,
                        )));
                    }
                };
                if cacheable
                    && let Source::Decoded(sound) = &source
                    && let Some(error) = save_cache(
                        session,
                        key,
                        &encode_sound(sound),
                        "sound",
                        &entry.id,
                        Asset::Sound,
                        *fingerprint,
                    )
                {
                    return error;
                }
                source
            };
            TaskResult::Items(vec![Item::Sound(PreparedSound {
                entry: entry.clone(),
                fingerprint: *fingerprint,
                source,
            })])
        }
        Work::Environment { entry, fingerprint } => {
            let cacheable = matches!(entry.source, EnvironmentSource::Panorama(_));
            let key = environment_key(*fingerprint);
            let requested = session.limit.extent();
            let cached = cacheable
                .then(|| {
                    session
                        .cache
                        .as_ref()
                        .and_then(|cache| cache.load(key))
                        .and_then(|bytes| decode_panorama(&bytes, requested))
                })
                .flatten();
            let data = if let Some(panorama) = cached {
                session.counters.hit();
                EnvironmentData::Panorama(panorama)
            } else {
                session.counters.miss();
                let data = match environment_data(session.scene, entry, &mut sources, session.limit)
                {
                    Ok(data) => data,
                    Err(message) => {
                        return TaskResult::Fault(Box::new(fault(
                            "environment",
                            &entry.id,
                            message,
                            Asset::Environment,
                            *fingerprint,
                        )));
                    }
                };
                if cacheable
                    && let EnvironmentData::Panorama(panorama) = &data
                    && let Some(error) = save_cache(
                        session,
                        key,
                        &encode_panorama(requested, panorama),
                        "environment",
                        &entry.id,
                        Asset::Environment,
                        *fingerprint,
                    )
                {
                    return error;
                }
                data
            };
            TaskResult::Items(vec![Item::Environment(PreparedEnvironment {
                entry: entry.clone(),
                fingerprint: *fingerprint,
                data: Arc::new(data),
            })])
        }
    }
}

fn decode_image_work(
    image: &ImageWork,
    session: &Session<'_>,
    models: &mut Models<'_>,
    sources: &mut Sources,
) -> TaskResult {
    let ImageWork {
        id,
        fingerprint,
        spaces,
    } = image;
    let id = id.as_str();
    let key = image_key(*fingerprint, *spaces);
    let requested = session.limit.extent();
    let cached = session
        .cache
        .as_ref()
        .and_then(|cache| cache.load(key))
        .and_then(|bytes| decode_cached_image(&bytes, id, *fingerprint, requested));
    let textures = if let Some(textures) = cached {
        session.counters.hit();
        textures
    } else {
        session.counters.miss();
        let entry = session
            .scene
            .image(id)
            .expect("a scanned image keeps the entry its scene holds");
        let mut decoded = match decode_image(
            entry,
            session.scene,
            models,
            sources,
            session.limit,
            *spaces,
        ) {
            Ok(decoded) => decoded,
            Err(message) => {
                return TaskResult::Fault(Box::new(fault(
                    "image",
                    id,
                    message,
                    Asset::Image,
                    *fingerprint,
                )));
            }
        };
        let mut textures = Vec::new();
        for color in spaces.each() {
            let texture = decoded.take(color);
            let format = texture.format();
            let data = texture.shared_levels();
            let mipmapped = entry.sampler.mipmapped();
            let full = dome_render::Texture::full_mip_levels(texture.width(), texture.height());
            let mip_levels = if !mipmapped {
                1
            } else if format.is_compressed() {
                full.min(texture.levels())
            } else {
                full
            };
            let generate_mips = !format.is_compressed() && mip_levels > 1;
            textures.push(PreparedTexture {
                key: texture_key(id, color),
                fingerprint: *fingerprint,
                width: texture.width(),
                height: texture.height(),
                source_format: format,
                format: texture_format(format),
                data,
                mip_levels,
                generate_mips,
            });
        }
        if let Some(error) = save_cache(
            session,
            key,
            &encode_image(requested, &textures),
            "image",
            id,
            Asset::Image,
            *fingerprint,
        ) {
            return error;
        }
        textures
    };
    for texture in &textures {
        if let Some(kind) = texture.source_format.compression() {
            let supported = match kind {
                dome_image::Compression::Bc => session.compression.bc,
                dome_image::Compression::Astc => session.compression.astc,
            };
            if !supported {
                return TaskResult::Fault(Box::new(fault(
                    "image",
                    id,
                    format!(
                        "is stored in a {:?} format the device does not support",
                        texture.source_format
                    ),
                    Asset::Image,
                    *fingerprint,
                )));
            }
        }
    }
    TaskResult::Items(textures.into_iter().map(Item::Texture).collect())
}

fn save_cache(
    session: &Session<'_>,
    key: Digest,
    payload: &[u8],
    kind: &'static str,
    id: &str,
    asset: Asset,
    fingerprint: Digest,
) -> Option<TaskResult> {
    let cache = session.cache.as_ref()?;
    cache
        .store(key, payload)
        .err()
        .map(|message| TaskResult::Fault(Box::new(fault(kind, id, message, asset, fingerprint))))
}

fn alive(generation: u64, latest: &AtomicU64) -> bool {
    generation == latest.load(Ordering::SeqCst)
}

fn emit(generation: u64, event: Event, events: &Sender<(u64, Event)>) -> bool {
    events.send((generation, event)).is_ok()
}

fn ready(
    generation: u64,
    item: Item,
    latest: &AtomicU64,
    window: &Arc<Window>,
    events: &Sender<(u64, Event)>,
) -> bool {
    if !alive(generation, latest) {
        return false;
    }
    let bytes = measure(&item);
    let Some(charged) = window.charge(bytes, item, generation, latest) else {
        return false;
    };
    emit(generation, Event::Ready(charged), events)
}

fn scan(job: &Job) -> (Manifest, Vec<Work>, Sources, BTreeSet<std::path::PathBuf>) {
    let scene = job.scene.as_ref();
    let mut files = BTreeSet::new();
    let mut sources = job.sources.clone();
    let mut models = super::prepare::Models::new(scene);
    let mut faults = Vec::new();
    let mut changes = DependencyChanges::default();

    let mut ledger = Ledger::default();
    let mut samplers = HashMap::new();
    let mut image_fingerprints = HashMap::new();
    let mut stale_images = HashSet::new();
    for entry in scene.images() {
        let mut asset_files = BTreeSet::new();
        let source = image_source(entry, scene, &mut sources, &mut asset_files, &mut models);
        let fingerprint = image_fingerprint(entry, source.as_ref().ok().copied());
        if job
            .ledger
            .get(Asset::Image, &entry.id)
            .is_none_or(|held| held.fingerprint != fingerprint)
        {
            stale_images.insert(entry.id.clone());
        }
        samplers.insert(entry.id.clone(), entry.sampler);
        image_fingerprints.insert(entry.id.clone(), fingerprint);
        files.extend(asset_files.iter().cloned());
        changes.set(
            AssetKey::Image(entry.id.clone()),
            asset_files,
            BTreeSet::new(),
        );
    }

    let mut requests: HashMap<String, Spaces> = HashMap::new();
    let mut materials = Vec::new();
    let mut live = HashSet::new();
    let mut rejected_ids = Vec::new();
    for entry in scene.materials() {
        let mut dependencies = Vec::new();
        let mut missing = None;
        for held in entry.asset.textures().into_iter().flatten() {
            match image_fingerprints.get(held.image.as_str()) {
                Some(fingerprint) => dependencies.push(*fingerprint),
                None => {
                    missing = Some(String::from(held.image.as_str()));
                    break;
                }
            }
        }
        let fingerprint = if missing.is_some() {
            material_fingerprint(entry, &[])
        } else {
            material_fingerprint(entry, &dependencies)
        };
        let deps = image_modes(entry)
            .into_iter()
            .filter_map(|(id, _)| id)
            .map(|id| AssetKey::Image(String::from(id)))
            .collect::<BTreeSet<_>>();
        changes.set(AssetKey::Material(entry.id.clone()), BTreeSet::new(), deps);
        if let Some(held) = job
            .ledger
            .get(Asset::Material, &entry.id)
            .filter(|held| held.fingerprint == fingerprint)
        {
            let mut missing = false;
            for (id, color) in image_modes(entry) {
                let Some(id) = id else {
                    continue;
                };
                let key = texture_key(id, color);
                live.insert(key.clone());
                let stale = stale_images.contains(id);
                let failed = !stale
                    && job
                        .ledger
                        .get(Asset::Image, id)
                        .is_some_and(|held| held.outcome == Outcome::Failed);
                if !failed && (stale || !job.textures.contains(&key)) {
                    requests
                        .entry(String::from(id))
                        .and_modify(|held| *held = held.with(color))
                        .or_insert(Spaces::of(color));
                    missing = true;
                }
            }
            if missing {
                ledger.insert(
                    Asset::Material,
                    entry.id.clone(),
                    Entry::pending(fingerprint),
                );
                materials.push(PreparedMaterial {
                    entry: entry.clone(),
                    fingerprint,
                    rebind: true,
                });
            } else {
                ledger.insert(Asset::Material, entry.id.clone(), held);
            }
            continue;
        }
        let rejected = missing.map(|image| {
            format!(
                "the material {} samples the image {image}, which the scene builds none",
                entry.id,
            )
        });
        match rejected {
            Some(message) => {
                faults.push(fail("material", &entry.id, message));
                rejected_ids.push(entry.id.clone());
                ledger.insert(
                    Asset::Material,
                    entry.id.clone(),
                    Entry::failed(fingerprint),
                );
            }
            None => {
                for (id, color) in image_modes(entry) {
                    let Some(id) = id else {
                        continue;
                    };
                    let key = texture_key(id, color);
                    let stale = stale_images.contains(id);
                    let failed = !stale
                        && job
                            .ledger
                            .get(Asset::Image, id)
                            .is_some_and(|held| held.outcome == Outcome::Failed);
                    if !failed && (stale || !job.textures.contains(&key)) {
                        requests
                            .entry(String::from(id))
                            .and_modify(|held| *held = held.with(color))
                            .or_insert(Spaces::of(color));
                    }
                    live.insert(key);
                }
                materials.push(PreparedMaterial {
                    entry: entry.clone(),
                    fingerprint,
                    rebind: false,
                });
                ledger.insert(
                    Asset::Material,
                    entry.id.clone(),
                    Entry::pending(fingerprint),
                );
            }
        }
    }

    let mut changed_images = HashSet::new();
    let mut work = Vec::new();
    for entry in scene.images() {
        let fingerprint = image_fingerprints[&entry.id];
        let previous = job.ledger.get(Asset::Image, &entry.id);
        let held = if requests.contains_key(&entry.id) {
            if stale_images.contains(&entry.id) {
                changed_images.insert(entry.id.clone());
            }
            Entry::pending(fingerprint)
        } else if let Some(held) = previous {
            held
        } else {
            continue;
        };
        ledger.insert(Asset::Image, entry.id.clone(), held);
        if let Some(spaces) = requests.get(&entry.id).copied() {
            work.push(Work::Image(ImageWork {
                id: entry.id.clone(),
                fingerprint,
                spaces,
            }));
        }
    }

    for entry in scene.meshes() {
        let mut asset_files = BTreeSet::new();
        let model = match entry.asset.geometry() {
            dome_scene::Geometry::Model { model, .. } => models.digest(
                model.as_str(),
                super::prepare::Scope::Geometry,
                &mut sources,
                &mut asset_files,
            ),
            dome_scene::Geometry::Shape(_) | dome_scene::Geometry::Vertices(_) => {
                Ok(crate::digest::Digest::default())
            }
        };
        let fingerprint = mesh_fingerprint(entry, model.as_ref().ok().copied());
        files.extend(asset_files.iter().cloned());
        changes.set(
            AssetKey::Mesh(entry.id.clone()),
            asset_files,
            BTreeSet::new(),
        );
        if let Some(held) = job
            .ledger
            .get(Asset::Mesh, &entry.id)
            .filter(|held| held.fingerprint == fingerprint)
        {
            ledger.insert(Asset::Mesh, entry.id.clone(), held);
            continue;
        }
        ledger.insert(Asset::Mesh, entry.id.clone(), Entry::pending(fingerprint));
        work.push(Work::Mesh {
            entry: entry.clone(),
            fingerprint,
        });
    }

    for entry in scene.skins() {
        let mut asset_files = BTreeSet::new();
        let model = models.digest(
            entry.asset.model_of().as_str(),
            super::prepare::Scope::Geometry,
            &mut sources,
            &mut asset_files,
        );
        let fingerprint = skin_fingerprint(entry, model.as_ref().ok().copied());
        files.extend(asset_files.iter().cloned());
        changes.set(
            AssetKey::Skin(entry.id.clone()),
            asset_files,
            BTreeSet::new(),
        );
        if let Some(held) = job
            .ledger
            .get(Asset::Skin, &entry.id)
            .filter(|held| held.fingerprint == fingerprint)
        {
            ledger.insert(Asset::Skin, entry.id.clone(), held);
            continue;
        }
        ledger.insert(Asset::Skin, entry.id.clone(), Entry::pending(fingerprint));
        work.push(Work::Skin {
            entry: entry.clone(),
            fingerprint,
        });
    }

    for entry in scene.animations() {
        let mut asset_files = BTreeSet::new();
        let model = models.digest(
            entry.asset.model_of().as_str(),
            super::prepare::Scope::Geometry,
            &mut sources,
            &mut asset_files,
        );
        let fingerprint = animation_fingerprint(entry, model.as_ref().ok().copied());
        files.extend(asset_files.iter().cloned());
        changes.set(
            AssetKey::Animation(entry.id.clone()),
            asset_files,
            BTreeSet::new(),
        );
        if let Some(held) = job
            .ledger
            .get(Asset::Animation, &entry.id)
            .filter(|held| held.fingerprint == fingerprint)
        {
            ledger.insert(Asset::Animation, entry.id.clone(), held);
            continue;
        }
        ledger.insert(
            Asset::Animation,
            entry.id.clone(),
            Entry::pending(fingerprint),
        );
        work.push(Work::Animation {
            entry: entry.clone(),
            fingerprint,
        });
    }

    for entry in scene.sounds() {
        let file = scene.asset(&entry.path);
        let mut asset_files = BTreeSet::new();
        asset_files.insert(file.clone());
        files.insert(file.clone());
        let digest = sources.digest(&file);
        let fingerprint = sound_fingerprint(entry, digest.as_ref().ok().copied());
        changes.set(
            AssetKey::Sound(entry.id.clone()),
            asset_files,
            BTreeSet::new(),
        );
        if let Some(held) = job
            .ledger
            .get(Asset::Sound, &entry.id)
            .filter(|held| held.fingerprint == fingerprint)
        {
            ledger.insert(Asset::Sound, entry.id.clone(), held);
            continue;
        }
        ledger.insert(Asset::Sound, entry.id.clone(), Entry::pending(fingerprint));
        work.push(Work::Sound {
            entry: entry.clone(),
            fingerprint,
        });
    }

    for entry in scene.environments() {
        let mut asset_files = BTreeSet::new();
        let digest = match &entry.source {
            EnvironmentSource::Panorama(path) => {
                let file = scene.asset(path);
                asset_files.insert(file.clone());
                files.insert(file.clone());
                sources.digest(&file).ok()
            }
            EnvironmentSource::Atmosphere(_) | EnvironmentSource::Capture => None,
        };
        let fingerprint = environment_fingerprint(entry, digest);
        changes.set(
            AssetKey::Environment(entry.id.clone()),
            asset_files,
            BTreeSet::new(),
        );
        if let Some(held) = job
            .ledger
            .get(Asset::Environment, &entry.id)
            .filter(|held| held.fingerprint == fingerprint)
        {
            ledger.insert(Asset::Environment, entry.id.clone(), held);
            continue;
        }
        ledger.insert(
            Asset::Environment,
            entry.id.clone(),
            Entry::pending(fingerprint),
        );
        work.push(Work::Environment {
            entry: entry.clone(),
            fingerprint,
        });
    }

    let removed = Removed {
        images: absent(job.ledger.ids(Asset::Image), scene.images(), |entry| {
            entry.id.as_str()
        }),
        materials: absent(
            job.ledger.ids(Asset::Material),
            scene.materials(),
            |entry| entry.id.as_str(),
        )
        .into_iter()
        .chain(rejected_ids)
        .collect(),
        meshes: absent(job.ledger.ids(Asset::Mesh), scene.meshes(), |entry| {
            entry.id.as_str()
        }),
        skins: absent(job.ledger.ids(Asset::Skin), scene.skins(), |entry| {
            entry.id.as_str()
        }),
        animations: absent(
            job.ledger.ids(Asset::Animation),
            scene.animations(),
            |entry| entry.id.as_str(),
        ),
        sounds: absent(job.ledger.ids(Asset::Sound), scene.sounds(), |entry| {
            entry.id.as_str()
        }),
        environments: absent(
            job.ledger.ids(Asset::Environment),
            scene.environments(),
            |entry| entry.id.as_str(),
        ),
    };
    for id in &removed.images {
        changes.remove(AssetKey::Image(id.clone()));
    }
    for id in &removed.materials {
        changes.remove(AssetKey::Material(id.clone()));
    }
    for id in &removed.meshes {
        changes.remove(AssetKey::Mesh(id.clone()));
    }
    for id in &removed.skins {
        changes.remove(AssetKey::Skin(id.clone()));
    }
    for id in &removed.animations {
        changes.remove(AssetKey::Animation(id.clone()));
    }
    for id in &removed.sounds {
        changes.remove(AssetKey::Sound(id.clone()));
    }
    for id in &removed.environments {
        changes.remove(AssetKey::Environment(id.clone()));
    }
    let manifest = Manifest {
        scene: Arc::clone(&job.scene),
        dependencies: changes,
        materials,
        ledger,
        samplers,
        live,
        changed_images,
        removed,
        faults,
    };
    (manifest, work, sources, files)
}

fn scan_incremental(
    job: &Job,
    affected: &BTreeSet<AssetKey>,
) -> (Manifest, Vec<Work>, Sources, BTreeSet<std::path::PathBuf>) {
    let scene = job.scene.as_ref();
    let mut files = BTreeSet::new();
    let mut sources = job.sources.clone();
    let mut models = super::prepare::Models::new(scene);
    let mut faults = Vec::new();
    let mut changes = DependencyChanges::default();
    let mut ledger = job.ledger.clone();
    let mut removed = Removed::default();
    let mut live = HashSet::new();
    let mut samplers = HashMap::new();
    let mut stale_images = HashSet::new();
    let mut image_fingerprints: HashMap<String, Digest> = HashMap::new();
    let mut changed_images = HashSet::new();
    let mut requests: HashMap<String, Spaces> = HashMap::new();
    let mut materials = Vec::new();
    let mut work = Vec::new();

    for entry in scene.images() {
        samplers.insert(entry.id.clone(), entry.sampler);
    }
    for entry in scene.materials() {
        for (image, color) in image_modes(entry) {
            if let Some(image) = image {
                live.insert(texture_key(image, color));
            }
        }
    }

    let image_ids = affected
        .iter()
        .filter_map(|key| match key {
            AssetKey::Image(id) => Some(id.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for id in &image_ids {
        let Some(entry) = scene.image(id) else {
            removed.images.push(id.clone());
            ledger.remove(Asset::Image, id);
            changes.remove(AssetKey::Image(id.clone()));
            continue;
        };
        let mut asset_files = BTreeSet::new();
        let source = image_source(entry, scene, &mut sources, &mut asset_files, &mut models);
        let fingerprint = image_fingerprint(entry, source.as_ref().ok().copied());
        if job
            .ledger
            .get(Asset::Image, id)
            .is_none_or(|held| held.fingerprint != fingerprint)
        {
            stale_images.insert(id.clone());
        }
        image_fingerprints.insert(id.clone(), fingerprint);
        files.extend(asset_files.iter().cloned());
        changes.set(AssetKey::Image(id.clone()), asset_files, BTreeSet::new());
    }

    let material_ids = affected
        .iter()
        .filter_map(|key| match key {
            AssetKey::Material(id) => Some(id.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for id in material_ids {
        let Some(entry) = scene.material(&id) else {
            removed.materials.push(id.clone());
            ledger.remove(Asset::Material, &id);
            changes.remove(AssetKey::Material(id));
            continue;
        };
        let mut dependencies = Vec::new();
        let mut missing_image = None;
        for held in entry.asset.textures().into_iter().flatten() {
            let image = held.image.as_str();
            let fingerprint = image_fingerprints.get(image).copied().or_else(|| {
                job.ledger
                    .get(Asset::Image, image)
                    .filter(|_| scene.image(image).is_some())
                    .map(|held| held.fingerprint)
            });
            match fingerprint {
                Some(fingerprint) => dependencies.push(fingerprint),
                None => {
                    missing_image = Some(String::from(image));
                    break;
                }
            }
        }
        let fingerprint = if missing_image.is_some() {
            material_fingerprint(entry, &[])
        } else {
            material_fingerprint(entry, &dependencies)
        };
        let deps = image_modes(entry)
            .into_iter()
            .filter_map(|(image, _)| image)
            .map(|image| AssetKey::Image(String::from(image)))
            .collect::<BTreeSet<_>>();
        changes.set(AssetKey::Material(id.clone()), BTreeSet::new(), deps);
        if let Some(held) = job
            .ledger
            .get(Asset::Material, &id)
            .filter(|held| held.fingerprint == fingerprint)
        {
            let mut missing_texture = false;
            for (image, color) in image_modes(entry) {
                let Some(image) = image else {
                    continue;
                };
                let key = texture_key(image, color);
                let stale = stale_images.contains(image);
                let failed = !stale
                    && job
                        .ledger
                        .get(Asset::Image, image)
                        .is_some_and(|held| held.outcome == Outcome::Failed);
                if !failed && (stale || !job.textures.contains(&key)) {
                    requests
                        .entry(String::from(image))
                        .and_modify(|held| *held = held.with(color))
                        .or_insert(Spaces::of(color));
                    missing_texture = true;
                }
            }
            if missing_texture {
                ledger.insert(Asset::Material, id, Entry::pending(fingerprint));
                materials.push(PreparedMaterial {
                    entry: entry.clone(),
                    fingerprint,
                    rebind: true,
                });
            } else {
                ledger.insert(Asset::Material, id, held);
            }
            continue;
        }
        let rejected = missing_image.map(|image| {
            format!(
                "the material {} samples the image {image}, which the scene builds none",
                entry.id,
            )
        });
        match rejected {
            Some(message) => {
                faults.push(fail("material", &entry.id, message));
                removed.materials.push(id.clone());
                ledger.insert(Asset::Material, id, Entry::failed(fingerprint));
            }
            None => {
                for (image, color) in image_modes(entry) {
                    let Some(image) = image else {
                        continue;
                    };
                    let key = texture_key(image, color);
                    let stale = stale_images.contains(image);
                    let failed = !stale
                        && job
                            .ledger
                            .get(Asset::Image, image)
                            .is_some_and(|held| held.outcome == Outcome::Failed);
                    if !failed && (stale || !job.textures.contains(&key)) {
                        requests
                            .entry(String::from(image))
                            .and_modify(|held| *held = held.with(color))
                            .or_insert(Spaces::of(color));
                    }
                }
                materials.push(PreparedMaterial {
                    entry: entry.clone(),
                    fingerprint,
                    rebind: false,
                });
                ledger.insert(Asset::Material, id, Entry::pending(fingerprint));
            }
        }
    }

    let mut image_work_ids = image_ids.into_iter().collect::<BTreeSet<_>>();
    image_work_ids.extend(requests.keys().cloned());
    for id in image_work_ids {
        let Some(entry) = scene.image(&id) else {
            continue;
        };
        let fingerprint = match image_fingerprints.get(&id).copied() {
            Some(fingerprint) => fingerprint,
            None => match job.ledger.get(Asset::Image, &id) {
                Some(previous) => previous.fingerprint,
                None => {
                    let mut asset_files = BTreeSet::new();
                    let source =
                        image_source(entry, scene, &mut sources, &mut asset_files, &mut models);
                    let fingerprint = image_fingerprint(entry, source.as_ref().ok().copied());
                    if job
                        .ledger
                        .get(Asset::Image, &id)
                        .is_none_or(|held| held.fingerprint != fingerprint)
                    {
                        stale_images.insert(id.clone());
                    }
                    image_fingerprints.insert(id.clone(), fingerprint);
                    files.extend(asset_files.iter().cloned());
                    changes.set(AssetKey::Image(id.clone()), asset_files, BTreeSet::new());
                    fingerprint
                }
            },
        };
        let previous = job.ledger.get(Asset::Image, &id);
        let held = if requests.contains_key(&id) {
            if stale_images.contains(&id) {
                changed_images.insert(id.clone());
            }
            Entry::pending(fingerprint)
        } else if let Some(held) = previous {
            held
        } else {
            continue;
        };
        ledger.insert(Asset::Image, id.clone(), held);
        if let Some(spaces) = requests.get(&id).copied() {
            work.push(Work::Image(ImageWork {
                id,
                fingerprint,
                spaces,
            }));
        }
    }

    let mesh_ids = affected
        .iter()
        .filter_map(|key| match key {
            AssetKey::Mesh(id) => Some(id.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for id in mesh_ids {
        let Some(entry) = scene.mesh(&id) else {
            removed.meshes.push(id.clone());
            ledger.remove(Asset::Mesh, &id);
            changes.remove(AssetKey::Mesh(id));
            continue;
        };
        let mut asset_files = BTreeSet::new();
        let model = match entry.asset.geometry() {
            dome_scene::Geometry::Model { model, .. } => models.digest(
                model.as_str(),
                super::prepare::Scope::Geometry,
                &mut sources,
                &mut asset_files,
            ),
            dome_scene::Geometry::Shape(_) | dome_scene::Geometry::Vertices(_) => {
                Ok(crate::digest::Digest::default())
            }
        };
        let fingerprint = mesh_fingerprint(entry, model.as_ref().ok().copied());
        files.extend(asset_files.iter().cloned());
        changes.set(AssetKey::Mesh(id.clone()), asset_files, BTreeSet::new());
        if let Some(held) = job
            .ledger
            .get(Asset::Mesh, &id)
            .filter(|held| held.fingerprint == fingerprint)
        {
            ledger.insert(Asset::Mesh, id, held);
            continue;
        }
        ledger.insert(Asset::Mesh, id.clone(), Entry::pending(fingerprint));
        work.push(Work::Mesh {
            entry: entry.clone(),
            fingerprint,
        });
    }

    let skin_ids = affected
        .iter()
        .filter_map(|key| match key {
            AssetKey::Skin(id) => Some(id.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for id in skin_ids {
        let Some(entry) = scene.skin(&id) else {
            removed.skins.push(id.clone());
            ledger.remove(Asset::Skin, &id);
            changes.remove(AssetKey::Skin(id));
            continue;
        };
        let mut asset_files = BTreeSet::new();
        let model = models.digest(
            entry.asset.model_of().as_str(),
            super::prepare::Scope::Geometry,
            &mut sources,
            &mut asset_files,
        );
        let fingerprint = skin_fingerprint(entry, model.as_ref().ok().copied());
        files.extend(asset_files.iter().cloned());
        changes.set(AssetKey::Skin(id.clone()), asset_files, BTreeSet::new());
        if let Some(held) = job
            .ledger
            .get(Asset::Skin, &id)
            .filter(|held| held.fingerprint == fingerprint)
        {
            ledger.insert(Asset::Skin, id, held);
            continue;
        }
        ledger.insert(Asset::Skin, id.clone(), Entry::pending(fingerprint));
        work.push(Work::Skin {
            entry: entry.clone(),
            fingerprint,
        });
    }

    let animation_ids = affected
        .iter()
        .filter_map(|key| match key {
            AssetKey::Animation(id) => Some(id.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for id in animation_ids {
        let Some(entry) = scene.animation(&id) else {
            removed.animations.push(id.clone());
            ledger.remove(Asset::Animation, &id);
            changes.remove(AssetKey::Animation(id));
            continue;
        };
        let mut asset_files = BTreeSet::new();
        let model = models.digest(
            entry.asset.model_of().as_str(),
            super::prepare::Scope::Geometry,
            &mut sources,
            &mut asset_files,
        );
        let fingerprint = animation_fingerprint(entry, model.as_ref().ok().copied());
        files.extend(asset_files.iter().cloned());
        changes.set(
            AssetKey::Animation(id.clone()),
            asset_files,
            BTreeSet::new(),
        );
        if let Some(held) = job
            .ledger
            .get(Asset::Animation, &id)
            .filter(|held| held.fingerprint == fingerprint)
        {
            ledger.insert(Asset::Animation, id, held);
            continue;
        }
        ledger.insert(Asset::Animation, id.clone(), Entry::pending(fingerprint));
        work.push(Work::Animation {
            entry: entry.clone(),
            fingerprint,
        });
    }

    let sound_ids = affected
        .iter()
        .filter_map(|key| match key {
            AssetKey::Sound(id) => Some(id.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for id in sound_ids {
        let Some(entry) = scene.sound(&id) else {
            removed.sounds.push(id.clone());
            ledger.remove(Asset::Sound, &id);
            changes.remove(AssetKey::Sound(id));
            continue;
        };
        let file = scene.asset(&entry.path);
        let mut asset_files = BTreeSet::new();
        asset_files.insert(file.clone());
        files.insert(file.clone());
        let digest = sources.digest(&file);
        let fingerprint = sound_fingerprint(entry, digest.as_ref().ok().copied());
        changes.set(AssetKey::Sound(id.clone()), asset_files, BTreeSet::new());
        if let Some(held) = job
            .ledger
            .get(Asset::Sound, &id)
            .filter(|held| held.fingerprint == fingerprint)
        {
            ledger.insert(Asset::Sound, id, held);
            continue;
        }
        ledger.insert(Asset::Sound, id.clone(), Entry::pending(fingerprint));
        work.push(Work::Sound {
            entry: entry.clone(),
            fingerprint,
        });
    }

    let environment_ids = affected
        .iter()
        .filter_map(|key| match key {
            AssetKey::Environment(id) => Some(id.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for id in environment_ids {
        let Some(entry) = scene.environment(&id) else {
            removed.environments.push(id.clone());
            ledger.remove(Asset::Environment, &id);
            changes.remove(AssetKey::Environment(id));
            continue;
        };
        let mut asset_files = BTreeSet::new();
        let digest = match &entry.source {
            EnvironmentSource::Panorama(path) => {
                let file = scene.asset(path);
                asset_files.insert(file.clone());
                files.insert(file.clone());
                sources.digest(&file).ok()
            }
            EnvironmentSource::Atmosphere(_) | EnvironmentSource::Capture => None,
        };
        let fingerprint = environment_fingerprint(entry, digest);
        changes.set(
            AssetKey::Environment(id.clone()),
            asset_files,
            BTreeSet::new(),
        );
        if let Some(held) = job
            .ledger
            .get(Asset::Environment, &id)
            .filter(|held| held.fingerprint == fingerprint)
        {
            ledger.insert(Asset::Environment, id, held);
            continue;
        }
        ledger.insert(Asset::Environment, id.clone(), Entry::pending(fingerprint));
        work.push(Work::Environment {
            entry: entry.clone(),
            fingerprint,
        });
    }

    let manifest = Manifest {
        scene: Arc::clone(&job.scene),
        dependencies: changes,
        materials,
        ledger,
        samplers,
        live,
        changed_images,
        removed,
        faults,
    };
    (manifest, work, sources, files)
}

fn fail(kind: &'static str, id: &str, message: String) -> AssetError {
    AssetError {
        kind,
        id: String::from(id),
        message,
    }
}

fn fault(
    kind: &'static str,
    id: &str,
    message: String,
    asset: Asset,
    fingerprint: Digest,
) -> Event {
    Event::Fault {
        error: fail(kind, id, message),
        asset,
        fingerprint,
    }
}

fn absent<'a, T>(
    held: impl Iterator<Item = &'a String>,
    entries: &[T],
    id: impl Fn(&T) -> &str,
) -> Vec<String> {
    let present = entries
        .iter()
        .map(|entry| String::from(id(entry)))
        .collect::<HashSet<_>>();
    held.filter(|id| !present.contains(*id)).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::super::dependencies::DependencyGraph;
    use super::*;
    use dome_image::DecodeLimit;
    use dome_render::Compression;
    use dome_schema::Registry;
    use std::fs;

    const SCENE: &str = r#"format = "dome_scene"
models = []
images = [
    { id = "a", path = "assets/a.png", min_filter = "linear", mag_filter = "linear", mip_filter = "linear", wrap_u = "repeat", wrap_v = "repeat" },
    { id = "b", path = "assets/b.png", min_filter = "linear", mag_filter = "linear", mip_filter = "linear", wrap_u = "repeat", wrap_v = "repeat" },
]
sounds = []
environments = []
animations = []
graphs = []

[[meshes]]
id = "cube"
shape = "cube"

[[materials]]
id = "ma"
base_color = [1.0, 1.0, 1.0]
alpha = 1.0
alpha_mode = "opaque"
alpha_cutoff = 0.5
metallic = 0.0
roughness = 0.6
normal_scale = 1.0
occlusion_strength = 1.0
emissive = [0.0, 0.0, 0.0]
base_color_image = "a"

[[materials]]
id = "mb"
base_color = [1.0, 1.0, 1.0]
alpha = 1.0
alpha_mode = "opaque"
alpha_cutoff = 0.5
metallic = 0.0
roughness = 0.6
normal_scale = 1.0
occlusion_strength = 1.0
emissive = [0.0, 0.0, 0.0]
base_color_image = "b"

[[nodes]]
id = "camera"
transform = { translation = [0.0, 1.0, 4.0], rotation = [0.0, 0.0, 0.0, 1.0], scale = [1.0, 1.0, 1.0] }
camera = { vertical_fov = 60.0, near = 0.1, far = 1000.0 }
"#;

    fn job(scene: Arc<dome_scene::Scene>, ledger: Ledger, sources: Sources) -> Job {
        Job {
            scene,
            ledger,
            textures: HashSet::new(),
            sources,
            limit: DecodeLimit::of(4096),
            compression: Compression {
                bc: true,
                astc: true,
            },
            cache: None,
            counters: Arc::new(Counters::default()),
            mode: JobMode::Scan,
        }
    }

    #[test]
    fn incremental_scan_only_rebuilds_assets_reached_by_dirty_files() {
        let root =
            std::env::temp_dir().join(format!("dome-incremental-scan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::create_dir_all(root.join("scenes")).unwrap();
        let a = root.join("assets/a.png");
        let b = root.join("assets/b.png");
        fs::write(&a, b"image-a-one").unwrap();
        fs::write(&b, b"image-b-one").unwrap();
        let scene_path = root.join("scenes/main.scene.toml");
        fs::write(&scene_path, SCENE).unwrap();
        let scene = Arc::new(
            dome_scene::Scene::load(&scene_path, &root, Arc::new(Registry::default())).unwrap(),
        );
        let mut initial = job(Arc::clone(&scene), Ledger::default(), Sources::new());
        initial.mode = JobMode::Scan;
        let (manifest, work, sources, _) = scan(&initial);
        assert_eq!(work.len(), 3);
        let mut ledger = Ledger::default();
        for asset in [Asset::Image, Asset::Material, Asset::Mesh] {
            for id in manifest
                .ledger
                .ids(asset)
                .filter(|_| true)
                .cloned()
                .collect::<Vec<_>>()
            {
                let held = manifest
                    .ledger
                    .get(asset, &id)
                    .expect("a scanned asset stays in the ledger");
                ledger.insert(asset, id, Entry::built(held.fingerprint));
            }
        }
        let mut graph = DependencyGraph::default();
        graph.apply(manifest.dependencies.clone());
        fs::write(&a, b"image-a-two").unwrap();
        let dirty = vec![a];
        let mut sources = sources;
        sources.invalidate(&dirty);
        let affected = graph.closure(graph.file_assets(&dirty));
        assert_eq!(
            affected,
            BTreeSet::from([
                AssetKey::Image(String::from("a")),
                AssetKey::Material(String::from("ma")),
            ])
        );
        let mut changed_job = job(Arc::clone(&scene), ledger, sources);
        changed_job.mode = JobMode::Incremental(affected.clone());
        let (manifest, work, _, _) = scan_incremental(&changed_job, &affected);
        assert_eq!(work.len(), 1);
        match &work[0] {
            Work::Image(image) => assert_eq!(image.id, "a"),
            _ => panic!("the incremental scan loads only the dirty image"),
        }
        let material_ids = manifest
            .materials
            .iter()
            .map(|item| item.entry.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(material_ids, ["ma"]);
        assert_eq!(manifest.changed_images, HashSet::from([String::from("a")]));
        assert!(manifest.faults.is_empty());
        assert!(manifest.ledger.get(Asset::Image, "b").is_some());
        assert!(manifest.ledger.get(Asset::Material, "mb").is_some());
        assert!(manifest.removed.images.is_empty());
        assert!(manifest.removed.materials.is_empty());
        let _ = fs::remove_dir_all(&root);
    }
}
