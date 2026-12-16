use crate::abi::Fvec4;
use crate::abi::{ALPHA_BLEND, ALPHA_MASK, ALPHA_OPAQUE, MaterialRecord, MaterialTextureRecord};
use crate::stats::Footprint;
use crate::watermark::Watermark;
use dome_ecs::{State, StateHasher};
use dome_gpu::{
    AddressMode, Device, FilterMode, MipFilter, Queue, Sampler, SamplerDesc, SamplerTable,
    TableCapacity, Texture, TextureFormat, TextureRange, TextureTable, TextureUsages,
};
pub use dome_material::AlphaMode;
use dome_material::{FactorField, FactorValue, MaterialFactors, MaterialOverride, TextureSlot};
pub use dome_material::{TextureCoordinate, TextureTransform};

use dome_math::Vec3;

const UNWATCHED: u32 = u32::MAX;
const WHITE: [u8; 4] = [255, 255, 255, 255];
const FLAT_NORMAL: [u8; 4] = [128, 128, 255, 255];
const ANISOTROPY_DEFAULT: [u8; 4] = [255, 128, 255, 255];

pub(crate) const DEFAULT_TEXTURES: u32 = 4;
pub(crate) const DEFAULT_SAMPLERS: u32 = 1;
pub(crate) const IMAGE_SLOTS: u32 = TextureSlot::COUNT as u32;

fn alpha_code(mode: AlphaMode) -> u32 {
    match mode {
        AlphaMode::Opaque => ALPHA_OPAQUE,
        AlphaMode::Mask => ALPHA_MASK,
        AlphaMode::Blend => ALPHA_BLEND,
    }
}

