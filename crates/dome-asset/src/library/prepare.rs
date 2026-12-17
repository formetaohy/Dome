use super::work::{EnvironmentData, Loaded};
use crate::digest::{Digest, DigestBuilder};
use crate::source::{Bundle, Sources};
use dome_animation::{Clip, Track};
use dome_audio::Sound;
use dome_gltf::Model;
use dome_image::DecodeLimit;
use dome_image::Images;
use dome_image::Radiance;
use dome_image::Spaces;
use dome_render::environment::Panorama;
use dome_render::{AddressMode, CookedMesh, FilterMode, MipFilter, SamplerDesc, Vertex};
use dome_scene::AnimationEntry;
use dome_scene::MaterialEntry;
use dome_scene::Scene;
use dome_scene::SoundEntry;
use dome_scene::{EnvironmentEntry, EnvironmentSource};
use dome_scene::{Geometry, MeshEntry};
use dome_scene::{GraphEntry, ModelEntry};
use dome_scene::{ImageEntry, ImageSource};
use dome_scene::{SkinData, SkinEntry};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

type LoadedCell = Arc<OnceLock<Result<Arc<Loaded>, String>>>;

pub(super) struct SharedModels {
    loaded: Mutex<HashMap<String, LoadedCell>>,
}

impl SharedModels {
    pub(super) fn new() -> Self {
        Self {
            loaded: Mutex::new(HashMap::new()),
        }
    }

    fn cell(&self, id: &str) -> LoadedCell {
        let mut loaded = self
            .loaded
            .lock()
            .expect("the shared model cache of the asset worker is not poisoned");
        Arc::clone(loaded.entry(String::from(id)).or_default())
    }
}

type CachedDigest = (Result<Digest, String>, BTreeSet<PathBuf>);

pub(super) struct Models<'a> {
    scene: &'a Scene,
    loaded: HashMap<String, Result<Arc<Loaded>, String>>,
    digests: HashMap<(String, Scope), CachedDigest>,
    shared: Arc<SharedModels>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Scope {
    Geometry,
    Image(u32),
}

impl Scope {
    fn name(self) -> String {
        match self {
            Self::Geometry => String::from("geometry"),
            Self::Image(index) => format!("image {index}"),
        }
    }
}

impl<'a> Models<'a> {
    pub(super) fn new(scene: &'a Scene) -> Self {
        Self::shared(scene, Arc::new(SharedModels::new()))
    }

    pub(super) fn shared(scene: &'a Scene, shared: Arc<SharedModels>) -> Self {
        Models {
            scene,
            loaded: HashMap::new(),
            digests: HashMap::new(),
            shared,
        }
    }

    pub(super) fn digest(
        &mut self,
        id: &str,
        scope: Scope,
        sources: &mut Sources,
        files: &mut BTreeSet<PathBuf>,
    ) -> Result<Digest, String> {
        let key = (String::from(id), scope);
        if let Some((held, used)) = self.digests.get(&key) {
            files.extend(used.iter().cloned());
            return held.clone();
        }
        let mut used = BTreeSet::new();
        let held = self.digest_uncached(id, scope, sources, &mut used);
        files.extend(used.iter().cloned());
        self.digests.insert(key, (held.clone(), used));
        held
    }

    fn digest_uncached(
        &mut self,
        id: &str,
        scope: Scope,
        sources: &mut Sources,
        files: &mut BTreeSet<PathBuf>,
    ) -> Result<Digest, String> {
        let entry = self
            .scene
            .model(id)
            .ok_or_else(|| format!("the scene holds no model {id}"))?;
        let path = self.scene.asset(&entry.path);
        files.insert(path.clone());
        let (file, dependencies) = sources.dependencies(&path)?;
        let mut digest = Digest::builder();
        digest
            .text("model")
            .text(&scope.name())
            .text(id)
            .text(&path.to_string_lossy())
            .digest(file);
        for source in &dependencies.buffers {
            asset_dependency(self.scene, id, "buffer", source)?;
            files.insert(source.clone());
            digest.digest(sources.digest(source)?);
        }
        if let Scope::Image(index) = scope {
            let image = dependencies
                .images
                .get(index as usize)
                .ok_or_else(|| format!("the model {id} holds no image {index}"))?;
            if let Some(source) = image.file() {
                asset_dependency(self.scene, id, "image", source)?;
                files.insert(source.to_path_buf());
                digest.digest(sources.digest(source)?);
            }
        }
        Ok(digest.finish())
    }

    pub(super) fn load(&mut self, id: &str, sources: &mut Sources) -> Result<&Model, String> {
        self.load_entry(id, sources).map(|loaded| &loaded.model)
    }

