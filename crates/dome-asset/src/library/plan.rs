use super::AssetError;
use super::codec::{
    decode_image as decode_cached_image, decode_panorama, decode_sound, encode_image,
    encode_panorama, encode_sound, environment_key, image_key, mesh_key, sound_key,
};
use super::prepare::{
    Models, SharedModels, animation_data, animation_fingerprint, decode_image, environment_data,
    environment_fingerprint, graph_fingerprint, image_bytes, image_fingerprint, image_source,
    material_fingerprint, mesh_data, mesh_fingerprint, model_fingerprint, skin_data,
    skin_fingerprint, sound_data, sound_fingerprint,
};
use super::work::{
    Asset, AssetKey, Counters, DependencyChanges, Entry, EnvironmentData, Event, ImageStage,
    ImageWork, Item, Job, JobMode, Ledger, Manifest, Outcome, PreparedAnimation,
    PreparedEnvironment, PreparedMaterial, PreparedMesh, PreparedPreview, PreparedSkin,
    PreparedSound, PreparedTexture, Removed, Window, Work, image_modes, measure, texture_format,
    texture_key,
};
use crate::cache::CookStore;
use crate::digest::Digest;
use crate::source::Sources;
use dome_audio::Source;
use dome_image::{ColorSpace, DecodeLimit, Spaces};
use dome_render::CookedMesh;
use dome_scene::EnvironmentSource;
use dome_scene::ImageSource;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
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
        Work::Image(image) => match image.stage {
            ImageStage::Preview => decode_preview_work(image, session, &mut models, &mut sources),
            ImageStage::Full => decode_image_work(image, session, &mut models, &mut sources),
        },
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
        stage: _,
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

const PREVIEW_SIDE: u32 = 256;

fn level_dimensions(width: u32, height: u32, level: u32) -> (u32, u32) {
    ((width >> level).max(1), (height >> level).max(1))
}

fn preview_level(width: u32, height: u32, levels: u32) -> u32 {
    let mut level = 0;
    while level + 1 < levels {
        let (held_width, held_height) = level_dimensions(width, height, level);
        if held_width.max(held_height) <= PREVIEW_SIDE {
            break;
        }
        level += 1;
    }
    level
}