fn transform_record(transform: TextureTransform) -> (Fvec4, Fvec4) {
    let (sine, cosine) = transform.rotation.sin_cos();
    (
        Fvec4 {
            x: transform.offset.x,
            y: transform.offset.y,
            z: transform.scale.x,
            w: transform.scale.y,
        },
        Fvec4 {
            x: cosine,
            y: sine,
            z: 0.0,
            w: 0.0,
        },
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Material {
    index: u32,
    generation: u64,
    fingerprint: u64,
}

impl Material {
    pub(crate) fn index(self) -> u32 {
        self.index
    }

    #[cfg(test)]
    pub(crate) fn simulated(index: u32, generation: u64, fingerprint: u64) -> Self {
        Self {
            index,
            generation,
            fingerprint,
        }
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
            transform.is_finite(),
            "a material image holds a texture transform of no finite number",
        );
        self.transform = transform;
        self
    }
}

#[derive(Clone)]
pub struct MaterialDesc {
    factors: MaterialFactors,
    images: [Option<MaterialImage>; TextureSlot::COUNT],
}

impl std::ops::Deref for MaterialDesc {
    type Target = MaterialFactors;

    fn deref(&self) -> &MaterialFactors {
        &self.factors
    }
}

impl std::ops::DerefMut for MaterialDesc {
    fn deref_mut(&mut self) -> &mut MaterialFactors {
        &mut self.factors
    }
}

impl MaterialDesc {
    pub fn new(base_color: Vec3) -> Self {
        let mut held = Self::from_factors(MaterialFactors::default());
        held.set(FactorField::BaseColor, FactorValue::vector3(base_color));
        held
    }

    pub fn from_factors(factors: MaterialFactors) -> Self {
        if let Err(error) = factors.validate("the material") {
            panic!("{error}");
        }
        Self {
            factors,
            images: std::array::from_fn(|_| None),
        }
    }

    fn set(&mut self, field: FactorField, value: FactorValue) {
        self.factors.set_checked(field, value);
    }

    pub fn dispersion(mut self, dispersion: f32) -> Self {
        self.set(FactorField::Dispersion, FactorValue::number(dispersion));
        self
    }

    pub fn double_sided(mut self, double_sided: bool) -> Self {
        self.set(FactorField::DoubleSided, FactorValue::Bool(double_sided));
        self
    }

    pub fn image(mut self, slot: TextureSlot, image: MaterialImage) -> Self {
        self.images[slot.index()] = Some(image);
        self
    }

    pub fn alpha(mut self, alpha: f32) -> Self {
        self.set(FactorField::Alpha, FactorValue::number(alpha));
        self
    }

    pub fn alpha_mode(mut self, mode: AlphaMode) -> Self {
        self.set(FactorField::AlphaMode, FactorValue::Mode(mode));
        self
    }

    pub fn alpha_cutoff(mut self, cutoff: f32) -> Self {
        self.set(FactorField::AlphaCutoff, FactorValue::number(cutoff));
        self
    }

    pub fn metallic(mut self, metallic: f32) -> Self {
        self.set(FactorField::Metallic, FactorValue::number(metallic));
        self
    }

    pub fn roughness(mut self, roughness: f32) -> Self {
        self.set(FactorField::Roughness, FactorValue::number(roughness));
        self
    }

    pub fn normal_scale(mut self, scale: f32) -> Self {
        self.set(FactorField::NormalScale, FactorValue::number(scale));
        self
    }

    pub fn occlusion_strength(mut self, strength: f32) -> Self {
        self.set(
            FactorField::OcclusionStrength,
            FactorValue::number(strength),
        );
        self
    }

    pub fn emissive(mut self, emissive: Vec3) -> Self {
        self.set(FactorField::Emissive, FactorValue::vector3(emissive));
        self
    }

    pub fn emissive_strength(mut self, strength: f32) -> Self {
        self.set(FactorField::EmissiveStrength, FactorValue::number(strength));
        self
    }

    pub fn unlit(mut self, unlit: bool) -> Self {
        self.set(FactorField::Unlit, FactorValue::Bool(unlit));
        self
    }

    pub fn clearcoat(mut self, clearcoat: f32, clearcoat_roughness: f32) -> Self {
        self.set(FactorField::Clearcoat, FactorValue::number(clearcoat));
        self.set(
            FactorField::ClearcoatRoughness,
            FactorValue::number(clearcoat_roughness),
        );
        self
    }

    pub fn specular(mut self, specular: f32) -> Self {
        self.set(FactorField::Specular, FactorValue::number(specular));
        self
    }

    pub fn specular_color(mut self, specular_color: Vec3) -> Self {
        self.set(
            FactorField::SpecularColor,
            FactorValue::vector3(specular_color),
        );
        self
    }

    pub fn clearcoat_normal_scale(mut self, scale: f32) -> Self {
        self.set(
            FactorField::ClearcoatNormalScale,
            FactorValue::number(scale),
        );
        self
    }

    pub fn sheen(mut self, color: Vec3, roughness: f32) -> Self {
        self.set(FactorField::SheenColor, FactorValue::vector3(color));
        self.set(FactorField::SheenRoughness, FactorValue::number(roughness));
        self
    }

    pub fn anisotropy(mut self, strength: f32, rotation: f32) -> Self {
        self.set(FactorField::Anisotropy, FactorValue::number(strength));
        self.set(
            FactorField::AnisotropyRotation,
            FactorValue::number(rotation),
        );
        self
    }

    pub fn transmission(
        mut self,
        transmission: f32,
        ior: f32,
        thickness: f32,
        attenuation_color: Vec3,
        attenuation_distance: f32,
    ) -> Self {
        self.set(FactorField::Transmission, FactorValue::number(transmission));
        self.set(FactorField::Ior, FactorValue::number(ior));
        self.set(FactorField::Thickness, FactorValue::number(thickness));
        self.set(
            FactorField::AttenuationColor,
            FactorValue::vector3(attenuation_color),
        );
        self.set(
            FactorField::AttenuationDistance,
            FactorValue::number(attenuation_distance),
        );
        self
    }

    pub fn iridescence(
        mut self,
        strength: f32,
        ior: f32,
        thickness_minimum: f32,
        thickness_maximum: f32,
    ) -> Self {
        self.set(FactorField::Iridescence, FactorValue::number(strength));
        self.set(FactorField::IridescenceIor, FactorValue::number(ior));
        self.set(
            FactorField::IridescenceThicknessMinimum,
            FactorValue::number(thickness_minimum),
        );
        self.set(
            FactorField::IridescenceThicknessMaximum,
            FactorValue::number(thickness_maximum),
        );
        self
    }

    pub fn dielectric(mut self, dielectric: f32) -> Self {
        self.set(FactorField::Dielectric, FactorValue::number(dielectric));
        self
    }

    fn images(&self) -> [Option<&MaterialImage>; TextureSlot::COUNT] {
        std::array::from_fn(|at| self.images[at].as_ref())
    }
}

#[derive(Clone)]
struct Defaults {
    white_srgb: Texture,
    white_linear: Texture,
    flat_normal: Texture,
    anisotropy: Texture,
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
    anisotropy_index: u32,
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
        let anisotropy_index = textures.add(&defaults.anisotropy);
        for index in [
            white_srgb_index,
            white_linear_index,
            flat_normal_index,
            anisotropy_index,
        ] {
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
            anisotropy_index,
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

    fn slot_defaults(&self, slot: TextureSlot) -> (u32, u32) {
        match slot {
            TextureSlot::Normal | TextureSlot::ClearcoatNormal => {
                (self.flat_normal_index, self.clamp_index)
            }
            TextureSlot::Anisotropy => (self.anisotropy_index, self.clamp_index),
            _ if slot.srgb() => (self.white_srgb_index, self.clamp_index),
            _ => (self.white_linear_index, self.clamp_index),
        }
    }

    fn slot_texture(&mut self, desc: &MaterialDesc, slot: TextureSlot) -> MaterialTextureRecord {
        let (texture, sampler) = self.slot_defaults(slot);
        self.texture(desc.images[slot.index()].as_ref(), texture, sampler)
    }

    fn record(&mut self, desc: &MaterialDesc) -> MaterialRecord {
        let mut held: MaterialRecord = bytemuck::Zeroable::zeroed();
        held.base_color_texture = self.slot_texture(desc, TextureSlot::BaseColor);
        held.metallic_roughness_texture = self.slot_texture(desc, TextureSlot::MetallicRoughness);
        held.normal_texture = self.slot_texture(desc, TextureSlot::Normal);
        held.occlusion_texture = self.slot_texture(desc, TextureSlot::Occlusion);
        held.emissive_texture = self.slot_texture(desc, TextureSlot::Emissive);
        held.specular_texture = self.slot_texture(desc, TextureSlot::Specular);
        held.specular_color_texture = self.slot_texture(desc, TextureSlot::SpecularColor);
        held.clearcoat_texture = self.slot_texture(desc, TextureSlot::Clearcoat);
        held.clearcoat_roughness_texture = self.slot_texture(desc, TextureSlot::ClearcoatRoughness);
        held.clearcoat_normal_texture = self.slot_texture(desc, TextureSlot::ClearcoatNormal);
        held.sheen_color_texture = self.slot_texture(desc, TextureSlot::SheenColor);
        held.sheen_roughness_texture = self.slot_texture(desc, TextureSlot::SheenRoughness);
        held.anisotropy_texture = self.slot_texture(desc, TextureSlot::Anisotropy);
        held.transmission_texture = self.slot_texture(desc, TextureSlot::Transmission);
        held.thickness_texture = self.slot_texture(desc, TextureSlot::Thickness);
        held.iridescence_texture = self.slot_texture(desc, TextureSlot::Iridescence);
        held.iridescence_thickness_texture =
            self.slot_texture(desc, TextureSlot::IridescenceThickness);
        write_factors(&mut held, &desc.factors);
        held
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
                image.coordinate.index() as u32,
                transform_record(image.transform),
            ),
            None => {
                self.acquire_texture_index(texture);
                self.acquire_sampler_index(sampler);
                (
                    texture,
                    sampler,
                    TextureCoordinate::First.index() as u32,
                    transform_record(TextureTransform::IDENTITY),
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
        for held in record_textures(record) {
            self.release_texture(held.image);
            self.release_sampler(held.sampler);
        }
    }
}

fn record_textures(record: &MaterialRecord) -> [MaterialTextureRecord; TextureSlot::COUNT] {
    [
        record.base_color_texture,
        record.metallic_roughness_texture,
        record.normal_texture,
        record.occlusion_texture,
        record.emissive_texture,
        record.specular_texture,
        record.clearcoat_texture,
        record.clearcoat_roughness_texture,
        record.clearcoat_normal_texture,
        record.sheen_color_texture,
        record.sheen_roughness_texture,
        record.anisotropy_texture,
        record.transmission_texture,
        record.thickness_texture,
        record.iridescence_texture,
        record.iridescence_thickness_texture,
        record.specular_color_texture,
    ]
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
        let base = desc.images[TextureSlot::BaseColor.index()].as_ref();
        let (coordinate, (placement, rotation)) = match base {
            Some(image) => (
                image.coordinate.index() as u32,
                transform_record(image.transform),
            ),
            None => (
                TextureCoordinate::First.index() as u32,
                transform_record(TextureTransform::IDENTITY),
            ),
        };
        Self {
            image: base.map(|image| image.texture.range()),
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
    let texture = desc.images[TextureSlot::BaseColor.index()]
        .as_ref()?
        .texture
        .clone();
    let revision = texture.revision();
    Some((texture, revision))
}

#[derive(Clone)]
struct Held {
    page: u32,
    authored: MaterialFactors,
    effective: MaterialFactors,
    shadow: ShadowMaterial,
    shadow_texture: Option<(Texture, u64)>,
}
struct Slot {
    generation: u64,
    fingerprint: u64,
    held: Option<Held>,
}

pub(crate) struct MaterialLibrary {
    device: Device,
    capacity: TableCapacity,
    defaults: Defaults,
    pages: Vec<Page>,
    records: Vec<MaterialRecord>,
    slots: Vec<Slot>,
    neutral: Option<MaterialRecord>,
    shadow_dirty: Vec<u32>,
    shadow_watch: Vec<u32>,
    watch_at: Vec<u32>,
    free: Vec<u32>,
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
        let anisotropy = Texture::new(
            device,
            "dome material anisotropy direction",
            1,
            1,
            1,
            TextureFormat::Rgba8Unorm,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        anisotropy.write(queue, &ANISOTROPY_DEFAULT);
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
                anisotropy,
                clamp,
            },
            pages: Vec::new(),
            records: Vec::new(),
            slots: Vec::new(),
            neutral: None,
            shadow_dirty: Vec::new(),
            shadow_watch: Vec::new(),
            watch_at: Vec::new(),
            free: Vec::new(),
            dirty: Vec::new(),
            watermark: Watermark::new(),
        }
    }

    fn page_for(&mut self, desc: &MaterialDesc) -> u32 {
        if let Some(page) = (0..self.pages.len()).find(|page| self.pages[*page].accepts(desc)) {
            return page as u32;
        }
        let mut page = Page::new(&self.device, self.capacity, &self.defaults);
        let demand = page.demand(desc);
        assert!(
            page.fits(demand),
            "a material of {} images and {} samplers outruns the {} images and {} samplers of an empty page",
            demand.textures,
            demand.samplers,
            self.capacity.textures,
            self.capacity.samplers,
        );
        if self.neutral.is_none() {
            let held = page.record(&MaterialDesc::new(Vec3::ONE));
            page.release(&held);
            self.neutral = Some(held);
        }
        self.pages.push(page);
        (self.pages.len() - 1) as u32
    }

    pub(crate) fn add(&mut self, desc: MaterialDesc) -> Material {
        self.validate(&desc);
        let fingerprint = material_fingerprint(&desc);
        let page = self.page_for(&desc);
        let record = self.pages[page as usize].record(&desc);
        let held = held_of(page, &desc);
        let index = match self.free.pop() {
            Some(index) => {
                let at = index as usize;
                let generation = self.slots[at]
                    .generation
                    .checked_add(1)
                    .unwrap_or_else(|| panic!("material {index} exhausts its generations"));
                if held.shadow.mask {
                    self.shadow_dirty.push(index);
                }
                self.records[at] = record;
                self.slots[at] = Slot {
                    generation,
                    fingerprint,
                    held: Some(held),
                };
                index
            }
            None => {
                let index = self.records.len() as u32;
                self.records.push(record);
                self.slots.push(Slot {
                    generation: 1,
                    fingerprint,
                    held: Some(held),
                });
                self.watch_at.push(UNWATCHED);
                index
            }
        };
        self.watch(index);
        self.touch(index);
        Material {
            index,
            generation: self.slots[index as usize].generation,
            fingerprint,
        }
    }

    pub(crate) fn remove(&mut self, material: Material) {
        let held = self.held(material).clone();
        let at = material.index as usize;
        let record = self.records[at];
        self.pages[held.page as usize].release(&record);
        self.records[at] = self
            .neutral
            .expect("a material table that frees a slot holds its neutral record");
        self.slots[at].held = None;
        self.watch(material.index);
        self.shadow_dirty.push(material.index);
        self.free.push(material.index);
        self.touch(material.index);
    }

    pub(crate) fn set(&mut self, material: Material, desc: MaterialDesc) -> Material {
        self.validate(&desc);
        let previous = self.held(material).clone();
        let fingerprint = material_fingerprint(&desc);
        let at = material.index as usize;
        let record = self.records[at];
        self.pages[previous.page as usize].release(&record);
        let page = self.page_for(&desc);
        self.records[at] = self.pages[page as usize].record(&desc);
        let held = held_of(page, &desc);
        if previous.shadow.differs(held.shadow) {
            self.shadow_dirty.push(material.index);
        }
        self.slots[at].held = Some(held);
        self.slots[at].fingerprint = fingerprint;
        self.watch(material.index);
        self.touch(material.index);
        Material {
            index: material.index,
            generation: material.generation,
            fingerprint,
        }
    }

    pub(crate) fn rebind(&mut self, material: Material, desc: MaterialDesc) {
        self.validate(&desc);
        let previous = self.held(material).clone();
        let at = material.index as usize;
        let record = self.records[at];
        self.pages[previous.page as usize].release(&record);
        let page = self.page_for(&desc);
        self.records[at] = self.pages[page as usize].record(&desc);
        let held = held_of(page, &desc);
        if previous.shadow.differs(held.shadow) {
            self.shadow_dirty.push(material.index);
        }
        self.slots[at].held = Some(held);
        self.watch(material.index);
        self.touch(material.index);
    }

    fn watch(&mut self, index: u32) {
        let watched = self.slots[index as usize]
            .held
            .as_ref()
            .is_some_and(|held| held.shadow.mask && held.shadow_texture.is_some());
        let at = self.watch_at[index as usize];
        if watched && at == UNWATCHED {
            self.watch_at[index as usize] = self.shadow_watch.len() as u32;
            self.shadow_watch.push(index);
        } else if !watched && at != UNWATCHED {
            let last = *self
                .shadow_watch
                .last()
                .expect("a watched slot stands in the shadow watch");
            self.shadow_watch.pop();
            if last != index {
                self.shadow_watch[at as usize] = last;
                self.watch_at[last as usize] = at;
            }
            self.watch_at[index as usize] = UNWATCHED;
        }
    }

    pub(crate) fn take_shadow_dirty(&mut self, out: &mut Vec<u32>) -> bool {
        let Self {
            slots,
            shadow_dirty,
            shadow_watch,
            ..
        } = self;
        for &index in shadow_watch.iter() {
            let held = slots[index as usize]
                .held
                .as_mut()
                .expect("a watched slot holds its material");
            let (texture, snapshot) = held
                .shadow_texture
                .as_mut()
                .expect("a watched slot holds its shadow texture");
            let revision = texture.revision();
            if revision == *snapshot {
                continue;
            }
            *snapshot = revision;
            shadow_dirty.push(index);
        }
        out.clear();
        out.append(shadow_dirty);
        !out.is_empty()
    }

    fn assert_held(&self, material: Material) {
        assert!(
            self.slots.get(material.index as usize).is_some_and(|slot| {
                slot.generation == material.generation
                    && slot.fingerprint == material.fingerprint
                    && slot.held.is_some()
            }),
            "material {} belongs to another renderer",
            material.index
        );
    }

    fn held(&self, material: Material) -> &Held {
        self.assert_held(material);
        self.slots[material.index as usize]
            .held
            .as_ref()
            .expect("a held material slot holds its state")
    }

    fn touch(&mut self, index: u32) {
        self.dirty.push(index);
    }

    pub(crate) fn take_dirty(&mut self, out: &mut Vec<u32>) {
        out.clear();
        out.append(&mut self.dirty);
    }

    fn validate(&self, desc: &MaterialDesc) {
        for slot in TextureSlot::ALL {
            let expected_srgb = slot.srgb();
            assert!(
                desc.images[slot.index()].as_ref().is_none_or(|image| {
                    let format = image.texture.format();
                    format.is_srgb() == expected_srgb
                        && (format == TextureFormat::Rgba8UnormSrgb && expected_srgb
                            || format == TextureFormat::Rgba8Unorm && !expected_srgb
                            || format.is_compressed())
                }),
                "a material samples a {} image of another format",
                slot.name(),
            );
        }
        if let Err(error) = desc.factors.validate("the material") {
            panic!("{error}");
        }
    }

    pub(crate) fn mode(&self, material: Material) -> AlphaMode {
        self.held(material).effective.alpha_mode
    }

    pub(crate) fn handle(&self, index: u32) -> Option<Material> {
        let slot = self.slots.get(index as usize)?;
        slot.held.as_ref()?;
        Some(Material {
            index,
            generation: slot.generation,
            fingerprint: slot.fingerprint,
        })
    }

    pub(crate) fn double_sided(&self, material: Material) -> bool {
        self.held(material).effective.double_sided
    }

    pub(crate) fn transmissive(&self, material: Material) -> bool {
        let held = self.held(material);
        held.effective.transmission > 0.0 && held.effective.alpha_mode != AlphaMode::Blend
    }

    pub(crate) fn reflective(&self, material: Material) -> bool {
        let held = self.held(material);
        held.effective.roughness < crate::abi::SSR_ROUGHNESS_MAX
            && !held.effective.unlit
            && held.effective.alpha_mode != AlphaMode::Blend
    }

    pub(crate) fn apply_override(
        &mut self,
        material: Material,
        overrides: Option<&MaterialOverride>,
    ) -> bool {
        let held = self.held(material);
        let authored = held.authored;
        let current = held.effective;
        let mut effective = authored;
        if let Some(overrides) = overrides {
            for (property, slot) in overrides.active() {
                effective.blend(property, slot.value, slot.weight);
            }
        }
        if effective == current {
            return false;
        }
        if let Err(error) = effective.validate("the material") {
            panic!("{error}");
        }
        write_factors(&mut self.records[material.index as usize], &effective);
        let held = self
            .slots
            .get_mut(material.index as usize)
            .and_then(|slot| slot.held.as_mut())
            .expect("a held material slot holds its state");
        held.effective = effective;
        self.touch(material.index);
        true
    }
    pub(crate) fn page(&self, material: Material) -> u32 {
        self.held(material).page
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
            .slots
            .iter()
            .any(|slot| slot.held.as_ref().is_some_and(|held| held.page == last))
    }

    pub(crate) fn footprint(&self) -> Footprint {
        let rows = (self.records.capacity() * std::mem::size_of::<MaterialRecord>()) as u64;
        let slots = (self.slots.capacity() * std::mem::size_of::<Slot>()) as u64;
        let pages = self.pages.iter().map(Page::bytes).sum::<u64>();
        let used = (self.records.len() - self.free.len()) as u64
            * std::mem::size_of::<MaterialRecord>() as u64;
        Footprint::of(rows + slots + pages, used)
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

fn held_of(page: u32, desc: &MaterialDesc) -> Held {
    Held {
        page,
        authored: desc.factors,
        effective: desc.factors,
        shadow: ShadowMaterial::of(desc),
        shadow_texture: shadow_texture_of(desc),
    }
}

fn write_factors(record: &mut MaterialRecord, factors: &MaterialFactors) {
    for spec in dome_material::FACTORS {
        write_factor(record, factors, spec.field);
    }
}

fn write_factor(
    record: &mut MaterialRecord,
    factors: &MaterialFactors,
    field: dome_material::FactorField,
) {
    use dome_material::FactorField as Field;
    match field {
        Field::BaseColor => {
            record.base_color = Fvec4 {
                x: factors.base_color.x,
                y: factors.base_color.y,
                z: factors.base_color.z,
                w: factors.alpha,
            };
        }
        Field::Alpha => record.base_color.w = factors.alpha,
        Field::AlphaMode => record.alpha_mode = alpha_code(factors.alpha_mode),
        Field::AlphaCutoff => record.alpha_cutoff = factors.alpha_cutoff,
        Field::DoubleSided => record.double_sided = u32::from(factors.double_sided),
        Field::Metallic => record.metallic = factors.metallic,
        Field::Roughness => record.roughness = factors.roughness,
        Field::NormalScale => record.normal_scale = factors.normal_scale,
        Field::OcclusionStrength => record.occlusion_strength = factors.occlusion_strength,
        Field::Emissive => record.emissive = vector(factors.emissive),
        Field::EmissiveStrength => record.emissive_strength = factors.emissive_strength,
        Field::Dielectric => record.dielectric = factors.dielectric,
        Field::Specular => record.specular = factors.specular,
        Field::SpecularColor => record.specular_color = vector(factors.specular_color),
        Field::Unlit => record.unlit = u32::from(factors.unlit),
        Field::Clearcoat => record.clearcoat = factors.clearcoat,
        Field::ClearcoatRoughness => record.clearcoat_roughness = factors.clearcoat_roughness,
        Field::ClearcoatNormalScale => {
            record.clearcoat_normal_scale = factors.clearcoat_normal_scale
        }
        Field::SheenColor => record.sheen_color = vector(factors.sheen_color),
        Field::SheenRoughness => record.sheen_roughness = factors.sheen_roughness,
        Field::Anisotropy => record.anisotropy = factors.anisotropy,
        Field::AnisotropyRotation => record.anisotropy_rotation = factors.anisotropy_rotation,
        Field::Ior => record.ior = factors.ior,
        Field::Transmission => record.transmission = factors.transmission,
        Field::Thickness => record.thickness = factors.thickness,
        Field::AttenuationColor => record.attenuation_color = vector(factors.attenuation_color),
        Field::AttenuationDistance => record.attenuation_distance = factors.attenuation_distance,
        Field::Iridescence => record.iridescence = factors.iridescence,
        Field::IridescenceIor => record.iridescence_ior = factors.iridescence_ior,
        Field::IridescenceThicknessMinimum => {
            record.iridescence_thickness_minimum = factors.iridescence_thickness_minimum
        }
        Field::IridescenceThicknessMaximum => {
            record.iridescence_thickness_maximum = factors.iridescence_thickness_maximum
        }
        Field::Dispersion => record.dispersion = factors.dispersion,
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

impl State for Material {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_u64(self.fingerprint);
    }
}

fn material_fingerprint(desc: &MaterialDesc) -> u64 {
    let mut state = StateHasher::new();
    desc.factors.feed_state(&mut state);
    for slot in TextureSlot::ALL {
        match desc.images[slot.index()].as_ref() {
            Some(image) => {
                state.feed_bool(true);
                crate::environment::TextureState::of(&image.texture).feed_state(&mut state);
                crate::environment::sampler_state(&image.sampler).feed_state(&mut state);
                image.coordinate.feed_state(&mut state);
                image.transform.feed_state(&mut state);
            }
            None => state.feed_bool(false),
        }
    }
    state.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_material::default as shared;

    fn state_digest<T: State>(value: &T) -> u64 {
        let mut state = StateHasher::new();
        value.feed_state(&mut state);
        state.finish()
    }

    #[test]
    fn material_fingerprint_tracks_authored_content() {
        let base = MaterialDesc::new(Vec3::splat(0.5));
        assert_eq!(material_fingerprint(&base), material_fingerprint(&base));
        for changed in [
            MaterialDesc::new(Vec3::new(0.25, 0.5, 0.5)),
            base.clone().roughness(0.75),
            base.clone().metallic(0.25),
            base.clone().alpha(0.5),
            base.clone().alpha_mode(AlphaMode::Mask),
            base.clone().double_sided(true),
            base.clone().emissive(Vec3::X),
            base.clone().clearcoat(0.4, 0.3),
            base.clone().transmission(0.5, 1.4, 2.0, Vec3::ONE, 4.0),
        ] {
            assert_ne!(material_fingerprint(&base), material_fingerprint(&changed));
        }
    }

    #[test]
    fn material_state_ignores_slot_allocation_order() {
        let first = Material::simulated(0, 1, 42);
        let second = Material::simulated(9, 17, 42);
        assert_eq!(state_digest(&first), state_digest(&second));
        assert_ne!(
            state_digest(&first),
            state_digest(&Material::simulated(0, 1, 43))
        );
    }

    #[test]
    fn material_image_table_covers_every_texture_slot() {
        assert_eq!(IMAGE_SLOTS, TextureSlot::COUNT as u32);
        assert_eq!(IMAGE_SLOTS, 17);
    }

    #[test]
    fn material_desc_defaults_follow_the_shared_table() {
        let desc = MaterialDesc::new(shared::BASE_COLOR);
        assert_eq!(desc.alpha, shared::ALPHA);
        assert_eq!(desc.alpha_mode, AlphaMode::Opaque);
        assert_eq!(desc.alpha_cutoff, shared::ALPHA_CUTOFF);
        assert_eq!(desc.double_sided, shared::DOUBLE_SIDED);
        assert_eq!(desc.metallic, shared::METALLIC);
        assert_eq!(desc.roughness, shared::ROUGHNESS);
        assert_eq!(desc.normal_scale, shared::NORMAL_SCALE);
        assert_eq!(desc.occlusion_strength, shared::OCCLUSION_STRENGTH);
        assert_eq!(desc.emissive, shared::EMISSIVE);
        assert_eq!(desc.emissive_strength, shared::EMISSIVE_STRENGTH);
        assert_eq!(desc.dielectric, shared::DIELECTRIC);
        assert_eq!(desc.specular, shared::SPECULAR);
        assert_eq!(desc.specular_color, shared::SPECULAR_COLOR);
        assert_eq!(desc.unlit, shared::UNLIT);
        assert_eq!(desc.clearcoat, shared::CLEARCOAT);
        assert_eq!(desc.clearcoat_roughness, shared::CLEARCOAT_ROUGHNESS);
        assert_eq!(desc.clearcoat_normal_scale, shared::CLEARCOAT_NORMAL_SCALE);
        assert_eq!(desc.sheen_color, shared::SHEEN_COLOR);
        assert_eq!(desc.sheen_roughness, shared::SHEEN_ROUGHNESS);
        assert_eq!(desc.anisotropy, shared::ANISOTROPY);
        assert_eq!(desc.anisotropy_rotation, shared::ANISOTROPY_ROTATION);
        assert_eq!(desc.ior, shared::IOR);
        assert_eq!(desc.transmission, shared::TRANSMISSION);
        assert_eq!(desc.thickness, shared::THICKNESS);
        assert_eq!(desc.attenuation_color, shared::ATTENUATION_COLOR);
        assert_eq!(desc.attenuation_distance, shared::ATTENUATION_DISTANCE);
        assert_eq!(desc.iridescence, shared::IRIDESCENCE);
        assert_eq!(desc.iridescence_ior, shared::IRIDESCENCE_IOR);
        assert_eq!(
            desc.iridescence_thickness_minimum,
            shared::IRIDESCENCE_THICKNESS_MINIMUM
        );
        assert_eq!(
            desc.iridescence_thickness_maximum,
            shared::IRIDESCENCE_THICKNESS_MAXIMUM
        );
        assert_eq!(desc.dispersion, shared::DISPERSION);
        assert_eq!(TextureTransform::IDENTITY.offset, shared::TRANSFORM_OFFSET);
        assert_eq!(
            TextureTransform::IDENTITY.rotation,
            shared::TRANSFORM_ROTATION
        );
        assert_eq!(TextureTransform::IDENTITY.scale, shared::TRANSFORM_SCALE);
    }
    #[test]
    fn material_desc_builders_enforce_factor_metadata_boundaries() {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        let panics = |run: &dyn Fn()| catch_unwind(AssertUnwindSafe(run)).is_err();
        let accepts = |run: &dyn Fn()| catch_unwind(AssertUnwindSafe(run)).is_ok();
        let base = Vec3::splat(0.5);

        assert!(accepts(&|| {
            MaterialDesc::new(Vec3::ZERO);
            MaterialDesc::new(Vec3::ONE);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(Vec3::new(-0.001, 0.0, 0.0));
        }));
        assert!(panics(&|| {
            MaterialDesc::new(Vec3::new(1.001, 0.0, 0.0));
        }));
        assert!(accepts(&|| {
            MaterialDesc::new(base).alpha(0.0).alpha(1.0);
            MaterialDesc::new(base).alpha_cutoff(0.0).alpha_cutoff(1.0);
            MaterialDesc::new(base).metallic(0.0).metallic(1.0);
            MaterialDesc::new(base).roughness(0.0).roughness(1.0);
            MaterialDesc::new(base).normal_scale(-2.0).normal_scale(2.0);
            MaterialDesc::new(base)
                .occlusion_strength(0.0)
                .occlusion_strength(1.0);
            MaterialDesc::new(base).dispersion(0.0).dispersion(4.0);
            MaterialDesc::new(base)
                .emissive(Vec3::ZERO)
                .emissive(Vec3::ONE);
            MaterialDesc::new(base)
                .emissive_strength(0.0)
                .emissive_strength(4.0);
            MaterialDesc::new(base)
                .clearcoat(0.0, 1.0)
                .clearcoat(1.0, 0.0);
            MaterialDesc::new(base).specular(0.0).specular(1.0);
            MaterialDesc::new(base)
                .specular_color(Vec3::ZERO)
                .specular_color(Vec3::splat(3.0));
            MaterialDesc::new(base)
                .clearcoat_normal_scale(-2.0)
                .clearcoat_normal_scale(2.0);
            MaterialDesc::new(base)
                .sheen(Vec3::ZERO, 1.0)
                .sheen(Vec3::ONE, 0.0);
            MaterialDesc::new(base)
                .anisotropy(0.0, -2.0)
                .anisotropy(1.0, 2.0);
            MaterialDesc::new(base).transmission(0.0, 1.0, 0.0, Vec3::ZERO, f32::INFINITY);
            MaterialDesc::new(base).transmission(1.0, 2.0, 2.0, Vec3::ONE, 1.0);
            MaterialDesc::new(base)
                .iridescence(0.0, 1.0, 0.0, 0.0)
                .iridescence(1.0, 2.0, 5.0, 5.0);
            MaterialDesc::new(base).dielectric(0.0).dielectric(1.0);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).alpha(-0.001);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).alpha(f32::NAN);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).alpha_cutoff(1.001);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).metallic(-0.001);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).roughness(1.001);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).normal_scale(f32::INFINITY);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).occlusion_strength(1.001);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).dispersion(-0.001);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).emissive(Vec3::new(1.001, 0.0, 0.0));
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).emissive_strength(-0.001);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).clearcoat(1.001, 0.0);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).clearcoat(0.0, 1.001);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).specular(1.001);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).specular_color(Vec3::new(-0.001, 0.0, 0.0));
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).clearcoat_normal_scale(f32::NAN);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).sheen(Vec3::new(1.001, 0.0, 0.0), 0.0);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).sheen(Vec3::ZERO, 1.001);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).anisotropy(1.001, 0.0);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).anisotropy(0.0, f32::INFINITY);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).transmission(1.001, 1.5, 0.0, Vec3::ONE, 1.0);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).transmission(0.0, 0.999, 0.0, Vec3::ONE, 1.0);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).transmission(0.0, 1.5, -0.001, Vec3::ONE, 1.0);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).transmission(0.0, 1.5, 0.0, Vec3::ONE, 0.0);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).transmission(0.0, 1.5, 0.0, Vec3::splat(1.001), 1.0);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).iridescence(1.001, 1.5, 0.0, 0.0);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).iridescence(0.0, 0.999, 0.0, 0.0);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).iridescence(0.0, 1.5, -0.001, 0.0);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).iridescence(0.0, 1.5, 0.0, -0.001);
        }));
        assert!(panics(&|| {
            MaterialDesc::new(base).dielectric(1.001);
        }));
    }

    #[test]
    fn every_material_factor_reaches_the_material_record() {
        use dome_material::{FACTORS, FactorDefault, FactorField, FactorValue};
        for spec in FACTORS {
            let mut factors = MaterialFactors::default();
            let replacement = match spec.default {
                FactorDefault::Number(value) => {
                    let value = if value == f32::INFINITY {
                        2.0
                    } else {
                        value + 0.125
                    };
                    FactorValue::number(value)
                }
                FactorDefault::Vector3(value) => {
                    let mut value = value;
                    value.x += 0.125;
                    FactorValue::vector3(value)
                }
                FactorDefault::Bool(value) => FactorValue::Bool(!value),
                FactorDefault::Mode(mode) => FactorValue::Mode(match mode {
                    AlphaMode::Opaque => AlphaMode::Blend,
                    AlphaMode::Mask => AlphaMode::Opaque,
                    AlphaMode::Blend => AlphaMode::Mask,
                }),
            };
            factors.set_factor(spec.field, replacement);
            let mut record: MaterialRecord = bytemuck::Zeroable::zeroed();
            write_factors(&mut record, &factors);
            let zero: MaterialRecord = bytemuck::Zeroable::zeroed();
            assert_ne!(
                bytemuck::bytes_of(&record),
                bytemuck::bytes_of(&zero),
                "{} does not reach the record",
                spec.field.name(),
            );
            let mut changed = false;
            for byte in bytemuck::bytes_of(&record) {
                changed |= *byte != 0;
            }
            assert!(changed, "{}", FactorField::name(spec.field));
        }
    }
}
