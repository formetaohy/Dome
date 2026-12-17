use super::work::AssetKey;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Default)]
pub(super) struct DependencyEntry {
    pub(super) files: BTreeSet<PathBuf>,
    pub(super) deps: BTreeSet<AssetKey>,
}

#[derive(Clone, Default)]
pub(super) struct DependencyChanges {
    pub(super) updated: BTreeMap<AssetKey, DependencyEntry>,
    pub(super) removed: BTreeSet<AssetKey>,
    pub(super) prefabs: BTreeMap<PathBuf, BTreeSet<AssetKey>>,
}

impl DependencyChanges {
    pub(super) fn set(
        &mut self,
        key: AssetKey,
        files: BTreeSet<PathBuf>,
        deps: BTreeSet<AssetKey>,
    ) {
        self.removed.remove(&key);
        self.updated.insert(key, DependencyEntry { files, deps });
    }

    pub(super) fn remove(&mut self, key: AssetKey) {
        self.updated.remove(&key);
        self.removed.insert(key);
    }
}

#[derive(Clone, Default)]
pub(super) struct DependencyGraph {
    files: BTreeMap<PathBuf, BTreeSet<AssetKey>>,
    prefabs: BTreeMap<PathBuf, BTreeSet<AssetKey>>,
    assets: BTreeMap<AssetKey, DependencyEntry>,
    dependents: BTreeMap<AssetKey, BTreeSet<AssetKey>>,
}

impl DependencyGraph {
    pub(super) fn knows(&self, path: &Path) -> bool {
        self.files.contains_key(path) || self.prefabs.contains_key(path)
    }

    pub(super) fn file_assets(&self, dirty: &[PathBuf]) -> BTreeSet<AssetKey> {
        let mut seeds = BTreeSet::new();
        for path in dirty {
            if let Some(keys) = self.files.get(path) {
                seeds.extend(keys.iter().cloned());
            }
            if let Some(keys) = self.prefabs.get(path) {
                seeds.extend(keys.iter().cloned());
            }
        }
        seeds
    }

    pub(super) fn closure(&self, seeds: BTreeSet<AssetKey>) -> BTreeSet<AssetKey> {
        let mut affected = seeds.clone();
        let mut pending: Vec<AssetKey> = seeds.into_iter().collect();
        while let Some(key) = pending.pop() {
            if let Some(following) = self.dependents.get(&key) {
                for dependent in following {
                    if affected.insert(dependent.clone()) {
                        pending.push(dependent.clone());
                    }
                }
            }
        }
        affected
    }

    pub(super) fn apply(&mut self, changes: DependencyChanges) {
        self.prefabs = changes.prefabs;
        for key in changes.removed {
            self.remove(&key);
        }
        for (key, entry) in changes.updated {
            self.replace(key, entry);
        }
    }

    pub(super) fn file_set(&self) -> BTreeSet<PathBuf> {
        self.files.keys().cloned().collect()
    }

    fn replace(&mut self, key: AssetKey, entry: DependencyEntry) {
        self.remove(&key);
        for file in &entry.files {
            self.files
                .entry(file.clone())
                .or_default()
                .insert(key.clone());
        }
        for dependency in &entry.deps {
            self.dependents
                .entry(dependency.clone())
                .or_default()
                .insert(key.clone());
        }
        self.assets.insert(key, entry);
    }

    fn remove(&mut self, key: &AssetKey) {
        let Some(old) = self.assets.remove(key) else {
            return;
        };
        for file in old.files {
            if let Some(keys) = self.files.get_mut(&file) {
                keys.remove(key);
                if keys.is_empty() {
                    self.files.remove(&file);
                }
            }
        }
        for dependency in old.deps {
            if let Some(dependents) = self.dependents.get_mut(&dependency) {
                dependents.remove(key);
                if dependents.is_empty() {
                    self.dependents.remove(&dependency);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str) -> AssetKey {
        AssetKey::Image(String::from(name))
    }

    #[test]
    fn dependency_graph_tracks_files_and_transitive_dependents() {
        let mut graph = DependencyGraph::default();
        let mut changes = DependencyChanges::default();
        changes.set(
            key("image"),
            BTreeSet::from([PathBuf::from("assets/a.png")]),
            BTreeSet::new(),
        );
        changes.set(
            AssetKey::Material(String::from("material")),
            BTreeSet::new(),
            BTreeSet::from([key("image")]),
        );
        changes.set(
            AssetKey::Mesh(String::from("mesh")),
            BTreeSet::from([PathBuf::from("assets/model.gltf")]),
            BTreeSet::new(),
        );
        graph.apply(changes);
        assert!(graph.knows(Path::new("assets/a.png")));
        assert!(!graph.knows(Path::new("assets/missing.png")));
        let seeds = graph.file_assets(&[PathBuf::from("assets/a.png")]);
        assert_eq!(seeds, BTreeSet::from([key("image")]));
        let affected = graph.closure(seeds);
        assert_eq!(
            affected,
            BTreeSet::from([key("image"), AssetKey::Material(String::from("material")),])
        );
        let mesh = graph.closure(graph.file_assets(&[PathBuf::from("assets/model.gltf")]));
        assert_eq!(mesh, BTreeSet::from([AssetKey::Mesh(String::from("mesh"))]));
        assert_eq!(
            graph.file_set(),
            BTreeSet::from([
                PathBuf::from("assets/a.png"),
                PathBuf::from("assets/model.gltf"),
            ])
        );
    }

    #[test]
    fn replacing_and_removing_assets_cleans_stale_edges() {
        let mut graph = DependencyGraph::default();
        let mut changes = DependencyChanges::default();
        changes.set(
            key("image"),
            BTreeSet::from([PathBuf::from("assets/a.png")]),
            BTreeSet::new(),
        );
        changes.set(
            AssetKey::Material(String::from("material")),
            BTreeSet::new(),
            BTreeSet::from([key("image")]),
        );
        graph.apply(changes);
        let mut changes = DependencyChanges::default();
        changes.set(
            key("image"),
            BTreeSet::from([PathBuf::from("assets/b.png")]),
            BTreeSet::new(),
        );
        graph.apply(changes);
        assert!(!graph.knows(Path::new("assets/a.png")));
        assert!(graph.knows(Path::new("assets/b.png")));
        let affected = graph.closure(graph.file_assets(&[PathBuf::from("assets/b.png")]));
        assert!(affected.contains(&AssetKey::Material(String::from("material"))));
        let mut changes = DependencyChanges::default();
        changes.remove(AssetKey::Material(String::from("material")));
        graph.apply(changes);
        let affected = graph.closure(graph.file_assets(&[PathBuf::from("assets/b.png")]));
        assert_eq!(affected, BTreeSet::from([key("image")]));
        assert!(graph.file_set() == BTreeSet::from([PathBuf::from("assets/b.png")]));
    }
}
