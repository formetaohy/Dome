use crate::AnimationGraph;
use crate::Parameter;
use crate::graph::State;
use crate::player::AnimationPlayer;
use crate::pose::Pose;
use dome_ecs::{Entity, StateHasher, World, WorldView};
use dome_math::Transform;
use std::sync::Arc;

#[derive(Clone)]
pub struct AnimationMachine {
    graph: Arc<AnimationGraph>,
    values: Vec<Parameter>,
    current: usize,
    player: AnimationPlayer,
    playing: bool,
    fade: f32,
}

impl AnimationMachine {
    pub fn new(graph: Arc<AnimationGraph>, playing: bool, fade: f32) -> Self {
        assert!(
            fade.is_finite() && fade >= 0.0,
            "an animation fade of {fade} is no finite non-negative span",
        );
        let entry = graph.entry();
        let state = &graph.states()[entry];
        let player = AnimationPlayer::new(
            String::from(state.id()),
            Arc::clone(state.source()),
            state.speed(),
            state.looped(),
            playing,
        );
        Self {
            values: graph.defaults(),
            graph,
            current: entry,
            player,
            playing,
            fade,
        }
    }

    pub fn graph(&self) -> &AnimationGraph {
        &self.graph
    }

    pub(crate) fn feed(&self, state: &mut StateHasher) {
        dome_ecs::State::feed_state(self.graph.as_ref(), state);
        state.feed_u64(self.current as u64);
        state.feed_u64(self.values.len() as u64);
        for value in &self.values {
            match value {
                Parameter::Number(number) => {
                    state.feed_u32(0);
                    state.feed_f32(*number);
                }
                Parameter::Boolean(flag) => {
                    state.feed_u32(1);
                    state.feed_bool(*flag);
                }
            }
        }
        state.feed_bool(self.playing);
        state.feed_f32(self.fade);
        self.player.feed(state);
    }

    pub fn rebase(&mut self, graph: Arc<AnimationGraph>) {
        let state = String::from(self.state().id());
        let defaults = graph.defaults();
        let mut values = defaults.clone();
        for (index, (name, _)) in graph.parameters().enumerate() {
            if let Some(value) = self.parameter(name)
                && value.shares_kind(defaults[index])
            {
                values[index] = value;
            }
        }
        self.values = values;
        match graph.state(&state) {
            Some(current) => {
                self.player.rebase(&graph);
                if self.player.layers().is_empty() {
                    self.player = self.enterable(&graph, current);
                } else {
                    self.player.set_playing(self.playing);
                }
                self.current = current;
            }
            None => {
                self.current = graph.entry();
                self.player = self.enterable(&graph, self.current);
            }
        }
        self.graph = graph;
    }

    pub fn state(&self) -> &State {
        &self.graph.states()[self.current]
    }

    pub fn time(&self) -> f32 {
        self.player.time()
    }

    pub fn set_time(&mut self, time: f32) {
        self.player.set_time(time);
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
        self.player.set_playing(playing);
    }

    pub fn fade(&self) -> f32 {
        self.fade
    }

    pub fn set_fade(&mut self, fade: f32) {
        assert!(
            fade.is_finite() && fade >= 0.0,
            "an animation fade of {fade} is no finite non-negative span",
        );
        self.fade = fade;
    }

    pub fn set_state(&mut self, id: &str) -> Result<(), String> {
        let index = self.graph.state(id).ok_or_else(|| {
            format!(
                "the animation graph {} holds no state {id}",
                self.graph.name()
            )
        })?;
        let fade = self.fade;
        self.enter(index, fade);
        Ok(())
    }

    pub fn parameter(&self, name: &str) -> Option<Parameter> {
        self.graph.parameter(name).map(|index| self.values[index])
    }

