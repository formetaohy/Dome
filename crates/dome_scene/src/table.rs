use crate::reference::valid_id;
use std::collections::HashMap;
use std::ops::Index;

pub(crate) trait Identified {
    fn id(&self) -> &str;
}

pub(crate) struct Table<T> {
    entries: Vec<T>,
    index: HashMap<String, usize>,
}

impl<T> Table<T> {
    pub(crate) fn new() -> Self {
        Self {
            entries: Vec::new(),
            index: HashMap::new(),
        }
    }

    pub(crate) fn entries(&self) -> &[T] {
        &self.entries
    }

    pub(crate) fn iter(&self) -> std::slice::Iter<'_, T> {
        self.entries.iter()
    }
}

impl<T: Identified> Table<T> {
    pub(crate) fn get(&self, id: &str) -> Option<&T> {
        self.index.get(id).map(|at| &self.entries[*at])
    }

    pub(crate) fn index_of(&self, id: &str) -> Option<usize> {
        self.index.get(id).copied()
    }

    pub(crate) fn get_mut(&mut self, id: &str) -> Option<&mut T> {
        let at = self.index_of(id)?;
        self.entries.get_mut(at)
    }

    pub(crate) fn push(&mut self, entry: T) {
        let at = self.entries.len();
        self.claim(entry.id(), at);
        self.entries.push(entry);
    }

    fn claim(&mut self, id: &str, at: usize) {
        assert!(
            self.index.insert(String::from(id), at).is_none(),
            "a scene table holds the entry {id} once",
        );
    }

    pub(crate) fn checked(entries: Vec<T>, what: &str, kind: &str) -> Result<Self, String> {
        let mut table = Self {
            index: HashMap::with_capacity(entries.len()),
            entries,
        };
        for at in 0..table.entries.len() {
            let id = table.entries[at].id();
            if !valid_id(id) {
                return Err(format!(
                    "{what} holds the {kind} id {id}, which holds no letter, digit, _ or -",
                ));
            }
            if table.index.contains_key(id) {
                return Err(format!("{what} holds two {kind} entries named {id}"));
            }
            table.index.insert(String::from(id), at);
        }
        Ok(table)
    }
}

impl<T> Default for Table<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Clone> Clone for Table<T> {
    fn clone(&self) -> Self {
        Self {
            entries: self.entries.clone(),
            index: self.index.clone(),
        }
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Table<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.entries.fmt(formatter)
    }
}

impl<T: PartialEq> PartialEq for Table<T> {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
    }
}

impl<T> Index<usize> for Table<T> {
    type Output = T;

    fn index(&self, at: usize) -> &Self::Output {
        &self.entries[at]
    }
}
