use crate::ClipSource;
use crate::graph::AnimationGraph;
use crate::layer::AnimationLayer;
use crate::pose::Pose;
use dome_ecs::Entity;
use dome_ecs::StateHasher;
use dome_ecs::World;
use dome_math::Transform;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub(crate) struct AnimationPlayer {
    layers: Vec<AnimationLayer>,
    primary: usize,
    pose: Pose,
}

impl AnimationPlayer {
    pub(crate) fn new(
        state: String,
        source: Arc<ClipSource>,
        speed: f32,
        looped: bool,
        playing: bool,
    ) -> Self {
        let start = start_of(&source, speed);
        Self {
            layers: vec![AnimationLayer::new(
                state, source, start, speed, looped, playing, 1.0,
            )],
            primary: 0,
            pose: Pose::new(),
        }
    }

    pub(crate) fn layers(&self) -> &[AnimationLayer] {
        &self.layers
    }

    pub(crate) fn feed(&self, state: &mut StateHasher) {
        state.feed_u64(self.layers.len() as u64);
        state.feed_u64(self.primary as u64);
        for layer in &self.layers {
            layer.feed(state);
        }
    }

    pub(crate) fn posed(&self) -> &[Entity] {
        self.pose.posed()
    }

    pub(crate) fn time(&self) -> f32 {
        self.primary_layer().time()
    }

    pub(crate) fn progress(&self) -> f32 {
        self.primary_layer().progress()
    }

    pub(crate) fn set_time(&mut self, time: f32) {
        self.primary_layer_mut().set_time(time);
    }

    pub(crate) fn set_playing(&mut self, playing: bool) {
        for (index, layer) in self.layers.iter_mut().enumerate() {
            if !playing {
                layer.pause();
            } else if index == self.primary {
                layer.resume();
            } else {
                layer.play();
            }
        }
    }

    pub(crate) fn fade_to(
        &mut self,
        state: String,
        source: Arc<ClipSource>,
        speed: f32,
        looped: bool,
        duration: f32,
        playing: bool,
    ) {
        assert!(
            duration.is_finite() && duration >= 0.0,
            "an animation fade of {duration} is no finite non-negative span",
        );
        self.pose.invalidate();
        let start = start_of(&source, speed);
        if duration == 0.0 {
            self.layers.clear();
            self.layers.push(AnimationLayer::new(
                state, source, start, speed, looped, playing, 1.0,
            ));
            self.primary = 0;
            return;
        }
        for layer in &mut self.layers {
            layer.fade_to(0.0, duration);
        }
        self.layers.push({
            let mut layer = AnimationLayer::new(state, source, start, speed, looped, playing, 0.0);
            layer.fade_to(1.0, duration);
            layer
        });
        self.primary = self.layers.len() - 1;
    }

    pub(crate) fn rebase(&mut self, graph: &AnimationGraph) {
        self.pose.invalidate();
        let mut index = 0;
        while index < self.layers.len() {
            let name = self.layers[index].state().to_owned();
            match graph.state(&name) {
                Some(at) => {
                    let state = &graph.states()[at];
                    self.layers[index].rebase(
                        Arc::clone(state.source()),
                        state.speed(),
                        state.looped(),
                    );
                    index += 1;
                }
                None => {
                    self.layers.remove(index);
                    if index < self.primary {
                        self.primary -= 1;
                    }
                }
            }
        }
        if !self.layers.is_empty() {
            self.primary = self.primary.min(self.layers.len() - 1);
        }
    }

    pub(crate) fn advance(&mut self, delta: f32) -> bool {
        assert!(delta.is_finite(), "an animation delta of {delta} is finite");
        let mut changed = false;
        for layer in &mut self.layers {
            let active = layer.active();
            changed |= layer.advance(delta);
            if active != layer.active() {
                self.pose.invalidate();
            }
        }
        let mut index = 0;
        while index < self.layers.len() {
            if self.layers[index].retiring() {
                self.layers.remove(index);
                self.pose.invalidate();
                changed = true;
                if self.layers.is_empty() {
                    self.primary = 0;
                } else if index < self.primary {
                    self.primary -= 1;
                } else if index == self.primary {
                    self.primary = self.layers.len() - 1;
                }
            } else {
                index += 1;
            }
        }
        changed
    }

    pub(crate) fn pose(&mut self, world: &World) -> &[(Entity, Transform)] {
        self.pose.resolve(world, &self.layers)
    }

    pub(crate) fn posed_weights(&self) -> &[(Entity, ([f32; 4], f32))] {
        self.pose.posed_weights()
    }

    pub(crate) fn cleared_weights(&self) -> &[Entity] {
        self.pose.cleared_weights()
    }

    pub(crate) fn posed_emissives(&self) -> &[(Entity, (dome_math::Vec3, f32))] {
        self.pose.posed_emissives()
    }

    pub(crate) fn cleared_emissives(&self) -> &[Entity] {
        self.pose.cleared_emissives()
    }

    pub(crate) fn posed_intensities(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_intensities()
    }

    pub(crate) fn cleared_intensities(&self) -> &[Entity] {
        self.pose.cleared_intensities()
    }

    pub(crate) fn posed_colors(&self) -> &[(Entity, (dome_math::Vec3, f32))] {
        self.pose.posed_colors()
    }

    pub(crate) fn cleared_colors(&self) -> &[Entity] {
        self.pose.cleared_colors()
    }

    pub(crate) fn posed_strengths(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_strengths()
    }

    pub(crate) fn cleared_strengths(&self) -> &[Entity] {
        self.pose.cleared_strengths()
    }

    pub(crate) fn posed_base_colors(&self) -> &[(Entity, ([f32; 4], f32))] {
        self.pose.posed_base_colors()
    }

