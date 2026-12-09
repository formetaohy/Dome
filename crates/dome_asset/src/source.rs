use crate::digest::Digest;
use dome_gltf::{Model, ModelSources};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Default)]
struct Held {
    digest: Option<Digest>,
    dependencies: ModelSources,
    explored: Option<Digest>,
}

#[derive(Default)]
pub struct Sources {
    files: BTreeMap<PathBuf, Held>,
    content: BTreeMap<PathBuf, Result<Digest, String>>,
}

impl Clone for Sources {
    fn clone(&self) -> Self {
        Self {
            files: self.files.clone(),
            content: BTreeMap::new(),
        }
    }
}

impl Sources {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn digest(&mut self, path: &Path) -> Result<Digest, String> {
        if let Some(held) = self.content.get(path) {
            return held.clone();
        }
        if let Some(digest) = self.files.get(path).and_then(|held| held.digest) {
            self.content.insert(path.to_path_buf(), Ok(digest));
            return Ok(digest);
        }
        self.read(path).map(|(digest, _)| digest)
    }

    pub fn read(&mut self, path: &Path) -> Result<(Digest, Arc<[u8]>), String> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                let message = format!(
                    "the asset source {} reads no bytes: {error}",
                    path.display(),
                );
                self.content
                    .insert(path.to_path_buf(), Err(message.clone()));
                return Err(message);
            }
        };
        let digest = Digest::of(&bytes);
        self.files.entry(path.to_path_buf()).or_default().digest = Some(digest);
        self.content.insert(path.to_path_buf(), Ok(digest));
        Ok((digest, Arc::from(bytes)))
    }

    pub fn dependencies(&mut self, path: &Path) -> Result<(Digest, ModelSources), String> {
        let digest = self.digest(path)?;
        if let Some(held) = self.files.get(path)
            && held.explored == Some(digest)
        {
            return Ok((digest, held.dependencies.clone()));
        }
        let (_, bytes) = self.read(path)?;
        let dependencies = Model::sources(&bytes, path)?;
        let held = self.files.entry(path.to_path_buf()).or_default();
        held.explored = Some(digest);
        held.dependencies = dependencies.clone();
        Ok((digest, dependencies))
    }

    pub fn invalidate(&mut self, paths: &[PathBuf]) {
        for path in paths {
            self.content.remove(path);
            if let Some(held) = self.files.get_mut(path) {
                held.digest = None;
            }
        }
    }

    pub fn retain(&mut self, used: &BTreeSet<PathBuf>) {
        self.files.retain(|path, _| used.contains(path));
        self.content.clear();
    }
}

#[derive(Default)]
pub struct Bundle {
    files: BTreeMap<PathBuf, Arc<[u8]>>,
}

impl Bundle {
    pub fn insert(&mut self, path: PathBuf, bytes: Arc<[u8]>) {
        self.files.insert(path, bytes);
    }
}

impl dome_gltf::Blobs for Bundle {
    fn read(&self, path: &Path) -> Result<Cow<'_, [u8]>, String> {
        self.files
            .get(path)
            .map(|bytes| Cow::Borrowed(&bytes[..]))
            .ok_or_else(|| String::from("holds no bytes"))
    }
}
