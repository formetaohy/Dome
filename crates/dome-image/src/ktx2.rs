use crate::image::Image;
use crate::image::ImageInfo;
use crate::image::Images;
use crate::limit::DecodeLimit;
use crate::pixel::AstcBlock;
use crate::pixel::PixelFormat;
use crate::space::Spaces;

pub(crate) const KTX2_MAGIC: [u8; 12] = [
    0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A,
];

const HEADER_BYTES: usize = 80;
const LEVEL_BYTES: usize = 24;

struct Layout {
    width: u32,
    height: u32,
    format: PixelFormat,
    color: crate::space::ColorSpace,
    levels: u32,
    ranges: Vec<(usize, usize)>,
}

fn layout(bytes: &[u8], what: &str, limit: DecodeLimit, spaces: Spaces) -> Result<Layout, String> {
    if !bytes.starts_with(&KTX2_MAGIC) {
        return Err(format!("{what} holds no KTX2 container"));
    }
    if bytes.len() < HEADER_BYTES {
        return Err(format!("{what} ends inside its KTX2 header"));
    }
    let vk_format = word(bytes, 12, what)?;
    let type_size = word(bytes, 16, what)?;
    let width = word(bytes, 20, what)?;
    let height = word(bytes, 24, what)?;
    let depth = word(bytes, 28, what)?;
    let layers = word(bytes, 32, what)?;
    let faces = word(bytes, 36, what)?;
    let given_levels = word(bytes, 40, what)?;
    let scheme = word(bytes, 44, what)?;
    let dfd_offset = word(bytes, 48, what)?;
    let dfd_length = word(bytes, 52, what)?;
    let kvd_offset = word(bytes, 56, what)?;
    let kvd_length = word(bytes, 60, what)?;
    let sgd_offset = long(bytes, 64, what)?;
    let sgd_length = long(bytes, 72, what)?;
    if scheme != 0 {
        return Err(format!(
            "{what} supercompresses its KTX2 levels with scheme {scheme}"
        ));
    }
    if type_size != 1 {
        return Err(format!(
            "{what} holds a block compressed KTX2 type size of {type_size}"
        ));
    }
    if width == 0 || height == 0 {
        return Err(format!("{what} spans a {width} by {height} KTX2 texture"));
    }
    if depth > 1 {
        return Err(format!("{what} holds a {depth} deep KTX2 texture"));
    }
    if layers > 1 {
        return Err(format!("{what} holds {layers} layered KTX2 texture"));
    }
    if faces != 1 {
        return Err(format!("{what} holds a {faces} faced KTX2 texture"));
    }
    if sgd_length != 0 || sgd_offset != 0 {
        return Err(format!("{what} holds a KTX2 supercompression global data"));
    }
    check_region(
        bytes,
        dfd_offset as usize,
        dfd_length as usize,
        "descriptor",
        what,
    )?;
    check_region(
        bytes,
        kvd_offset as usize,
        kvd_length as usize,
        "key value data",
        what,
    )?;
    let format = format_of(vk_format)
        .ok_or_else(|| format!("{what} holds the unsupported KTX2 Vulkan format {vk_format}"))?;
    let (block_width, block_height) = format.block_dimensions();
    if !width.is_multiple_of(block_width) || !height.is_multiple_of(block_height) {
        return Err(format!(
            "{what} holds a {width} by {height} {:?} texture that spans partial blocks",
            format,
        ));
    }
    let color = format.color_space();
    if spaces != Spaces::of(color) {
        return Err(format!(
            "{what} holds a {color:?} KTX2 texture where its slots sample {spaces:?}"
        ));
    }
    limit.span(width, height, what)?;
    let levels = given_levels.max(1);
    let full = 32 - width.max(height).leading_zeros();
    if levels > full {
        return Err(format!(
            "{what} holds {levels} KTX2 levels above the {full} a {width} by {height} texture holds"
        ));
    }
    let index_end = HEADER_BYTES + levels as usize * LEVEL_BYTES;
    if bytes.len() < index_end {
        return Err(format!("{what} ends inside its KTX2 level index"));
    }
    let mut ranges = Vec::with_capacity(levels as usize);
    for level in 0..levels {
        let at = HEADER_BYTES + level as usize * LEVEL_BYTES;
        let offset = long(bytes, at, what)?;
        let length = long(bytes, at + 8, what)?;
        let uncompressed = long(bytes, at + 16, what)?;
        let level_width = (width >> level).max(1);
        let level_height = (height >> level).max(1);
        let expected = format.level_bytes(level_width, level_height);
        if length != expected {
            return Err(format!(
                "{what} KTX2 level {level} holds {length} bytes where {expected} come in"
            ));
        }
        if uncompressed != 0 && uncompressed != length {
            return Err(format!(
                "{what} KTX2 level {level} declares {uncompressed} uncompressed bytes for {length} compressed"
            ));
        }
        let start = usize::try_from(offset)
            .map_err(|_| format!("{what} KTX2 level {level} starts past the address space"))?;
        let count = usize::try_from(length)
            .map_err(|_| format!("{what} KTX2 level {level} spans past the address space"))?;
        let end = start
            .checked_add(count)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| format!("{what} KTX2 level {level} reads beyond its bytes"))?;
        ranges.push((start, end));
    }
    Ok(Layout {
        width,
        height,
        format,
        color,
        levels,
        ranges,
    })
}

