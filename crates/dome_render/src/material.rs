use crate::abi::Fvec4;
use crate::abi::{ALPHA_BLEND, ALPHA_MASK, ALPHA_OPAQUE, MaterialRecord, MaterialTextureRecord};
use crate::stats::Footprint;
use crate::watermark::Watermark;
use dome_gpu::{
    AddressMode, Device, FilterMode, MipFilter, Queue, Sampler, SamplerDesc, SamplerTable,
    TableCapacity, Texture, TextureFormat, TextureRange, TextureTable, TextureUsages,
};
use dome_math::{Vec2, Vec3};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const FLAT_NORMAL: [u8; 4] = [128, 128, 255, 255];

pub(crate) const DEFAULT_TEXTURES: u32 = 3;
pub(crate) const DEFAULT_SAMPLERS: u32 = 1;
pub(crate) const IMAGE_SLOTS: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AlphaMode {
    Opaque,
    Mask,
    Blend,
}

impl AlphaMode {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Opaque => "opaque",
            Self::Mask => "mask",
            Self::Blend => "blend",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        match name {
            "opaque" => Some(Self::Opaque),
            "mask" => Some(Self::Mask),
            "blend" => Some(Self::Blend),
            _ => None,
        }
    }

    pub(crate) const fn code(self) -> u32 {
        match self {
            Self::Opaque => ALPHA_OPAQUE,
            Self::Mask => ALPHA_MASK,
            Self::Blend => ALPHA_BLEND,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextureCoordinate {
    First,
    Second,
}

impl TextureCoordinate {
    pub const fn index(self) -> u32 {
        match self {
            Self::First => crate::abi::TEXTURE_COORDINATE_FIRST,
            Self::Second => crate::abi::TEXTURE_COORDINATE_SECOND,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextureTransform {
    pub offset: Vec2,
    pub rotation: f32,
    pub scale: Vec2,
}

impl TextureTransform {
    pub const IDENTITY: Self = Self {
        offset: Vec2::ZERO,
        rotation: 0.0,
        scale: Vec2::ONE,
    };

    fn record(self) -> (Fvec4, Fvec4) {
        let (sine, cosine) = self.rotation.sin_cos();
        (
            Fvec4 {
                x: self.offset.x,
                y: self.offset.y,
                z: self.scale.x,
                w: self.scale.y,
            },
            Fvec4 {
                x: cosine,
                y: sine,
                z: 0.0,
                w: 0.0,
            },
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Material {
    index: u32,
    generation: u32,
}

impl Material {
    pub(crate) fn index(self) -> u32 {
        self.index
    }
}

#[derive(Clone)]
pub struct MaterialImage {
    texture: Texture,
    sampler: Sampler,
    coordinate: TextureCoordinate,
    transform: TextureTransform,
}

impl MaterialImage {
    pub fn new(texture: Texture, sampler: Sampler) -> Self {
        assert!(
            texture.usages().contains(TextureUsages::TEXTURE_BINDING),
            "a material image holds an unsampled texture",
        );
        Self {
            texture,
            sampler,
            coordinate: TextureCoordinate::First,
            transform: TextureTransform::IDENTITY,
        }
    }

    pub fn coordinate(mut self, coordinate: TextureCoordinate) -> Self {
        self.coordinate = coordinate;
        self
    }

    pub fn transform(mut self, transform: TextureTransform) -> Self {
        assert!(
            transform.offset.x.is_finite()
                && transform.offset.y.is_finite()
                && transform.scale.x.is_finite()
                && transform.scale.y.is_finite()
                && transform.rotation.is_finite(),
            "a material image holds a texture transform of no finite number",
        );
        self.transform = transform;
        self
    }
}

pub struct MaterialDesc {
    base_color: Vec3,
    alpha: f32,
    alpha_mode: AlphaMode,
    alpha_cutoff: f32,
    double_sided: bool,
    base_color_image: Option<MaterialImage>,
    metallic: f32,
    roughness: f32,
    metallic_roughness_image: Option<MaterialImage>,
    normal_image: Option<MaterialImage>,
    normal_scale: f32,
    occlusion_image: Option<MaterialImage>,
    occlusion_strength: f32,
    emissive: Vec3,
    emissive_image: Option<MaterialImage>,
}

impl MaterialDesc {
    pub fn new(base_color: Vec3) -> Self {
        assert!(
            (0.0..=1.0).contains(&base_color.x)
                && (0.0..=1.0).contains(&base_color.y)
                && (0.0..=1.0).contains(&base_color.z),
            "a material of base color {base_color:?} lies outside the unit cube",
        );
        Self {
            base_color,
            alpha: 1.0,
            alpha_mode: AlphaMode::Opaque,
            alpha_cutoff: 0.5,
            double_sided: false,
            base_color_image: None,
            metallic: 0.0,
            roughness: 1.0,
            metallic_roughness_image: None,
            normal_image: None,
            normal_scale: 1.0,
            occlusion_image: None,
            occlusion_strength: 1.0,
            emissive: Vec3::ZERO,
            emissive_image: None,
        }
    }

    pub fn double_sided(mut self, double_sided: bool) -> Self {
        self.double_sided = double_sided;
        self
    }

    pub fn base_color_image(mut self, image: MaterialImage) -> Self {
        self.base_color_image = Some(image);
        self
    }

    pub fn alpha(mut self, alpha: f32) -> Self {
        assert!(
            (0.0..=1.0).contains(&alpha),
            "a material of alpha {alpha} lies outside the unit range",
        );
        self.alpha = alpha;
        self
    }

    pub fn alpha_mode(mut self, mode: AlphaMode) -> Self {
        self.alpha_mode = mode;
        self
    }

    pub fn alpha_cutoff(mut self, cutoff: f32) -> Self {
        assert!(
            cutoff.is_finite() && cutoff >= 0.0,
            "a material of alpha cutoff {cutoff} lies below zero",
        );
        self.alpha_cutoff = cutoff;
        self
    }

    pub fn metallic(mut self, metallic: f32) -> Self {
        assert!(
            (0.0..=1.0).contains(&metallic),
            "a material of metallic {metallic} lies outside the metallic range",
        );
        self.metallic = metallic;
        self
    }

    pub fn roughness(mut self, roughness: f32) -> Self {
        assert!(
            (0.0..=1.0).contains(&roughness),
            "a material of roughness {roughness} lies outside the scatter range",
        );
        self.roughness = roughness;
        self
    }

    pub fn metallic_roughness_image(mut self, image: MaterialImage) -> Self {
        self.metallic_roughness_image = Some(image);
        self
    }

    pub fn normal_image(mut self, image: MaterialImage) -> Self {
        self.normal_image = Some(image);
        self
    }

    pub fn normal_scale(mut self, scale: f32) -> Self {
        assert!(
            scale.is_finite(),
            "a material of normal scale {scale} scales no normal",
        );
        self.normal_scale = scale;
        self
    }

    pub fn occlusion_image(mut self, image: MaterialImage) -> Self {
        self.occlusion_image = Some(image);
        self
    }

    pub fn occlusion_strength(mut self, strength: f32) -> Self {
        assert!(
            (0.0..=1.0).contains(&strength),
            "a material of occlusion strength {strength} lies outside the unit range",
        );
        self.occlusion_strength = strength;
        self
    }

    pub fn emissive(mut self, emissive: Vec3) -> Self {
        assert!(
            emissive.x >= 0.0 && emissive.y >= 0.0 && emissive.z >= 0.0,
            "a material emits the light {emissive:?}",
        );
        self.emissive = emissive;
        self
    }

    pub fn emissive_image(mut self, image: MaterialImage) -> Self {
        self.emissive_image = Some(image);
        self
    }

    fn images(&self) -> [Option<&MaterialImage>; IMAGE_SLOTS as usize] {
        [
            self.base_color_image.as_ref(),
            self.metallic_roughness_image.as_ref(),
            self.normal_image.as_ref(),
            self.occlusion_image.as_ref(),
            self.emissive_image.as_ref(),
        ]
    }
}

#[derive(Clone)]
struct Defaults {
    white_srgb: Texture,
    white_linear: Texture,
    flat_normal: Texture,
    clamp: Sampler,
}

#[derive(Clone, Copy)]
struct Demand {
    textures: u32,
    samplers: u32,
}

struct Page {
    textures: TextureTable,
    samplers: SamplerTable,
    texture_counts: Vec<u32>,
    sampler_counts: Vec<u32>,
    defaults: Defaults,
    white_srgb_index: u32,
    white_linear_index: u32,
    flat_normal_index: u32,
    clamp_index: u32,
}

impl Page {
    fn bytes(&self) -> u64 {
        self.textures.bytes()
            + self.samplers.bytes()
            + (self.texture_counts.capacity() + self.sampler_counts.capacity()) as u64
                * std::mem::size_of::<u32>() as u64
    }

    fn new(device: &Device, capacity: TableCapacity, defaults: &Defaults) -> Self {
        let mut textures = TextureTable::new(device, capacity.textures, &defaults.white_srgb);
        let mut samplers = SamplerTable::new(device, capacity.samplers, &defaults.clamp);
        let mut texture_counts = vec![0; capacity.textures as usize];
        let white_srgb_index = textures.add(&defaults.white_srgb);
        let white_linear_index = textures.add(&defaults.white_linear);
        let flat_normal_index = textures.add(&defaults.flat_normal);
        for index in [white_srgb_index, white_linear_index, flat_normal_index] {
            texture_counts[index as usize] = 1;
        }
        let mut sampler_counts = vec![0; capacity.samplers as usize];
        let clamp_index = samplers.add(&defaults.clamp);
        sampler_counts[clamp_index as usize] = 1;
        Self {
            textures,
            samplers,
            texture_counts,
            sampler_counts,
            defaults: defaults.clone(),
            white_srgb_index,
            white_linear_index,
            flat_normal_index,
            clamp_index,
        }
    }

    fn demand(&self, desc: &MaterialDesc) -> Demand {
        let mut textures = Vec::new();
        let mut samplers: Vec<SamplerDesc> = Vec::new();
        for image in desc.images().into_iter().flatten() {
            let identity = image.texture.range();
            if !textures.contains(&identity) && self.textures.position(&image.texture).is_none() {
                textures.push(identity);
            }
            let sampler = image.sampler.desc();
            if !samplers.contains(&sampler) && self.samplers.position(sampler).is_none() {
                samplers.push(sampler);
            }
        }
        Demand {
            textures: textures.len() as u32,
            samplers: samplers.len() as u32,
        }
    }

    fn fits(&self, demand: Demand) -> bool {
        demand.textures <= self.textures.capacity() - self.textures.filled()
            && demand.samplers <= self.samplers.capacity() - self.samplers.filled()
    }

    fn accepts(&self, desc: &MaterialDesc) -> bool {
        self.fits(self.demand(desc))
    }

    fn record(&mut self, desc: &MaterialDesc) -> MaterialRecord {
        let (white_srgb, white_linear, flat_normal, clamp) = (
            self.white_srgb_index,
            self.white_linear_index,
            self.flat_normal_index,
            self.clamp_index,
        );
        MaterialRecord {
            base_color: Fvec4 {
                x: desc.base_color.x,
                y: desc.base_color.y,
                z: desc.base_color.z,
                w: desc.alpha,
            },
            emissive: vector(desc.emissive),
            base_color_texture: self.texture(desc.base_color_image.as_ref(), white_srgb, clamp),
            metallic_roughness_texture: self.texture(
                desc.metallic_roughness_image.as_ref(),
                white_linear,
                clamp,
            ),
            normal_texture: self.texture(desc.normal_image.as_ref(), flat_normal, clamp),
            occlusion_texture: self.texture(desc.occlusion_image.as_ref(), white_linear, clamp),
            emissive_texture: self.texture(desc.emissive_image.as_ref(), white_srgb, clamp),
            metallic: desc.metallic,
            roughness: desc.roughness,
            normal_scale: desc.normal_scale,
            occlusion_strength: desc.occlusion_strength,
            alpha_mode: desc.alpha_mode.code(),
            alpha_cutoff: desc.alpha_cutoff,
            double_sided: u32::from(desc.double_sided),
            pad0: 0,
        }
    }

    fn texture(
        &mut self,
        image: Option<&MaterialImage>,
        texture: u32,
        sampler: u32,
    ) -> MaterialTextureRecord {
        let (image, sampler, coordinate, (placement, rotation)) = match image {
            Some(image) => (
                self.acquire_texture(&image.texture),
                self.acquire_sampler(&image.sampler),
                image.coordinate.index(),
                image.transform.record(),
            ),
            None => {
                self.acquire_texture_index(texture);
                self.acquire_sampler_index(sampler);
                (
                    texture,
                    sampler,
                    TextureCoordinate::First.index(),
                    TextureTransform::IDENTITY.record(),
                )
            }
        };
        MaterialTextureRecord {
            image,
            sampler,
            coordinate,
            pad0: 0,
            placement,
            rotation,
        }
    }

    fn acquire_texture(&mut self, texture: &Texture) -> u32 {
        match self.textures.position(texture) {
            Some(index) => {
                self.acquire_texture_index(index);
                index
            }
            None => {
                let index = self.textures.add(texture);
                self.texture_counts[index as usize] = 1;
                index
            }
        }
    }

    fn acquire_texture_index(&mut self, index: u32) {
        self.texture_counts[index as usize] += 1;
    }

    fn release_texture(&mut self, index: u32) {
        let count = &mut self.texture_counts[index as usize];
        assert!(*count > 0, "a material page releases an unheld texture");
        *count -= 1;
        if *count == 0 {
            self.textures.release(index, &self.defaults.white_srgb);
        }
    }

    fn acquire_sampler(&mut self, sampler: &Sampler) -> u32 {
        match self.samplers.position(sampler.desc()) {
            Some(index) => {
                self.acquire_sampler_index(index);
                index
            }
            None => {
                let index = self.samplers.add(sampler);
                self.sampler_counts[index as usize] = 1;
                index
            }
        }
    }

    fn acquire_sampler_index(&mut self, index: u32) {
        self.sampler_counts[index as usize] += 1;
    }

    fn release_sampler(&mut self, index: u32) {
        let count = &mut self.sampler_counts[index as usize];
        assert!(*count > 0, "a material page releases an unheld sampler");
        *count -= 1;
        if *count == 0 {
            self.samplers.release(index, &self.defaults.clamp);
        }
    }

    fn release(&mut self, record: &MaterialRecord) {
        for held in [
            record.base_color_texture,
            record.metallic_roughness_texture,
            record.normal_texture,
            record.occlusion_texture,
            record.emissive_texture,
        ] {
            self.release_texture(held.image);
            self.release_sampler(held.sampler);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct ShadowTexture {
    image: Option<TextureRange>,
    coordinate: u32,
    placement: [u32; 4],
    rotation: [u32; 4],
}

impl ShadowTexture {
    fn of(desc: &MaterialDesc) -> Self {
        let (coordinate, (placement, rotation)) = match &desc.base_color_image {
            Some(image) => (image.coordinate.index(), image.transform.record()),
            None => (
                TextureCoordinate::First.index(),
                TextureTransform::IDENTITY.record(),
            ),
        };
        Self {
            image: desc
                .base_color_image
                .as_ref()
                .map(|image| image.texture.range()),
            coordinate,
            placement: [
                placement.x.to_bits(),
                placement.y.to_bits(),
                placement.z.to_bits(),
                placement.w.to_bits(),
            ],
            rotation: [
                rotation.x.to_bits(),
                rotation.y.to_bits(),
                rotation.z.to_bits(),
                rotation.w.to_bits(),
            ],
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct ShadowMaterial {
    mask: bool,
    cutoff: u32,
    alpha: u32,
    texture: ShadowTexture,
}

impl ShadowMaterial {
    fn of(desc: &MaterialDesc) -> Self {
        Self {
            mask: desc.alpha_mode == AlphaMode::Mask,
            cutoff: desc.alpha_cutoff.to_bits(),
            alpha: desc.alpha.to_bits(),
            texture: ShadowTexture::of(desc),
        }
    }

    fn differs(self, other: Self) -> bool {
        (self.mask || other.mask) && self != other
    }
}

fn shadow_texture_of(desc: &MaterialDesc) -> Option<(Texture, u64)> {
    let texture = desc.base_color_image.as_ref()?.texture.clone();
    let revision = texture.revision();
    Some((texture, revision))
}

pub(crate) struct MaterialLibrary {
    device: Device,
    capacity: TableCapacity,
    defaults: Defaults,
    pages: Vec<Page>,
    records: Vec<MaterialRecord>,
    modes: Vec<AlphaMode>,
    sided: Vec<bool>,
    shadow: Vec<ShadowMaterial>,
    shadow_textures: Vec<Option<(Texture, u64)>>,
    shadow_dirty: Vec<u32>,
    generations: Vec<u32>,
    occupied: Vec<bool>,
    free: Vec<u32>,
    material_pages: Vec<u32>,
    dirty: Vec<u32>,
    watermark: Watermark,
}

impl MaterialLibrary {
    pub(crate) fn new(device: &Device, queue: &Queue, capacity: TableCapacity) -> Self {
        assert!(
            capacity.textures >= DEFAULT_TEXTURES,
            "a material page of {} images opens without the {DEFAULT_TEXTURES} default images every material samples",
            capacity.textures,
        );
        assert!(
            capacity.samplers >= DEFAULT_SAMPLERS,
            "a material page of {} samplers opens without the {DEFAULT_SAMPLERS} default sampler every material samples",
            capacity.samplers,
        );
        let white_srgb = Texture::new(
            device,
            "dome material white",
            1,
            1,
            1,
            TextureFormat::Rgba8UnormSrgb,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        white_srgb.write(queue, &WHITE);
        let white_linear = Texture::new(
            device,
            "dome material linear white",
            1,
            1,
            1,
            TextureFormat::Rgba8Unorm,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        white_linear.write(queue, &WHITE);
        let flat_normal = Texture::new(
            device,
            "dome material flat normal",
            1,
            1,
            1,
            TextureFormat::Rgba8Unorm,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        flat_normal.write(queue, &FLAT_NORMAL);
        let clamp = Sampler::new(
            device,
            SamplerDesc {
                min_filter: FilterMode::Nearest,
                mag_filter: FilterMode::Nearest,
                mip_filter: MipFilter::Nearest,
                address_mode_u: AddressMode::ClampToEdge,
                address_mode_v: AddressMode::ClampToEdge,
                compare: None,
            },
        );
        Self {
            device: device.clone(),
            capacity,
            defaults: Defaults {
                white_srgb,
                white_linear,
                flat_normal,
                clamp,
            },
            pages: Vec::new(),
            records: Vec::new(),
            modes: Vec::new(),
            sided: Vec::new(),
            shadow: Vec::new(),
            shadow_textures: Vec::new(),
            shadow_dirty: Vec::new(),
            generations: Vec::new(),
            occupied: Vec::new(),
            free: Vec::new(),
            material_pages: Vec::new(),
            dirty: Vec::new(),
            watermark: Watermark::new(),
        }
    }

    fn page_for(&mut self, desc: &MaterialDesc) -> u32 {
        if let Some(page) = (0..self.pages.len()).find(|page| self.pages[*page].accepts(desc)) {
            return page as u32;
        }
        let page = Page::new(&self.device, self.capacity, &self.defaults);
        let demand = page.demand(desc);
        assert!(
            page.fits(demand),
            "a material of {} images and {} samplers outruns the {} images and {} samplers of an empty page",
            demand.textures,
            demand.samplers,
            self.capacity.textures,
            self.capacity.samplers,
        );
        self.pages.push(page);
        (self.pages.len() - 1) as u32
    }

    pub(crate) fn add(&mut self, desc: MaterialDesc) -> Material {
        self.validate(&desc);
        let reused = self.free.pop();
        if let Some(index) = reused {
            let held = self.records[index as usize];
            let page = self.material_pages[index as usize];
            self.pages[page as usize].release(&held);
        }
        let page = self.page_for(&desc);
        let record = self.pages[page as usize].record(&desc);
        let shadow = ShadowMaterial::of(&desc);
        let shadow_texture = shadow_texture_of(&desc);
        let index = match reused {
            Some(index) => {
                if self.shadow[index as usize].differs(shadow) {
                    self.shadow_dirty.push(index);
                }
                self.records[index as usize] = record;
                self.modes[index as usize] = desc.alpha_mode;
                self.sided[index as usize] = desc.double_sided;
                self.shadow[index as usize] = shadow;
                self.shadow_textures[index as usize] = shadow_texture;
                self.generations[index as usize] += 1;
                self.occupied[index as usize] = true;
                self.material_pages[index as usize] = page;
                index
            }
            None => {
                let index = self.records.len() as u32;
                self.records.push(record);
                self.modes.push(desc.alpha_mode);
                self.sided.push(desc.double_sided);
                self.shadow.push(shadow);
                self.shadow_textures.push(shadow_texture);
                self.generations.push(1);
                self.occupied.push(true);
                self.material_pages.push(page);
                index
            }
        };
        self.touch(index);
        Material {
            index,
            generation: self.generations[index as usize],
        }
    }

    pub(crate) fn remove(&mut self, material: Material) {
        self.assert_held(material);
        let at = material.index as usize;
        let held = self.records[at];
        let page = &mut self.pages[self.material_pages[at] as usize];
        page.release(&held);
        self.records[at] = page.record(&MaterialDesc::new(Vec3::ONE));
        self.modes[at] = AlphaMode::Opaque;
        self.sided[at] = false;
        self.shadow[at] = ShadowMaterial::of(&MaterialDesc::new(Vec3::ONE));
        self.shadow_textures[at] = None;
        self.occupied[at] = false;
        self.free.push(material.index);
        self.touch(material.index);
    }

    pub(crate) fn set(&mut self, material: Material, desc: MaterialDesc) {
        self.validate(&desc);
        self.assert_held(material);
        let at = material.index as usize;
        let held = self.records[at];
        self.pages[self.material_pages[at] as usize].release(&held);
        let page = self.page_for(&desc);
        self.records[at] = self.pages[page as usize].record(&desc);
        self.modes[at] = desc.alpha_mode;
        self.sided[at] = desc.double_sided;
        self.material_pages[at] = page;
        let shadow = ShadowMaterial::of(&desc);
        if self.shadow[at].differs(shadow) {
            self.shadow_dirty.push(material.index);
        }
        self.shadow[at] = shadow;
        self.shadow_textures[at] = shadow_texture_of(&desc);
        self.touch(material.index);
    }

    pub(crate) fn take_shadow_dirty(&mut self, out: &mut Vec<u32>) {
        for at in 0..self.occupied.len() {
            if !self.occupied[at] || !self.shadow[at].mask {
                continue;
            }
            let Some((texture, snapshot)) = self.shadow_textures[at].as_mut() else {
                continue;
            };
            let revision = texture.revision();
            if revision == *snapshot {
                continue;
            }
            *snapshot = revision;
            self.shadow_dirty.push(at as u32);
        }
        out.clear();
        out.append(&mut self.shadow_dirty);
    }

    fn assert_held(&self, material: Material) {
        assert!(
            self.occupied
                .get(material.index as usize)
                .copied()
                .unwrap_or(false)
                && self.generations[material.index as usize] == material.generation,
            "material {} belongs to another renderer",
            material.index
        );
    }

    fn touch(&mut self, index: u32) {
        self.dirty.push(index);
    }

    pub(crate) fn take_dirty(&mut self, out: &mut Vec<u32>) {
        out.clear();
        out.append(&mut self.dirty);
    }

    fn validate(&self, desc: &MaterialDesc) {
        assert!(
            desc.base_color_image
                .as_ref()
                .is_none_or(|image| image.texture.format() == TextureFormat::Rgba8UnormSrgb),
            "a material samples a base color image of another format",
        );
        assert!(
            desc.emissive_image
                .as_ref()
                .is_none_or(|image| image.texture.format() == TextureFormat::Rgba8UnormSrgb),
            "a material samples an emissive image of another format",
        );
        assert!(
            desc.metallic_roughness_image
                .as_ref()
                .is_none_or(|image| image.texture.format() == TextureFormat::Rgba8Unorm),
            "a material samples a metallic roughness image of another format",
        );
        assert!(
            desc.normal_image
                .as_ref()
                .is_none_or(|image| image.texture.format() == TextureFormat::Rgba8Unorm),
            "a material samples a normal image of another format",
        );
        assert!(
            desc.occlusion_image
                .as_ref()
                .is_none_or(|image| image.texture.format() == TextureFormat::Rgba8Unorm),
            "a material samples an occlusion image of another format",
        );
        assert!(
            desc.alpha.is_finite() && (0.0..=1.0).contains(&desc.alpha),
            "a material of alpha {} lies outside the unit range",
            desc.alpha,
        );
        assert!(
            desc.alpha_cutoff.is_finite() && desc.alpha_cutoff >= 0.0,
            "a material of alpha cutoff {} lies below zero",
            desc.alpha_cutoff,
        );
    }

    pub(crate) fn mode(&self, material: Material) -> AlphaMode {
        self.assert_held(material);
        self.modes[material.index as usize]
    }

    pub(crate) fn double_sided(&self, material: Material) -> bool {
        self.assert_held(material);
        self.sided[material.index as usize]
    }

    pub(crate) fn page(&self, material: Material) -> u32 {
        self.assert_held(material);
        self.material_pages[material.index as usize]
    }

    pub(crate) fn page_count(&self) -> u32 {
        self.pages.len() as u32
    }

    pub(crate) fn reclaim(&mut self) {
        if !self
            .watermark
            .due(self.footprint().resident, self.footprint().used)
        {
            return;
        }
        while self.pages.len() > 1 && self.trailing_page_empty() {
            self.pages.pop();
        }
    }

    fn trailing_page_empty(&self) -> bool {
        let last = self.pages.len() as u32 - 1;
        !self
            .occupied
            .iter()
            .enumerate()
            .any(|(at, held)| *held && self.material_pages[at] == last)
    }

    pub(crate) fn footprint(&self) -> Footprint {
        let rows = (self.records.capacity() * std::mem::size_of::<MaterialRecord>()) as u64;
        let pages = self.pages.iter().map(Page::bytes).sum::<u64>();
        let used = (self.occupied.iter().filter(|held| **held).count()
            * std::mem::size_of::<MaterialRecord>()) as u64;
        Footprint::of(rows + pages, used)
    }

    pub(crate) fn textures(&self, page: u32) -> &TextureTable {
        &self.pages[page as usize].textures
    }

    pub(crate) fn samplers(&self, page: u32) -> &SamplerTable {
        &self.pages[page as usize].samplers
    }

    pub(crate) fn records(&self) -> &[MaterialRecord] {
        &self.records
    }
}

fn vector(value: Vec3) -> Fvec4 {
    Fvec4 {
        x: value.x,
        y: value.y,
        z: value.z,
        w: 0.0,
    }
}
