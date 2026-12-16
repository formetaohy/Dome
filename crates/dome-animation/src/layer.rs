use crate::ClipSource;
use dome_ecs::{State as EcsState, StateHasher};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Transport {
    Playing,
    Paused,
    Finished,
}

#[derive(Clone, Copy, Debug)]
struct Fade {
    from: f32,
    to: f32,
    duration: f32,
    elapsed: f32,
}

#[derive(Clone, Debug)]
pub(crate) struct AnimationLayer {
    state: String,
    source: Arc<ClipSource>,
    time: f32,
    speed: f32,
    looped: bool,
    transport: Transport,
    weight: f32,
    fade: Option<Fade>,
}

impl AnimationLayer {
    pub fn new(
        state: String,
        source: Arc<ClipSource>,
        time: f32,
        speed: f32,
        looped: bool,
        playing: bool,
        weight: f32,
    ) -> Self {
        assert!(time.is_finite(), "an animation time of {time} is finite");
        assert!(speed.is_finite(), "an animation speed of {speed} is finite");
        assert!(
            weight.is_finite() && weight >= 0.0,
            "an animation weight of {weight} is no finite non-negative number",
        );
        let mut layer = Self {
            state,
            source,
            time: 0.0,
            speed,
            looped,
            transport: if playing {
                Transport::Playing
            } else {
                Transport::Paused
            },
            weight,
            fade: None,
        };
        layer.set_time(time);
        layer
    }

    pub fn state(&self) -> &str {
        &self.state
    }

    pub fn source(&self) -> &ClipSource {
        &self.source
    }

    pub(crate) fn feed(&self, state: &mut StateHasher) {
        state.feed_text(&self.state);
        EcsState::feed_state(self.source.as_ref(), state);
        state.feed_f32(self.time);
        state.feed_f32(self.speed);
        state.feed_bool(self.looped);
        state.feed_u32(match self.transport {
            Transport::Playing => 0,
            Transport::Paused => 1,
            Transport::Finished => 2,
        });
        state.feed_f32(self.weight);
        match self.fade {
            Some(fade) => {
                state.feed_bool(true);
                state.feed_f32(fade.from);
                state.feed_f32(fade.to);
                state.feed_f32(fade.duration);
                state.feed_f32(fade.elapsed);
            }
            None => state.feed_bool(false),
        }
    }

    pub(crate) fn active(&self) -> bool {
        self.weight > 0.0
    }

    pub(crate) fn rebase(&mut self, source: Arc<ClipSource>, speed: f32, looped: bool) {
        assert!(speed.is_finite(), "an animation speed of {speed} is finite");
        let time = self.time;
        self.source = source;
        self.speed = speed;
        self.looped = looped;
        self.set_time(time);
    }

    pub fn time(&self) -> f32 {
        self.time
    }

    pub fn set_time(&mut self, time: f32) {
        assert!(time.is_finite(), "an animation time of {time} is finite");
        let duration = self.source.clip().duration();
        self.time = if duration > 0.0 {
            if self.looped {
                time.rem_euclid(duration)
            } else {
                time.clamp(0.0, duration)
            }
        } else {
            0.0
        };
    }

    pub(crate) fn progress(&self) -> f32 {
        let duration = self.source.clip().duration();
        if duration <= 0.0 {
            return 0.0;
        }
        if self.speed < 0.0 {
            duration - self.time
        } else {
            self.time
        }
    }

    pub(crate) fn play(&mut self) {
        if self.transport == Transport::Paused {
            self.transport = Transport::Playing;
        }
    }

    pub(crate) fn pause(&mut self) {
        if self.transport == Transport::Playing {
            self.transport = Transport::Paused;
        }
    }

    pub(crate) fn resume(&mut self) {
        match self.transport {
            Transport::Paused => self.transport = Transport::Playing,
            Transport::Finished => self.replay(),
            Transport::Playing => {}
        }
    }

    fn replay(&mut self) {
        let duration = self.source.clip().duration();
        self.set_time(if self.speed < 0.0 { duration } else { 0.0 });
        self.transport = Transport::Playing;
    }

    pub fn weight(&self) -> f32 {
        self.weight
    }

    pub fn fade_to(&mut self, weight: f32, duration: f32) {
        assert!(
            weight.is_finite() && weight >= 0.0,
            "an animation weight of {weight} is no finite non-negative number",
        );
        assert!(
            duration.is_finite() && duration >= 0.0,
            "an animation fade of {duration} is no finite non-negative span",
        );
        if duration == 0.0 {
            self.weight = weight;
            self.fade = None;
            return;
        }
        self.fade = Some(Fade {
            from: self.weight,
            to: weight,
            duration,
            elapsed: 0.0,
        });
    }

