use crate::component::ReferenceKind;
use std::collections::HashMap;
use std::path::PathBuf;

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
}

impl Owners {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn entries(&self) -> &[Owned] {
        &self.entries
    }

    pub(crate) fn get(&self, kind: ReferenceKind, id: &str) -> Option<&Owned> {
        self.index
            .get(&kind)
            .and_then(|held| held.get(id))
            .map(|at| &self.entries[*at])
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
        self.entries == other.entries
    }
}
