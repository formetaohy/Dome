use crate::context::Device;
use crate::identity::Liveness;
use crate::sampler::{Sampler, SamplerDesc};
use crate::texture::{Texture, TextureUsages};
use std::mem::size_of;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub const TEXTURE_TABLE_CAPACITY: u32 = 1024;
pub const SAMPLER_TABLE_CAPACITY: u32 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TableCapacity {
    pub textures: u32,
    pub samplers: u32,
}

impl TableCapacity {
    pub fn of(limits: &wgpu::Limits, texture_tables: u32, sampler_tables: u32) -> Option<Self> {
        if texture_tables == 0 || sampler_tables == 0 {
            return None;
        }
        let textures = (limits.max_binding_array_elements_per_shader_stage / texture_tables)
            .min(TEXTURE_TABLE_CAPACITY);
        let samplers = (limits.max_binding_array_sampler_elements_per_shader_stage
            / sampler_tables)
            .min(SAMPLER_TABLE_CAPACITY);
        (textures > 0 && samplers > 0).then_some(Self { textures, samplers })
    }
}

struct TextureTableState {
    generation: AtomicU64,
    liveness: std::sync::Arc<Liveness>,
}

pub struct TextureTable {
    device: Device,
    capacity: u32,
    entries: Vec<Texture>,
    fallback: Texture,
    occupied: Vec<bool>,
    free: Vec<u32>,
    grown: u32,
    filled: u32,
    state: Arc<TextureTableState>,
}

impl TextureTable {
    pub fn new(device: &Device, capacity: u32, fallback: &Texture) -> Self {
        assert!(capacity > 0, "a texture table holds no image");
        assert!(
            fallback.device().same(device),
            "a texture table fills from another device"
        );
        assert!(
            fallback.usages().contains(TextureUsages::TEXTURE_BINDING),
            "a texture table fills from an unsampled texture"
        );
        Self {
            device: device.clone(),
            capacity,
            entries: vec![fallback.clone(); capacity as usize],
            fallback: fallback.clone(),
            occupied: vec![false; capacity as usize],
            free: Vec::new(),
            grown: 0,
            filled: 0,
            state: Arc::new(TextureTableState {
                generation: AtomicU64::new(1),
                liveness: Liveness::new(),
            }),
        }
    }

    pub fn reset(&mut self, fallback: &Texture) {
        assert!(
            fallback.device().same(&self.device),
            "a texture table fills from another device"
        );
        assert!(
            fallback.usages().contains(TextureUsages::TEXTURE_BINDING),
            "a texture table fills from an unsampled texture"
        );
        self.entries.fill(fallback.clone());
        self.fallback = fallback.clone();
        self.occupied.fill(false);
        self.free.clear();
        self.grown = 0;
        self.filled = 0;
        self.retire();
    }

    pub fn add(&mut self, texture: &Texture) -> u32 {
        let index = match self.free.pop() {
            Some(index) => index,
            None => {
                assert!(
                    self.grown < self.capacity,
                    "a texture table of {} images is full",
                    self.capacity
                );
                self.grown += 1;
                self.grown - 1
            }
        };
        self.occupied[index as usize] = true;
        self.filled += 1;
        self.set(index, texture);
        index
    }

    pub fn release(&mut self, index: u32, fallback: &Texture) {
        assert!(
            self.occupied(index),
            "a texture table of {} images releases the slot {index} it holds no image in",
            self.capacity,
        );
        self.fill(index, fallback);
        self.occupied[index as usize] = false;
        self.filled -= 1;
        self.free.push(index);
    }

    pub fn set(&mut self, index: u32, texture: &Texture) {
        assert!(
            index < self.capacity,
            "a texture table of {} images holds no slot {index}",
            self.capacity
        );
        assert!(
            self.occupied(index),
            "a texture table of {} images writes the slot {index} it holds no image in",
            self.capacity,
        );
        self.fill(index, texture);
    }

    pub fn add_shared(&mut self, texture: &Texture) -> u32 {
        match self.position(texture) {
            Some(index) => index,
            None => self.add(texture),
        }
    }