fn decode_preview_work(
    image: &ImageWork,
    session: &Session<'_>,
    models: &mut Models<'_>,
    sources: &mut Sources,
) -> TaskResult {
    let id = image.id.as_str();
    let entry = session
        .scene
        .image(id)
        .expect("a scanned image keeps the entry its scene holds");
    let what = format!("the image {id}");
    let stream_path = match &entry.source {
        ImageSource::Path(path) => {
            let file = session.scene.asset(path);
            let mut head = [0u8; 12];
            let mut handle = match File::open(&file) {
                Ok(handle) => handle,
                Err(error) => {
                    return TaskResult::Fault(Box::new(fault(
                        "image",
                        id,
                        format!(
                            "the asset source {} reads no bytes: {error}",
                            file.display(),
                        ),
                        Asset::Image,
                        image.fingerprint,
                    )));
                }
            };
            let mut filled = 0usize;
            while filled < head.len() {
                match handle.read(&mut head[filled..]) {
                    Ok(0) => break,
                    Ok(read) => filled += read,
                    Err(error) => {
                        return TaskResult::Fault(Box::new(fault(
                            "image",
                            id,
                            format!(
                                "the asset source {} reads no bytes: {error}",
                                file.display(),
                            ),
                            Asset::Image,
                            image.fingerprint,
                        )));
                    }
                }
            }
            dome_image::Images::streams(&head[..filled]).then_some(file)
        }
        ImageSource::Model { .. } => None,
    };
    let (info, bytes) = if let Some(file) = &stream_path {
        let handle = match File::open(file) {
            Ok(handle) => handle,
            Err(error) => {
                return TaskResult::Fault(Box::new(fault(
                    "image",
                    id,
                    format!(
                        "the asset source {} reads no bytes: {error}",
                        file.display(),
                    ),
                    Asset::Image,
                    image.fingerprint,
                )));
            }
        };
        let mut reader = BufReader::with_capacity(64 << 10, handle);
        let info = match dome_image::Images::probe_reader(&mut reader, &what, session.limit) {
            Ok(info) => info,
            Err(message) => {
                return TaskResult::Fault(Box::new(fault(
                    "image",
                    id,
                    message,
                    Asset::Image,
                    image.fingerprint,
                )));
            }
        };
        (info, None)
    } else {
        let bytes = match image_bytes(entry, session.scene, models, sources) {
            Ok(bytes) => bytes,
            Err(message) => {
                return TaskResult::Fault(Box::new(fault(
                    "image",
                    id,
                    message,
                    Asset::Image,
                    image.fingerprint,
                )));
            }
        };
        let info = match dome_image::Images::probe(&bytes, &what, session.limit, image.spaces) {
            Ok(info) => info,
            Err(message) => {
                return TaskResult::Fault(Box::new(fault(
                    "image",
                    id,
                    message,
                    Asset::Image,
                    image.fingerprint,
                )));
            }
        };
        (info, Some(bytes))
    };
    let mipmapped = entry.sampler.mipmapped();
    if let Some(format) = info.format
        && let Some(kind) = format.compression()
    {
        let supported = match kind {
            dome_image::Compression::Bc => session.compression.bc,
            dome_image::Compression::Astc => session.compression.astc,
        };
        if !supported {
            return TaskResult::Fault(Box::new(fault(
                "image",
                id,
                format!("is stored in a {format:?} format the device does not support"),
                Asset::Image,
                image.fingerprint,
            )));
        }
    }
    let mut previews = Vec::new();
    for color in image.spaces.each() {
        let preview = match info.format {
            Some(source_format) => {
                let format = texture_format(source_format);
                let full_mip_levels = if mipmapped { info.levels } else { 1 };
                let level = preview_level(info.width, info.height, info.levels);
                let (first, count, mip_levels) = if mipmapped {
                    let first = level.min(full_mip_levels.saturating_sub(1));
                    (first, full_mip_levels - first, full_mip_levels - first)
                } else {
                    (level, 1, 1)
                };
                let bytes = bytes.as_ref().expect("a compressed image keeps its bytes");
                let mut images = match dome_image::Images::ktx2_levels(
                    bytes,
                    &what,
                    session.limit,
                    image.spaces,
                    first,
                    count,
                ) {
                    Ok(images) => images,
                    Err(message) => {
                        return TaskResult::Fault(Box::new(fault(
                            "image",
                            id,
                            message,
                            Asset::Image,
                            image.fingerprint,
                        )));
                    }
                };
                let decoded = images.take(color);
                PreparedPreview {
                    key: texture_key(id, color),
                    fingerprint: image.fingerprint,
                    width: decoded.width(),
                    height: decoded.height(),
                    format,
                    data: decoded.shared_levels(),
                    mip_levels,
                    generate_mips: false,
                    full_width: info.width,
                    full_height: info.height,
                    full_format: format,
                    full_mip_levels,
                }
            }
            None => {
                let full_source_format = dome_image::PixelFormat::Rgba8 {
                    srgb: matches!(color, ColorSpace::Srgb),
                };
                let full_format = texture_format(full_source_format);
                let (full_width, full_height) =
                    session
                        .limit
                        .resident(info.width, info.height, image.spaces.count(), 4);
                let full_chain = dome_render::Texture::full_mip_levels(full_width, full_height);
                let full_mip_levels = if mipmapped { full_chain } else { 1 };
                let level = preview_level(full_width, full_height, full_chain);
                let (width, height) = level_dimensions(full_width, full_height, level);
                let extent = width.max(height);
                let decoded = if let Some(file) = &stream_path {
                    let handle = match File::open(file) {
                        Ok(handle) => handle,
                        Err(error) => {
                            return TaskResult::Fault(Box::new(fault(
                                "image",
                                id,
                                format!(
                                    "the asset source {} reads no bytes: {error}",
                                    file.display(),
                                ),
                                Asset::Image,
                                image.fingerprint,
                            )));
                        }
                    };
                    let mut reader = BufReader::with_capacity(64 << 10, handle);
                    match dome_image::Images::decode_reader(
                        &mut reader,
                        &what,
                        DecodeLimit::of(extent),
                        image.spaces,
                    ) {
                        Ok(mut images) => images.take(color),
                        Err(message) => {
                            return TaskResult::Fault(Box::new(fault(
                                "image",
                                id,
                                message,
                                Asset::Image,
                                image.fingerprint,
                            )));
                        }
                    }
                } else {
                    let bytes = bytes.as_ref().expect("a raster image keeps its bytes");
                    let mut images = match dome_image::Images::decode(
                        bytes,
                        &what,
                        DecodeLimit::of(extent),
                        image.spaces,
                    ) {
                        Ok(images) => images,
                        Err(message) => {
                            return TaskResult::Fault(Box::new(fault(
                                "image",
                                id,
                                message,
                                Asset::Image,
                                image.fingerprint,
                            )));
                        }
                    };
                    images.take(color)
                };
                if (decoded.width(), decoded.height()) != (width, height) {
                    return TaskResult::Fault(Box::new(fault(
                        "image",
                        id,
                        format!(
                            "decodes a preview of {} by {} where the {level} mip level holds {width} by {height}",
                            decoded.width(),
                            decoded.height(),
                        ),
                        Asset::Image,
                        image.fingerprint,
                    )));
                }
                let mip_levels = if mipmapped {
                    full_mip_levels - level
                } else {
                    1
                };
                PreparedPreview {
                    key: texture_key(id, color),
                    fingerprint: image.fingerprint,
                    width,
                    height,
                    format: full_format,
                    data: decoded.shared_levels(),
                    mip_levels,
                    generate_mips: mipmapped && mip_levels > 1,
                    full_width,
                    full_height,
                    full_format,
                    full_mip_levels,
                }
            }
        };
        previews.push(Item::Preview(preview));
    }
    TaskResult::Items(previews)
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
    let mut animation_fingerprints = HashMap::new();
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
            image_model_deps(entry),
        );
    }

    let mut requests: HashMap<String, Spaces> = HashMap::new();
    let mut changed_models = HashSet::new();
    for entry in scene.models() {
        let mut asset_files = BTreeSet::new();
        let model = models.digest(
            entry.id.as_str(),
            super::prepare::Scope::Geometry,
            &mut sources,
            &mut asset_files,
        );
        let fingerprint = model_fingerprint(entry, model.as_ref().ok().copied());
        files.extend(asset_files.iter().cloned());
        changes.set(
            AssetKey::Model(entry.id.clone()),
            asset_files,
            BTreeSet::new(),
        );
        if job
            .ledger
            .get(Asset::Model, &entry.id)
            .is_none_or(|held| held.fingerprint != fingerprint)
        {
            changed_models.insert(entry.id.clone());
        }
        ledger.insert(Asset::Model, entry.id.clone(), Entry::built(fingerprint));
    }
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
                stage: ImageStage::Full,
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
            model_deps_for_geometry(entry),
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
            model_dependency(entry.asset.model_of().as_str()),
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
        animation_fingerprints.insert(entry.id.clone(), fingerprint);
        files.extend(asset_files.iter().cloned());
        changes.set(
            AssetKey::Animation(entry.id.clone()),
            asset_files,
            model_dependency(entry.asset.model_of().as_str()),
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

    let mut changed_graphs = HashSet::new();
    for entry in scene.graphs() {
        let deps = graph_dependencies(entry);
        let digests: Vec<Digest> = entry
            .asset
            .states()
            .iter()
            .map(|state| {
                animation_fingerprints
                    .get(state.clip().as_str())
                    .copied()
                    .or_else(|| {
                        job.ledger
                            .get(Asset::Animation, state.clip().as_str())
                            .map(|held| held.fingerprint)
                    })
                    .unwrap_or_default()
            })
            .collect();
        let fingerprint = graph_fingerprint(entry, &digests);
        changes.set(AssetKey::Graph(entry.id.clone()), BTreeSet::new(), deps);
        if job
            .ledger
            .get(Asset::Graph, &entry.id)
            .is_none_or(|held| held.fingerprint != fingerprint)
        {
            changed_graphs.insert(entry.id.clone());
        }
        ledger.insert(Asset::Graph, entry.id.clone(), Entry::built(fingerprint));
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
        models: absent(job.ledger.ids(Asset::Model), scene.models(), |entry| {
            entry.id.as_str()
        }),
        graphs: absent(job.ledger.ids(Asset::Graph), scene.graphs(), |entry| {
            entry.id.as_str()
        }),
    };
    for id in &removed.models {
        changed_models.insert(id.clone());
    }
    for id in &removed.graphs {
        changed_graphs.insert(id.clone());
    }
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
    for id in &removed.models {
        changes.remove(AssetKey::Model(id.clone()));
    }
    for id in &removed.graphs {
        changes.remove(AssetKey::Graph(id.clone()));
    }
    changes.prefabs = prefab_dependencies(scene);
    let manifest = Manifest {
        scene: Arc::clone(&job.scene),
        dependencies: changes,
        materials,
        ledger,
        samplers,
        live,
        changed_images,
        changed_models,
        changed_graphs,
        removed,
        faults,
    };
    (manifest, work, sources, files)
}

