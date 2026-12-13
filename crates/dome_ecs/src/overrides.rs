use dome_math::{Vec3, Vec4};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EmissiveOverride(pub Vec3);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IntensityOverride(pub f32);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ColorOverride(pub Vec3);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EmissiveStrengthOverride(pub f32);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BaseColorOverride(pub Vec4);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MetallicOverride(pub f32);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RoughnessOverride(pub f32);