pub(crate) fn read(
    bytes: &[u8],
    what: &str,
    limit: DecodeLimit,
    spaces: Spaces,
) -> Result<Images, String> {
    let layout = layout(bytes, what, limit, spaces)?;
    read_layout(bytes, &layout, 0, layout.levels, limit, what)
}

pub(crate) fn read_range(
    bytes: &[u8],
    what: &str,
    limit: DecodeLimit,
    spaces: Spaces,
    first: u32,
    count: u32,
) -> Result<Images, String> {
    let layout = layout(bytes, what, limit, spaces)?;
    if !bytes.starts_with(&KTX2_MAGIC) {
        return Err(format!("{what} holds no KTX2 container"));
    }
    if count == 0 || first >= layout.levels || first.saturating_add(count) > layout.levels {
        return Err(format!(
            "{what} holds {} KTX2 levels where the range {first} to {} reads",
            layout.levels,
            first.saturating_add(count),
        ));
    }
    read_layout(bytes, &layout, first, count, limit, what)
}

fn read_layout(
    bytes: &[u8],
    layout: &Layout,
    first: u32,
    count: u32,
    limit: DecodeLimit,
    what: &str,
) -> Result<Images, String> {
    let mut data = Vec::with_capacity(count as usize);
    let mut total = 0u64;
    for level in first..first + count {
        let (start, end) = layout.ranges[level as usize];
        let length = (end - start) as u64;
        total = total.saturating_add(length);
        if total > limit.bytes() {
            return Err(format!(
                "{what} holds {total} compressed bytes where a decode holds at most {}",
                limit.bytes(),
            ));
        }
        data.push(bytes[start..end].to_vec());
    }
    let width = (layout.width >> first).max(1);
    let height = (layout.height >> first).max(1);
    let mut images = Images::new();
    images.insert(
        layout.color,
        Image::from_levels(width, height, layout.format, data),
    );
    Ok(images)
}

pub(crate) fn probe(
    bytes: &[u8],
    what: &str,
    limit: DecodeLimit,
    spaces: Spaces,
) -> Result<ImageInfo, String> {
    let layout = layout(bytes, what, limit, spaces)?;
    let mut total = 0u64;
    for (start, end) in &layout.ranges {
        total = total.saturating_add((end - start) as u64);
        if total > limit.bytes() {
            return Err(format!(
                "{what} holds {total} compressed bytes where a decode holds at most {}",
                limit.bytes(),
            ));
        }
    }
    Ok(ImageInfo {
        width: layout.width,
        height: layout.height,
        levels: layout.levels,
        format: Some(layout.format),
    })
}

fn check_region(
    bytes: &[u8],
    offset: usize,
    length: usize,
    name: &str,
    what: &str,
) -> Result<(), String> {
    if length == 0 {
        return Ok(());
    }
    offset
        .checked_add(length)
        .filter(|end| *end <= bytes.len())
        .map(|_| ())
        .ok_or_else(|| format!("{what} KTX2 {name} reads beyond its bytes"))
}

