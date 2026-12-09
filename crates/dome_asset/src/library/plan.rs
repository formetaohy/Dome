use super::AssetError;
use super::placeholder;
use super::prepare::{
    animation_data, animation_fingerprint, atmosphere_fingerprint, decode_image, environment_data,
    environment_fingerprint, image_fingerprint, image_source, material_fingerprint, mesh_data,
    mesh_fingerprint, skin_data, skin_fingerprint, sound_data, sound_fingerprint,
    validate_material,
};
use super::work::{
    Decode, Event, Item, Job, Manifest, PreparedAnimation, PreparedEnvironment, PreparedMaterial,
    PreparedMesh, PreparedSkin, PreparedSound, PreparedTexture, Removed, Window, Work, image_modes,
    measure, texture_key,
};
use dome_image::{ColorSpace, mip_chain};
use dome_scene::EnvironmentSource;
use dome_scene::ImageSource;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc::Sender};

const COLOR_SPACES: [ColorSpace; 2] = [ColorSpace::Srgb, ColorSpace::Linear];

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
            Work::Image { id, colors } => {
                stream_image(
                    generation,
                    &id,
                    &colors,
                    &mut decode,
                    latest,
                    window,
                    events,
                );
            }
            Work::Mesh { entry, fingerprint } => {
                let prepared = mesh_data(&entry, &mut decode.models, &mut decode.sources);
                let data = match prepared {
                    Ok(data) => data,
                    Err(message) => {
                        if !emit(
                            generation,
                            Event::Fault(fail("mesh", &entry.id, message)),
                            events,
                        ) {
                            return;
                        }
                        placeholder::mesh()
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
                            Event::Fault(fail("skin", &entry.id, message)),
                            events,
                        ) {
                            return;
                        }
                        placeholder::skin(&entry)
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
                            Event::Fault(fail("animation", &entry.id, message)),
                            events,
                        ) {
                            return;
                        }
                        placeholder::animation(decode.scene, &entry)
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
                            Event::Fault(fail("sound", &entry.id, message)),
                            events,
                        ) {
                            return;
                        }
                        placeholder::sound()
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
                let prepared = environment_data(decode.scene, &entry, &mut decode.sources);
                let data = match prepared {
                    Ok(data) => data,
                    Err(message) => {
                        if !emit(
                            generation,
                            Event::Fault(fail("environment", &entry.id, message)),
                            events,
                        ) {
                            return;
                        }
                        placeholder::environment()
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
    id: &str,
    colors: &[ColorSpace],
    decode: &mut Decode<'_>,
    latest: &AtomicU64,
    window: &Arc<Window>,
    events: &Sender<(u64, Event)>,
) -> bool {
    let entry = decode
        .scene
        .image(id)
        .expect("a scanned image keeps the entry its scene holds");
    let decoded = decode_image(entry, decode.scene, &mut decode.models, &mut decode.sources);
    let bytes = match decoded {
        Ok(bytes) => bytes,
        Err(message) => {
            if !emit(generation, Event::Fault(fail("image", id, message)), events) {
                return false;
            }
            placeholder::image()
        }
    };
    let mipmapped = entry.sampler.mipmapped();
    for color in COLOR_SPACES {
        if !colors.contains(&color) {
            continue;
        }
        let texture = PreparedTexture {
            key: texture_key(id, color),
            width: bytes.width,
            height: bytes.height,
            levels: levels(&bytes, color, mipmapped),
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
    let mut uses: HashMap<(String, u32), usize> = HashMap::new();
    let mut models = super::prepare::Models::new(scene, HashMap::new());
    let mut faults = Vec::new();

    let mut images = HashMap::new();
    let mut samplers = HashMap::new();
    let mut changed_images = HashSet::new();
    for entry in scene.images() {
        let source = image_source(entry, scene, &mut sources, &mut files, &mut models);
        let fingerprint = image_fingerprint(entry, source.as_ref().ok().copied());
        if job.fingerprints.images.get(&entry.id).copied() != Some(fingerprint) {
            changed_images.insert(entry.id.clone());
        }
        samplers.insert(entry.id.clone(), entry.sampler);
        images.insert(entry.id.clone(), fingerprint);
    }

    let mut requests: HashMap<String, HashSet<ColorSpace>> = HashMap::new();
    let mut materials = Vec::new();
    let mut live = HashSet::new();
    for entry in scene.materials() {
        let mut dependencies = Vec::new();
        let mut missing = None;
        for held in entry.asset.textures().into_iter().flatten() {
            match images.get(held.image.as_str()) {
                Some(fingerprint) => dependencies.push(*fingerprint),
                None => {
                    missing = Some(String::from(held.image.as_str()));
                    break;
                }
            }
        }
        let fingerprint = material_fingerprint(entry, &dependencies);
        if job.fingerprints.materials.get(&entry.id).copied() == Some(fingerprint) {
            for (id, color) in image_modes(entry) {
                if let Some(id) = id {
                    live.insert(texture_key(id, color));
                }
            }
            continue;
        }
        let rejected = match missing {
            Some(image) => Some(format!(
                "the material {} samples the image {image}, which the scene builds none",
                entry.id,
            )),
            None => validate_material(entry).err(),
        };
        match rejected {
            Some(message) => {
                faults.push(fail("material", &entry.id, message));
                materials.push(PreparedMaterial {
                    entry: placeholder::material(entry),
                    fingerprint,
                });
            }
            None => {
                for (id, color) in image_modes(entry) {
                    let Some(id) = id else {
                        continue;
                    };
                    let key = texture_key(id, color);
                    if changed_images.contains(id) || !job.textures.contains(&key) {
                        requests.entry(String::from(id)).or_default().insert(color);
                    }
                    live.insert(key);
                }
                materials.push(PreparedMaterial {
                    entry: entry.clone(),
                    fingerprint,
                });
            }
        }
    }

    let mut work = Vec::new();
    for entry in scene.images() {
        let Some(colors) = requests.get(&entry.id) else {
            continue;
        };
        if let ImageSource::Model { model, image } = &entry.source {
            *uses
                .entry((String::from(model.as_str()), *image))
                .or_insert(0) += 1;
        }
        work.push(Work::Image {
            id: entry.id.clone(),
            colors: colors.iter().copied().collect(),
        });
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
        let previous = job.fingerprints.meshes.get(&entry.id).copied();
        if previous == Some(fingerprint) {
            continue;
        }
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
        let previous = job.fingerprints.skins.get(&entry.id).copied();
        if previous == Some(fingerprint) {
            continue;
        }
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
        let previous = job.fingerprints.animations.get(&entry.id).copied();
        if previous == Some(fingerprint) {
            continue;
        }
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
        let previous = job.fingerprints.sounds.get(&entry.id).copied();
        if previous == Some(fingerprint) {
            continue;
        }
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
                sources.digest(&file)
            }
            EnvironmentSource::Atmosphere(atmosphere) => Ok(atmosphere_fingerprint(atmosphere)),
            EnvironmentSource::Capture => Ok(crate::digest::Digest::of(entry.id.as_bytes())),
        };
        let fingerprint = environment_fingerprint(entry, digest.as_ref().ok().copied());
        let previous = job.fingerprints.environments.get(&entry.id).copied();
        if previous == Some(fingerprint) {
            continue;
        }
        work.push(Work::Environment {
            entry: entry.clone(),
            fingerprint,
        });
    }

    models.uses = uses;
    let manifest = Manifest {
        materials,
        images,
        samplers,
        live,
        changed_images,
        removed: Removed {
            images: absent(&job.fingerprints.images, scene.images(), |entry| {
                entry.id.as_str()
            }),
            materials: absent(&job.fingerprints.materials, scene.materials(), |entry| {
                entry.id.as_str()
            }),
            meshes: absent(&job.fingerprints.meshes, scene.meshes(), |entry| {
                entry.id.as_str()
            }),
            skins: absent(&job.fingerprints.skins, scene.skins(), |entry| {
                entry.id.as_str()
            }),
            animations: absent(&job.fingerprints.animations, scene.animations(), |entry| {
                entry.id.as_str()
            }),
            sounds: absent(&job.fingerprints.sounds, scene.sounds(), |entry| {
                entry.id.as_str()
            }),
            environments: absent(
                &job.fingerprints.environments,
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
    };
    (manifest, work, decode)
}

fn levels(bytes: &super::prepare::ImageBytes, color: ColorSpace, mipmapped: bool) -> Vec<Vec<u8>> {
    if mipmapped {
        mip_chain(bytes.width, bytes.height, color, &bytes.rgba)
    } else {
        vec![bytes.rgba.to_vec()]
    }
}

fn fail(kind: &'static str, id: &str, message: String) -> AssetError {
    AssetError {
        kind,
        id: String::from(id),
        message,
    }
}

fn absent<T>(
    held: &HashMap<String, crate::digest::Digest>,
    entries: &[T],
    id: impl Fn(&T) -> &str,
) -> Vec<String> {
    let present = entries
        .iter()
        .map(|entry| String::from(id(entry)))
        .collect::<HashSet<_>>();
    held.keys()
        .filter(|id| !present.contains(*id))
        .cloned()
        .collect()
}
