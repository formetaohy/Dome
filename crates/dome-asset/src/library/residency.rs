use super::work::TextureKey;
use dome_image::ColorSpace;
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Clone, Copy)]
struct Held {
    texels: u64,
    used: u64,
}

pub(super) struct ResidentTextures {
    cap: u64,
    clock: u64,
    held: HashMap<TextureKey, Held>,
}

impl ResidentTextures {
    pub(super) fn new(cap: u64) -> Self {
        assert!(
            cap > 0,
            "a texture residency budget of {cap} holds no texel"
        );
        Self {
            cap,
            clock: 0,
            held: HashMap::new(),
        }
    }

    pub(super) fn cap(&self) -> u64 {
        self.cap
    }

    pub(super) fn admit(&mut self, key: TextureKey, texels: u64) {
        self.clock = self.clock.wrapping_add(1);
        self.held.insert(
            key,
            Held {
                texels,
                used: self.clock,
            },
        );
    }

    pub(super) fn touch(&mut self, key: &TextureKey) -> bool {
        let Some(held) = self.held.get_mut(key) else {
            return false;
        };
        self.clock = self.clock.wrapping_add(1);
        held.used = self.clock;
        true
    }

    pub(super) fn retain(&mut self, live: &HashSet<TextureKey>) {
        self.held.retain(|key, _| live.contains(key));
    }

    pub(super) fn evict_over_budget(
        &mut self,
        required: &BTreeSet<TextureKey>,
        preferred: &BTreeSet<TextureKey>,
    ) -> Vec<TextureKey> {
        let mut evicted = Vec::new();
        loop {
            let total = self
                .held
                .values()
                .map(|held| held.texels)
                .fold(0u64, u64::saturating_add);
            if total <= self.cap {
                break;
            }
            let victim = self
                .held
                .iter()
                .min_by(|(left, a), (right, b)| {
                    class(left, required, preferred)
                        .cmp(&class(right, required, preferred))
                        .then_with(|| a.used.cmp(&b.used))
                        .then_with(|| color_code(left.1).cmp(&color_code(right.1)))
                        .then_with(|| left.0.cmp(&right.0))
                })
                .map(|(key, _)| key.clone());
            let Some(victim) = victim else {
                break;
            };
            self.held.remove(&victim);
            evicted.push(victim);
        }
        evicted
    }

    #[cfg(test)]
    fn total_texels(&self) -> u64 {
        self.held.values().map(|held| held.texels).sum()
    }

    #[cfg(test)]
    fn contains(&self, key: &TextureKey) -> bool {
        self.held.contains_key(key)
    }
}

fn class(
    key: &TextureKey,
    required: &BTreeSet<TextureKey>,
    preferred: &BTreeSet<TextureKey>,
) -> u8 {
    if required.contains(key) {
        2
    } else if preferred.contains(key) {
        1
    } else {
        0
    }
}