fn prefab_dependencies(
    scene: &dome_scene::Scene,
) -> BTreeMap<std::path::PathBuf, BTreeSet<AssetKey>> {
    let mut edges: BTreeMap<std::path::PathBuf, BTreeSet<AssetKey>> = BTreeMap::new();
    for (prefab, assets) in scene.prefab_declarations() {
        let file = scene.root().join(prefab);
        for (kind, id) in assets {
            if let Some(key) = AssetKey::from_kind(*kind, id) {
                edges.entry(file.clone()).or_default().insert(key);
            }
        }
    }
    edges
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
    let mut animation_fingerprints: HashMap<String, Digest> = HashMap::new();
    let mut changed_images = HashSet::new();
    let mut changed_models = HashSet::new();
    let mut changed_graphs = HashSet::new();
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

    let model_ids = affected
        .iter()
        .filter_map(|key| match key {
            AssetKey::Model(id) => Some(id.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for id in model_ids {
        let Some(entry) = scene.model(&id) else {
            removed.models.push(id.clone());
            ledger.remove(Asset::Model, &id);
            changes.remove(AssetKey::Model(id.clone()));
            changed_models.insert(id);
            continue;
        };
        let mut asset_files = BTreeSet::new();
        let model = models.digest(
            &id,
            super::prepare::Scope::Geometry,
            &mut sources,
            &mut asset_files,
        );
        let fingerprint = model_fingerprint(entry, model.as_ref().ok().copied());
        files.extend(asset_files.iter().cloned());
        changes.set(AssetKey::Model(id.clone()), asset_files, BTreeSet::new());
        if job
            .ledger
            .get(Asset::Model, &id)
            .is_none_or(|held| held.fingerprint != fingerprint)
        {
            changed_models.insert(id.clone());
        }
        ledger.insert(Asset::Model, id, Entry::built(fingerprint));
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
        changes.set(
            AssetKey::Image(id.clone()),
            asset_files,
            image_model_deps(entry),
        );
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
                    changes.set(
                        AssetKey::Image(id.clone()),
                        asset_files,
                        image_model_deps(entry),
                    );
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
                stage: ImageStage::Full,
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
        changes.set(
            AssetKey::Mesh(id.clone()),
            asset_files,
            model_deps_for_geometry(entry),
        );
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
        changes.set(
            AssetKey::Skin(id.clone()),
            asset_files,
            model_dependency(entry.asset.model_of().as_str()),
        );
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
        animation_fingerprints.insert(id.clone(), fingerprint);
        files.extend(asset_files.iter().cloned());
        changes.set(
            AssetKey::Animation(id.clone()),
            asset_files,
            model_dependency(entry.asset.model_of().as_str()),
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

    let graph_ids = affected
        .iter()
        .filter_map(|key| match key {
            AssetKey::Graph(id) => Some(id.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for id in graph_ids {
        let Some(entry) = scene.graph(&id) else {
            removed.graphs.push(id.clone());
            ledger.remove(Asset::Graph, &id);
            changes.remove(AssetKey::Graph(id.clone()));
            changed_graphs.insert(id);
            continue;
        };
        let deps = graph_dependencies(entry);
        let digests: Vec<Digest> = entry
            .asset
            .states()
            .iter()
            .map(|state| {
                animation_fingerprints
                    .get(state.clip().as_str())
                    .copied()
                    .or_else(|| {
                        ledger
                            .get(Asset::Animation, state.clip().as_str())
                            .map(|held| held.fingerprint)
                    })
                    .unwrap_or_default()
            })
            .collect();
        let fingerprint = graph_fingerprint(entry, &digests);
        changes.set(AssetKey::Graph(id.clone()), BTreeSet::new(), deps);
        if job
            .ledger
            .get(Asset::Graph, &id)
            .is_none_or(|held| held.fingerprint != fingerprint)
        {
            changed_graphs.insert(id.clone());
        }
        ledger.insert(Asset::Graph, id, Entry::built(fingerprint));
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

    changes.prefabs = prefab_dependencies(scene);
    let manifest = Manifest {
        scene: Arc::clone(&job.scene),
        dependencies: changes,
        materials,
        ledger,
        samplers,
        live,
        changed_images,
        changed_models,
        changed_graphs,
        removed,
        faults,
    };
    (manifest, work, sources, files)
}

fn model_dependency(model: &str) -> BTreeSet<AssetKey> {
    BTreeSet::from([AssetKey::Model(String::from(model))])
}

fn image_model_deps(entry: &dome_scene::ImageEntry) -> BTreeSet<AssetKey> {
    match &entry.source {
        dome_scene::ImageSource::Model { model, .. } => model_dependency(model.as_str()),
        dome_scene::ImageSource::Path(_) => BTreeSet::new(),
    }
}

fn model_deps_for_geometry(entry: &dome_scene::MeshEntry) -> BTreeSet<AssetKey> {
    match entry.asset.geometry() {
        dome_scene::Geometry::Model { model, .. } => model_dependency(model.as_str()),
        dome_scene::Geometry::Shape(_) | dome_scene::Geometry::Vertices(_) => BTreeSet::new(),
    }
}

fn graph_dependencies(entry: &dome_scene::GraphEntry) -> BTreeSet<AssetKey> {
    entry
        .asset
        .states()
        .iter()
        .map(|state| AssetKey::Animation(String::from(state.clip().as_str())))
        .collect()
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

    const MODEL: &str = r#"{
        "asset": { "version": "2.0" },
        "buffers": [],
        "images": [{ "uri": "embedded.png" }]
    }"#;

    const PREFAB: &str = r#"format = "dome_prefab"
models = [{ id = "m", path = "assets/model.gltf" }]
images = [{ id = "tex", model = "m", image = 0, min_filter = "linear", mag_filter = "linear", mip_filter = "linear", wrap_u = "repeat", wrap_v = "repeat" }]
sounds = []
environments = []
meshes = [{ id = "shape", shape = "cube" }]
materials = [{ id = "mat", base_color = [1.0, 1.0, 1.0], alpha = 1.0, alpha_mode = "opaque", alpha_cutoff = 0.5, metallic = 0.0, roughness = 0.6, normal_scale = 1.0, occlusion_strength = 1.0, emissive = [0.0, 0.0, 0.0], base_color_image = "tex" }]
animations = [{ id = "anim", model = "m", animation = 0, targets = ["target"] }]
graphs = [{ id = "graph", entry = "idle", states = [{ id = "idle", clip = "anim", speed = 1.0, looped = true }], transitions = [] }]

[[nodes]]
id = "target"
"#;

    const PREFAB_SCENE: &str = r#"format = "dome_scene"
models = []
images = [{ id = "other", path = "assets/b.png", min_filter = "linear", mag_filter = "linear", mip_filter = "linear", wrap_u = "repeat", wrap_v = "repeat" }]
sounds = []
environments = []
meshes = []
materials = []
animations = []
graphs = []

[[nodes]]
id = "hero"
prefab = "prefabs/unit.prefab.toml"

[[nodes]]
id = "camera"
camera = { vertical_fov = 60.0, near = 0.1, far = 1000.0 }
"#;

    fn complete_ledger(ledger: &mut Ledger) {
        for asset in [
            Asset::Image,
            Asset::Material,
            Asset::Mesh,
            Asset::Skin,
            Asset::Animation,
            Asset::Sound,
            Asset::Environment,
            Asset::Model,
            Asset::Graph,
        ] {
            let ids: Vec<String> = ledger.ids(asset).cloned().collect();
            for id in ids {
                let held = ledger
                    .get(asset, &id)
                    .expect("a scanned asset stays in the ledger");
                ledger.insert(asset, id, Entry::built(held.fingerprint));
            }
        }
    }

    fn ktx2_bc1_srgb(width: u32, height: u32) -> Vec<u8> {
        const MAGIC: [u8; 12] = [
            0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A,
        ];
        let levels = 32 - width.max(height).leading_zeros();
        let mut data = Vec::new();
        for level in 0..levels {
            let level_width = (width >> level).max(1);
            let level_height = (height >> level).max(1);
            let blocks = level_width.div_ceil(4) * level_height.div_ceil(4);
            data.push(vec![(level + 1) as u8; (blocks * 8) as usize]);
        }
        let mut held = MAGIC.to_vec();
        held.extend_from_slice(&132u32.to_le_bytes());
        held.extend_from_slice(&1u32.to_le_bytes());
        held.extend_from_slice(&width.to_le_bytes());
        held.extend_from_slice(&height.to_le_bytes());
        held.extend_from_slice(&0u32.to_le_bytes());
        held.extend_from_slice(&0u32.to_le_bytes());
        held.extend_from_slice(&1u32.to_le_bytes());
        held.extend_from_slice(&levels.to_le_bytes());
        held.extend_from_slice(&0u32.to_le_bytes());
        held.extend_from_slice(&0u32.to_le_bytes());
        held.extend_from_slice(&0u32.to_le_bytes());
        held.extend_from_slice(&0u32.to_le_bytes());
        held.extend_from_slice(&0u32.to_le_bytes());
        held.extend_from_slice(&0u64.to_le_bytes());
        held.extend_from_slice(&0u64.to_le_bytes());
        let base = 80 + levels as usize * 24;
        let mut offset = base as u64;
        for level in &data {
            held.extend_from_slice(&offset.to_le_bytes());
            held.extend_from_slice(&(level.len() as u64).to_le_bytes());
            held.extend_from_slice(&0u64.to_le_bytes());
            offset += level.len() as u64;
        }
        for level in &data {
            held.extend_from_slice(level);
        }
        held
    }

    #[test]
    fn preview_stage_streams_tail_mips_before_full_decode() {
        let root = std::env::temp_dir().join(format!("dome-preview-stream-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::create_dir_all(root.join("scenes")).unwrap();
        let ktx = ktx2_bc1_srgb(512, 512);
        fs::write(root.join("assets/a.ktx2"), &ktx).unwrap();
        let png = dome_image::encode(1024, 512, &vec![255u8; 1024 * 512 * 4]);
        fs::write(root.join("assets/b.png"), &png).unwrap();
        let text = |path: &str| {
            format!(
                "format = \"dome_scene\"\nmodels = []\nsounds = []\nenvironments = []\nanimations = []\ngraphs = []\nmeshes = []\nmaterials = []\nimages = [{{ id = \"img\", path = \"{path}\", min_filter = \"linear\", mag_filter = \"linear\", mip_filter = \"linear\", wrap_u = \"repeat\", wrap_v = \"repeat\" }}]\n[[nodes]]\nid = \"camera\"\ncamera = {{ vertical_fov = 60.0, near = 0.1, far = 1000.0 }}\n"
            )
        };
        let scene_path = root.join("scenes/ktx.scene.toml");
        fs::write(&scene_path, text("assets/a.ktx2")).unwrap();
        let ktx_scene = Arc::new(
            dome_scene::Scene::load(&scene_path, &root, Arc::new(Registry::default())).unwrap(),
        );
        let session = Session {
            scene: &ktx_scene,
            sources: Sources::new(),
            models: Arc::new(SharedModels::new()),
            limit: dome_image::DecodeLimit::of(4096),
            compression: Compression {
                bc: true,
                astc: true,
            },
            cache: None,
            counters: Arc::new(Counters::default()),
        };
        let work = ImageWork {
            id: String::from("img"),
            fingerprint: Digest::of(&ktx),
            spaces: Spaces::SRGB,
            stage: ImageStage::Preview,
        };
        let mut sources = Sources::new();
        let mut models = Models::shared(session.scene, Arc::clone(&session.models));
        let TaskResult::Items(items) =
            decode_preview_work(&work, &session, &mut models, &mut sources)
        else {
            panic!("the ktx2 preview decodes");
        };
        assert_eq!(items.len(), 1);
        let Item::Preview(preview) = &items[0] else {
            panic!("the preview stage emits a preview");
        };
        assert_eq!((preview.width, preview.height), (256, 256));
        assert_eq!(preview.full_width, 512);
        assert_eq!(preview.full_height, 512);
        assert_eq!(preview.mip_levels, 9);
        assert_eq!(preview.data.len(), 9);
        assert_eq!(preview.data[0][0], 2, "the preview starts at mip level one");
        assert_eq!(preview.data[8].len(), 8, "the tail keeps the one block mip");
        assert_eq!(preview.priority_order(), (0..9).rev().collect::<Vec<_>>());
        let full_work = ImageWork {
            stage: ImageStage::Full,
            ..work.clone()
        };
        let TaskResult::Items(items) =
            decode_image_work(&full_work, &session, &mut models, &mut sources)
        else {
            panic!("the ktx2 full image decodes");
        };
        let Item::Texture(texture) = &items[0] else {
            panic!("the full stage emits a texture");
        };
        assert_eq!((texture.width, texture.height), (512, 512));
        assert_eq!(texture.mip_levels, 10);
        assert_eq!(
            texture.data[0].len(),
            128 * 128 * 8,
            "compressed level stays packed"
        );
        assert_eq!(texture.data[0][0], 1);

        let png_path = root.join("scenes/png.scene.toml");
        fs::write(&png_path, text("assets/b.png")).unwrap();
        let png_scene = Arc::new(
            dome_scene::Scene::load(&png_path, &root, Arc::new(Registry::default())).unwrap(),
        );
        let session = Session {
            scene: &png_scene,
            ..session
        };
        let work = ImageWork {
            id: String::from("img"),
            fingerprint: Digest::of(&png),
            spaces: Spaces::SRGB,
            stage: ImageStage::Preview,
        };
        let mut sources = Sources::new();
        let mut models = Models::shared(session.scene, Arc::clone(&session.models));
        let TaskResult::Items(items) =
            decode_preview_work(&work, &session, &mut models, &mut sources)
        else {
            panic!("the raster preview decodes");
        };
        let Item::Preview(preview) = &items[0] else {
            panic!("the raster preview stage emits a preview");
        };
        assert_eq!((preview.width, preview.height), (256, 128));
        assert_eq!(preview.full_width, 1024);
        assert_eq!(preview.full_height, 512);
        assert_eq!(preview.mip_levels, 9);
        assert!(preview.generate_mips);
        assert_eq!(preview.data.len(), 1);
        assert_eq!(preview.data[0].len(), 256 * 128 * 4);
        assert_eq!(preview.priority_order(), [0]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn model_and_graph_edges_rebuild_only_affected_assets() {
        let root =
            std::env::temp_dir().join(format!("dome-model-graph-scan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::create_dir_all(root.join("scenes")).unwrap();
        fs::create_dir_all(root.join("prefabs")).unwrap();
        let model = root.join("assets/model.gltf");
        let embedded = root.join("assets/embedded.png");
        let other = root.join("assets/b.png");
        fs::write(&model, MODEL).unwrap();
        fs::write(&embedded, dome_image::encode(1, 1, &[255, 0, 0, 255])).unwrap();
        fs::write(&other, dome_image::encode(1, 1, &[0, 255, 0, 255])).unwrap();
        fs::write(root.join("prefabs/unit.prefab.toml"), PREFAB).unwrap();
        let scene_path = root.join("scenes/main.scene.toml");
        fs::write(&scene_path, PREFAB_SCENE).unwrap();
        let scene = Arc::new(
            dome_scene::Scene::load(&scene_path, &root, Arc::new(Registry::default())).unwrap(),
        );
        let mut initial = job(Arc::clone(&scene), Ledger::default(), Sources::new());
        initial.mode = JobMode::Scan;
        let (manifest, _, mut sources, _) = scan(&initial);
        let faults: Vec<String> = manifest.faults.iter().map(ToString::to_string).collect();
        assert!(faults.is_empty(), "{faults:?}");
        let mut graph = DependencyGraph::default();
        graph.apply(manifest.dependencies.clone());
        let mut ledger = manifest.ledger.clone();
        complete_ledger(&mut ledger);
        let model_key = AssetKey::Model(String::from("m"));
        let graph_key = AssetKey::Graph(String::from("hero_graph"));
        let image_key = AssetKey::Image(String::from("tex"));
        let animation_key = AssetKey::Animation(String::from("hero_anim"));
        let affected = graph.closure(BTreeSet::from([model_key.clone()]));
        assert!(affected.contains(&model_key));
        assert!(affected.contains(&image_key));
        assert!(affected.contains(&animation_key));
        assert!(affected.contains(&graph_key));
        assert!(affected.contains(&AssetKey::Material(String::from("mat"))));
        assert!(!affected.contains(&AssetKey::Image(String::from("other"))));
        assert!(manifest.changed_models.contains("m"));
        assert!(manifest.changed_graphs.contains("hero_graph"));

        let mut changed = MODEL.to_string();
        changed.push('\n');
        fs::write(&model, changed).unwrap();
        let dirty = vec![model.clone()];
        sources.invalidate(&dirty);
        let seeds = graph.file_assets(&dirty);
        assert!(seeds.contains(&model_key));
        assert!(seeds.contains(&AssetKey::Image(String::from("tex"))));
        let affected = graph.closure(seeds);
        let mut changed_job = job(Arc::clone(&scene), ledger.clone(), sources.clone());
        changed_job.mode = JobMode::Incremental(affected.clone());
        let (mut incremental, work, _, _) = scan_incremental(&changed_job, &affected);
        assert_eq!(
            work.len(),
            3,
            "the dirty model rebuilds its image and both animation entries"
        );
        assert!(incremental.changed_models.contains("m"));
        incremental.changed_models.remove("m");
        assert!(incremental.changed_graphs.contains("hero_graph"));
        assert!(!work.iter().any(|held| match held {
            Work::Image(image) => image.id == "other",
            _ => false,
        }));
        assert!(
            work.iter()
                .any(|held| matches!(held, Work::Image(image) if image.id == "tex"))
        );
        assert!(
            work.iter().any(
                |held| matches!(held, Work::Animation { entry, .. } if entry.id == "hero_anim")
            )
        );
        assert!(!work.iter().any(|held| matches!(held, Work::Mesh { .. })));
        assert!(
            incremental
                .materials
                .iter()
                .any(|item| item.entry.id == "mat")
        );
        assert!(incremental.removed.images.is_empty());
        let graph_affected = graph.closure(BTreeSet::from([graph_key.clone()]));
        assert_eq!(graph_affected, BTreeSet::from([graph_key.clone()]));
        let mut graph_job = job(Arc::clone(&scene), ledger, sources);
        graph_job.mode = JobMode::Incremental(graph_affected.clone());
        let (graph_manifest, graph_work, _, _) = scan_incremental(&graph_job, &graph_affected);
        assert!(
            graph_work.is_empty(),
            "a pure graph entry change decodes no asset pixels"
        );
        assert!(
            !graph_manifest.changed_graphs.contains("hero_graph"),
            "an unchanged graph keeps its ledger fingerprint"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prefab_file_edges_rebuild_only_assets_the_prefab_declares() {
        let root = std::env::temp_dir().join(format!("dome-prefab-scan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::create_dir_all(root.join("scenes")).unwrap();
        fs::create_dir_all(root.join("prefabs")).unwrap();
        fs::write(root.join("assets/model.gltf"), MODEL).unwrap();
        fs::write(
            root.join("assets/embedded.png"),
            dome_image::encode(1, 1, &[255, 0, 0, 255]),
        )
        .unwrap();
        fs::write(
            root.join("assets/b.png"),
            dome_image::encode(1, 1, &[0, 255, 0, 255]),
        )
        .unwrap();
        let prefab_path = root.join("prefabs/unit.prefab.toml");
        fs::write(&prefab_path, PREFAB).unwrap();
        let scene_path = root.join("scenes/main.scene.toml");
        fs::write(&scene_path, PREFAB_SCENE).unwrap();
        let scene = Arc::new(
            dome_scene::Scene::load(&scene_path, &root, Arc::new(Registry::default())).unwrap(),
        );
        let declared = scene.prefab_declarations();
        assert!(
            declared.contains_key(std::path::Path::new("prefabs/unit.prefab.toml")),
            "{declared:?}"
        );
        let mut initial = job(Arc::clone(&scene), Ledger::default(), Sources::new());
        initial.mode = JobMode::Scan;
        let (manifest, _, mut sources, _) = scan(&initial);
        let faults: Vec<String> = manifest.faults.iter().map(ToString::to_string).collect();
        assert!(faults.is_empty(), "{faults:?}");
        let mut graph = DependencyGraph::default();
        graph.apply(manifest.dependencies.clone());
        let mut ledger = manifest.ledger.clone();
        complete_ledger(&mut ledger);
        let dirty = vec![prefab_path.clone()];
        assert!(graph.knows(&prefab_path));
        let seeds = graph.file_assets(&dirty);
        for key in [
            AssetKey::Model(String::from("m")),
            AssetKey::Image(String::from("tex")),
            AssetKey::Mesh(String::from("shape")),
            AssetKey::Material(String::from("mat")),
            AssetKey::Animation(String::from("hero_anim")),
            AssetKey::Graph(String::from("hero_graph")),
        ] {
            assert!(seeds.contains(&key), "{key:?}");
        }
        assert!(!seeds.contains(&AssetKey::Image(String::from("other"))));
        let affected = graph.closure(seeds);
        assert!(affected.contains(&AssetKey::Material(String::from("mat"))));
        assert!(!affected.contains(&AssetKey::Image(String::from("other"))));
        let changed_prefab = PREFAB.replace("roughness = 0.6", "roughness = 0.5");
        fs::write(&prefab_path, &changed_prefab).unwrap();
        let path = scene_path.clone();
        let fresh =
            Arc::new(dome_scene::Scene::load(&path, &root, Arc::new(Registry::default())).unwrap());
        let difference = scene.diff(&fresh);
        assert!(
            difference.touches(dome_scene::ReferenceKind::Material, "mat"),
            "a prefab asset change reports its material"
        );
        assert!(
            !difference.touches(dome_scene::ReferenceKind::Image, "other"),
            "a prefab asset change leaves unrelated assets alone"
        );
        sources.invalidate(&dirty);
        let mut changed = job(fresh, ledger, sources);
        changed.mode = JobMode::Incremental(affected.clone());
        let (incremental, work, _, _) = scan_incremental(&changed, &affected);
        assert!(
            work.iter()
                .any(|held| matches!(held, Work::Image(image) if image.id == "tex"))
        );
        assert!(!work.iter().any(|held| match held {
            Work::Image(image) => image.id == "other",
            _ => false,
        }));
        assert!(
            incremental
                .materials
                .iter()
                .any(|item| item.entry.id == "mat" && !item.rebind)
        );
        assert!(incremental.removed.materials.is_empty());
        let edges = graph.closure(graph.file_assets(&dirty));
        assert_eq!(edges, affected);
        let _ = fs::remove_dir_all(&root);
    }
}
