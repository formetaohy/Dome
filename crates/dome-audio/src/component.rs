use crate::source::Source;
use dome_ecs::{State, StateHasher};

#[derive(Clone)]
pub struct AudioSource {
    name: String,
    source: Source,
    bus: String,
    gain: f32,
    looping: bool,
    spatial: bool,
    min_distance: f32,
    max_distance: f32,
    pitch: f32,
    priority: u8,
    playing: bool,
    generation: u64,
}

impl AudioSource {
    pub fn new(name: impl Into<String>, source: Source) -> Self {
        Self {
            name: name.into(),
            source,
            bus: String::new(),
            gain: 1.0,
            looping: false,
            spatial: true,
            min_distance: 1.0,
            max_distance: 50.0,
            pitch: 1.0,
            priority: 0,
            playing: false,
            generation: 0,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn source(&self) -> &Source {
        &self.source
    }

    pub fn set_source(&mut self, source: Source) {
        self.source = source;
    }

    pub fn priority(&self) -> u8 {
        self.priority
    }

    pub fn set_priority(&mut self, priority: u8) {
        self.priority = priority;
    }

    pub fn bus(&self) -> &str {
        &self.bus
    }

    pub fn set_bus(&mut self, bus: impl Into<String>) {
        self.bus = bus.into();
    }

    pub fn gain(&self) -> f32 {
        self.gain
    }

    pub fn set_gain(&mut self, gain: f32) {
        assert!(
            gain.is_finite() && gain >= 0.0,
            "an audio source of gain {gain} plays silence or less",
        );
        self.gain = gain;
    }

    pub fn looping(&self) -> bool {
        self.looping
    }

    pub fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    pub fn spatial(&self) -> bool {
        self.spatial
    }

    pub fn set_spatial(&mut self, spatial: bool) {
        self.spatial = spatial;
    }

    pub fn min_distance(&self) -> f32 {
        self.min_distance
    }

    pub fn max_distance(&self) -> f32 {
        self.max_distance
    }

    pub fn set_distances(&mut self, min_distance: f32, max_distance: f32) {
        assert!(
            min_distance.is_finite() && min_distance > 0.0,
            "an audio source of {min_distance} units starts its falloff nowhere",
        );
        assert!(
            max_distance.is_finite() && max_distance > min_distance,
            "an audio source of {min_distance} to {max_distance} units falls off nowhere",
        );
        self.min_distance = min_distance;
        self.max_distance = max_distance;
    }

    pub fn pitch(&self) -> f32 {
        self.pitch
    }

    pub fn set_pitch(&mut self, pitch: f32) {
        assert!(
            pitch.is_finite() && pitch > 0.0,
            "an audio source of pitch {pitch} holds no frequency",
        );
        self.pitch = pitch;
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn play(&mut self) {
        if self.playing {
            return;
        }
        self.playing = true;
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn stop(&mut self) {
        self.playing = false;
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn finished(&mut self, generation: u64) -> bool {
        if self.generation == generation {
            self.playing = false;
            return true;
        }
        false
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioListener;

impl State for AudioSource {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_text(&self.name);
        state.feed_text(&self.bus);
        state.feed_f32(self.gain);
        state.feed_bool(self.looping);
        state.feed_bool(self.spatial);
        state.feed_f32(self.min_distance);
        state.feed_f32(self.max_distance);
        state.feed_f32(self.pitch);
        state.feed_u32(u32::from(self.priority));
        state.feed_bool(self.playing);
        state.feed_u64(self.generation);
        state.feed_u32(match self.source {
            Source::Decoded(_) => 0,
            Source::Stream(_) => 1,
        });
        state.feed_u64(self.source.fingerprint());
        state.feed_u32(self.source.sample_rate());
        state.feed_u32(self.source.channels().count() as u32);
        state.feed_u64(self.source.frame_count());
    }
}

impl State for AudioListener {
    fn feed_state(&self, _state: &mut StateHasher) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sound::{Channels, Sound};
    use crate::source::Source;
    use dome_ecs::{StateHasher, World};
    use std::sync::Arc;

    fn digest(world: &World) -> u64 {
        let mut state = StateHasher::new();
        world.feed_state(&mut state);
        state.finish()
    }

    fn sound(frames: Vec<f32>) -> Arc<Sound> {
        Arc::new(Sound::new(48_000, Channels::Mono, frames))
    }

    fn world_with(source: Arc<Sound>) -> World {
        let mut world = World::new();
        let entity = world.spawn();
        world.insert(entity, AudioSource::new("beep", Source::decoded(source)));
        world
    }

    #[test]
    fn audio_source_digest_is_stable_across_worlds() {
        let first = world_with(sound(vec![0.0, 0.25, 0.5, 0.25]));
        let second = world_with(sound(vec![0.0, 0.25, 0.5, 0.25]));
        assert_eq!(digest(&first), digest(&second));
        let changed = world_with(sound(vec![0.0, 0.25, 0.75, 0.25]));
        assert_ne!(digest(&first), digest(&changed));
    }

    #[test]
    fn audio_source_fields_reach_the_digest() {
        let base = world_with(sound(vec![0.0, 0.5]));
        let before = digest(&base);
        let mut world = world_with(sound(vec![0.0, 0.5]));
        let entity = world.entities().next().expect("the world holds its source");
        let mut source = world
            .get::<AudioSource>(entity)
            .expect("the source")
            .clone();
        source.set_bus("music");
        world.insert(entity, source);
        assert_ne!(before, digest(&world), "bus");
        let mut world = world_with(sound(vec![0.0, 0.5]));
        let mut source = world
            .get::<AudioSource>(entity)
            .expect("the source")
            .clone();
        source.set_gain(0.5);
        world.insert(entity, source);
        assert_ne!(before, digest(&world), "gain");
        let mut world = world_with(sound(vec![0.0, 0.5]));
        let mut source = world
            .get::<AudioSource>(entity)
            .expect("the source")
            .clone();
        source.set_looping(true);
        world.insert(entity, source);
        assert_ne!(before, digest(&world), "looping");
        let mut world = world_with(sound(vec![0.0, 0.5]));
        let mut source = world
            .get::<AudioSource>(entity)
            .expect("the source")
            .clone();
        source.set_spatial(false);
        world.insert(entity, source);
        assert_ne!(before, digest(&world), "spatial");
        let mut world = world_with(sound(vec![0.0, 0.5]));
        let mut source = world
            .get::<AudioSource>(entity)
            .expect("the source")
            .clone();
        source.set_distances(2.0, 40.0);
        world.insert(entity, source);
        assert_ne!(before, digest(&world), "distances");
        let mut world = world_with(sound(vec![0.0, 0.5]));
        let mut source = world
            .get::<AudioSource>(entity)
            .expect("the source")
            .clone();
        source.set_pitch(1.5);
        world.insert(entity, source);
        assert_ne!(before, digest(&world), "pitch");
        let mut world = world_with(sound(vec![0.0, 0.5]));
        let mut source = world
            .get::<AudioSource>(entity)
            .expect("the source")
            .clone();
        source.set_priority(3);
        world.insert(entity, source);
        assert_ne!(before, digest(&world), "priority");
        let mut world = world_with(sound(vec![0.0, 0.5]));
        let mut source = world
            .get::<AudioSource>(entity)
            .expect("the source")
            .clone();
        source.play();
        world.insert(entity, source);
        assert_ne!(before, digest(&world), "playing");
    }
}
