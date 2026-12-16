use dome_ecs::{State as EcsState, StateHasher};
use dome_material::MaterialProperty;
use dome_material::material_animated_properties;
use dome_math::{Quat, Vec3};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SampleShape {
    Scalar,
    Vector,
    Vector4,
    Rotation,
    Weights,
}

macro_rules! property_components {
    (scalar) => {
        1
    };
    (vector3) => {
        3
    };
    (vector4) => {
        4
    };
}

macro_rules! property_shape {
    (scalar) => {
        SampleShape::Scalar
    };
    (vector3) => {
        SampleShape::Vector
    };
    (vector4) => {
        SampleShape::Vector4
    };
}

macro_rules! define_property {
    ($(($variant:ident, $gltf:literal, $kind:ident)),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Property {
            Translation,
            Rotation,
            Scale,
            Weights,
            Intensity,
            Color,
            Range,
            SpotInner,
            SpotOuter,
            $($variant),*
        }

        impl Property {
            pub fn components(self) -> usize {
                match self {
                    Self::Rotation | Self::Weights => 4,
                    Self::Translation | Self::Scale | Self::Color => 3,
                    Self::Intensity | Self::Range | Self::SpotInner | Self::SpotOuter => 1,
                    $(Self::$variant => property_components!($kind)),*
                }
            }

            pub fn name(self) -> &'static str {
                match self {
                    Self::Translation => "translation",
                    Self::Rotation => "rotation",
                    Self::Scale => "scale",
                    Self::Weights => "weights",
                    Self::Intensity => "intensity",
                    Self::Color => "color",
                    Self::Range => "range",
                    Self::SpotInner => "innerConeAngle",
                    Self::SpotOuter => "outerConeAngle",
                    $(Self::$variant => $gltf),*
                }
            }

            pub fn material(self) -> Option<MaterialProperty> {
                match self {
                    Self::Translation
                    | Self::Rotation
                    | Self::Scale
                    | Self::Weights
                    | Self::Intensity
                    | Self::Color
                    | Self::Range
                    | Self::SpotInner
                    | Self::SpotOuter => None,
                    $(Self::$variant => Some(MaterialProperty::$variant)),*
                }
            }

            pub fn from_material(property: MaterialProperty) -> Self {
                match property {
                    $(MaterialProperty::$variant => Self::$variant),*
                }
            }

            fn shape(self) -> SampleShape {
                match self {
                    Self::Rotation => SampleShape::Rotation,
                    Self::Weights => SampleShape::Weights,
                    Self::Translation | Self::Scale | Self::Color => SampleShape::Vector,
                    Self::Intensity | Self::Range | Self::SpotInner | Self::SpotOuter => {
                        SampleShape::Scalar
                    }
                    $(Self::$variant => property_shape!($kind)),*
                }
            }
        }
    };
}

material_animated_properties!(define_property);

pub const SPOT_CONE_TOLERANCE: f32 = 0.00001;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interpolation {
    Step,
    Linear,
    CubicSpline,
}

