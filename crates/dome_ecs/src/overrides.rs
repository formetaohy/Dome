use dome_math::{Vec3, Vec4};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EmissiveOverride {
    pub value: Vec3,
    pub weight: f32,
}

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
pub struct EmissiveStrengthOverride {
    pub value: f32,
    pub weight: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BaseColorOverride {
    pub value: Vec4,
    pub weight: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MetallicOverride {
    pub value: f32,
    pub weight: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RoughnessOverride {
    pub value: f32,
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

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DispersionOverride {
    pub value: f32,
    pub weight: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SheenColorOverride {
    pub value: Vec3,
    pub weight: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SheenRoughnessOverride {
    pub value: f32,
    pub weight: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClearcoatOverride {
    pub value: f32,
    pub weight: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClearcoatRoughnessOverride {
    pub value: f32,
    pub weight: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IridescenceOverride {
    pub value: f32,
    pub weight: f32,
}
