use dome_math::Vec3;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IntensityOverride {
    pub value: f32,
    pub weight: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ColorOverride {
    pub value: Vec3,
    pub weight: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RangeOverride {
    pub value: f32,
    pub weight: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpotInnerOverride {
    pub value: f32,
    pub weight: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpotOuterOverride {
    pub value: f32,
    pub weight: f32,
}