fn format_of(vk_format: u32) -> Option<PixelFormat> {
    Some(match vk_format {
        131 => PixelFormat::Bc1 { srgb: false },
        132 => PixelFormat::Bc1 { srgb: true },
        133 => PixelFormat::Bc1 { srgb: false },
        134 => PixelFormat::Bc1 { srgb: true },
        135 => PixelFormat::Bc2 { srgb: false },
        136 => PixelFormat::Bc2 { srgb: true },
        137 => PixelFormat::Bc3 { srgb: false },
        138 => PixelFormat::Bc3 { srgb: true },
        139 => PixelFormat::Bc4 { signed: false },
        140 => PixelFormat::Bc4 { signed: true },
        141 => PixelFormat::Bc5 { signed: false },
        142 => PixelFormat::Bc5 { signed: true },
        143 => PixelFormat::Bc6h { signed: false },
        144 => PixelFormat::Bc6h { signed: true },
        145 => PixelFormat::Bc7 { srgb: false },
        146 => PixelFormat::Bc7 { srgb: true },
        other => astc_of(other)?,
    })
}

fn astc_of(vk_format: u32) -> Option<PixelFormat> {
    let index = vk_format.checked_sub(157)?;
    if index >= AstcBlock::ALL.len() as u32 * 2 {
        return None;
    }
    let block = AstcBlock::ALL[(index / 2) as usize];
    Some(PixelFormat::Astc {
        block,
        srgb: index % 2 == 1,
    })
}

fn word(bytes: &[u8], at: usize, what: &str) -> Result<u32, String> {
    bytes
        .get(at..at + 4)
        .map(|held| u32::from_le_bytes([held[0], held[1], held[2], held[3]]))
        .ok_or_else(|| format!("{what} ends inside its KTX2 header"))
}