    fn load_entry(&mut self, id: &str, sources: &mut Sources) -> Result<&Loaded, String> {
        if !self.loaded.contains_key(id) {
            let cell = self.shared.cell(id);
            let held = cell.get_or_init(|| self.load_uncached(id, sources).map(Arc::new));
            self.loaded.insert(String::from(id), held.clone());
        }
        match self
            .loaded
            .get(id)
            .expect("a loaded model keeps the slot it was asked for")
        {
            Ok(loaded) => Ok(loaded.as_ref()),
            Err(error) => Err(error.clone()),
        }
    }

    fn load_uncached(&self, id: &str, sources: &mut Sources) -> Result<Loaded, String> {
        let entry = self
            .scene
            .model(id)
            .ok_or_else(|| format!("the scene holds no model {id}"))?;
        let path = self.scene.asset(&entry.path);
        let (_, bytes) = sources.read(&path)?;
        let (_, dependencies) = sources.dependencies(&path)?;
        let mut bundle = Bundle::default();
        for source in &dependencies.buffers {
            asset_dependency(self.scene, id, "buffer", source)?;
            bundle.insert(source.clone(), sources.read(source)?.1);
        }
        bundle.insert(path.clone(), Arc::clone(&bytes));
        let model = Model::open(&bytes, &path, &bundle)?;
        Ok(Loaded { model, bytes })
    }

    pub(super) fn image(
        &mut self,
        id: &str,
        index: u32,
        what: &str,
        sources: &mut Sources,
        limit: DecodeLimit,
        spaces: Spaces,
    ) -> Result<Images, String> {
        let bytes = self.image_bytes(id, index, what, sources)?;
        Images::decode(&bytes, what, limit, spaces)
    }

    pub(super) fn image_bytes(
        &mut self,
        id: &str,
        index: u32,
        what: &str,
        sources: &mut Sources,
    ) -> Result<Arc<[u8]>, String> {
        let loaded = self.load_entry(id, sources)?;
        let source = loaded
            .model
            .images
            .get(index as usize)
            .ok_or_else(|| format!("{what} reads the image {index} of the model {id}"))?;
        let file = match source.file() {
            Some(path) => sources.read(path)?.1,
            None => Arc::from(&[][..]),
        };
        source.resolve(&loaded.bytes, file, what)
    }
}

pub(super) fn image_bytes(
    entry: &ImageEntry,
    scene: &Scene,
    models: &mut Models<'_>,
    sources: &mut Sources,
) -> Result<Arc<[u8]>, String> {
    let what = format!("the image {}", entry.id);
    match &entry.source {
        ImageSource::Path(path) => Ok(sources.read(&scene.asset(path))?.1),
        ImageSource::Model { model, image } => {
            models.image_bytes(model.as_str(), *image, &what, sources)
        }
    }
}

pub(super) fn asset_dependency(
    scene: &Scene,
    id: &str,
    kind: &str,
    path: &std::path::Path,
) -> Result<(), String> {
    let inside = path
        .strip_prefix(scene.root())
        .is_ok_and(|relative| dome_scene::Folder::Asset.holds(relative));
    if inside {
        Ok(())
    } else {
        Err(format!(
            "the model {id} reads its {kind} {} outside the assets folder",
            path.display(),
        ))
    }
}

pub(super) fn image_source(
    entry: &ImageEntry,
    scene: &Scene,
    sources: &mut Sources,
    files: &mut BTreeSet<PathBuf>,
    models: &mut Models<'_>,
) -> Result<Digest, String> {
    match &entry.source {
        ImageSource::Path(path) => {
            let file = scene.asset(path);
            files.insert(file.clone());
            sources.digest(&file)
        }
        ImageSource::Model { model, image } => {
            models.digest(model.as_str(), Scope::Image(*image), sources, files)
        }
    }
}

pub(super) fn decode_image(
    entry: &ImageEntry,
    scene: &Scene,
    models: &mut Models<'_>,
    sources: &mut Sources,
    limit: DecodeLimit,
    spaces: Spaces,
) -> Result<Images, String> {
    let what = format!("the image {}", entry.id);
    match &entry.source {
        ImageSource::Path(path) => {
            let file = scene.asset(path);
            let reader = std::fs::File::open(&file).map_err(|error| {
                format!(
                    "the asset source {} reads no bytes: {error}",
                    file.display()
                )
            })?;
            let mut reader = std::io::BufReader::with_capacity(64 << 10, reader);
            Images::decode_reader(&mut reader, &what, limit, spaces)
        }
        ImageSource::Model { model, image } => {
            models.image(model.as_str(), *image, &what, sources, limit, spaces)
        }
    }
}

