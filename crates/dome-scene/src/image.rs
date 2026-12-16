use crate::reference::ModelId;
use dome_render::{AddressMode, FilterMode, MipFilter, SamplerDesc};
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
    SamplerDesc {
        min_filter: FilterMode::Linear,
        mag_filter: FilterMode::Linear,
        mip_filter: MipFilter::Linear,
        address_mode_u: AddressMode::Repeat,
        address_mode_v: AddressMode::Repeat,
        compare: None,
    }
}

const FILTERS: [(&str, FilterMode); 2] = [
    ("linear", FilterMode::Linear),
    ("nearest", FilterMode::Nearest),
];
const MIP_FILTERS: [(&str, MipFilter); 3] = [
    ("none", MipFilter::None),
    ("linear", MipFilter::Linear),
    ("nearest", MipFilter::Nearest),
];
const ADDRESSES: [(&str, AddressMode); 3] = [
    ("repeat", AddressMode::Repeat),
    ("mirror", AddressMode::MirrorRepeat),
    ("clamp", AddressMode::ClampToEdge),
];

const fn names<const N: usize, T: Copy>(table: &[(&'static str, T); N]) -> [&'static str; N] {
    let mut names = [""; N];
    let mut index = 0;
    while index < N {
        names[index] = table[index].0;
        index += 1;
    }
    names
}

fn lookup<const N: usize, T: Copy>(table: &[(&'static str, T); N], name: &str) -> Option<T> {
    table
        .iter()
        .find(|(held, _)| *held == name)
        .map(|(_, value)| *value)
}

pub const FILTER_NAMES: &[&str] = &names(&FILTERS);
pub const MIP_FILTER_NAMES: &[&str] = &names(&MIP_FILTERS);
pub const ADDRESS_NAMES: &[&str] = &names(&ADDRESSES);

pub fn filter_of(name: &str) -> Option<FilterMode> {
    lookup(&FILTERS, name)
}

pub fn mip_of(name: &str) -> Option<MipFilter> {
    lookup(&MIP_FILTERS, name)
}

pub fn address_of(name: &str) -> Option<AddressMode> {
    lookup(&ADDRESSES, name)
}

fn name_of<const N: usize, T: Copy + PartialEq>(
    table: &[(&'static str, T); N],
    value: T,
) -> &'static str {
    table
        .iter()
        .find(|(_, held)| *held == value)
        .map(|(name, _)| *name)
        .unwrap_or_else(|| panic!("a sampler value names no table entry"))
}

pub fn filter_name(value: FilterMode) -> &'static str {
    name_of(&FILTERS, value)
}

pub fn mip_name(value: MipFilter) -> &'static str {
    name_of(&MIP_FILTERS, value)
}

pub fn address_name(value: AddressMode) -> &'static str {
    name_of(&ADDRESSES, value)
}

impl crate::table::Identified for ImageEntry {
    fn id(&self) -> &str {
        &self.id
    }
}
