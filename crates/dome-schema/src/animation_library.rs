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
            dome_ecs::State::feed_state(source.as_ref(), state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_animation::{Clip, Interpolation, Property, Track};
    use dome_ecs::{State, StateHasher, World};
    use std::sync::Arc;

    fn source(values: Vec<f32>) -> Arc<ClipSource> {
        let mut world = World::new();
        let target = world.spawn();
        let track = Track::new(
            "node",
            Property::Translation,
            Interpolation::Linear,
            vec![0.0, 1.0],
            values,
        )
        .expect("a translation track holds its samples");
        Arc::new(ClipSource::new(
            "clip",
            Arc::new(Clip::new(vec![track])),
            Arc::from([target]),
        ))
    }

    fn digest(library: &AnimationLibrary) -> u64 {
        let mut state = StateHasher::new();
        library.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn animation_library_state_tracks_clip_content() {
        let first = AnimationLibrary {
            sources: HashMap::from([(
                String::from("a"),
                source(vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
            )]),
        };
        let second = AnimationLibrary {
            sources: HashMap::from([(
                String::from("a"),
                source(vec![0.0, 0.0, 0.0, 2.0, 0.0, 0.0]),
            )]),
        };
        assert_ne!(digest(&first), digest(&second));
        let mut target_shifted = World::new();
        let _ = target_shifted.spawn();
        let target = target_shifted.spawn();
        let moved = Arc::new(ClipSource::new(
            "clip",
            Arc::new(Clip::new(vec![
                Track::new(
                    "node",
                    Property::Translation,
                    Interpolation::Linear,
                    vec![0.0, 1.0],
                    vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                )
                .expect("a translation track holds its samples"),
            ])),
            Arc::from([target]),
        ));
        let shifted = AnimationLibrary {
            sources: HashMap::from([(String::from("a"), moved)]),
        };
        assert_ne!(digest(&first), digest(&shifted));
        let names = HashMap::from([(
            String::from("b"),
            source(vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        )]);
        assert_ne!(digest(&first), digest(&AnimationLibrary { sources: names }));
    }
}
