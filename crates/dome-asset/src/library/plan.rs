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
    Asset, Counters, Entry, EnvironmentData, Event, ImageWork, Item, Job, JobMode, Ledger,
    Manifest, Outcome, PreparedAnimation, PreparedEnvironment, PreparedMaterial, PreparedMesh,
    PreparedSkin, PreparedSound, PreparedTexture, Removed, Window, Work, image_modes, measure,
    texture_format, texture_key,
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
                data: Box::new(data),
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
                data,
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

    let mut ledger = Ledger::default();
    let mut samplers = HashMap::new();
    let mut image_fingerprints = HashMap::new();
    let mut stale_images = HashSet::new();
    for entry in scene.images() {
        let source = image_source(entry, scene, &mut sources, &mut files, &mut models);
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
        let model = match entry.asset.geometry() {
            dome_scene::Geometry::Model { model, .. } => models.digest(
                model.as_str(),
                super::prepare::Scope::Geometry,
                &mut sources,
                &mut files,
            ),
            dome_scene::Geometry::Shape(_) | dome_scene::Geometry::Vertices(_) => {
                Ok(crate::digest::Digest::default())
            }
        };
        let fingerprint = mesh_fingerprint(entry, model.as_ref().ok().copied());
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
        let model = models.digest(
            entry.asset.model_of().as_str(),
            super::prepare::Scope::Geometry,
            &mut sources,
            &mut files,
        );
        let fingerprint = skin_fingerprint(entry, model.as_ref().ok().copied());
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
        let model = models.digest(
            entry.asset.model_of().as_str(),
            super::prepare::Scope::Geometry,
            &mut sources,
            &mut files,
        );
        let fingerprint = animation_fingerprint(entry, model.as_ref().ok().copied());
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
        files.insert(file.clone());
        let digest = sources.digest(&file);
        let fingerprint = sound_fingerprint(entry, digest.as_ref().ok().copied());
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
        let digest = match &entry.source {
            EnvironmentSource::Panorama(path) => {
                let file = scene.asset(path);
                files.insert(file.clone());
                sources.digest(&file).ok()
            }
            EnvironmentSource::Atmosphere(_) | EnvironmentSource::Capture => None,
        };
        let fingerprint = environment_fingerprint(entry, digest);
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

    let manifest = Manifest {
        materials,
        ledger,
        samplers,
        live,
        changed_images,
        removed: Removed {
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
        },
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