    pub(crate) fn advance(&mut self, delta: f32) -> bool {
        let mut changed = false;
        if let Some(mut fade) = self.fade {
            let step = delta.max(0.0);
            if step > 0.0 {
                changed = true;
                fade.elapsed = (fade.elapsed + step).min(fade.duration);
                let phase = fade.elapsed / fade.duration;
                self.weight = fade.from + (fade.to - fade.from) * phase;
                if fade.elapsed >= fade.duration {
                    self.weight = fade.to;
                    self.fade = None;
                } else {
                    self.fade = Some(fade);
                }
            }
        }
        if self.transport != Transport::Playing || delta == 0.0 {
            return changed;
        }
        let time = self.time + delta * self.speed;
        let duration = self.source.clip().duration();
        if duration <= 0.0 {
            self.time = 0.0;
            self.transport = Transport::Finished;
            return true;
        }
        if self.looped {
            self.time = time.rem_euclid(duration);
            changed |= self.speed != 0.0;
        } else if time >= duration {
            self.time = duration;
            self.transport = Transport::Finished;
            changed = true;
        } else if time < 0.0 {
            self.time = 0.0;
            self.transport = Transport::Finished;
            changed = true;
        } else {
            self.time = time;
            changed |= self.speed != 0.0;
        }
        changed
    }

    pub(crate) fn retiring(&self) -> bool {
        !self.active() && self.fade.is_none_or(|fade| fade.to <= 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Clip, ClipSource, Interpolation, Property, Track};
    use dome_ecs::World;

    fn source(value: f32) -> Arc<ClipSource> {
        let mut world = World::new();
        let target = world.spawn();
        let track = Track::new(
            "node",
            Property::Translation,
            Interpolation::Linear,
            vec![0.0, 1.0],
            vec![0.0, 0.0, 0.0, value, 0.0, 0.0],
        )
        .expect("a translation track holds its samples");
        Arc::new(ClipSource::new(
            "clip",
            Arc::new(Clip::new(vec![track])),
            Arc::from([target]),
        ))
    }

    fn layer() -> AnimationLayer {
        AnimationLayer::new(String::from("idle"), source(1.0), 0.5, 1.0, true, true, 1.0)
    }

    fn digest(layer: &AnimationLayer) -> u64 {
        let mut state = StateHasher::new();
        layer.feed(&mut state);
        state.finish()
    }

    #[test]
    fn every_layer_field_reaches_the_digest() {
        let base = layer();
        let rest = digest(&base);
        let mut held = layer();
        held.state = String::from("walk");
        assert_ne!(rest, digest(&held), "state");
        let mut held = layer();
        held.source = source(2.0);
        assert_ne!(rest, digest(&held), "source");
        let mut held = layer();
        held.time = 0.25;
        assert_ne!(rest, digest(&held), "time");
        let mut held = layer();
        held.speed = 2.0;
        assert_ne!(rest, digest(&held), "speed");
        let mut held = layer();
        held.looped = false;
        assert_ne!(rest, digest(&held), "looped");
        let mut held = layer();
        held.transport = Transport::Paused;
        assert_ne!(rest, digest(&held), "transport");
        let mut held = layer();
        held.weight = 0.5;
        assert_ne!(rest, digest(&held), "weight");
        let mut held = layer();
        held.fade = Some(Fade {
            from: 0.0,
            to: 1.0,
            duration: 1.0,
            elapsed: 0.25,
        });
        let faded = digest(&held);
        assert_ne!(rest, faded, "fade");
        let mut changed = held.clone();
        changed.fade = Some(Fade {
            from: 0.5,
            ..held.fade.expect("the layer fades")
        });
        assert_ne!(faded, digest(&changed), "fade.from");
        let mut changed = held.clone();
        changed.fade = Some(Fade {
            to: 0.5,
            ..held.fade.expect("the layer fades")
        });
        assert_ne!(faded, digest(&changed), "fade.to");
        let mut changed = held.clone();
        changed.fade = Some(Fade {
            duration: 2.0,
            ..held.fade.expect("the layer fades")
        });
        assert_ne!(faded, digest(&changed), "fade.duration");
        let mut changed = held.clone();
        changed.fade = Some(Fade {
            elapsed: 0.5,
            ..held.fade.expect("the layer fades")
        });
        assert_ne!(faded, digest(&changed), "fade.elapsed");
    }
}