    pub(crate) fn cleared_base_colors(&self) -> &[Entity] {
        self.pose.cleared_base_colors()
    }

    pub(crate) fn posed_metallics(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_metallics()
    }

    pub(crate) fn cleared_metallics(&self) -> &[Entity] {
        self.pose.cleared_metallics()
    }

    pub(crate) fn posed_roughnesses(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_roughnesses()
    }

    pub(crate) fn cleared_roughnesses(&self) -> &[Entity] {
        self.pose.cleared_roughnesses()
    }

    pub(crate) fn posed_ranges(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_ranges()
    }

    pub(crate) fn cleared_ranges(&self) -> &[Entity] {
        self.pose.cleared_ranges()
    }

    pub(crate) fn posed_spot_inners(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_spot_inners()
    }

    pub(crate) fn cleared_spot_inners(&self) -> &[Entity] {
        self.pose.cleared_spot_inners()
    }

    pub(crate) fn posed_spot_outers(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_spot_outers()
    }

    pub(crate) fn cleared_spot_outers(&self) -> &[Entity] {
        self.pose.cleared_spot_outers()
    }

    pub(crate) fn posed_dispersions(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_dispersions()
    }

    pub(crate) fn cleared_dispersions(&self) -> &[Entity] {
        self.pose.cleared_dispersions()
    }

    pub(crate) fn posed_iors(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_iors()
    }

    pub(crate) fn cleared_iors(&self) -> &[Entity] {
        self.pose.cleared_iors()
    }

    pub(crate) fn posed_iridescence_iors(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_iridescence_iors()
    }

    pub(crate) fn cleared_iridescence_iors(&self) -> &[Entity] {
        self.pose.cleared_iridescence_iors()
    }

    pub(crate) fn posed_iridescence_thickness_minimums(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_iridescence_thickness_minimums()
    }

    pub(crate) fn cleared_iridescence_thickness_minimums(&self) -> &[Entity] {
        self.pose.cleared_iridescence_thickness_minimums()
    }

    pub(crate) fn posed_iridescence_thickness_maximums(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_iridescence_thickness_maximums()
    }

    pub(crate) fn cleared_iridescence_thickness_maximums(&self) -> &[Entity] {
        self.pose.cleared_iridescence_thickness_maximums()
    }

    pub(crate) fn posed_transmissions(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_transmissions()
    }

    pub(crate) fn cleared_transmissions(&self) -> &[Entity] {
        self.pose.cleared_transmissions()
    }

    pub(crate) fn posed_speculars(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_speculars()
    }

    pub(crate) fn cleared_speculars(&self) -> &[Entity] {
        self.pose.cleared_speculars()
    }

    pub(crate) fn posed_attenuation_colors(&self) -> &[(Entity, (dome_math::Vec3, f32))] {
        self.pose.posed_attenuation_colors()
    }

    pub(crate) fn cleared_attenuation_colors(&self) -> &[Entity] {
        self.pose.cleared_attenuation_colors()
    }

    pub(crate) fn posed_attenuation_distances(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_attenuation_distances()
    }

    pub(crate) fn cleared_attenuation_distances(&self) -> &[Entity] {
        self.pose.cleared_attenuation_distances()
    }

    pub(crate) fn posed_thicknesses(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_thicknesses()
    }

    pub(crate) fn cleared_thicknesses(&self) -> &[Entity] {
        self.pose.cleared_thicknesses()
    }

    pub(crate) fn posed_sheen_colors(&self) -> &[(Entity, (dome_math::Vec3, f32))] {
        self.pose.posed_sheen_colors()
    }

    pub(crate) fn cleared_sheen_colors(&self) -> &[Entity] {
        self.pose.cleared_sheen_colors()
    }

    pub(crate) fn posed_specular_colors(&self) -> &[(Entity, (dome_math::Vec3, f32))] {
        self.pose.posed_specular_colors()
    }

    pub(crate) fn cleared_specular_colors(&self) -> &[Entity] {
        self.pose.cleared_specular_colors()
    }

    pub(crate) fn posed_sheen_roughnesses(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_sheen_roughnesses()
    }

    pub(crate) fn cleared_sheen_roughnesses(&self) -> &[Entity] {
        self.pose.cleared_sheen_roughnesses()
    }

    pub(crate) fn posed_clearcoats(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_clearcoats()
    }

    pub(crate) fn cleared_clearcoats(&self) -> &[Entity] {
        self.pose.cleared_clearcoats()
    }

    pub(crate) fn posed_clearcoat_roughnesses(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_clearcoat_roughnesses()
    }

    pub(crate) fn cleared_clearcoat_roughnesses(&self) -> &[Entity] {
        self.pose.cleared_clearcoat_roughnesses()
    }

    pub(crate) fn posed_iridescences(&self) -> &[(Entity, (f32, f32))] {
        self.pose.posed_iridescences()
    }

    pub(crate) fn cleared_iridescences(&self) -> &[Entity] {
        self.pose.cleared_iridescences()
    }

    pub(crate) fn stale(&self) -> bool {
        self.pose.stale()
    }

    fn primary_layer(&self) -> &AnimationLayer {
        self.layers
            .get(self.primary)
            .unwrap_or_else(|| panic!("the animation holds no layer to play"))
    }

    fn primary_layer_mut(&mut self) -> &mut AnimationLayer {
        let primary = self.primary;
        self.layers
            .get_mut(primary)
            .unwrap_or_else(|| panic!("the animation holds no layer to play"))
    }
}

fn start_of(source: &ClipSource, speed: f32) -> f32 {
    if speed < 0.0 {
        source.clip().duration()
    } else {
        0.0
    }
}
