use crate::assets::Assets;
use crate::install::NodeMap;
use dome_animation::ClipSource;
use dome_scene::Changed;
use dome_scene::ReferenceKind;
use dome_scene::Scene;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
pub struct AnimationLibrary {
    sources: HashMap<String, Arc<ClipSource>>,
}

impl AnimationLibrary {
    pub(crate) fn rebuild(&mut self, scene: &Scene, assets: &dyn Assets, nodes: &NodeMap) {
        self.revise_with(scene, assets, nodes, |_| true);
    }

    pub(crate) fn revise(
        &mut self,
        scene: &Scene,
        assets: &dyn Assets,
        nodes: &NodeMap,
        changed: &Changed,
    ) -> HashSet<String> {
        self.revise_with(scene, assets, nodes, |id| {
            changed.touches(ReferenceKind::Animation, id)
        })
    }

    fn revise_with(
        &mut self,
        scene: &Scene,
        assets: &dyn Assets,
        nodes: &NodeMap,
        stale: impl Fn(&str) -> bool,
    ) -> HashSet<String> {
        let held = scene
            .animations()
            .iter()
            .map(|entry| entry.id.as_str())
            .collect::<HashSet<_>>();
        self.sources.retain(|id, _| held.contains(id.as_str()));
        let mut rebuilt = HashSet::new();
        for entry in scene.animations() {
            if self.sources.contains_key(&entry.id) && !stale(&entry.id) {
                continue;
            }
            let clip = assets.animation(entry.id.as_str(), entry.asset.targets());
            let targets = entry
                .asset
                .targets()
                .iter()
                .map(|target| nodes.entity(target.as_str()))
                .collect::<Vec<_>>();
            self.sources.insert(
                entry.id.clone(),
                Arc::new(ClipSource::new(entry.id.as_str(), clip, Arc::from(targets))),
            );
            rebuilt.insert(entry.id.clone());
        }
        rebuilt
    }

    pub fn source(&self, id: &str) -> Arc<ClipSource> {
        Arc::clone(self.sources.get(id).unwrap_or_else(|| {
            panic!("the scene plays the animation {id}, which it does not hold")
        }))
    }

    pub fn get(&self, id: &str) -> Option<Arc<ClipSource>> {
        self.sources.get(id).cloned()
    }
}

impl dome_ecs::State for AnimationLibrary {
    fn feed_state(&self, state: &mut dome_ecs::StateHasher) {
        let mut entries = self.sources.iter().collect::<Vec<_>>();
        entries.sort_by_key(|(id, _)| id.as_str());
        state.feed_u64(entries.len() as u64);
        for (id, source) in entries {
            state.feed_text(id.as_str());
            state.feed_text(source.name());
            state.feed_u64(source.targets().len() as u64);
            for target in source.targets() {
                state.feed_entity(*target);
            }
            state.feed_f32(source.clip().duration());
            state.feed_u64(source.clip().tracks().len() as u64);
            for track in source.clip().tracks() {
                state.feed_text(track.target());
                state.feed_text(track.property().name());
                state.feed_u64(track.bytes());
            }
        }
    }
}