    pub fn position(&self, texture: &Texture) -> Option<u32> {
        self.indices()
            .find(|index| self.entries[*index as usize].range() == texture.range())
    }

    pub fn capacity(&self) -> u32 {
        self.capacity
    }

    pub fn filled(&self) -> u32 {
        self.filled
    }

    pub fn bytes(&self) -> u64 {
        (self.entries.capacity() * size_of::<Texture>()
            + self.occupied.capacity()
            + self.free.capacity() * size_of::<u32>()) as u64
    }

    pub(crate) fn device(&self) -> &Device {
        &self.device
    }

    pub(crate) fn identity(&self) -> crate::identity::ResourceId {
        self.state.liveness.id()
    }

    pub fn generation(&self) -> u64 {
        self.state.generation.load(Ordering::Relaxed)
    }

    pub(crate) fn views(&self) -> Vec<&wgpu::TextureView> {
        let grown = self.grown.max(1) as usize;
        if self.grown == 0 {
            return vec![self.fallback.view()];
        }
        self.entries[..grown]
            .iter()
            .map(|texture| texture.view())
            .collect()
    }

    fn occupied(&self, index: u32) -> bool {
        self.occupied.get(index as usize).is_some_and(|held| *held)
    }

    fn indices(&self) -> impl Iterator<Item = u32> {
        self.occupied
            .iter()
            .enumerate()
            .filter(|(_, held)| **held)
            .map(|(index, _)| index as u32)
    }

    fn retire(&mut self) {
        self.state.generation.fetch_add(1, Ordering::Relaxed);
    }

    fn fill(&mut self, index: u32, texture: &Texture) {
        assert!(
            texture.device().same(&self.device),
            "a texture table fills from another device"
        );
        assert!(
            texture.usages().contains(TextureUsages::TEXTURE_BINDING),
            "a texture table holds sampled textures"
        );
        self.entries[index as usize] = texture.clone();
        self.retire();
    }
}

struct SamplerTableState {
    generation: AtomicU64,
    liveness: std::sync::Arc<Liveness>,
}

pub struct SamplerTable {
    device: Device,
    capacity: u32,
    entries: Vec<Sampler>,
    fallback: Sampler,
    occupied: Vec<bool>,
    free: Vec<u32>,
    grown: u32,
    filled: u32,
    state: Arc<SamplerTableState>,
}

impl SamplerTable {
    pub fn new(device: &Device, capacity: u32, fallback: &Sampler) -> Self {
        assert!(capacity > 0, "a sampler table holds no sampler");
        assert!(
            fallback.device().same(device),
            "a sampler table fills from another device"
        );
        Self {
            device: device.clone(),
            capacity,
            entries: vec![fallback.clone(); capacity as usize],
            fallback: fallback.clone(),
            occupied: vec![false; capacity as usize],
            free: Vec::new(),
            grown: 0,
            filled: 0,
            state: Arc::new(SamplerTableState {
                generation: AtomicU64::new(1),
                liveness: Liveness::new(),
            }),
        }
    }

    pub fn reset(&mut self, fallback: &Sampler) {
        assert!(
            fallback.device().same(&self.device),
            "a sampler table fills from another device"
        );
        self.entries.fill(fallback.clone());
        self.fallback = fallback.clone();
        self.occupied.fill(false);
        self.free.clear();
        self.grown = 0;
        self.filled = 0;
        self.retire();
    }

    pub fn add(&mut self, sampler: &Sampler) -> u32 {
        let index = match self.free.pop() {
            Some(index) => index,
            None => {
                assert!(
                    self.grown < self.capacity,
                    "a sampler table of {} samplers is full",
                    self.capacity
                );
                self.grown += 1;
                self.grown - 1
            }
        };
        self.occupied[index as usize] = true;
        self.filled += 1;
        self.set(index, sampler);
        index
    }

    pub fn add_described(&mut self, desc: SamplerDesc) -> u32 {
        match self.position(desc) {
            Some(index) => index,
            None => {
                let sampler = Sampler::new(&self.device, desc);
                self.add(&sampler)
            }
        }
    }