pub(super) fn mesh_data(
    entry: &MeshEntry,
    models: &mut Models<'_>,
    sources: &mut Sources,
) -> Result<CookedMesh, String> {
    let (vertices, indices, skin, morphs, weights) = match entry.asset.geometry() {
        Geometry::Shape(shape) => {
            let vertices = shape.vertices();
            let indices = (0..vertices.len() as u32).collect::<Vec<u32>>();
            (vertices, indices, None, Vec::new(), [0.0f32; 4])
        }
        Geometry::Vertices(vertices) => {
            let indices = (0..vertices.len() as u32).collect::<Vec<u32>>();
            (vertices.to_vec(), indices, None, Vec::new(), [0.0f32; 4])
        }
        Geometry::Model {
            model,
            mesh,
            primitive,
        } => {
            let held = models.load(model.as_str(), sources)?;
            let mesh = held.meshes.get(*mesh as usize).ok_or_else(|| {
                format!(
                    "the mesh {} reads the mesh {mesh} of the model {model}",
                    entry.id
                )
            })?;
            let primitive = mesh.primitives.get(*primitive as usize).ok_or_else(|| {
                format!(
                    "the mesh {} reads the primitive {primitive} of the model {model}",
                    entry.id,
                )
            })?;
            (
                primitive
                    .vertices
                    .iter()
                    .map(|vertex| dome_schema::vertex(*vertex))
                    .collect::<Vec<_>>(),
                primitive.indices.to_vec(),
                primitive.skin.as_ref().map(|skin| {
                    skin.iter()
                        .map(|vertex| dome_schema::skin_vertex(*vertex))
                        .collect::<Vec<_>>()
                }),
                primitive
                    .morphs
                    .iter()
                    .map(|target| dome_render::MorphTarget {
                        positions: target.positions.clone(),
                        normals: target.normals.clone(),
                        tangents: target.tangents.clone(),
                    })
                    .collect::<Vec<_>>(),
                mesh.weights,
            )
        }
    };
    if vertices.is_empty() {
        return Err(format!("the mesh {} holds no vertex", entry.id));
    }
    Ok(CookedMesh::cook(
        &vertices,
        &indices,
        skin.as_deref(),
        &morphs,
        weights,
    ))
}

pub(super) fn skin_data(entry: &SkinEntry, model: &Model) -> Result<SkinData, String> {
    let held = model
        .skins
        .get(entry.asset.index() as usize)
        .ok_or_else(|| {
            format!(
                "the skin {} reads the skin {} of the model {}",
                entry.id,
                entry.asset.index(),
                entry.asset.model_of(),
            )
        })?;
    if held.inverse_binds.len() != entry.asset.joints().len() {
        return Err(format!(
            "the skin {} maps {} joints onto a model skin of {}",
            entry.id,
            entry.asset.joints().len(),
            held.inverse_binds.len(),
        ));
    }
    let inverse_binds = held.inverse_binds.iter().copied();
    Ok(SkinData::new(
        entry.asset.joints().iter().cloned().zip(inverse_binds),
    ))
}

pub(super) fn animation_data(entry: &AnimationEntry, model: &Model) -> Result<Arc<Clip>, String> {
    let held = model
        .animations
        .get(entry.asset.index() as usize)
        .ok_or_else(|| {
            format!(
                "the animation {} reads the animation {} of the model {}",
                entry.id,
                entry.asset.index(),
                entry.asset.model_of(),
            )
        })?;
    if held.channels.len() != entry.asset.targets().len() {
        return Err(format!(
            "the animation {} maps {} channels to {} targets",
            entry.id,
            held.channels.len(),
            entry.asset.targets().len(),
        ));
    }
    let tracks = held
        .channels
        .iter()
        .zip(entry.asset.targets())
        .map(|(channel, target)| {
            Track::new(
                target.as_str(),
                channel.property,
                channel.interpolation,
                channel.times.clone(),
                channel.values.clone(),
            )
        })
        .collect::<Result<Vec<_>, String>>()?;
    if tracks.is_empty() {
        return Err(format!("the animation {} holds no track", entry.id));
    }
    Ok(Arc::new(Clip::new(tracks)))
}

pub(super) fn sound_data(
    scene: &Scene,
    entry: &SoundEntry,
    sources: &mut Sources,
) -> Result<dome_audio::Source, String> {
    let file = scene.asset(&entry.path);
    if entry.stream {
        return dome_audio::Source::stream(file);
    }
    let (_, bytes) = sources.read(&file)?;
    let sound = Sound::decode(&bytes, &format!("the sound {}", file.display()))?;
    Ok(dome_audio::Source::decoded(Arc::new(sound)))
}

