use crate::animation_library::AnimationLibrary;
use dome_animation::{AnimationGraph, ConditionDesc, ParameterDesc, StateDesc, TransitionDesc};
use dome_scene::Changed;
use dome_scene::GraphAsset;
use dome_scene::ReferenceKind;
use dome_scene::Scene;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Default)]
pub struct GraphLibrary {
    graphs: HashMap<String, Arc<AnimationGraph>>,
    names: HashMap<String, String>,
    main: HashSet<String>,
}

impl GraphLibrary {
    pub(crate) fn rebuild(&mut self, scene: &Scene, animations: &AnimationLibrary) {
        self.revise_with(scene, animations, &HashSet::new(), |_| true);
    }

    pub(crate) fn revise(
        &mut self,
        scene: &Scene,
        animations: &AnimationLibrary,
        rebuilt: &HashSet<String>,
        changed: &Changed,
    ) {
        self.revise_with(scene, animations, rebuilt, |id| {
            changed.touches(ReferenceKind::Graph, id)
        });
    }

    fn revise_with(
        &mut self,
        scene: &Scene,
        animations: &AnimationLibrary,
        rebuilt: &HashSet<String>,
        stale: impl Fn(&str) -> bool,
    ) {
        let wanted = scene
            .graphs()
            .iter()
            .filter(|entry| !scene.is_catalog_asset(ReferenceKind::Graph, &entry.id))
            .map(|entry| entry.id.clone())
            .collect::<HashSet<_>>();
        let removed = self.main.difference(&wanted).cloned().collect::<Vec<_>>();
        for id in removed {
            self.graphs.remove(&id);
            self.names.remove(&id);
        }
        for entry in scene.graphs() {
            if scene.is_catalog_asset(ReferenceKind::Graph, &entry.id) {
                continue;
            }
            let references = entry
                .asset
                .states()
                .iter()
                .any(|state| rebuilt.contains(state.clip().as_str()));
            if self.main.contains(&entry.id)
                && self.graphs.contains_key(&entry.id)
                && !stale(&entry.id)
                && !references
            {
                continue;
            }
            let held = graph(entry.id.as_str(), &entry.asset, animations)
                .unwrap_or_else(|| panic!("the graph {} holds its clips", entry.id));
            self.graphs.insert(entry.id.clone(), Arc::new(held));
            self.names.insert(entry.id.clone(), entry.id.clone());
        }
        self.main = wanted;
    }

    pub(crate) fn register_instance(
        &mut self,
        scene: &Scene,
        prefix: &str,
        animations: &AnimationLibrary,
    ) -> Vec<String> {
        let mut registered = Vec::new();
        for entry in scene.graphs() {
            if scene.is_catalog_asset(ReferenceKind::Graph, &entry.id) {
                continue;
            }
            let asset = entry.asset.rebased(prefix);
            let Some(held) = graph(entry.id.as_str(), &asset, animations) else {
                continue;
            };
            let id = format!("{prefix}{}", entry.id);
            self.graphs.insert(id.clone(), Arc::new(held));
            self.names.insert(id.clone(), entry.id.clone());
            registered.push(id);
        }
        registered
    }

    pub(crate) fn remove_instance(&mut self, ids: &[String]) {
        for id in ids {
            self.graphs.remove(id);
            self.names.remove(id);
        }
    }

    pub fn origin(&self, id: &str) -> Option<&str> {
        self.names.get(id).map(String::as_str)
    }

    pub fn get(&self, id: &str) -> Option<Arc<AnimationGraph>> {
        self.graphs.get(id).cloned()
    }

    pub fn source(&self, id: &str) -> Arc<AnimationGraph> {
        self.get(id).unwrap_or_else(|| {
            panic!("the scene plays the animation graph {id}, which it does not hold")
        })
    }
}

fn graph(name: &str, asset: &GraphAsset, animations: &AnimationLibrary) -> Option<AnimationGraph> {
    let parameters = asset
        .parameters()
        .iter()
        .map(|held| ParameterDesc {
            name: String::from(held.name()),
            default: held.default(),
        })
        .collect();
    let states = asset
        .states()
        .iter()
        .map(|held| {
            animations
                .get(held.clip().as_str())
                .map(|source| StateDesc {
                    id: String::from(held.id()),
                    source,
                    speed: held.speed(),
                    looped: held.looped(),
                })
        })
        .collect::<Option<Vec<_>>>()?;
    let transitions = asset
        .transitions()
        .iter()
        .map(|held| TransitionDesc {
            from: String::from(held.from()),
            to: String::from(held.to()),
            fade: held.fade(),
            exit: held.exit(),
            conditions: held
                .conditions()
                .iter()
                .map(|held| ConditionDesc {
                    parameter: String::from(held.parameter()),
                    comparison: held.comparison(),
                    value: held.value(),
                })
                .collect(),
        })
        .collect();
    let position = asset
        .states()
        .iter()
        .position(|held| held.id() == asset.entry())
        .expect("a validated graph enters a state it holds");
    Some(AnimationGraph::new(
        name,
        parameters,
        states,
        transitions,
        position,
    ))
}

