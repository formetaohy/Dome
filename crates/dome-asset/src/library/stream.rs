use super::work::TextureKey;
use dome_render::TextureFormat;
use std::collections::{BTreeSet, HashMap, HashSet};

pub(super) const PREVIEW_ESTIMATE_BYTES: u64 = 512 << 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Bound {
    pub(super) bytes: u64,
    pub(super) complete: bool,
}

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
    pub(super) preview: Vec<TextureKey>,
    pub(super) full: Vec<TextureKey>,
}

pub(super) fn select(
    required: BTreeSet<TextureKey>,
    prefetch: BTreeSet<TextureKey>,
    bound: &HashMap<TextureKey, Bound>,
    failed: &HashSet<TextureKey>,
    footprints: &HashMap<TextureKey, (u64, u64)>,
    cap: u64,
) -> Selection {
    let mut used = required
        .iter()
        .filter_map(|key| bound.get(key).map(|held| held.bytes))
        .fold(0u64, u64::saturating_add);
    let mut preview = Vec::new();
    let mut full = Vec::new();
    for key in required.iter().chain(prefetch.iter()) {
        if failed.contains(key) {
            continue;
        }
        match bound.get(key) {
            None => {
                let estimate = footprints
                    .get(key)
                    .map_or(0, |held| held.1.min(PREVIEW_ESTIMATE_BYTES));
                if estimate == 0 || estimate <= cap.saturating_sub(used) {
                    used = used.saturating_add(estimate);
                    preview.push(key.clone());
                }
            }
            Some(held) if !held.complete => {
                let cost = footprints.get(key).map_or(0, |entry| entry.1);
                let delta = cost.saturating_sub(held.bytes);
                if delta == 0 || delta <= cap.saturating_sub(used) {
                    used = used.saturating_add(delta);
                    full.push(key.clone());
                }
            }
            Some(_) => {}
        }
    }
    Selection { preview, full }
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

    fn bound(entries: &[(&str, u64, bool)]) -> HashMap<TextureKey, Bound> {
        entries
            .iter()
            .map(|(name, bytes, complete)| {
                (
                    key(name),
                    Bound {
                        bytes: *bytes,
                        complete: *complete,
                    },
                )
            })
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
    fn previews_load_before_full_levels_and_full_levels_respect_the_budget() {
        let held = bound(&[("held", 40, true)]);
        let footprints = footprints(&[("held", 40), ("needed", 90), ("near", 20), ("huge", 190)]);
        let required = BTreeSet::from([key("held"), key("needed"), key("huge")]);
        let prefetch = BTreeSet::from([key("near")]);
        let selected = select(
            required.clone(),
            prefetch.clone(),
            &held,
            &HashSet::new(),
            &footprints,
            150,
        );
        assert_eq!(selected.preview, [key("needed"), key("near")]);
        assert!(selected.full.is_empty());
        let previews = bound(&[
            ("held", 40, true),
            ("needed", 30, false),
            ("near", 10, false),
        ]);
        let selected = select(
            required.clone(),
            prefetch.clone(),
            &previews,
            &HashSet::new(),
            &footprints,
            150,
        );
        assert!(selected.preview.is_empty());
        assert_eq!(selected.full, [key("needed"), key("near")]);
        let small = bound(&[("held", 40, true), ("needed", 30, false)]);
        let selected = select(
            BTreeSet::from([key("held"), key("needed")]),
            BTreeSet::new(),
            &small,
            &HashSet::new(),
            &footprints,
            100,
        );
        assert!(
            selected.full.is_empty(),
            "a full level set that does not fit keeps its preview"
        );
    }

    #[test]
    fn failed_images_and_completed_ones_do_not_reload() {
        let held = bound(&[("held", 10, true), ("broken", 10, false)]);
        let failed = HashSet::from([key("broken")]);
        let footprints = footprints(&[("held", 10), ("broken", 10), ("next", 10)]);
        let selected = select(
            BTreeSet::from([key("held"), key("broken"), key("next")]),
            BTreeSet::new(),
            &held,
            &failed,
            &footprints,
            100,
        );
        assert_eq!(selected.preview, [key("next")]);
        assert!(selected.full.is_empty());
    }

    #[test]
    fn large_ktx2_images_switch_preview_and_full_under_budget() {
        use super::super::residency::ResidentTextures;

        let budget = 64 << 20;
        let (texels, bytes) = footprint(8192, 8192, 14, TextureFormat::Bc1RgbaUnormSrgb);
        assert!(texels > 16_777_216, "the mip chain outruns a texel budget");
        assert!(bytes < budget && bytes * 2 > budget);
        let footprints = footprints(&[("a", bytes), ("b", bytes)]);
        let (a, b) = (key("a"), key("b"));
        let failed = HashSet::new();
        let mut resident = ResidentTextures::new(budget);
        let mut bound = HashMap::new();
        let preview_cost = bytes.min(PREVIEW_ESTIMATE_BYTES);
        let a_preview = select(
            BTreeSet::from([a.clone()]),
            BTreeSet::new(),
            &bound,
            &failed,
            &footprints,
            budget,
        );
        assert_eq!(a_preview.preview, std::slice::from_ref(&a));
        assert!(a_preview.full.is_empty());
        bound.insert(
            a.clone(),
            Bound {
                bytes: preview_cost,
                complete: false,
            },
        );
        resident.admit(a.clone(), preview_cost);
        let a_full = select(
            BTreeSet::from([a.clone()]),
            BTreeSet::new(),
            &bound,
            &failed,
            &footprints,
            budget,
        );
        assert_eq!(a_full.full, std::slice::from_ref(&a));
        bound.insert(
            a.clone(),
            Bound {
                bytes,
                complete: true,
            },
        );
        resident.admit(a.clone(), bytes);
        for _ in 0..4 {
            let selected = select(
                BTreeSet::from([a.clone()]),
                BTreeSet::new(),
                &bound,
                &failed,
                &footprints,
                budget,
            );
            assert!(selected.preview.is_empty() && selected.full.is_empty());
            assert!(
                resident
                    .evict_over_budget(&BTreeSet::from([a.clone()]), &BTreeSet::new())
                    .is_empty()
            );
        }
        let b_preview = select(
            BTreeSet::from([b.clone()]),
            BTreeSet::new(),
            &bound,
            &failed,
            &footprints,
            budget,
        );
        assert_eq!(b_preview.preview, std::slice::from_ref(&b));
        bound.insert(
            b.clone(),
            Bound {
                bytes: preview_cost,
                complete: false,
            },
        );
        let b_full = select(
            BTreeSet::from([b.clone()]),
            BTreeSet::new(),
            &bound,
            &failed,
            &footprints,
            budget,
        );
        assert_eq!(
            b_full.full,
            std::slice::from_ref(&b),
            "switching loads the full b page and evicts a"
        );
        bound.insert(
            b.clone(),
            Bound {
                bytes,
                complete: true,
            },
        );
        resident.admit(b.clone(), bytes);
        let evicted = resident.evict_over_budget(&BTreeSet::from([b.clone()]), &BTreeSet::new());
        assert_eq!(evicted.as_slice(), std::slice::from_ref(&a));
        bound.remove(&a);
    }
}