pub(super) fn environment_data(
    scene: &Scene,
    entry: &EnvironmentEntry,
    sources: &mut Sources,
    limit: DecodeLimit,
) -> Result<EnvironmentData, String> {
    match &entry.source {
        EnvironmentSource::Panorama(path) => {
            let file = scene.asset(path);
            let (_, bytes) = sources.read(&file)?;
            let radiance = Radiance::decode(
                &bytes,
                &format!("the environment {}", file.display()),
                limit,
            )?;
            Ok(EnvironmentData::Panorama(Panorama::new(
                radiance.width(),
                radiance.height(),
                radiance.rgb(),
            )))
        }
        EnvironmentSource::Atmosphere(atmosphere) => Ok(EnvironmentData::Atmosphere(*atmosphere)),
        EnvironmentSource::Capture => Ok(EnvironmentData::Empty),
    }
}

pub(super) fn environment_fingerprint(entry: &EnvironmentEntry, digest: Option<Digest>) -> Digest {
    let mut fingerprint = Digest::builder();
    fingerprint.text("environment").text(&entry.id);
    match &entry.source {
        EnvironmentSource::Panorama(path) => {
            fingerprint.text("panorama").text(&path.to_string_lossy());
        }
        EnvironmentSource::Atmosphere(atmosphere) => {
            fingerprint.text("atmosphere");
            fingerprint
                .number(u64::from(dome_render::environment::MODEL_VERSION))
                .number(u64::from(atmosphere.sun_elevation.to_bits()))
                .number(u64::from(atmosphere.sun_azimuth.to_bits()))
                .number(u64::from(atmosphere.sun_intensity.to_bits()))
                .number(u64::from(atmosphere.rayleigh.to_bits()))
                .number(u64::from(atmosphere.mie.to_bits()))
                .number(u64::from(atmosphere.mie_anisotropy.to_bits()))
                .number(u64::from(atmosphere.ozone.to_bits()))
                .number(u64::from(atmosphere.ground_albedo.x.to_bits()))
                .number(u64::from(atmosphere.ground_albedo.y.to_bits()))
                .number(u64::from(atmosphere.ground_albedo.z.to_bits()))
                .number(u64::from(atmosphere.altitude.to_bits()));
        }
        EnvironmentSource::Capture => {
            fingerprint.text("capture");
        }
    }
    match digest {
        Some(digest) => fingerprint.digest(digest),
        None => fingerprint.number(0),
    };
    fingerprint.finish()
}

pub(super) fn model_fingerprint(entry: &ModelEntry, digest: Option<Digest>) -> Digest {
    let mut fingerprint = Digest::builder();
    fingerprint
        .text("model")
        .text(&entry.id)
        .text(&entry.path.to_string_lossy());
    match digest {
        Some(digest) => fingerprint.digest(digest),
        None => fingerprint.number(0),
    };
    fingerprint.finish()
}

pub(super) fn graph_fingerprint(entry: &GraphEntry, animations: &[Digest]) -> Digest {
    let mut fingerprint = Digest::builder();
    fingerprint
        .text("graph")
        .number(entry.state_hash())
        .number(animations.len() as u64);
    for animation in animations {
        fingerprint.digest(*animation);
    }
    fingerprint.finish()
}

pub(super) fn image_fingerprint(entry: &ImageEntry, source: Option<Digest>) -> Digest {
    let mut digest = Digest::builder();
    digest.text("image").text(&entry.id);
    source_digest(&mut digest, &entry.source);
    match source {
        Some(source) => digest.digest(source),
        None => digest.number(0),
    };
    sampler_digest(&mut digest, entry.sampler);
    digest.finish()
}

fn source_digest(digest: &mut DigestBuilder, source: &ImageSource) {
    match source {
        ImageSource::Path(path) => {
            digest.text("path").text(&path.to_string_lossy());
        }
        ImageSource::Model { model, image } => {
            digest
                .text("model")
                .text(model.as_str())
                .number(u64::from(*image));
        }
    }
}

pub(super) fn material_fingerprint(entry: &MaterialEntry, images: &[Digest]) -> Digest {
    let asset = &entry.asset;
    let mut digest = Digest::builder();
    digest.text("material").text(&entry.id);
    for spec in dome_material::FACTORS {
        digest.text(spec.field.name());
        match asset.factors.factor(spec.field) {
            dome_material::FactorValue::Number(bits) => {
                digest.number(u64::from(bits));
            }
            dome_material::FactorValue::Vector3(bits) => {
                for bits in bits {
                    digest.number(u64::from(bits));
                }
            }
            dome_material::FactorValue::Bool(value) => {
                digest.number(u64::from(value));
            }
            dome_material::FactorValue::Mode(mode) => {
                digest.text(mode.name());
            }
        }
    }
    for slot in dome_material::TextureSlot::ALL {
        digest.text(slot.name());
        match asset.texture(slot) {
            Some(held) => {
                digest
                    .text(held.image.as_str())
                    .text(held.coordinate.name());
                for (name, value) in dome_scene::structured_fields(&held.transform) {
                    digest.text(name);
                    field_value_digest(&mut digest, &value);
                }
            }
            None => {
                digest.number(0);
            }
        }
    }
    for image in images {
        digest.digest(*image);
    }
    digest.finish()
}

