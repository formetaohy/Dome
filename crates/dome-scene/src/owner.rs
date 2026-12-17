use crate::component::ReferenceKind;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Owned {
    pub(crate) kind: ReferenceKind,
    pub(crate) id: String,
    pub(crate) source: PathBuf,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Owners {
    entries: Vec<Owned>,
    index: HashMap<ReferenceKind, HashMap<String, usize>>,
    declarations: BTreeMap<PathBuf, BTreeSet<(ReferenceKind, String)>>,
}

impl Owners {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn entries(&self) -> &[Owned] {
        &self.entries
    }

    pub(crate) fn declarations(&self) -> &BTreeMap<PathBuf, BTreeSet<(ReferenceKind, String)>> {
        &self.declarations
    }

    pub(crate) fn get(&self, kind: ReferenceKind, id: &str) -> Option<&Owned> {
        self.index
            .get(&kind)
            .and_then(|held| held.get(id))
            .map(|at| &self.entries[*at])
    }

    pub(crate) fn declare(&mut self, source: &Path, kind: ReferenceKind, id: &str) {
        if crate::folder::Folder::Prefab.holds(source) {
            self.declarations
                .entry(source.to_path_buf())
                .or_default()
                .insert((kind, String::from(id)));
        }
    }

    pub(crate) fn insert(&mut self, owned: Owned) {
        let at = self.entries.len();
        let previous = self
            .index
            .entry(owned.kind)
            .or_default()
            .insert(owned.id.clone(), at);
        assert!(
            previous.is_none(),
            "the scene owns the {} {} once",
            owned.kind.name(),
            owned.id,
        );
        self.entries.push(owned);
    }
}

impl PartialEq for Owners {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries && self.declarations == other.declarations
    }
}