impl Interpolation {
    pub fn name(self) -> &'static str {
        match self {
            Self::Step => "step",
            Self::Linear => "linear",
            Self::CubicSpline => "cubic_spline",
        }
    }

    fn stride(self) -> usize {
        match self {
            Self::CubicSpline => 3,
            Self::Step | Self::Linear => 1,
        }
    }

    fn value_slot(self, key: usize) -> usize {
        match self {
            Self::CubicSpline => key * 3 + 1,
            Self::Step | Self::Linear => key,
        }
    }

    fn out_slot(self, key: usize) -> usize {
        key * 3 + 2
    }

    fn in_slot(self, key: usize) -> usize {
        key * 3
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    target: String,
    property: Property,
    interpolation: Interpolation,
    times: Vec<f32>,
    values: Vec<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sample {
    Vector(Vec3),
    Rotation(Quat),
    Weights([f32; 4]),
    Scalar(f32),
    Vector4([f32; 4]),
}

impl Track {
    pub fn new(
        target: impl Into<String>,
        property: Property,
        interpolation: Interpolation,
        times: Vec<f32>,
        values: Vec<f32>,
    ) -> Result<Self, String> {
        let target = target.into();
        if target.is_empty() {
            return Err(format!(
                "an animation track of {property:?} targets no node"
            ));
        }
        if times.is_empty() {
            return Err(format!("the track of {target} holds no key"));
        }
        if !times.iter().all(|time| time.is_finite()) {
            return Err(format!(
                "the track of {target} holds a time that is no finite number"
            ));
        }
        if !times.windows(2).all(|window| window[0] < window[1]) {
            return Err(format!("the track of {target} holds times out of order"));
        }
        let components = property.components();
        let expected = times.len() * components * interpolation.stride();
        if values.len() != expected {
            return Err(format!(
                "the track of {target} holds {} values where {expected} stand",
                values.len(),
            ));
        }
        if !values.iter().all(|value| value.is_finite()) {
            return Err(format!(
                "the track of {target} holds a value that is no finite number"
            ));
        }
        let mut track = Self {
            target,
            property,
            interpolation,
            times,
            values,
        };
        track.check_keys()?;
        if property == Property::Rotation {
            track.normalize_rotations();
        }
        Ok(track)
    }

    fn check_keys(&self) -> Result<(), String> {
        let components = self.property.components();
        for key in 0..self.times.len() {
            let at = self.interpolation.value_slot(key) * components;
            match self.property.shape() {
                SampleShape::Rotation => {
                    let values = self.values[at..at + 4].iter().map(|value| value * value);
                    if values.sum::<f32>() <= 0.0 {
                        return Err(format!(
                            "the track of {} holds the rotation key {key} of no rotation",
                            self.target,
                        ));
                    }
                }
                SampleShape::Vector if self.property == Property::Scale => {
                    for axis in 0..components {
                        if self.values[at + axis] == 0.0 {
                            return Err(format!(
                                "the track of {} collapses the scale of key {key}",
                                self.target,
                            ));
                        }
                    }
                    if key > 0 {
                        let previous = self.interpolation.value_slot(key - 1) * components;
                        for axis in 0..components {
                            if self.values[previous + axis] * self.values[at + axis] < 0.0 {
                                return Err(format!(
                                    "the track of {} passes the scale of axis {axis} through zero between keys {} and {key}",
                                    self.target,
                                    key - 1,
                                ));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub fn target(&self) -> &str {
        &self.target
    }

    pub fn bytes(&self) -> u64 {
        (self.target.len() + (self.times.len() + self.values.len()) * 4) as u64
    }

    pub fn property(&self) -> Property {
        self.property
    }

    pub fn interpolation(&self) -> Interpolation {
        self.interpolation
    }

    pub fn sample(&self, time: f32) -> Sample {
        assert!(
            time.is_finite(),
            "the track of {} samples no finite time",
            self.target,
        );
        if time <= self.times[0] {
            return self.sample_at(0);
        }
        let last = self.times.len() - 1;
        if time >= self.times[last] {
            return self.sample_at(last);
        }
        let next = self.times.partition_point(|held| *held <= time);
        self.segment(next - 1, next, time)
    }

    fn sample_at(&self, key: usize) -> Sample {
        let components = self.property.components();
        let slot = self.interpolation.value_slot(key);
        self.decode(slot * components)
    }

    fn segment(&self, first: usize, second: usize, time: f32) -> Sample {
        let components = self.property.components();
        let start = self.times[first];
        let end = self.times[second];
        let span = end - start;
        assert!(
            span > 0.0,
            "the track of {} holds two keys at one time",
            self.target,
        );
        let phase = (time - start) / span;
        match self.interpolation {
            Interpolation::Step => self.sample_at(first),
            Interpolation::Linear => {
                let a = self.interpolation.value_slot(first) * components;
                let b = self.interpolation.value_slot(second) * components;
                self.linear(a, b, phase)
            }
            Interpolation::CubicSpline => {
                let a = self.interpolation.value_slot(first) * components;
                let b = self.interpolation.value_slot(second) * components;
                let out = self.interpolation.out_slot(first) * components;
                let incoming = self.interpolation.in_slot(second) * components;
                self.cubic(a, b, out, incoming, phase, span)
            }
        }
    }

    fn linear(&self, a: usize, b: usize, phase: f32) -> Sample {
        let mix = |width: usize| -> [f32; 4] {
            let mut values = [0.0; 4];
            for (index, value) in values.iter_mut().enumerate().take(width) {
                *value = self.values[a + index] * (1.0 - phase) + self.values[b + index] * phase;
            }
            values
        };
        match self.property.shape() {
            SampleShape::Rotation => {
                let first = self.quaternion(a);
                let second = self.quaternion(b);
                Sample::Rotation(first.slerp(second, phase))
            }
            SampleShape::Weights | SampleShape::Vector4 => {
                let values = mix(4);
                if self.property == Property::Weights {
                    Sample::Weights(values)
                } else {
                    Sample::Vector4(values)
                }
            }
            SampleShape::Scalar => Sample::Scalar(mix(1)[0]),
            SampleShape::Vector => {
                let values = mix(3);
                Sample::Vector(Vec3::new(values[0], values[1], values[2]))
            }
        }
    }

    fn cubic(
        &self,
        a: usize,
        b: usize,
        out: usize,
        incoming: usize,
        phase: f32,
        span: f32,
    ) -> Sample {
        let phase2 = phase * phase;
        let phase3 = phase2 * phase;
        let h00 = 2.0 * phase3 - 3.0 * phase2 + 1.0;
        let h10 = phase3 - 2.0 * phase2 + phase;
        let h01 = -2.0 * phase3 + 3.0 * phase2;
        let h11 = phase3 - phase2;
        let mix = |width: usize| -> [f32; 4] {
            let mut values = [0.0; 4];
            for (index, value) in values.iter_mut().enumerate().take(width) {
                *value = h00 * self.values[a + index]
                    + h10 * span * self.values[out + index]
                    + h01 * self.values[b + index]
                    + h11 * span * self.values[incoming + index];
            }
            values
        };
        match self.property.shape() {
            SampleShape::Rotation => {
                let values = mix(4);
                let rotation = Quat::new(values[0], values[1], values[2], values[3]);
                Sample::Rotation(rotation.normalize())
            }
            SampleShape::Weights => Sample::Weights(mix(4)),
            SampleShape::Scalar => Sample::Scalar(mix(1)[0]),
            SampleShape::Vector4 => Sample::Vector4(mix(4)),
            SampleShape::Vector => {
                let values = mix(3);
                Sample::Vector(Vec3::new(values[0], values[1], values[2]))
            }
        }
    }

    fn decode(&self, at: usize) -> Sample {
        match self.property.shape() {
            SampleShape::Rotation => Sample::Rotation(self.quaternion(at)),
            SampleShape::Weights => Sample::Weights(self.weights4(at)),
            SampleShape::Scalar => Sample::Scalar(self.values[at]),
            SampleShape::Vector4 => Sample::Vector4(self.weights4(at)),
            SampleShape::Vector => Sample::Vector(self.vector(at)),
        }
    }

    fn weights4(&self, at: usize) -> [f32; 4] {
        [
            self.values[at],
            self.values[at + 1],
            self.values[at + 2],
            self.values[at + 3],
        ]
    }

    fn vector(&self, at: usize) -> Vec3 {
        Vec3::new(self.values[at], self.values[at + 1], self.values[at + 2])
    }

    fn quaternion(&self, at: usize) -> Quat {
        Quat::new(
            self.values[at],
            self.values[at + 1],
            self.values[at + 2],
            self.values[at + 3],
        )
    }

    fn normalize_rotations(&mut self) {
        let components = self.property.components();
        for key in 0..self.times.len() {
            let at = self.interpolation.value_slot(key) * components;
            let rotation = self.quaternion(at);
            let normalized = rotation.normalize();
            self.values[at] = normalized.x;
            self.values[at + 1] = normalized.y;
            self.values[at + 2] = normalized.z;
            self.values[at + 3] = normalized.w;
        }
    }

    fn duration(&self) -> f32 {
        self.times[self.times.len() - 1]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    tracks: Vec<Track>,
    duration: f32,
}

impl Clip {
    pub fn new(tracks: Vec<Track>) -> Self {
        let duration = tracks.iter().map(Track::duration).fold(0.0, f32::max);
        Self { tracks, duration }
    }

    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    pub fn bytes(&self) -> u64 {
        self.tracks.iter().map(Track::bytes).sum()
    }

    pub fn duration(&self) -> f32 {
        self.duration
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }
}

impl EcsState for Track {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_text(&self.target);
        state.feed_text(self.property.name());
        state.feed_text(self.interpolation.name());
        state.feed_u64(self.times.len() as u64);
        for time in &self.times {
            state.feed_f32(*time);
        }
        state.feed_u64(self.values.len() as u64);
        for value in &self.values {
            state.feed_f32(*value);
        }
    }
}

impl EcsState for Clip {
    fn feed_state(&self, state: &mut StateHasher) {
        EcsState::feed_state(&self.tracks, state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intensity_and_emissive_tracks_sample() {
        let intensity = Track::new(
            "lamp",
            Property::Intensity,
            Interpolation::Linear,
            vec![0.0, 2.0],
            vec![0.0, 40.0],
        )
        .unwrap();
        assert_eq!(intensity.sample(1.0), Sample::Scalar(20.0));
        assert_eq!(intensity.sample(4.0), Sample::Scalar(40.0));
        let emissive = Track::new(
            "m",
            Property::Emissive,
            Interpolation::Linear,
            vec![0.0, 2.0],
            vec![0.0, 0.0, 0.0, 1.0, 0.5, 0.25],
        )
        .unwrap();
        assert_eq!(
            emissive.sample(1.0),
            Sample::Vector(Vec3::new(0.5, 0.25, 0.125))
        );
        let color = Track::new(
            "lamp",
            Property::Color,
            Interpolation::Step,
            vec![0.0, 1.0],
            vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        )
        .unwrap();
        assert_eq!(color.sample(0.5), Sample::Vector(Vec3::new(1.0, 0.0, 0.0)));
    }

    #[test]
    fn every_material_property_keeps_its_gltf_channel_name() {
        for property in MaterialProperty::ALL {
            let listed = Property::from_material(*property);
            assert_eq!(listed.name(), property.gltf_name());
            assert_eq!(listed.material(), Some(*property));
            assert_eq!(listed.components(), property.components());
        }
    }
}