impl dome_ecs::State for GraphLibrary {
    fn feed_state(&self, state: &mut dome_ecs::StateHasher) {
        let mut entries = self.graphs.iter().collect::<Vec<_>>();
        entries.sort_by_key(|(id, _)| id.as_str());
        state.feed_u64(entries.len() as u64);
        for (id, graph) in entries {
            state.feed_text(id.as_str());
            dome_ecs::State::feed_state(graph.as_ref(), state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_animation::{
        AnimationGraph, Clip, Comparison, ConditionDesc, Interpolation, Parameter, ParameterDesc,
        Property, StateDesc, Track, TransitionDesc,
    };
    use dome_ecs::{State, StateHasher, World};

    fn clip_source(target: dome_ecs::Entity, value: f32) -> Arc<dome_animation::ClipSource> {
        let track = Track::new(
            "node",
            Property::Translation,
            Interpolation::Linear,
            vec![0.0, 1.0],
            vec![0.0, 0.0, 0.0, value, 0.0, 0.0],
        )
        .expect("a translation track holds its samples");
        Arc::new(dome_animation::ClipSource::new(
            "clip",
            Arc::new(Clip::new(vec![track])),
            Arc::from([target]),
        ))
    }

    fn graph_with(
        source: Arc<dome_animation::ClipSource>,
        fade: f32,
        default: Parameter,
        entry: usize,
    ) -> Arc<AnimationGraph> {
        Arc::new(AnimationGraph::new(
            "graph",
            vec![ParameterDesc {
                name: String::from("speed"),
                default,
            }],
            vec![
                StateDesc {
                    id: String::from("idle"),
                    source: Arc::clone(&source),
                    speed: 1.0,
                    looped: true,
                },
                StateDesc {
                    id: String::from("walk"),
                    source,
                    speed: 2.0,
                    looped: false,
                },
            ],
            vec![TransitionDesc {
                from: String::from("idle"),
                to: String::from("walk"),
                fade,
                exit: 0.5,
                conditions: vec![ConditionDesc {
                    parameter: String::from("speed"),
                    comparison: Comparison::Above,
                    value: Parameter::Number(0.0),
                }],
            }],
            entry,
        ))
    }

    fn library(graph: Arc<AnimationGraph>) -> GraphLibrary {
        GraphLibrary {
            graphs: HashMap::from([(String::from("graph"), graph)]),
            ..GraphLibrary::default()
        }
    }

    fn digest(library: &GraphLibrary) -> u64 {
        let mut state = StateHasher::new();
        library.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn graph_library_state_tracks_graph_content() {
        let mut world = World::new();
        let target = world.spawn();
        let source = clip_source(target, 1.0);
        let base = library(graph_with(
            Arc::clone(&source),
            0.25,
            Parameter::Number(0.0),
            0,
        ));
        let rest = digest(&base);
        assert_ne!(
            rest,
            digest(&library(
                graph_with(source, 0.5, Parameter::Number(0.0), 0,)
            ))
        );
        let source = clip_source(target, 1.0);
        assert_ne!(
            rest,
            digest(&library(graph_with(
                source,
                0.25,
                Parameter::Number(1.0),
                0,
            )))
        );
        let source = clip_source(target, 1.0);
        assert_ne!(
            rest,
            digest(&library(graph_with(
                source,
                0.25,
                Parameter::Number(0.0),
                1,
            )))
        );
        let source = clip_source(target, 2.0);
        assert_ne!(
            rest,
            digest(&library(graph_with(
                source,
                0.25,
                Parameter::Number(0.0),
                0,
            )))
        );
        let changed = AnimationGraph::new(
            "graph",
            vec![ParameterDesc {
                name: String::from("speed"),
                default: Parameter::Number(0.0),
            }],
            vec![StateDesc {
                id: String::from("idle"),
                source: clip_source(target, 1.0),
                speed: 1.0,
                looped: true,
            }],
            Vec::new(),
            0,
        );
        assert_ne!(rest, digest(&library(Arc::new(changed))));
    }
}