pub(super) fn mesh_fingerprint(entry: &MeshEntry, model: Option<Digest>) -> Digest {
    let mut digest = Digest::builder();
    digest.text("mesh").text(&entry.id);
    match entry.asset.geometry() {
        Geometry::Shape(shape) => {
            digest.text("shape").text(shape.name());
        }
        Geometry::Vertices(vertices) => {
            digest.text("vertices").number(vertices.len() as u64);
            for vertex in vertices.iter() {
                vertex_digest(&mut digest, vertex);
            }
        }
        Geometry::Model {
            model,
            mesh,
            primitive,
        } => {
            digest
                .text("model")
                .text(model.as_str())
                .number(*mesh as u64)
                .number(*primitive as u64);
        }
    }
    match model {
        Some(model) => digest.digest(model),
        None => digest.number(0),
    };
    match entry.asset.skin() {
        Some(skin) => {
            digest.number(1).number(u64::from(skin.joint_bound()));
        }
        None => {
            digest.number(0);
        }
    }
    digest.finish()
}

pub(super) fn skin_fingerprint(entry: &SkinEntry, model: Option<Digest>) -> Digest {
    let mut digest = Digest::builder();
    digest
        .text("skin")
        .text(&entry.id)
        .text(entry.asset.model_of().as_str())
        .number(entry.asset.index() as u64);
    for joint in entry.asset.joints() {
        digest.text(joint.as_str());
    }
    match model {
        Some(model) => digest.digest(model),
        None => digest.number(0),
    };
    digest.finish()
}

pub(super) fn animation_fingerprint(entry: &AnimationEntry, model: Option<Digest>) -> Digest {
    let mut digest = Digest::builder();
    digest
        .text("animation")
        .text(&entry.id)
        .text(entry.asset.model_of().as_str())
        .number(entry.asset.index() as u64);
    for target in entry.asset.targets() {
        digest.text(target.as_str());
    }
    match model {
        Some(model) => digest.digest(model),
        None => digest.number(0),
    };
    digest.finish()
}

pub(super) fn sound_fingerprint(entry: &SoundEntry, digest: Option<Digest>) -> Digest {
    let mut fingerprint = Digest::builder();
    fingerprint
        .text("sound")
        .text(&entry.id)
        .text(&entry.path.to_string_lossy())
        .number(u64::from(entry.stream));
    match digest {
        Some(digest) => fingerprint.digest(digest),
        None => fingerprint.number(0),
    };
    fingerprint.finish()
}

fn sampler_digest(digest: &mut DigestBuilder, sampler: SamplerDesc) {
    digest
        .number(filter_code(sampler.min_filter))
        .number(filter_code(sampler.mag_filter))
        .number(mip_code(sampler.mip_filter))
        .number(address_code(sampler.address_mode_u))
        .number(address_code(sampler.address_mode_v))
        .number(
            sampler
                .compare
                .map_or(0, |function| function.code() as u64 + 1),
        );
}

fn filter_code(filter: FilterMode) -> u64 {
    match filter {
        FilterMode::Nearest => 0,
        FilterMode::Linear => 1,
    }
}

fn mip_code(filter: MipFilter) -> u64 {
    match filter {
        MipFilter::None => 0,
        MipFilter::Nearest => 1,
        MipFilter::Linear => 2,
    }
}

fn address_code(mode: AddressMode) -> u64 {
    match mode {
        AddressMode::ClampToEdge => 0,
        AddressMode::Repeat => 1,
        AddressMode::MirrorRepeat => 2,
    }
}

fn vertex_digest(digest: &mut DigestBuilder, vertex: &Vertex) {
    digest.text("vertices");
    for (name, value) in dome_scene::structured_fields(vertex) {
        digest.text(name);
        field_value_digest(digest, &value);
    }
}