    pub fn parameters(&self) -> impl Iterator<Item = (&str, Parameter)> + '_ {
        self.graph
            .parameters()
            .zip(self.values.iter().copied())
            .map(|((name, _), value)| (name, value))
    }

    pub fn set_parameter(&mut self, name: &str, value: Parameter) -> Result<(), String> {
        let index = self.graph.parameter(name).ok_or_else(|| {
            format!(
                "the animation graph {} holds no parameter {name}",
                self.graph.name(),
            )
        })?;
        if !self.values[index].shares_kind(value) {
            return Err(format!(
                "the animation parameter {name} of {} holds a {}, not a {}",
                self.graph.name(),
                self.values[index].name(),
                value.name(),
            ));
        }
        self.values[index] = value;
        Ok(())
    }

    pub fn advance(&mut self, delta: f32) -> bool {
        assert!(delta.is_finite(), "an animation delta of {delta} is finite");
        let mut changed = self.player.advance(delta);
        if !self.playing() || self.player.layers().len() > 1 {
            return changed;
        }
        let progress = self.player.progress();
        let duration = self.state().source().clip().duration();
        let mut chosen = None;
        for transition in self.graph.transitions_from(self.current) {
            let exit = transition.exit();
            let exited = exit == 0.0 || progress >= exit * duration;
            if exited && transition.holds(&self.values) {
                chosen = Some((transition.to(), transition.fade()));
                break;
            }
        }
        if let Some((to, fade)) = chosen {
            self.enter(to, fade);
            changed = true;
        }
        changed
    }

    pub fn pose(&mut self, world: &World) -> &[(Entity, Transform)] {
        self.player.pose(world)
    }

    pub fn pose_view(&mut self, world: &WorldView) -> &[(Entity, Transform)] {
        self.player.pose_view(world)
    }

    pub(crate) fn resolve_view(&mut self, world: &WorldView) -> &Pose {
        self.player.resolve_view(world)
    }

    pub fn posed_weights(&self) -> &[(Entity, ([f32; 4], f32))] {
        self.player.posed_weights()
    }

    pub fn cleared_weights(&self) -> &[Entity] {
        self.player.cleared_weights()
    }

    pub fn posed_intensities(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_intensities()
    }

    pub fn cleared_intensities(&self) -> &[Entity] {
        self.player.cleared_intensities()
    }

    pub fn posed_colors(&self) -> &[(Entity, (dome_math::Vec3, f32))] {
        self.player.posed_colors()
    }

    pub fn cleared_colors(&self) -> &[Entity] {
        self.player.cleared_colors()
    }

    pub fn posed_ranges(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_ranges()
    }

    pub fn cleared_ranges(&self) -> &[Entity] {
        self.player.cleared_ranges()
    }

    pub fn posed_spot_inners(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_spot_inners()
    }

    pub fn cleared_spot_inners(&self) -> &[Entity] {
        self.player.cleared_spot_inners()
    }

    pub fn posed_spot_outers(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_spot_outers()
    }

    pub fn cleared_spot_outers(&self) -> &[Entity] {
        self.player.cleared_spot_outers()
    }

    pub fn posed_material(&self) -> &[(Entity, dome_material::MaterialOverride)] {
        self.player.posed_material()
    }

    pub fn cleared_material(&self) -> &[Entity] {
        self.player.cleared_material()
    }
    pub fn stale(&self) -> bool {
        self.player.stale()
    }

    pub fn posed(&self) -> &[Entity] {
        self.player.posed()
    }

    fn enter(&mut self, index: usize, fade: f32) {
        let state = &self.graph.states()[index];
        self.player.fade_to(
            String::from(state.id()),
            Arc::clone(state.source()),
            state.speed(),
            state.looped(),
            fade,
            self.playing,
        );
        self.current = index;
    }

    fn enterable(&self, graph: &AnimationGraph, index: usize) -> AnimationPlayer {
        let state = &graph.states()[index];
        AnimationPlayer::new(
            String::from(state.id()),
            Arc::clone(state.source()),
            state.speed(),
            state.looped(),
            self.playing,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Clip, ClipSource, Comparison, ConditionDesc, Interpolation, ParameterDesc, Property,
        StateDesc, Track, TransitionDesc,
    };
    use dome_ecs::{StateHasher, World};

    fn source() -> Arc<ClipSource> {
        let mut world = World::new();
        let target = world.spawn();
        let track = Track::new(
            "node",
            Property::Translation,
            Interpolation::Linear,
            vec![0.0, 1.0],
            vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        )
        .expect("a translation track holds its samples");
        Arc::new(ClipSource::new(
            "clip",
            Arc::new(Clip::new(vec![track])),
            Arc::from([target]),
        ))
    }

    fn graph(fade: f32) -> Arc<AnimationGraph> {
        Arc::new(AnimationGraph::new(
            "graph",
            vec![ParameterDesc {
                name: String::from("speed"),
                default: Parameter::Number(0.0),
            }],
            vec![
                StateDesc {
                    id: String::from("idle"),
                    source: source(),
                    speed: 1.0,
                    looped: true,
                },
                StateDesc {
                    id: String::from("walk"),
                    source: source(),
                    speed: 1.0,
                    looped: true,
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
            0,
        ))
    }

    fn machine() -> AnimationMachine {
        AnimationMachine::new(graph(0.25), true, 0.5)
    }

    fn digest(machine: &AnimationMachine) -> u64 {
        let mut state = StateHasher::new();
        machine.feed(&mut state);
        state.finish()
    }

    #[test]
    fn every_machine_field_reaches_the_digest() {
        let base = machine();
        let rest = digest(&base);
        let mut held = machine();
        held.graph = graph(0.5);
        assert_ne!(rest, digest(&held), "graph");
        let mut held = machine();
        held.current = 1;
        assert_ne!(rest, digest(&held), "current");
        let mut held = machine();
        held.values[0] = Parameter::Number(1.0);
        assert_ne!(rest, digest(&held), "values");
        let mut held = machine();
        held.playing = false;
        assert_ne!(rest, digest(&held), "playing");
        let mut held = machine();
        held.fade = 1.0;
        assert_ne!(rest, digest(&held), "fade");
        let mut held = machine();
        held.player.set_time(0.5);
        assert_ne!(rest, digest(&held), "player");
    }
}
