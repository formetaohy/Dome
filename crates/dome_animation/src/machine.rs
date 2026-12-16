use crate::AnimationGraph;
use crate::Parameter;
use crate::graph::State;
use crate::player::AnimationPlayer;
use dome_ecs::{Entity, StateHasher, World};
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
        state.feed_text(self.graph.name());
        state.feed_text(self.state().id());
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

    pub fn posed_weights(&self) -> &[(Entity, ([f32; 4], f32))] {
        self.player.posed_weights()
    }

    pub fn cleared_weights(&self) -> &[Entity] {
        self.player.cleared_weights()
    }

    pub fn posed_emissives(&self) -> &[(Entity, (dome_math::Vec3, f32))] {
        self.player.posed_emissives()
    }

    pub fn cleared_emissives(&self) -> &[Entity] {
        self.player.cleared_emissives()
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

    pub fn posed_strengths(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_strengths()
    }

    pub fn cleared_strengths(&self) -> &[Entity] {
        self.player.cleared_strengths()
    }

    pub fn posed_base_colors(&self) -> &[(Entity, ([f32; 4], f32))] {
        self.player.posed_base_colors()
    }

    pub fn cleared_base_colors(&self) -> &[Entity] {
        self.player.cleared_base_colors()
    }

    pub fn posed_metallics(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_metallics()
    }

    pub fn cleared_metallics(&self) -> &[Entity] {
        self.player.cleared_metallics()
    }

    pub fn posed_roughnesses(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_roughnesses()
    }

    pub fn cleared_roughnesses(&self) -> &[Entity] {
        self.player.cleared_roughnesses()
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

    pub fn posed_dispersions(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_dispersions()
    }

    pub fn cleared_dispersions(&self) -> &[Entity] {
        self.player.cleared_dispersions()
    }

    pub fn posed_iors(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_iors()
    }

    pub fn cleared_iors(&self) -> &[Entity] {
        self.player.cleared_iors()
    }

    pub fn posed_iridescence_iors(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_iridescence_iors()
    }

    pub fn cleared_iridescence_iors(&self) -> &[Entity] {
        self.player.cleared_iridescence_iors()
    }

    pub fn posed_iridescence_thickness_minimums(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_iridescence_thickness_minimums()
    }

    pub fn cleared_iridescence_thickness_minimums(&self) -> &[Entity] {
        self.player.cleared_iridescence_thickness_minimums()
    }

    pub fn posed_iridescence_thickness_maximums(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_iridescence_thickness_maximums()
    }

    pub fn cleared_iridescence_thickness_maximums(&self) -> &[Entity] {
        self.player.cleared_iridescence_thickness_maximums()
    }

    pub fn posed_transmissions(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_transmissions()
    }

    pub fn cleared_transmissions(&self) -> &[Entity] {
        self.player.cleared_transmissions()
    }

    pub fn posed_speculars(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_speculars()
    }

    pub fn cleared_speculars(&self) -> &[Entity] {
        self.player.cleared_speculars()
    }

    pub fn posed_attenuation_colors(&self) -> &[(Entity, (dome_math::Vec3, f32))] {
        self.player.posed_attenuation_colors()
    }

    pub fn cleared_attenuation_colors(&self) -> &[Entity] {
        self.player.cleared_attenuation_colors()
    }

    pub fn posed_attenuation_distances(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_attenuation_distances()
    }

    pub fn cleared_attenuation_distances(&self) -> &[Entity] {
        self.player.cleared_attenuation_distances()
    }

    pub fn posed_thicknesses(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_thicknesses()
    }

    pub fn cleared_thicknesses(&self) -> &[Entity] {
        self.player.cleared_thicknesses()
    }

    pub fn posed_sheen_colors(&self) -> &[(Entity, (dome_math::Vec3, f32))] {
        self.player.posed_sheen_colors()
    }

    pub fn cleared_sheen_colors(&self) -> &[Entity] {
        self.player.cleared_sheen_colors()
    }

    pub fn posed_specular_colors(&self) -> &[(Entity, (dome_math::Vec3, f32))] {
        self.player.posed_specular_colors()
    }

    pub fn cleared_specular_colors(&self) -> &[Entity] {
        self.player.cleared_specular_colors()
    }

    pub fn posed_sheen_roughnesses(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_sheen_roughnesses()
    }

    pub fn cleared_sheen_roughnesses(&self) -> &[Entity] {
        self.player.cleared_sheen_roughnesses()
    }

    pub fn posed_clearcoats(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_clearcoats()
    }

    pub fn cleared_clearcoats(&self) -> &[Entity] {
        self.player.cleared_clearcoats()
    }

    pub fn posed_clearcoat_roughnesses(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_clearcoat_roughnesses()
    }

    pub fn cleared_clearcoat_roughnesses(&self) -> &[Entity] {
        self.player.cleared_clearcoat_roughnesses()
    }

    pub fn posed_iridescences(&self) -> &[(Entity, (f32, f32))] {
        self.player.posed_iridescences()
    }

    pub fn cleared_iridescences(&self) -> &[Entity] {
        self.player.cleared_iridescences()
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
