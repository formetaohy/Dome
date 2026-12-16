use crate::context::Device;
use crate::identity::{Liveness, ResourceId};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use wgpu::{AstcBlock, AstcChannel};
pub use wgpu::{TextureFormat, TextureUsages};

pub trait TextureFormatExt {
    fn bytes_per_texel(&self) -> u32;
    fn is_srgb(&self) -> bool;
    fn is_depth(&self) -> bool;
    fn is_compressed(&self) -> bool;
    fn stable_code(&self) -> u32;
}

impl TextureFormatExt for TextureFormat {
    fn bytes_per_texel(&self) -> u32 {
        self.block_copy_size(None)
            .unwrap_or_else(|| panic!("a {self:?} texture holds no texel size"))
    }

    fn is_srgb(&self) -> bool {
        TextureFormat::is_srgb(self)
    }

    fn is_depth(&self) -> bool {
        self.is_depth_stencil_format()
    }

    fn is_compressed(&self) -> bool {
        self.block_dimensions() != (1, 1)
    }

    fn stable_code(&self) -> u32 {
        match self {
            Self::R8Unorm => 1,
            Self::R8Snorm => 2,
            Self::R8Uint => 3,
            Self::R8Sint => 4,
            Self::R16Uint => 5,
            Self::R16Sint => 6,
            Self::R16Unorm => 7,
            Self::R16Snorm => 8,
            Self::R16Float => 9,
            Self::Rg8Unorm => 10,
            Self::Rg8Snorm => 11,
            Self::Rg8Uint => 12,
            Self::Rg8Sint => 13,
            Self::R32Uint => 14,
            Self::R32Sint => 15,
            Self::R32Float => 16,
            Self::Rg16Uint => 17,
            Self::Rg16Sint => 18,
            Self::Rg16Unorm => 19,
            Self::Rg16Snorm => 20,
            Self::Rg16Float => 21,
            Self::Rgba8Unorm => 22,
            Self::Rgba8UnormSrgb => 23,
            Self::Rgba8Snorm => 24,
            Self::Rgba8Uint => 25,
            Self::Rgba8Sint => 26,
            Self::Bgra8Unorm => 27,
            Self::Bgra8UnormSrgb => 28,
            Self::Rgb9e5Ufloat => 29,
            Self::Rgb10a2Uint => 30,
            Self::Rgb10a2Unorm => 31,
            Self::Rg11b10Ufloat => 32,
            Self::R64Uint => 33,
            Self::Rg32Uint => 34,
            Self::Rg32Sint => 35,
            Self::Rg32Float => 36,
            Self::Rgba16Uint => 37,
            Self::Rgba16Sint => 38,
            Self::Rgba16Unorm => 39,
            Self::Rgba16Snorm => 40,
            Self::Rgba16Float => 41,
            Self::Rgba32Uint => 42,
            Self::Rgba32Sint => 43,
            Self::Rgba32Float => 44,
            Self::Stencil8 => 45,
            Self::Depth16Unorm => 46,
            Self::Depth24Plus => 47,
            Self::Depth24PlusStencil8 => 48,
            Self::Depth32Float => 49,
            Self::Depth32FloatStencil8 => 50,
            Self::NV12 => 51,
            Self::P010 => 52,
            Self::Bc1RgbaUnorm => 53,
            Self::Bc1RgbaUnormSrgb => 54,
            Self::Bc2RgbaUnorm => 55,
            Self::Bc2RgbaUnormSrgb => 56,
            Self::Bc3RgbaUnorm => 57,
            Self::Bc3RgbaUnormSrgb => 58,
            Self::Bc4RUnorm => 59,
            Self::Bc4RSnorm => 60,
            Self::Bc5RgUnorm => 61,
            Self::Bc5RgSnorm => 62,
            Self::Bc6hRgbUfloat => 63,
            Self::Bc6hRgbFloat => 64,
            Self::Bc7RgbaUnorm => 65,
            Self::Bc7RgbaUnormSrgb => 66,
            Self::Etc2Rgb8Unorm => 67,
            Self::Etc2Rgb8UnormSrgb => 68,
            Self::Etc2Rgb8A1Unorm => 69,
            Self::Etc2Rgb8A1UnormSrgb => 70,
            Self::Etc2Rgba8Unorm => 71,
            Self::Etc2Rgba8UnormSrgb => 72,
            Self::EacR11Unorm => 73,
            Self::EacR11Snorm => 74,
            Self::EacRg11Unorm => 75,
            Self::EacRg11Snorm => 76,
            Self::Astc { block, channel } => {
                100 + astc_block_code(*block) * 4 + astc_channel_code(*channel)
            }
        }
    }
}

