use crate::reference::ModelId;
use dome_material::{AddressMode, FilterMode, MipFilter, SamplerDesc};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub enum ImageSource {
    Path(PathBuf),
    Model { model: ModelId, image: u32 },
}

impl ImageSource {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Path(path) => Some(path),
            Self::Model { .. } => None,
        }
    }

    pub fn model(&self) -> Option<(&ModelId, u32)> {
        match self {
            Self::Path(_) => None,
            Self::Model { model, image } => Some((model, *image)),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageEntry {
    pub id: String,
    pub source: ImageSource,
    pub sampler: SamplerDesc,
}

impl ImageEntry {
    pub fn new(id: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        Self {
            id: id.into(),
            source: ImageSource::Path(path.into()),
            sampler: material_sampler(),
        }
    }

    pub fn embedded(id: impl Into<String>, model: ModelId, image: u32) -> Self {
        Self {
            id: id.into(),
            source: ImageSource::Model { model, image },
            sampler: material_sampler(),
        }
    }

    pub fn with_sampler(mut self, sampler: SamplerDesc) -> Self {
        self.sampler = sampler;
        self
    }
}

pub fn material_sampler() -> SamplerDesc {
    SamplerDesc::default()
}

pub const FILTER_NAMES: &[&str] = FilterMode::NAMES;
pub const MIP_FILTER_NAMES: &[&str] = MipFilter::NAMES;
pub const ADDRESS_NAMES: &[&str] = AddressMode::NAMES;

pub fn filter_of(name: &str) -> Option<FilterMode> {
    FilterMode::of(name)
}

pub fn mip_of(name: &str) -> Option<MipFilter> {
    MipFilter::of(name)
}

pub fn address_of(name: &str) -> Option<AddressMode> {
    AddressMode::of(name)
}

pub fn filter_name(value: FilterMode) -> &'static str {
    value.name()
}

pub fn mip_name(value: MipFilter) -> &'static str {
    value.name()
}

pub fn address_name(value: AddressMode) -> &'static str {
    value.name()
}

impl crate::table::Identified for ImageEntry {
    fn id(&self) -> &str {
        &self.id
    }
}
