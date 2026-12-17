use crate::change::Changed;
use crate::component::ReferenceKind;
use crate::scene::Scene;
use crate::table::{Identified, Table};
use std::collections::HashSet;
use std::sync::Arc;

pub fn diff(previous: &Scene, scene: &Scene) -> Changed {
    let mut changed = Changed::none();
    table(
        &previous.images,
        &scene.images,
        ReferenceKind::Image,
        &mut changed,
    );
    table(
        &previous.meshes,
        &scene.meshes,
        ReferenceKind::Mesh,
        &mut changed,
    );
    table(
        &previous.materials,
        &scene.materials,
        ReferenceKind::Material,
        &mut changed,
    );
    table(
        &previous.models,
        &scene.models,
        ReferenceKind::Model,
        &mut changed,
    );
    table(
        &previous.skins,
        &scene.skins,
        ReferenceKind::Skin,
        &mut changed,
    );
    table(
        &previous.animations,
        &scene.animations,
        ReferenceKind::Animation,
        &mut changed,
    );
    table(
        &previous.sounds,
        &scene.sounds,
        ReferenceKind::Sound,
        &mut changed,
    );
    table(
        &previous.graphs,
        &scene.graphs,
        ReferenceKind::Graph,
        &mut changed,
    );
    table(
        &previous.environments,
        &scene.environments,
        ReferenceKind::Environment,
        &mut changed,
    );
    nodes(previous, scene, &mut changed);
    changed.views = previous.views() != scene.views();
    if previous.root != scene.root
        || previous.prefab != scene.prefab
        || previous.owners.as_ref() != scene.owners.as_ref()
        || previous.prefabs.as_ref() != scene.prefabs.as_ref()
    {
        for kind in ReferenceKind::ALL {
            for id in scene.asset_ids(kind) {
                changed.insert(kind, id);
            }
        }
        for id in scene.asset_ids(ReferenceKind::Node) {
            changed.insert(ReferenceKind::Node, id);
        }
    }
    changed
}

fn table<T: Identified + PartialEq>(
    previous: &Arc<Table<T>>,
    scene: &Arc<Table<T>>,
    kind: ReferenceKind,
    changed: &mut Changed,
) {
    if Arc::ptr_eq(previous, scene) {
        return;
    }
    for entry in scene.entries() {
        if previous.get(entry.id()) != Some(entry) {
            changed.insert(kind, entry.id());
        }
    }
    for entry in previous.entries() {
        if scene.get(entry.id()).is_none() {
            changed.insert(kind, entry.id());
        }
    }
}

fn nodes(previous: &Scene, scene: &Scene, changed: &mut Changed) {
    let mut moved: HashSet<&str> = HashSet::new();
    for node in scene.nodes() {
        let before = previous
            .nodes()
            .get(previous.node_index(&node.id).unwrap_or(usize::MAX));
        let same = before.is_some_and(|held| held == node);
        if !same {
            changed.insert(ReferenceKind::Node, &node.id);
        }
        if let Some(before) = before
            && before.parent != node.parent
        {
            moved.insert(node.id.as_str());
        }
    }
    for node in previous.nodes() {
        if scene.node_index(&node.id).is_none() {
            changed.insert(ReferenceKind::Node, &node.id);
        }
    }
    for node in scene.nodes() {
        if moved.contains(node.id.as_str()) {
            if let Some(parent) = &node.parent {
                changed.insert(ReferenceKind::Node, parent);
            }
            if let Some(before) = previous
                .nodes()
                .get(previous.node_index(&node.id).unwrap_or(usize::MAX))
                && let Some(parent) = &before.parent
            {
                changed.insert(ReferenceKind::Node, parent);
            }
        }
    }
}