fn long(bytes: &[u8], at: usize, what: &str) -> Result<u64, String> {
    bytes
        .get(at..at + 8)
        .map(|held| {
            u64::from_le_bytes([
                held[0], held[1], held[2], held[3], held[4], held[5], held[6], held[7],
            ])
        })
        .ok_or_else(|| format!("{what} ends inside its KTX2 header"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::space::ColorSpace;

    fn ktx(format: u32, width: u32, height: u32, levels: &[&[u8]]) -> Vec<u8> {
        let mut held = KTX2_MAGIC.to_vec();
        held.extend_from_slice(&format.to_le_bytes());
        held.extend_from_slice(&1u32.to_le_bytes());
        held.extend_from_slice(&width.to_le_bytes());
        held.extend_from_slice(&height.to_le_bytes());
        held.extend_from_slice(&0u32.to_le_bytes());
        held.extend_from_slice(&0u32.to_le_bytes());
        held.extend_from_slice(&1u32.to_le_bytes());
        held.extend_from_slice(&(levels.len() as u32).to_le_bytes());
        held.extend_from_slice(&0u32.to_le_bytes());
        held.extend_from_slice(&0u32.to_le_bytes());
        held.extend_from_slice(&0u32.to_le_bytes());
        held.extend_from_slice(&0u32.to_le_bytes());
        held.extend_from_slice(&0u32.to_le_bytes());
        held.extend_from_slice(&0u64.to_le_bytes());
        held.extend_from_slice(&0u64.to_le_bytes());
        let base = HEADER_BYTES + levels.len() * LEVEL_BYTES;
        let mut offset = base as u64;
        for level in levels {
            held.extend_from_slice(&offset.to_le_bytes());
            held.extend_from_slice(&(level.len() as u64).to_le_bytes());
            held.extend_from_slice(&0u64.to_le_bytes());
            offset += level.len() as u64;
        }
        for level in levels {
            held.extend_from_slice(level);
        }
        held
    }

    fn decode(bytes: &[u8], spaces: Spaces) -> Result<Images, String> {
        read(bytes, "the texture", DecodeLimit::of(4096), spaces)
    }

    #[test]
    fn bc1_srgb_levels_pass_through() {
        let block = [7u8; 8];
        let bytes = ktx(132, 8, 8, &[&[1u8; 32], &[2u8; 8], &[3u8; 8]]);
        let mut images = decode(&bytes, Spaces::SRGB).unwrap();
        let image = images.take(ColorSpace::Srgb);
        assert_eq!(image.format(), PixelFormat::Bc1 { srgb: true });
        assert_eq!(image.levels(), 3);
        assert_eq!(image.level(0), [1u8; 32]);
        assert_eq!(image.level(1), [2u8; 8]);
        assert_eq!(image.level(2), [3u8; 8]);
        assert_eq!(image.width(), 8);
        assert_eq!(image.height(), 8);
        let single = ktx(132, 4, 4, &[&block]);
        let mut images = decode(&single, Spaces::SRGB).unwrap();
        assert_eq!(images.take(ColorSpace::Srgb).level(0), block);
    }

    #[test]
    fn astc_block_dimensions_validate_level_size() {
        let block = [3u8; 16];
        let crafted = ktx(173, 10, 5, &[&block]);
        let mut images = decode(&crafted, Spaces::LINEAR).unwrap();
        let image = images.take(ColorSpace::Linear);
        assert_eq!(
            image.format(),
            PixelFormat::Astc {
                block: AstcBlock::B10x5,
                srgb: false,
            }
        );
        assert_eq!(image.level(0), block);
        let wrong = ktx(173, 10, 5, &[&[3u8; 8]]);
        assert!(decode(&wrong, Spaces::LINEAR).is_err());
    }

    #[test]
    fn wrong_color_space_fails() {
        let bytes = ktx(132, 4, 4, &[&[0u8; 8]]);
        assert!(decode(&bytes, Spaces::LINEAR).is_err());
        assert!(decode(&bytes, Spaces::BOTH).is_err());
    }

    #[test]
    fn unsupported_format_and_partial_blocks_fail() {
        let unsupported = ktx(999, 4, 4, &[&[0u8; 8]]);
        assert!(decode(&unsupported, Spaces::SRGB).is_err());
        let partial = ktx(132, 6, 4, &[&[0u8; 16]]);
        let error = decode(&partial, Spaces::SRGB).err().unwrap();
        assert!(error.contains("partial blocks"), "{error}");
    }

    #[test]
    fn truncated_and_oversized_containers_fail() {
        let bytes = ktx(132, 4, 4, &[&[0u8; 8]]);
        assert!(decode(&bytes[..HEADER_BYTES + 4], Spaces::SRGB).is_err());
        let mut truncated = bytes.clone();
        truncated.pop();
        assert!(decode(&truncated, Spaces::SRGB).is_err());
        let huge = ktx(132, 65536, 65536, &[]);
        let error = decode(&huge, Spaces::SRGB).err().unwrap();
        assert!(error.contains("texels"), "{error}");
        let too_many = ktx(132, 4, 4, &[]);
        let mut held = too_many;
        held[40..44].copy_from_slice(&9u32.to_le_bytes());
        assert!(decode(&held, Spaces::SRGB).is_err());
    }

    #[test]
    fn supercompressed_containers_fail() {
        let mut bytes = ktx(132, 4, 4, &[&[0u8; 8]]);
        bytes[44..48].copy_from_slice(&1u32.to_le_bytes());
        let error = decode(&bytes, Spaces::SRGB).err().unwrap();
        assert!(error.contains("scheme 1"), "{error}");
    }

    #[test]
    fn level_ranges_decode_prefix_and_tail_without_other_levels() {
        let bytes = ktx(132, 8, 8, &[&[1u8; 32], &[2u8; 8], &[3u8; 8]]);
        let mut tail = read_range(
            &bytes,
            "the texture",
            DecodeLimit::of(4096),
            Spaces::SRGB,
            1,
            2,
        )
        .unwrap();
        let image = tail.take(ColorSpace::Srgb);
        assert_eq!((image.width(), image.height()), (4, 4));
        assert_eq!(image.levels(), 2);
        assert_eq!(image.level(0), [2u8; 8]);
        assert_eq!(image.level(1), [3u8; 8]);
        let info = probe(&bytes, "the texture", DecodeLimit::of(4096), Spaces::SRGB).unwrap();
        assert_eq!(info.width, 8);
        assert_eq!(info.height, 8);
        assert_eq!(info.levels, 3);
        assert_eq!(info.format, Some(PixelFormat::Bc1 { srgb: true }));
        assert!(
            read_range(
                &bytes,
                "the texture",
                DecodeLimit::of(4096),
                Spaces::SRGB,
                2,
                2
            )
            .is_err()
        );
    }
}