fn field_value_digest(digest: &mut DigestBuilder, value: &dome_scene::FieldValue) {
    use dome_scene::{FieldValue, Value};
    digest.text(value.kind());
    match value {
        FieldValue::Bool(value) => {
            digest.number(u64::from(*value));
        }
        FieldValue::Whole(value) => {
            digest.number(*value);
        }
        FieldValue::Number(value) => {
            digest.number(u64::from(value.to_bits()));
        }
        FieldValue::Text(text) => {
            digest.text(text);
        }
        FieldValue::Texts(texts) => {
            digest.number(texts.len() as u64);
            for text in texts {
                digest.text(text);
            }
        }
        FieldValue::Vector(values) => {
            digest.number(values.len() as u64);
            for value in values {
                digest.number(u64::from(value.to_bits()));
            }
        }
        FieldValue::Object => {}
        FieldValue::Objects(count) => {
            digest.number(*count as u64);
        }
        FieldValue::Value(value) => {
            digest.text(value.kind());
            match value {
                Value::Number(held) => {
                    digest.number(u64::from(held.to_bits()));
                }
                Value::Bool(held) => {
                    digest.number(u64::from(*held));
                }
                Value::Text(held) => {
                    digest.text(held);
                }
                Value::Vector(vector) => {
                    for held in vector.to_array() {
                        digest.number(u64::from(held.to_bits()));
                    }
                }
                Value::Color(color) => {
                    for held in color.to_array() {
                        digest.number(u64::from(held.to_bits()));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_material::{AlphaMode, FactorField, FactorValue, MaterialFactors};

    fn alternative(spec: &dome_material::FactorSpec) -> FactorValue {
        let default = spec.default_value();
        match spec.kind {
            dome_material::FactorKind::Number => {
                for candidate in [0.0, 0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 4.0, 10.0] {
                    let value = FactorValue::number(candidate);
                    let mut factors = MaterialFactors::default();
                    if value != default && factors.try_set(spec.field, value).is_ok() {
                        return value;
                    }
                }
                panic!(
                    "the {} field holds no alternative number",
                    spec.field.name()
                );
            }
            dome_material::FactorKind::Vector3 => {
                for candidate in [0.0, 0.25, 0.5, 0.75, 1.0, 2.0] {
                    let value = FactorValue::vector3(dome_math::Vec3::splat(candidate));
                    let mut factors = MaterialFactors::default();
                    if value != default && factors.try_set(spec.field, value).is_ok() {
                        return value;
                    }
                }
                panic!(
                    "the {} field holds no alternative vector",
                    spec.field.name()
                );
            }
            dome_material::FactorKind::Bool => {
                FactorValue::Bool(!matches!(default, FactorValue::Bool(true)))
            }
            dome_material::FactorKind::Mode => FactorValue::Mode(
                AlphaMode::ALL
                    .into_iter()
                    .find(|mode| FactorValue::Mode(*mode) != default)
                    .expect("the alpha mode holds an alternative"),
            ),
        }
    }

    #[test]
    fn material_fingerprint_covers_every_texture_field() {
        use dome_material::{TextureCoordinate, TextureSlot, TextureTransform};
        use dome_math::Vec2;
        use dome_scene::{ImageId, MaterialAsset, MaterialTexture};
        let entry = |asset: MaterialAsset| MaterialEntry::new("m", asset);
        let base = material_fingerprint(&entry(MaterialAsset::default()), &[]);
        for slot in TextureSlot::ALL {
            let mut held = MaterialAsset::default();
            held.textures[slot.index()] = Some(MaterialTexture::new(ImageId::new("image")));
            let with = material_fingerprint(&entry(held.clone()), &[]);
            assert_ne!(base, with, "slot {}", slot.name());
            let mut other_image = held.clone();
            other_image.textures[slot.index()] = Some(MaterialTexture::new(ImageId::new("other")));
            assert_ne!(with, material_fingerprint(&entry(other_image), &[]));
            let mut coordinate = held.clone();
            coordinate.textures[slot.index()] = Some(
                MaterialTexture::new(ImageId::new("image")).coordinate(TextureCoordinate::Second),
            );
            assert_ne!(with, material_fingerprint(&entry(coordinate), &[]));
            for transform in [
                TextureTransform {
                    offset: Vec2::new(0.25, 0.5),
                    ..TextureTransform::IDENTITY
                },
                TextureTransform {
                    rotation: 0.5,
                    ..TextureTransform::IDENTITY
                },
                TextureTransform {
                    scale: Vec2::new(2.0, 3.0),
                    ..TextureTransform::IDENTITY
                },
            ] {
                let mut changed = held.clone();
                changed.textures[slot.index()] =
                    Some(MaterialTexture::new(ImageId::new("image")).transform(transform));
                assert_ne!(
                    with,
                    material_fingerprint(&entry(changed), &[]),
                    "transform of slot {}",
                    slot.name(),
                );
            }
        }
        let images = material_fingerprint(&entry(MaterialAsset::default()), &[Digest::of(b"a")]);
        let other = material_fingerprint(&entry(MaterialAsset::default()), &[Digest::of(b"b")]);
        assert_ne!(images, other);
    }

    #[test]
    fn mesh_fingerprint_covers_geometry() {
        use dome_scene::{MeshAsset, ModelId, Shape};
        let shape = |name: Shape| MeshEntry::new("m", MeshAsset::shape(name));
        let cube = mesh_fingerprint(&shape(Shape::Cube), None);
        assert_ne!(cube, mesh_fingerprint(&shape(Shape::Plane), None));
        assert_ne!(cube, mesh_fingerprint(&shape(Shape::Sphere), None));
        let vertex = Vertex {
            position: [0.0, 0.0, 0.0],
            normal: [0.0, 1.0, 0.0],
            uv: [0.0, 0.0],
            uv1: [0.0, 0.0],
            color: [1.0; 4],
            tangent: [0.0; 4],
        };
        let vertices = |vertex: Vertex| {
            mesh_fingerprint(
                &MeshEntry::new("m", MeshAsset::vertices(vec![vertex])),
                None,
            )
        };
        let base = vertices(vertex);
        assert_ne!(
            base,
            vertices(Vertex {
                color: [0.5; 4],
                ..vertex
            })
        );
        assert_ne!(
            base,
            vertices(Vertex {
                tangent: [1.0, 0.0, 0.0, 0.0],
                ..vertex
            })
        );
        let model = |id: &str, mesh: u32, primitive: u32| {
            MeshEntry::new("m", MeshAsset::model(ModelId::new(id), mesh, primitive))
        };
        let held = mesh_fingerprint(&model("a", 0, 0), None);
        assert_ne!(held, mesh_fingerprint(&model("b", 0, 0), None));
        assert_ne!(held, mesh_fingerprint(&model("a", 1, 0), None));
        assert_ne!(held, mesh_fingerprint(&model("a", 0, 1), None));
        assert_ne!(
            held,
            mesh_fingerprint(&model("a", 0, 0), Some(Digest::of(b"model")))
        );
    }

    #[test]
    fn image_fingerprint_covers_source_and_sampler_fields() {
        use dome_material::{AddressMode, CompareFunction, FilterMode, MipFilter, SamplerDesc};
        use dome_scene::{ImageEntry, ModelId};
        let base = ImageEntry::new("i", "assets/a.png");
        let fingerprint =
            |entry: &ImageEntry, source: Option<Digest>| image_fingerprint(entry, source);
        let held = fingerprint(&base, None);
        assert_ne!(
            held,
            fingerprint(&ImageEntry::new("j", "assets/a.png"), None)
        );
        assert_ne!(
            held,
            fingerprint(&ImageEntry::new("i", "assets/b.png"), None)
        );
        assert_ne!(
            held,
            fingerprint(&ImageEntry::embedded("i", ModelId::new("m"), 0), None)
        );
        assert_ne!(
            held,
            fingerprint(&ImageEntry::embedded("i", ModelId::new("m"), 1), None)
        );
        assert_ne!(held, fingerprint(&base, Some(Digest::of(b"a"))));
        let with = |sampler: SamplerDesc| fingerprint(&base.clone().with_sampler(sampler), None);
        let default = SamplerDesc::default();
        let read = held;
        for changed in [
            SamplerDesc {
                min_filter: FilterMode::Nearest,
                ..default
            },
            SamplerDesc {
                mag_filter: FilterMode::Nearest,
                ..default
            },
            SamplerDesc {
                mip_filter: MipFilter::None,
                ..default
            },
            SamplerDesc {
                mip_filter: MipFilter::Nearest,
                ..default
            },
            SamplerDesc {
                address_mode_u: AddressMode::ClampToEdge,
                ..default
            },
            SamplerDesc {
                address_mode_v: AddressMode::MirrorRepeat,
                ..default
            },
            SamplerDesc {
                compare: Some(CompareFunction::Less),
                ..default
            },
        ] {
            assert_ne!(read, with(changed));
        }
    }

    #[test]
    fn skin_animation_sound_and_environment_fingerprints_cover_their_fields() {
        use dome_render::environment::Atmosphere;
        use dome_scene::{
            AnimationAsset, AnimationEntry, EnvironmentEntry, NodeId, SkinAsset, SkinEntry,
            SoundEntry,
        };
        let skin = |model: &str, index: u32, joint: &str| {
            SkinEntry::new(
                "s",
                SkinAsset::project(dome_scene::ModelId::new(model), index, 1, |_| {
                    Ok(NodeId::new(joint))
                })
                .unwrap(),
            )
        };
        let held = skin_fingerprint(&skin("m", 0, "joint"), None);
        assert_ne!(held, skin_fingerprint(&skin("m", 1, "joint"), None));
        assert_ne!(held, skin_fingerprint(&skin("n", 0, "joint"), None));
        assert_ne!(held, skin_fingerprint(&skin("m", 0, "other"), None));
        assert_ne!(
            held,
            skin_fingerprint(&skin("m", 0, "joint"), Some(Digest::of(b"model")))
        );
        let animation = |model: &str, index: u32, target: &str| {
            AnimationEntry::new(
                "a",
                AnimationAsset::model(
                    dome_scene::ModelId::new(model),
                    index,
                    vec![NodeId::new(target)],
                ),
            )
        };
        let held = animation_fingerprint(&animation("m", 0, "joint"), None);
        assert_ne!(
            held,
            animation_fingerprint(&animation("m", 1, "joint"), None)
        );
        assert_ne!(
            held,
            animation_fingerprint(&animation("n", 0, "joint"), None)
        );
        assert_ne!(
            held,
            animation_fingerprint(&animation("m", 0, "other"), None)
        );
        assert_ne!(
            held,
            animation_fingerprint(&animation("m", 0, "joint"), Some(Digest::of(b"model")))
        );
        let held = sound_fingerprint(&SoundEntry::new("s", "assets/a.wav"), None);
        assert_ne!(
            held,
            sound_fingerprint(&SoundEntry::streamed("s", "assets/a.wav"), None)
        );
        assert_ne!(
            held,
            sound_fingerprint(&SoundEntry::new("s", "assets/b.wav"), None)
        );
        assert_ne!(
            held,
            sound_fingerprint(&SoundEntry::new("t", "assets/a.wav"), None)
        );
        assert_ne!(
            held,
            sound_fingerprint(
                &SoundEntry::new("s", "assets/a.wav"),
                Some(Digest::of(b"a"))
            )
        );
        let environment = |entry: EnvironmentEntry, digest: Option<Digest>| {
            environment_fingerprint(&entry, digest)
        };
        let base = environment(EnvironmentEntry::new("e", "assets/a.hdr"), None);
        assert_eq!(
            base,
            environment(EnvironmentEntry::new("e", "assets/a.hdr"), None)
        );
        assert_ne!(
            base,
            environment(EnvironmentEntry::new("e", "assets/b.hdr"), None)
        );
        assert_ne!(
            base,
            environment(EnvironmentEntry::new("f", "assets/a.hdr"), None)
        );
        assert_ne!(base, environment(EnvironmentEntry::captured("e"), None));
        let atmosphere = Atmosphere::default();
        assert_ne!(
            base,
            environment(EnvironmentEntry::with_atmosphere("e", atmosphere), None)
        );
        let changed = Atmosphere {
            mie: atmosphere.mie + 0.1,
            ..atmosphere
        };
        assert_ne!(
            environment(EnvironmentEntry::with_atmosphere("e", atmosphere), None),
            environment(EnvironmentEntry::with_atmosphere("e", changed), None)
        );
        assert_ne!(
            base,
            environment(
                EnvironmentEntry::new("e", "assets/a.hdr"),
                Some(Digest::of(b"a"))
            )
        );
    }

    #[test]
    fn material_fingerprint_covers_every_factor() {
        let entry = MaterialEntry::new("m", dome_scene::MaterialAsset::default());
        let base = material_fingerprint(&entry, &[]);
        for spec in dome_material::FACTORS {
            let mut asset = dome_scene::MaterialAsset::default();
            let value = alternative(spec);
            asset.factors.try_set(spec.field, value).unwrap();
            let changed = MaterialEntry::new("m", asset);
            assert_ne!(
                base,
                material_fingerprint(&changed, &[]),
                "{}",
                spec.field.name(),
            );
        }
        let mut changed = dome_scene::MaterialAsset::default();
        changed
            .factors
            .try_set(FactorField::Alpha, FactorValue::number(0.25))
            .unwrap();
        assert_ne!(
            base,
            material_fingerprint(&MaterialEntry::new("m", changed), &[]),
            "alpha",
        );
    }

    #[test]
    fn vertex_digest_covers_every_component() {
        let vertex = Vertex {
            position: [0.0; 3],
            normal: [0.0; 3],
            uv: [0.0; 2],
            uv1: [0.0; 2],
            color: [1.0; 4],
            tangent: [0.0; 4],
        };
        let digest = |held: &Vertex| {
            let mut builder = Digest::builder();
            vertex_digest(&mut builder, held);
            builder.finish()
        };
        let base = digest(&vertex);
        for changed in [
            Vertex {
                position: [1.0, 0.0, 0.0],
                ..vertex
            },
            Vertex {
                normal: [0.0, 1.0, 0.0],
                ..vertex
            },
            Vertex {
                uv: [1.0, 0.0],
                ..vertex
            },
            Vertex {
                uv1: [0.0, 1.0],
                ..vertex
            },
            Vertex {
                color: [0.5; 4],
                ..vertex
            },
            Vertex {
                tangent: [1.0, 0.0, 0.0, 0.0],
                ..vertex
            },
        ] {
            assert_ne!(base, digest(&changed));
        }
    }
}
