use crate::node::Node;
use std::collections::HashMap;
use std::ops::Index;
use std::sync::Arc;

pub struct Nodes {
    entries: Vec<Arc<Node>>,
    index: Arc<Lookup>,
}

#[derive(Clone)]
struct Lookup {
    by_id: HashMap<String, usize>,
    children: HashMap<String, Vec<usize>>,
}

impl Lookup {
    fn build(entries: &[Arc<Node>]) -> Self {
        let mut index = Self {
            by_id: HashMap::with_capacity(entries.len()),
            children: HashMap::new(),
        };
        index.rebuild_children(entries);
        for (at, node) in entries.iter().enumerate() {
            index.by_id.insert(node.id.clone(), at);
        }
        index
    }

    fn rebuild_children(&mut self, entries: &[Arc<Node>]) {
        self.children.clear();
        for (at, node) in entries.iter().enumerate() {
            if let Some(parent) = &node.parent {
                self.children.entry(parent.clone()).or_default().push(at);
            }
        }
    }
}

impl Nodes {
    pub(crate) fn new() -> Self {
        Self {
            entries: Vec::new(),
            index: Arc::new(Lookup::build(&[])),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, index: usize) -> Option<&Node> {
        self.entries.get(index).map(|held| held.as_ref())
    }

    pub fn iter(&self) -> impl Iterator<Item = &Node> {
        self.entries.iter().map(AsRef::as_ref)
    }

    pub(crate) fn index_of(&self, id: &str) -> Option<usize> {
        self.index.by_id.get(id).copied()
    }

    pub(crate) fn children_of(&self, index: usize) -> &[usize] {
        self.entries
            .get(index)
            .and_then(|node| self.index.children.get(&node.id))
            .map_or(&[], Vec::as_slice)
    }

    pub(crate) fn replace(&mut self, at: usize, node: Arc<Node>) -> Arc<Node> {
        let held = std::mem::replace(&mut self.entries[at], node);
        let renamed = held.id != self.entries[at].id;
        let reparented = held.parent != self.entries[at].parent;
        if !renamed && !reparented {
            return held;
        }
        let index = Arc::make_mut(&mut self.index);
        if renamed {
            index.by_id.remove(&held.id);
            index.by_id.insert(self.entries[at].id.clone(), at);
        }
        index.rebuild_children(&self.entries);
        held
    }
}

impl Clone for Nodes {
    fn clone(&self) -> Self {
        Self {
            entries: self.entries.clone(),
            index: Arc::clone(&self.index),
        }
    }
}

impl Default for Nodes {
    fn default() -> Self {
        Self::new()
    }
}

impl PartialEq for Nodes {
    fn eq(&self, other: &Self) -> bool {
        self.entries.len() == other.entries.len()
            && self
                .entries
                .iter()
                .zip(&other.entries)
                .all(|(left, right)| Arc::ptr_eq(left, right) || left == right)
    }
}

impl std::fmt::Debug for Nodes {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.entries.fmt(formatter)
    }
}

impl Index<usize> for Nodes {
    type Output = Node;

    fn index(&self, index: usize) -> &Self::Output {
        self.entries[index].as_ref()
    }
}

impl From<Vec<Node>> for Nodes {
    fn from(entries: Vec<Node>) -> Self {
        let entries = entries.into_iter().map(Arc::new).collect::<Vec<_>>();
        Self {
            index: Arc::new(Lookup::build(&entries)),
            entries,
        }
    }
}

impl<'a> IntoIterator for &'a Nodes {
    type Item = &'a Node;
    type IntoIter = std::iter::Map<std::slice::Iter<'a, Arc<Node>>, fn(&Arc<Node>) -> &Node>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter().map(|held| held.as_ref())
    }
}