fn color_code(color: ColorSpace) -> u8 {
    match color {
        ColorSpace::Srgb => 0,
        ColorSpace::Linear => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str, color: ColorSpace) -> TextureKey {
        (String::from(name), color)
    }

    fn set(cap: u64, entries: &[(&str, u64)]) -> ResidentTextures {
        let mut held = ResidentTextures::new(cap);
        for (name, texels) in entries {
            held.admit(key(name, ColorSpace::Srgb), *texels);
        }
        held
    }

    #[test]
    fn eviction_drops_the_least_recently_used_textures_until_the_cap_holds() {
        let mut held = set(10, &[("a", 4), ("b", 4), ("c", 4)]);
        let evicted = held.evict_over_budget(&BTreeSet::new(), &BTreeSet::new());
        assert_eq!(evicted, [key("a", ColorSpace::Srgb)]);
        assert_eq!(held.total_texels(), 8);
        assert!(!held.contains(&key("a", ColorSpace::Srgb)));
        assert!(held.contains(&key("b", ColorSpace::Srgb)));
        assert!(held.contains(&key("c", ColorSpace::Srgb)));
    }

    #[test]
    fn touching_a_texture_protects_it_from_eviction() {
        let mut held = set(10, &[("a", 4), ("b", 4), ("c", 4)]);
        assert!(held.touch(&key("a", ColorSpace::Srgb)));
        assert!(!held.touch(&key("gone", ColorSpace::Srgb)));
        let evicted = held.evict_over_budget(&BTreeSet::new(), &BTreeSet::new());
        assert_eq!(evicted, [key("b", ColorSpace::Srgb)]);
        assert!(held.contains(&key("a", ColorSpace::Srgb)));
        assert!(held.contains(&key("c", ColorSpace::Srgb)));
    }

    #[test]
    fn eviction_keeps_evicting_until_even_one_oversized_texture_leaves() {
        let mut held = set(5, &[("a", 3), ("b", 3), ("huge", 9)]);
        let evicted = held.evict_over_budget(&BTreeSet::new(), &BTreeSet::new());
        assert_eq!(
            evicted,
            [
                key("a", ColorSpace::Srgb),
                key("b", ColorSpace::Srgb),
                key("huge", ColorSpace::Srgb),
            ]
        );
        assert_eq!(held.total_texels(), 0);
    }

    #[test]
    fn admitting_again_reloads_an_evicted_texture_and_refreshes_its_use() {
        let mut held = set(8, &[("a", 4), ("b", 4)]);
        assert!(
            held.evict_over_budget(&BTreeSet::new(), &BTreeSet::new())
                .is_empty()
        );
        held.admit(key("a", ColorSpace::Srgb), 4);
        held.admit(key("c", ColorSpace::Srgb), 4);
        let evicted = held.evict_over_budget(&BTreeSet::new(), &BTreeSet::new());
        assert_eq!(evicted, [key("b", ColorSpace::Srgb)]);
        held.admit(key("b", ColorSpace::Srgb), 4);
        let evicted = held.evict_over_budget(&BTreeSet::new(), &BTreeSet::new());
        assert_eq!(evicted, [key("a", ColorSpace::Srgb)]);
        assert!(held.contains(&key("b", ColorSpace::Srgb)));
        assert!(held.contains(&key("c", ColorSpace::Srgb)));
    }

    #[test]
    fn retaining_live_keys_releases_removed_textures_without_touching_the_budget() {
        let mut held = set(10, &[("a", 4), ("b", 4)]);
        let live = HashSet::from([key("b", ColorSpace::Srgb)]);
        held.retain(&live);
        assert!(!held.contains(&key("a", ColorSpace::Srgb)));
        assert!(held.contains(&key("b", ColorSpace::Srgb)));
        assert_eq!(held.total_texels(), 4);
    }

    #[test]
    fn budget_edges_are_inclusive() {
        let mut exact = set(8, &[("a", 4), ("b", 4)]);
        assert!(
            exact
                .evict_over_budget(&BTreeSet::new(), &BTreeSet::new())
                .is_empty()
        );
        let mut over = set(7, &[("a", 4), ("b", 4)]);
        assert_eq!(
            over.evict_over_budget(&BTreeSet::new(), &BTreeSet::new()),
            [key("a", ColorSpace::Srgb)]
        );
    }

    #[test]
    fn required_textures_are_evicted_after_prefetch_and_unused_textures() {
        let mut held = set(8, &[("used", 4), ("near", 4), ("needed", 4)]);
        let required = BTreeSet::from([key("needed", ColorSpace::Srgb)]);
        let preferred = BTreeSet::from([key("near", ColorSpace::Srgb)]);
        let evicted = held.evict_over_budget(&required, &preferred);
        assert_eq!(evicted, [key("used", ColorSpace::Srgb)]);
        assert!(held.contains(&key("near", ColorSpace::Srgb)));
        assert!(held.contains(&key("needed", ColorSpace::Srgb)));
    }

    #[test]
    fn required_textures_survive_when_the_budget_allows() {
        let mut held = set(8, &[("needed", 4), ("other", 4), ("extra", 4)]);
        let required = BTreeSet::from([key("needed", ColorSpace::Srgb)]);
        let evicted = held.evict_over_budget(&required, &BTreeSet::new());
        assert_eq!(evicted, [key("other", ColorSpace::Srgb)]);
        assert!(held.contains(&key("needed", ColorSpace::Srgb)));
    }

    #[test]
    fn required_textures_still_evict_oldest_when_they_alone_exceed_the_budget() {
        let mut held = set(5, &[("a", 4), ("b", 4)]);
        let required = BTreeSet::from([key("a", ColorSpace::Srgb), key("b", ColorSpace::Srgb)]);
        let evicted = held.evict_over_budget(&required, &BTreeSet::new());
        assert_eq!(evicted, [key("a", ColorSpace::Srgb)]);
        assert!(held.contains(&key("b", ColorSpace::Srgb)));
    }
}