    pub fn release(&mut self, index: u32, fallback: &Sampler) {
        assert!(
            self.occupied(index),
            "a sampler table of {} samplers releases the slot {index} it holds no sampler in",
            self.capacity,
        );
        self.fill(index, fallback);
        self.occupied[index as usize] = false;
        self.filled -= 1;
        self.free.push(index);
    }

    pub fn position(&self, desc: SamplerDesc) -> Option<u32> {
        self.indices()
            .find(|index| self.entries[*index as usize].desc() == desc)
    }

    pub fn set(&mut self, index: u32, sampler: &Sampler) {
        assert!(
            index < self.capacity,
            "a sampler table of {} samplers holds no slot {index}",
            self.capacity
        );
        assert!(
            self.occupied(index),
            "a sampler table of {} samplers writes the slot {index} it holds no sampler in",
            self.capacity,
        );
        self.fill(index, sampler);
    }

    pub fn capacity(&self) -> u32 {
        self.capacity
    }

    pub fn filled(&self) -> u32 {
        self.filled
    }

    pub fn bytes(&self) -> u64 {
        (self.entries.capacity() * size_of::<Sampler>()
            + self.occupied.capacity()
            + self.free.capacity() * size_of::<u32>()) as u64
    }

    pub(crate) fn device(&self) -> &Device {
        &self.device
    }

    pub(crate) fn identity(&self) -> crate::identity::ResourceId {
        self.state.liveness.id()
    }

    pub fn generation(&self) -> u64 {
        self.state.generation.load(Ordering::Relaxed)
    }

    pub(crate) fn samplers(&self) -> Vec<&wgpu::Sampler> {
        let grown = self.grown.max(1) as usize;
        if self.grown == 0 {
            return vec![self.fallback.native()];
        }
        self.entries[..grown]
            .iter()
            .map(|sampler| sampler.native())
            .collect()
    }

    fn occupied(&self, index: u32) -> bool {
        self.occupied.get(index as usize).is_some_and(|held| *held)
    }

    fn indices(&self) -> impl Iterator<Item = u32> {
        self.occupied
            .iter()
            .enumerate()
            .filter(|(_, held)| **held)
            .map(|(index, _)| index as u32)
    }

    fn retire(&mut self) {
        self.state.generation.fetch_add(1, Ordering::Relaxed);
    }

    fn fill(&mut self, index: u32, sampler: &Sampler) {
        assert!(
            sampler.device().same(&self.device),
            "a sampler table fills from another device"
        );
        self.entries[index as usize] = sampler.clone();
        self.retire();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(textures: u32, samplers: u32) -> wgpu::Limits {
        wgpu::Limits {
            max_binding_array_elements_per_shader_stage: textures,
            max_binding_array_sampler_elements_per_shader_stage: samplers,
            ..Default::default()
        }
    }

    #[test]
    fn capacity_rejects_zero_tables() {
        assert!(TableCapacity::of(&limits(1024, 64), 0, 1).is_none());
        assert!(TableCapacity::of(&limits(1024, 64), 1, 0).is_none());
    }

    #[test]
    fn capacity_rejects_limits_below_one_table() {
        assert!(TableCapacity::of(&limits(2, 64), 3, 1).is_none());
        assert!(TableCapacity::of(&limits(1024, 0), 1, 1).is_none());
    }

    #[test]
    fn capacity_clamps_to_the_table_maxima() {
        let held = TableCapacity::of(&limits(1_000_000, 1_000_000), 1, 1).unwrap();
        assert_eq!(held.textures, TEXTURE_TABLE_CAPACITY);
        assert_eq!(held.samplers, SAMPLER_TABLE_CAPACITY);
    }

    #[test]
    fn capacity_divides_the_limit_by_the_tables() {
        let held = TableCapacity::of(&limits(100, 90), 3, 4).unwrap();
        assert_eq!((held.textures, held.samplers), (33, 22));
    }
}
