use super::work::TextureKey;
use dome_render::TextureFormat;
use std::collections::{BTreeSet, HashMap, HashSet};

pub(super) fn footprint(
    width: u32,
    height: u32,
    mip_levels: u32,
    format: TextureFormat,
) -> (u64, u64) {
    let (block_width, block_height) = format.block_dimensions();
    let block_bytes = u64::from(
        format
            .block_copy_size(None)
            .expect("a renderable texture format holds a copy block"),
    );
    let mut texels = 0u64;
    let mut bytes = 0u64;
    for level in 0..mip_levels {
        let width = (width >> level).max(1);
        let height = (height >> level).max(1);
        texels += u64::from(width) * u64::from(height);
        let blocks_x = u64::from(width.div_ceil(block_width));
        let blocks_y = u64::from(height.div_ceil(block_height));
        bytes += blocks_x * blocks_y * block_bytes;
    }
    (texels, bytes)
}

pub(super) struct Selection {
    pub(super) load: Vec<TextureKey>,
}

pub(super) fn select(
    required: BTreeSet<TextureKey>,
    prefetch: BTreeSet<TextureKey>,
    resident: &HashSet<TextureKey>,
    failed: &HashSet<TextureKey>,
    footprints: &HashMap<TextureKey, (u64, u64)>,
    cap: u64,
) -> Selection {
    let mut used = required
        .iter()
        .filter(|key| resident.contains(*key))
        .map(|key| footprints.get(key).map_or(0, |held| held.0))
        .fold(0u64, u64::saturating_add);
    let mut load = Vec::new();
    for key in &required {
        if resident.contains(key) || failed.contains(key) {
            continue;
        }
        let cost = footprints.get(key).map_or(0, |held| held.0);
        if cost <= cap.saturating_sub(used) {
            used = used.saturating_add(cost);
            load.push(key.clone());
        }
    }
    for key in &prefetch {
        if required.contains(key) || resident.contains(key) || failed.contains(key) {
            continue;
        }
        let Some(&(cost, _)) = footprints.get(key) else {
            continue;
        };
        if cost == 0 || cost > cap.saturating_sub(used) {
            continue;
        }
        used = used.saturating_add(cost);
        load.push(key.clone());
    }
    Selection { load }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dome_image::ColorSpace;

    fn key(name: &str) -> TextureKey {
        (String::from(name), ColorSpace::Srgb)
    }

    fn footprints(entries: &[(&str, u64)]) -> HashMap<TextureKey, (u64, u64)> {
        entries
            .iter()
            .map(|(name, texels)| (key(name), (*texels, *texels)))
            .collect()
    }

    #[test]
    fn compressed_mip_footprints_account_for_block_bytes() {
        let bc7 = footprint(256, 256, 9, TextureFormat::Bc7RgbaUnormSrgb);
        let texels =
            256 * 256 + 128 * 128 + 64 * 64 + 32 * 32 + 16 * 16 + 8 * 8 + 4 * 4 + 2 * 2 + 1;
        assert_eq!(bc7.0, texels);
        let blocks: u64 = [
            (64, 64),
            (32, 32),
            (16, 16),
            (8, 8),
            (4, 4),
            (2, 2),
            (1, 1),
            (1, 1),
            (1, 1),
        ]
        .into_iter()
        .map(|(x, y)| u64::from(x as u32) * u64::from(y as u32))
        .sum();
        assert_eq!(bc7.1, blocks * 16);
        let astc = footprint(
            256,
            256,
            9,
            TextureFormat::Astc {
                block: dome_render::AstcBlock::B8x6,
                channel: dome_render::AstcChannel::Unorm,
            },
        );
        assert_eq!(astc.0, texels);
        assert!(astc.1 < bc7.1 && astc.1 > 0);
        let rgba = footprint(256, 256, 9, TextureFormat::Rgba8Unorm);
        assert_eq!(rgba.0, texels);
        assert_eq!(rgba.1, texels * 4);
    }

    #[test]
    fn required_textures_reload_before_prefetch_and_only_when_they_fit() {
        let resident = HashSet::from([key("held")]);
        let failed = HashSet::new();
        let footprints = footprints(&[("held", 40), ("needed", 50), ("near", 20), ("huge", 90)]);
        let required = BTreeSet::from([key("held"), key("needed"), key("huge")]);
        let prefetch = BTreeSet::from([key("near")]);
        let selected = select(required, prefetch, &resident, &failed, &footprints, 100);
        assert_eq!(selected.load, [key("needed")]);
    }

    #[test]
    fn prefetch_uses_spare_budget_after_required_textures() {
        let resident = HashSet::from([key("held")]);
        let footprints = footprints(&[("held", 40), ("needed", 30), ("near", 30), ("far", 10)]);
        let selected = select(
            BTreeSet::from([key("held"), key("needed")]),
            BTreeSet::from([key("near"), key("far")]),
            &resident,
            &HashSet::new(),
            &footprints,
            100,
        );
        assert_eq!(selected.load, [key("needed"), key("far")]);
    }

    #[test]
    fn failed_images_and_already_resident_ones_do_not_reload() {
        let resident = HashSet::from([key("held")]);
        let failed = HashSet::from([key("broken")]);
        let footprints = footprints(&[("held", 10), ("broken", 10), ("next", 10)]);
        let selected = select(
            BTreeSet::from([key("held"), key("broken"), key("next")]),
            BTreeSet::new(),
            &resident,
            &failed,
            &footprints,
            100,
        );
        assert_eq!(selected.load, [key("next")]);
    }
}
