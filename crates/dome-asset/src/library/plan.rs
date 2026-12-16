use super::AssetError;
use super::prepare::{
    animation_data, animation_fingerprint, decode_image, environment_data, environment_fingerprint,
    image_fingerprint, image_source, material_fingerprint, mesh_data, mesh_fingerprint, skin_data,
    skin_fingerprint, sound_data, sound_fingerprint,
};
use super::work::{
    Asset, Decode, Entry, Event, ImageWork, Item, Job, Ledger, Manifest, Outcome,
    PreparedAnimation, PreparedEnvironment, PreparedMaterial, PreparedMesh, PreparedSkin,
    PreparedSound, PreparedTexture, Removed, Window, Work, image_modes, measure, texture_format,
    texture_key,
};
use crate::digest::Digest;
use dome_image::Spaces;
use dome_scene::EnvironmentSource;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc::Sender};

pub(super) fn stream(
    generation: u64,
    job: Job,
    latest: &AtomicU64,
    window: &Arc<Window>,
    events: &Sender<(u64, Event)>,
) {
    let (manifest, work, mut decode) = scan(&job);
    if !alive(generation, latest) {
        return;
    }
    if events
        .send((generation, Event::Manifest(Box::new(manifest))))
        .is_err()
    {
        return;
    }
    for item in work {
        if !alive(generation, latest) {
            return;
        }
        match item {
            Work::Image(image) => {
                if !stream_image(generation, image, &mut decode, latest, window, events) {
                    return;
                }
            }
            Work::Mesh { entry, fingerprint } => {
                let prepared = mesh_data(&entry, &mut decode.models, &mut decode.sources);
                let data = match prepared {
                    Ok(data) => data,
                    Err(message) => {
                        if !emit(
                            generation,
                            fault("mesh", &entry.id, message, Asset::Mesh, fingerprint),
                            events,
                        ) {
                            return;
                        }
                        continue;
                    }
                };
                if !ready(
                    generation,
                    Item::Mesh(PreparedMesh {
                        entry,
                        fingerprint,
                        data,
                    }),
                    latest,
                    window,
                    events,
                ) {
                    return;
                }
            }
            Work::Skin { entry, fingerprint } => {
                let prepared = decode
                    .models
                    .load(entry.asset.model_of().as_str(), &mut decode.sources)
                    .and_then(|model| skin_data(&entry, model));
                let data = match prepared {
                    Ok(data) => data,
                    Err(message) => {
                        if !emit(
                            generation,
                            fault("skin", &entry.id, message, Asset::Skin, fingerprint),
                            events,
                        ) {
                            return;
                        }
                        continue;
                    }
                };
                if !ready(
                    generation,
                    Item::Skin(PreparedSkin {
                        entry,
                        fingerprint,
                        data,
                    }),
                    latest,
                    window,
                    events,
                ) {
                    return;
                }
            }
            Work::Animation { entry, fingerprint } => {
                let prepared = decode
                    .models
                    .load(entry.asset.model_of().as_str(), &mut decode.sources)
                    .and_then(|model| animation_data(&entry, model));
                let clip = match prepared {
                    Ok(clip) => clip,
                    Err(message) => {
                        if !emit(
                            generation,
                            fault(
                                "animation",
                                &entry.id,
                                message,
                                Asset::Animation,
                                fingerprint,
                            ),
                            events,
                        ) {
                            return;
                        }
                        continue;
                    }
                };
                if !ready(
                    generation,
                    Item::Animation(PreparedAnimation {
                        entry,
                        fingerprint,
                        clip,
                    }),
                    latest,
                    window,
                    events,
                ) {
                    return;
                }
            }
            Work::Sound { entry, fingerprint } => {
                let prepared = sound_data(decode.scene, &entry, &mut decode.sources);
                let source = match prepared {
                    Ok(source) => source,
                    Err(message) => {
                        if !emit(
                            generation,
                            fault("sound", &entry.id, message, Asset::Sound, fingerprint),
                            events,
                        ) {
                            return;
                        }
                        continue;
                    }
                };
                if !ready(
                    generation,
                    Item::Sound(PreparedSound {
                        entry,
                        fingerprint,
                        source,
                    }),
                    latest,
                    window,
                    events,
                ) {
                    return;
                }
            }
            Work::Environment { entry, fingerprint } => {
                let scene = decode.scene;
                let limit = decode.limit;
                let prepared = environment_data(scene, &entry, &mut decode.sources, limit);
                let data = match prepared {
                    Ok(data) => data,
                    Err(message) => {
                        if !emit(
                            generation,
                            fault(
                                "environment",
                                &entry.id,
                                message,
                                Asset::Environment,
                                fingerprint,
                            ),
                            events,
                        ) {
                            return;
                        }
                        continue;
                    }
                };
                if !ready(
                    generation,
                    Item::Environment(PreparedEnvironment {
                        entry,
                        fingerprint,
                        data,
                    }),
                    latest,
                    window,
                    events,
                ) {
                    return;
                }
            }
        }
    }
    let _ = events.send((
        generation,
        Event::Done {
            sources: decode.sources,
            files: decode.files,
        },
    ));
}

fn stream_image(
    generation: u64,
    image: ImageWork,
    decode: &mut Decode<'_>,
    latest: &AtomicU64,
    window: &Arc<Window>,
    events: &Sender<(u64, Event)>,
) -> bool {
    let ImageWork {
        id,
        fingerprint,
        spaces,
    } = image;
    let id = id.as_str();
    let scene = decode.scene;
    let limit = decode.limit;
    let entry = scene
        .image(id)
        .expect("a scanned image keeps the entry its scene holds");
    let mut decoded = match decode_image(
        entry,
        scene,
        &mut decode.models,
        &mut decode.sources,
        limit,
        spaces,
    ) {
        Ok(decoded) => decoded,
        Err(message) => {
            return emit(
                generation,
                fault("image", id, message, Asset::Image, fingerprint),
                events,
            );
        }
    };
    for color in spaces.each() {
        let image = decoded.take(color);
        let format = image.format();
        if let Some(kind) = format.compression() {
            let supported = match kind {
                dome_image::Compression::Bc => decode.compression.bc,
                dome_image::Compression::Astc => decode.compression.astc,
            };
            if !supported {
                return emit(
                    generation,
                    fault(
                        "image",
                        id,
                        format!("is stored in a {format:?} format the device does not support"),
                        Asset::Image,
                        fingerprint,
                    ),
                    events,
                );
            }
        }
        let mipmapped = entry.sampler.mipmapped();
        let data = image.shared_levels();
        let full = dome_render::Texture::full_mip_levels(image.width(), image.height());
        let mip_levels = if !mipmapped {
            1
        } else if format.is_compressed() {
            full.min(image.levels())
        } else {
            full
        };
        let generate_mips = !format.is_compressed() && mip_levels > 1;
        let texture = PreparedTexture {
            key: texture_key(id, color),
            fingerprint,
            width: image.width(),
            height: image.height(),
            format: texture_format(format),
            data,
            mip_levels,
            generate_mips,
        };
        if !ready(generation, Item::Texture(texture), latest, window, events) {
            return false;
        }
    }
    true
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

fn scan(job: &Job) -> (Manifest, Vec<Work>, Decode<'_>) {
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
    let decode = Decode {
        models,
        sources,
        files,
        scene,
        limit: job.limit,
        compression: job.compression,
    };
    (manifest, work, decode)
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