fn astc_block_code(block: AstcBlock) -> u32 {
    match block {
        AstcBlock::B4x4 => 0,
        AstcBlock::B5x4 => 1,
        AstcBlock::B5x5 => 2,
        AstcBlock::B6x5 => 3,
        AstcBlock::B6x6 => 4,
        AstcBlock::B8x5 => 5,
        AstcBlock::B8x6 => 6,
        AstcBlock::B8x8 => 7,
        AstcBlock::B10x5 => 8,
        AstcBlock::B10x6 => 9,
        AstcBlock::B10x8 => 10,
        AstcBlock::B10x10 => 11,
        AstcBlock::B12x10 => 12,
        AstcBlock::B12x12 => 13,
    }
}

fn astc_channel_code(channel: AstcChannel) -> u32 {
    match channel {
        AstcChannel::Unorm => 0,
        AstcChannel::UnormSrgb => 1,
        AstcChannel::Hdr => 2,
    }
}

const MAX_MIP_LEVELS: u32 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureRegion {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl TextureRegion {
    pub fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        assert!(
            width > 0 && height > 0,
            "a {width} by {height} texture region holds no texel"
        );
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub(crate) fn assert_within(self, width: u32, height: u32) {
        assert!(
            self.x
                .checked_add(self.width)
                .is_some_and(|right| right <= width)
                && self
                    .y
                    .checked_add(self.height)
                    .is_some_and(|bottom| bottom <= height),
            "the region {} by {} at {} by {} lies outside a {width} by {height} texture",
            self.x,
            self.y,
            self.width,
            self.height,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Compression;

    #[test]
    fn region_within_bounds() {
        TextureRegion::new(0, 0, 128, 128).assert_within(128, 128);
        TextureRegion::new(64, 32, 64, 96).assert_within(128, 128);
    }

    #[test]
    #[should_panic]
    fn region_past_the_edge_fails() {
        TextureRegion::new(64, 0, 65, 128).assert_within(128, 128);
    }

    #[test]
    #[should_panic]
    fn region_past_the_address_space_fails() {
        TextureRegion::new(u32::MAX, 0, 2, 128).assert_within(128, 128);
    }

    #[test]
    #[should_panic]
    fn empty_region_fails() {
        let _ = TextureRegion::new(0, 0, 0, 128);
    }

    #[test]
    fn format_texel_sizes() {
        assert_eq!(TextureFormat::R8Unorm.bytes_per_texel(), 1);
        assert_eq!(TextureFormat::Rg8Unorm.bytes_per_texel(), 2);
        assert_eq!(TextureFormat::Rgba8Unorm.bytes_per_texel(), 4);
        assert_eq!(TextureFormat::Rgba8UnormSrgb.bytes_per_texel(), 4);
        assert_eq!(TextureFormat::Rgba16Float.bytes_per_texel(), 8);
        assert_eq!(TextureFormat::Rgba32Float.bytes_per_texel(), 16);
    }

    #[test]
    fn format_classification() {
        assert!(TextureFormat::Rgba8UnormSrgb.is_srgb());
        assert!(!TextureFormat::Rgba8Unorm.is_srgb());
        assert!(TextureFormat::Depth32Float.is_depth());
        assert!(!TextureFormat::Rgba8Unorm.is_depth());
        assert!(!TextureFormat::Rgba8Unorm.is_compressed());
        assert!(TextureFormat::Bc7RgbaUnormSrgb.is_compressed());
        assert!(
            TextureFormat::Astc {
                block: wgpu::AstcBlock::B8x6,
                channel: wgpu::AstcChannel::Unorm,
            }
            .is_compressed()
        );
    }

    #[test]
    fn compressed_formats_measure_blocks() {
        let bc1 = TextureFormat::Bc1RgbaUnorm;
        assert_eq!(bc1.block_dimensions(), (4, 4));
        assert_eq!(bc1.block_copy_size(None), Some(8));
        assert!(
            Compression {
                bc: true,
                astc: false
            }
            .supports(bc1)
        );
        assert!(!Compression::default().supports(TextureFormat::Astc {
            block: wgpu::AstcBlock::B4x4,
            channel: wgpu::AstcChannel::Unorm,
        }));
    }

    #[test]
    fn format_codes_are_stable_and_distinct() {
        let formats = [
            TextureFormat::R8Unorm,
            TextureFormat::R8Snorm,
            TextureFormat::R8Uint,
            TextureFormat::R8Sint,
            TextureFormat::R16Uint,
            TextureFormat::R16Sint,
            TextureFormat::R16Unorm,
            TextureFormat::R16Snorm,
            TextureFormat::R16Float,
            TextureFormat::Rg8Unorm,
            TextureFormat::Rg8Snorm,
            TextureFormat::Rg8Uint,
            TextureFormat::Rg8Sint,
            TextureFormat::R32Uint,
            TextureFormat::R32Sint,
            TextureFormat::R32Float,
            TextureFormat::Rg16Uint,
            TextureFormat::Rg16Sint,
            TextureFormat::Rg16Unorm,
            TextureFormat::Rg16Snorm,
            TextureFormat::Rg16Float,
            TextureFormat::Rgba8Unorm,
            TextureFormat::Rgba8UnormSrgb,
            TextureFormat::Rgba8Snorm,
            TextureFormat::Rgba8Uint,
            TextureFormat::Rgba8Sint,
            TextureFormat::Bgra8Unorm,
            TextureFormat::Bgra8UnormSrgb,
            TextureFormat::Rgb9e5Ufloat,
            TextureFormat::Rgb10a2Uint,
            TextureFormat::Rgb10a2Unorm,
            TextureFormat::Rg11b10Ufloat,
            TextureFormat::R64Uint,
            TextureFormat::Rg32Uint,
            TextureFormat::Rg32Sint,
            TextureFormat::Rg32Float,
            TextureFormat::Rgba16Uint,
            TextureFormat::Rgba16Sint,
            TextureFormat::Rgba16Unorm,
            TextureFormat::Rgba16Snorm,
            TextureFormat::Rgba16Float,
            TextureFormat::Rgba32Uint,
            TextureFormat::Rgba32Sint,
            TextureFormat::Rgba32Float,
            TextureFormat::Stencil8,
            TextureFormat::Depth16Unorm,
            TextureFormat::Depth24Plus,
            TextureFormat::Depth24PlusStencil8,
            TextureFormat::Depth32Float,
            TextureFormat::Depth32FloatStencil8,
            TextureFormat::NV12,
            TextureFormat::P010,
            TextureFormat::Bc1RgbaUnorm,
            TextureFormat::Bc1RgbaUnormSrgb,
            TextureFormat::Bc2RgbaUnorm,
            TextureFormat::Bc2RgbaUnormSrgb,
            TextureFormat::Bc3RgbaUnorm,
            TextureFormat::Bc3RgbaUnormSrgb,
            TextureFormat::Bc4RUnorm,
            TextureFormat::Bc4RSnorm,
            TextureFormat::Bc5RgUnorm,
            TextureFormat::Bc5RgSnorm,
            TextureFormat::Bc6hRgbUfloat,
            TextureFormat::Bc6hRgbFloat,
            TextureFormat::Bc7RgbaUnorm,
            TextureFormat::Bc7RgbaUnormSrgb,
            TextureFormat::Etc2Rgb8Unorm,
            TextureFormat::Etc2Rgb8UnormSrgb,
            TextureFormat::Etc2Rgb8A1Unorm,
            TextureFormat::Etc2Rgb8A1UnormSrgb,
            TextureFormat::Etc2Rgba8Unorm,
            TextureFormat::Etc2Rgba8UnormSrgb,
            TextureFormat::EacR11Unorm,
            TextureFormat::EacR11Snorm,
            TextureFormat::EacRg11Unorm,
            TextureFormat::EacRg11Snorm,
            TextureFormat::Astc {
                block: AstcBlock::B4x4,
                channel: AstcChannel::Unorm,
            },
            TextureFormat::Astc {
                block: AstcBlock::B12x12,
                channel: AstcChannel::Hdr,
            },
        ];
        let mut codes = formats.map(|format| format.stable_code()).to_vec();
        assert_eq!(TextureFormat::Rgba8Unorm.stable_code(), 22);
        assert_eq!(TextureFormat::Rgba16Float.stable_code(), 41);
        assert_eq!(TextureFormat::Depth32Float.stable_code(), 49);
        let count = codes.len();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), count);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureRange {
    pub identity: ResourceId,
    pub base: u32,
    pub levels: u32,
}

#[derive(Clone)]
pub struct Texture {
    device: Device,
    native: wgpu::Texture,
    width: u32,
    height: u32,
    mip_levels: u32,
    format: TextureFormat,
    usages: TextureUsages,
    liveness: std::sync::Arc<Liveness>,
    revision: Arc<AtomicU64>,
    base_mip: u32,
    view: wgpu::TextureView,
    views: Arc<Mutex<HashMap<u32, wgpu::TextureView>>>,
}

impl Texture {
    pub const READBACK_ALIGNMENT: u64 = 256;

    pub fn new(
        device: &Device,
        label: &str,
        width: u32,
        height: u32,
        mip_levels: u32,
        format: TextureFormat,
        usages: TextureUsages,
    ) -> Self {
        assert!(
            width > 0 && height > 0,
            "a {label} texture spans {width} by {height} texels"
        );
        assert!(
            mip_levels > 0 && mip_levels <= Self::full_mip_levels(width, height),
            "a {label} texture of {width} by {height} texels holds {mip_levels} mip levels",
        );
        let extent = device.limits().max_texture_dimension_2d;
        assert!(
            width <= extent && height <= extent,
            "a {label} texture of {width} by {height} texels outruns the {extent} texel side its device holds",
        );
        assert!(!usages.is_empty(), "a {label} texture names no use");
        let (block_width, block_height) = format.block_dimensions();
        assert!(
            width.is_multiple_of(block_width) && height.is_multiple_of(block_height),
            "a {label} texture of {width} by {height} texels spans partial {format:?} blocks",
        );
        assert!(
            !format.is_depth() || !usages.contains(TextureUsages::COPY_DST),
            "a {label} depth texture takes no texel upload",
        );
        assert!(
            device.compression().supports(format),
            "a {label} texture of {format:?} requires a compression feature the device does not hold",
        );
        let native = device.native().create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: mip_levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: usages,
            view_formats: &[],
        });
        let view = native.create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            device: device.clone(),
            native,
            width,
            height,
            mip_levels,
            format,
            usages,
            liveness: Liveness::new(),
            revision: Arc::new(AtomicU64::new(0)),
            base_mip: 0,
            view,
            views: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub(crate) fn of(
        device: &Device,
        native: wgpu::Texture,
        width: u32,
        height: u32,
        format: TextureFormat,
        usages: TextureUsages,
    ) -> Self {
        let view = native.create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            device: device.clone(),
            native,
            width,
            height,
            mip_levels: 1,
            format,
            usages,
            liveness: Liveness::new(),
            revision: Arc::new(AtomicU64::new(0)),
            base_mip: 0,
            view,
            views: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub const fn full_mip_levels(width: u32, height: u32) -> u32 {
        let extent = if width > height { width } else { height };
        MAX_MIP_LEVELS - extent.leading_zeros()
    }

    pub fn range(&self) -> TextureRange {
        TextureRange {
            identity: self.liveness.id(),
            base: self.base_mip,
            levels: self.mip_levels,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub(crate) fn touch(&self) {
        self.revision.fetch_add(1, Ordering::AcqRel);
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn mip_count(&self) -> u32 {
        self.mip_levels
    }

    pub fn format(&self) -> TextureFormat {
        self.format
    }

    pub fn format_code(&self) -> u32 {
        self.format.stable_code()
    }

    pub fn usages(&self) -> TextureUsages {
        self.usages
    }

    pub fn level_extent(&self, level: u32) -> (u32, u32) {
        assert!(
            level < self.mip_levels,
            "a texture of {} mip levels holds no level {level}",
            self.mip_levels,
        );
        ((self.width >> level).max(1), (self.height >> level).max(1))
    }

    pub fn level_row_bytes(&self, level: u32) -> u64 {
        let (width, _) = self.level_extent(level);
        let (block_width, _) = self.format.block_dimensions();
        let block = self
            .format
            .block_copy_size(None)
            .expect("a renderable texture format holds a copy block");
        u64::from(width.div_ceil(block_width)) * u64::from(block)
    }

    pub fn level_row_count(&self, level: u32) -> u32 {
        let (_, height) = self.level_extent(level);
        let (_, block_height) = self.format.block_dimensions();
        height.div_ceil(block_height)
    }

    pub fn level_byte_size(&self, level: u32) -> u64 {
        self.level_row_bytes(level) * u64::from(self.level_row_count(level))
    }

    fn level_physical_extent(&self, level: u32) -> (u32, u32) {
        let (width, height) = self.level_extent(level);
        let (block_width, block_height) = self.format.block_dimensions();
        (
            width.div_ceil(block_width) * block_width,
            height.div_ceil(block_height) * block_height,
        )
    }

    pub fn level_row_stride(&self, level: u32) -> u64 {
        self.level_row_bytes(level)
            .div_ceil(Self::READBACK_ALIGNMENT)
            * Self::READBACK_ALIGNMENT
    }

    pub(crate) fn native_level(&self, level: u32) -> u32 {
        self.base_mip + level
    }

    pub fn write(&self, queue: &crate::Queue, pixels: &[u8]) {
        assert_eq!(
            self.mip_levels, 1,
            "writing one level of a {} level texture leaves the others undefined",
            self.mip_levels,
        );
        self.write_levels(queue, &[pixels]);
    }

    pub fn write_level_rows(
        &self,
        queue: &crate::Queue,
        level: u32,
        first_row: u32,
        rows: u32,
        pixels: &[u8],
    ) {
        assert!(
            self.usages.contains(TextureUsages::COPY_DST),
            "writing texels requires a copy destination texture"
        );
        assert!(
            level < self.mip_levels,
            "a texture of {} mip levels holds no level {level}",
            self.mip_levels,
        );
        let (_, _) = self.level_extent(level);
        let rows_held = self.level_row_count(level);
        assert!(
            rows > 0
                && first_row
                    .checked_add(rows)
                    .is_some_and(|end| end <= rows_held),
            "writing {rows} rows from row {first_row} outruns the {rows_held} rows of level {level}",
        );
        let row = self.level_row_bytes(level);
        assert_eq!(
            pixels.len() as u64,
            row * u64::from(rows),
            "writing {rows} rows of a {} by {} texture reads {} bytes where {} come in",
            self.width,
            self.height,
            row * u64::from(rows),
            pixels.len(),
        );
        let (_, block_height) = self.format.block_dimensions();
        let (physical_width, _) = self.level_physical_extent(level);
        self.touch();
        queue.native().write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.native,
                mip_level: self.native_level(level),
                origin: wgpu::Origin3d {
                    x: 0,
                    y: first_row * block_height,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row as u32),
                rows_per_image: Some(rows),
            },
            wgpu::Extent3d {
                width: physical_width,
                height: rows * block_height,
                depth_or_array_layers: 1,
            },
        );
    }

    pub fn write_levels(&self, queue: &crate::Queue, levels: &[&[u8]]) {
        assert!(
            self.usages.contains(TextureUsages::COPY_DST),
            "writing texels requires a copy destination texture"
        );
        assert_eq!(
            levels.len() as u32,
            self.mip_levels,
            "writing {} levels of a {} level texture leaves texels undefined",
            levels.len(),
            self.mip_levels,
        );
        for (level, pixels) in levels.iter().enumerate() {
            let level = level as u32;
            let (physical_width, physical_height) = self.level_physical_extent(level);
            let rows = self.level_row_count(level);
            let row = self.level_row_bytes(level);
            assert_eq!(
                pixels.len() as u64,
                row * u64::from(rows),
                "writing {level} of a {} by {} texture reads {} bytes where {} come in",
                self.width,
                self.height,
                row * u64::from(rows),
                pixels.len(),
            );
            self.touch();
            queue.native().write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.native,
                    mip_level: self.native_level(level),
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row as u32),
                    rows_per_image: Some(rows),
                },
                wgpu::Extent3d {
                    width: physical_width,
                    height: physical_height,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    pub fn write_region(
        &self,
        queue: &crate::Queue,
        region: TextureRegion,
        row_pitch: u64,
        pixels: &[u8],
    ) {
        let mut submission = crate::Submission::new(&self.device, "dome texture region write");
        submission.write_texture_region(self, 0, region, row_pitch, pixels);
        submission
            .submit(queue)
            .unwrap_or_else(|failure| panic!("{failure}"));
    }

    pub fn row_bytes(&self) -> u64 {
        self.level_row_bytes(0)
    }

    pub fn row_stride(&self) -> u64 {
        self.level_row_stride(0)
    }

    pub fn readback_bytes(&self) -> u64 {
        self.level_row_stride(0) * u64::from(self.level_row_count(0))
    }

    pub fn rows<'a>(&self, bytes: &'a [u8]) -> impl Iterator<Item = &'a [u8]> {
        let row_bytes = self.row_bytes() as usize;
        assert_eq!(
            bytes.len() as u64,
            self.readback_bytes(),
            "{} texels of {} need {} readback bytes and {} came back",
            self.width,
            self.height,
            self.readback_bytes(),
            bytes.len()
        );
        bytes
            .chunks(self.row_stride() as usize)
            .map(move |row| &row[..row_bytes])
    }

    pub fn rgba(&self, bytes: &[u8]) -> Vec<u8> {
        let mut rgba = Vec::with_capacity(self.width as usize * self.height as usize * 4);
        for row in self.rows(bytes) {
            match self.format {
                TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => {
                    rgba.extend_from_slice(row);
                }
                TextureFormat::Bgra8Unorm => {
                    for pixel in row.as_chunks::<4>().0 {
                        rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
                    }
                }
                other => panic!("a {other:?} texture holds no eight bit RGBA texels"),
            }
        }
        rgba
    }

    pub fn level(&self, level: u32) -> Self {
        assert!(
            level < self.mip_levels,
            "a texture of {} mip levels views no level {level}",
            self.mip_levels,
        );
        let (width, height) = self.level_extent(level);
        let view = self.level_view(level);
        Self {
            device: self.device.clone(),
            native: self.native.clone(),
            width,
            height,
            mip_levels: 1,
            format: self.format,
            usages: self.usages,
            liveness: Arc::clone(&self.liveness),
            revision: Arc::clone(&self.revision),
            base_mip: self.base_mip + level,
            view,
            views: Arc::clone(&self.views),
        }
    }

    pub(crate) fn device(&self) -> &Device {
        &self.device
    }

    pub(crate) fn native(&self) -> &wgpu::Texture {
        &self.native
    }

    pub(crate) fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    pub(crate) fn level_view(&self, level: u32) -> wgpu::TextureView {
        let mip = self.base_mip + level;
        self.views
            .lock()
            .expect("a texture view cache is never poisoned")
            .entry(mip)
            .or_insert_with(|| {
                self.native.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: mip,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .clone()
    }
}
