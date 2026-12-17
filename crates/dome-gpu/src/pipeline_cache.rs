use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

pub const PIPELINE_CACHE_VERSION: u32 = 1;

const MAGIC: &[u8; 8] = b"DOMEPIP1";
const OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;
const CHECKSUM_BYTES: usize = 16;
const HEADER_BYTES: usize = MAGIC.len() + 4 + 16 + 8;

static TEMP: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PipelineCacheStats {
    pub hits: u64,
    pub misses: u64,
    pub invalidated: u64,
    pub writes: u64,
    pub failures: u64,
}

pub(crate) struct KeyBuilder {
    digest: u128,
}

impl KeyBuilder {
    fn new() -> Self {
        Self { digest: OFFSET }
    }

    pub(crate) fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        for byte in bytes {
            self.digest ^= u128::from(*byte);
            self.digest = self.digest.wrapping_mul(PRIME);
        }
        self
    }

    pub(crate) fn number(&mut self, value: u64) -> &mut Self {
        self.bytes(&value.to_le_bytes())
    }

    pub(crate) fn text(&mut self, text: &str) -> &mut Self {
        self.number(text.len() as u64);
        self.bytes(text.as_bytes())
    }

    pub(crate) fn finish(&self) -> u128 {
        self.digest
    }
}

pub(crate) struct CacheOpen {
    pub(crate) enabled: bool,
    pub(crate) hit: bool,
    pub(crate) data: Option<Vec<u8>>,
}

pub(crate) struct PipelineStore {
    root: Option<PathBuf>,
    namespace: String,
    version: u32,
    stats: Mutex<PipelineCacheStats>,
}

impl PipelineStore {
    pub(crate) fn new(root: Option<PathBuf>, namespace: String, version: u32) -> Self {
        Self {
            root,
            namespace,
            version,
            stats: Mutex::new(PipelineCacheStats::default()),
        }
    }

    pub(crate) fn enabled(&self) -> bool {
        self.root.is_some()
    }

    pub(crate) fn stats(&self) -> PipelineCacheStats {
        *self
            .stats
            .lock()
            .expect("a pipeline cache register is never poisoned")
    }

    pub(crate) fn key(&self, tag: &str) -> KeyBuilder {
        let mut builder = KeyBuilder::new();
        builder.number(u64::from(self.version));
        builder.text(&self.namespace);
        builder.text(tag);
        builder
    }

    pub(crate) fn open(&self, key: u128) -> CacheOpen {
        let Some(root) = &self.root else {
            return CacheOpen {
                enabled: false,
                hit: false,
                data: None,
            };
        };
        let path = root.join(file_name(key));
        match fs::read(&path) {
            Ok(bytes) => match decode(key, self.version, &bytes) {
                Some(data) => {
                    self.record(|stats| stats.hits = stats.hits.saturating_add(1));
                    CacheOpen {
                        enabled: true,
                        hit: true,
                        data: Some(data),
                    }
                }
                None => {
                    let _ = fs::remove_file(&path);
                    self.record(|stats| {
                        stats.invalidated = stats.invalidated.saturating_add(1);
                        stats.misses = stats.misses.saturating_add(1);
                    });
                    CacheOpen {
                        enabled: true,
                        hit: false,
                        data: None,
                    }
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.record(|stats| stats.misses = stats.misses.saturating_add(1));
                CacheOpen {
                    enabled: true,
                    hit: false,
                    data: None,
                }
            }
            Err(_) => {
                self.record(|stats| {
                    stats.failures = stats.failures.saturating_add(1);
                    stats.misses = stats.misses.saturating_add(1);
                });
                CacheOpen {
                    enabled: true,
                    hit: false,
                    data: None,
                }
            }
        }
    }

    pub(crate) fn finish(&self, key: u128, opened: &CacheOpen, data: Option<Vec<u8>>) {
        if !opened.enabled {
            return;
        }
        let Some(data) = data else {
            return;
        };
        if opened.hit && opened.data.as_deref() == Some(data.as_slice()) {
            return;
        }
        match self.write(key, &data) {
            Ok(true) => self.record(|stats| stats.writes = stats.writes.saturating_add(1)),
            Ok(false) => {}
            Err(_) => self.record(|stats| stats.failures = stats.failures.saturating_add(1)),
        }
    }

    fn write(&self, key: u128, payload: &[u8]) -> std::io::Result<bool> {
        let root = self
            .root
            .as_ref()
            .expect("a storing pipeline cache holds its directory");
        fs::create_dir_all(root)?;
        let path = root.join(file_name(key));
        let temporary = root.join(format!(
            ".{:032x}.{}.{}.tmp",
            key,
            std::process::id(),
            TEMP.fetch_add(1, Ordering::Relaxed),
        ));
        let encoded = encode(key, self.version, payload);
        if let Err(error) = fs::write(&temporary, &encoded) {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
        match fs::rename(&temporary, &path) {
            Ok(()) => Ok(true),
            Err(error) => {
                if let Ok(existing) = fs::read(&path)
                    && decode(key, self.version, &existing).as_deref() == Some(payload)
                {
                    let _ = fs::remove_file(&temporary);
                    return Ok(false);
                }
                let _ = fs::remove_file(&path);
                match fs::rename(&temporary, &path) {
                    Ok(()) => Ok(true),
                    Err(_) => {
                        let _ = fs::remove_file(&temporary);
                        Err(error)
                    }
                }
            }
        }
    }

    fn record(&self, change: impl FnOnce(&mut PipelineCacheStats)) {
        let mut stats = self
            .stats
            .lock()
            .expect("a pipeline cache register is never poisoned");
        change(&mut stats);
    }
}

fn file_name(key: u128) -> String {
    format!("{key:032x}.pipeline")
}

fn encode(key: u128, version: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEADER_BYTES + payload.len() + CHECKSUM_BYTES);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&version.to_le_bytes());
    bytes.extend_from_slice(&key.to_le_bytes());
    bytes.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    bytes.extend_from_slice(payload);
    bytes.extend_from_slice(&checksum(payload).to_le_bytes());
    bytes
}

fn decode(key: u128, version: u32, bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < HEADER_BYTES + CHECKSUM_BYTES || &bytes[..MAGIC.len()] != MAGIC {
        return None;
    }
    let stored_version = u32::from_le_bytes(bytes[8..12].try_into().ok()?);
    if stored_version != version {
        return None;
    }
    let stored_key = u128::from_le_bytes(bytes[12..28].try_into().ok()?);
    if stored_key != key {
        return None;
    }
    let len = u64::from_le_bytes(bytes[28..36].try_into().ok()?) as usize;
    let end = HEADER_BYTES.checked_add(len)?;
    if end.checked_add(CHECKSUM_BYTES)? != bytes.len() {
        return None;
    }
    let payload = &bytes[HEADER_BYTES..end];
    let stored = u128::from_le_bytes(bytes[end..].try_into().ok()?);
    (stored == checksum(payload)).then(|| payload.to_vec())
}

fn checksum(bytes: &[u8]) -> u128 {
    let mut digest = OFFSET;
    for byte in bytes {
        digest ^= u128::from(*byte);
        digest = digest.wrapping_mul(PRIME);
    }
    digest
}

pub(crate) fn default_root() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("DOME_PIPELINE_CACHE") {
        return Some(PathBuf::from(path));
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA")
            .map(|root| PathBuf::from(root).join("Dome").join("pipelines"))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|root| {
            PathBuf::from(root)
                .join("Library")
                .join("Caches")
                .join("Dome")
                .join("pipelines")
        })
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|root| PathBuf::from(root).join(".cache")))
            .map(|root| root.join("dome").join("pipelines"))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("dome-pipeline-cache-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn keys_separate_content_and_namespace() {
        let first = PipelineStore::new(Some(temp("keys-a")), String::from("adapter"), 1);
        let second = PipelineStore::new(Some(temp("keys-b")), String::from("adapter"), 2);
        let third = PipelineStore::new(Some(temp("keys-c")), String::from("other"), 1);
        let mut a = first.key("compute");
        a.text("source").text("entry");
        let mut b = first.key("compute");
        b.text("source").text("entry");
        assert_eq!(a.finish(), b.finish());
        let mut changed = first.key("compute");
        changed.text("source").text("changed");
        assert_ne!(a.finish(), changed.finish());
        let mut versioned = second.key("compute");
        versioned.text("source").text("entry");
        assert_ne!(a.finish(), versioned.finish());
        let mut other = third.key("compute");
        other.text("source").text("entry");
        assert_ne!(a.finish(), other.finish());
        for name in ["keys-a", "keys-b", "keys-c"] {
            let _ = fs::remove_dir_all(temp(name));
        }
    }

    #[test]
    fn store_roundtrips_hits_and_rewrites_corrupt_entries() {
        let root = temp("roundtrip");
        let store = PipelineStore::new(Some(root.clone()), String::from("adapter"), 1);
        let key = store.key("compute").text("source").finish();
        let missing = store.open(key);
        assert!(missing.enabled && !missing.hit);
        assert_eq!(store.stats().misses, 1);
        store.finish(key, &missing, Some(vec![1, 2, 3, 4]));
        assert_eq!(store.stats().writes, 1);
        let hit = store.open(key);
        assert!(hit.hit);
        assert_eq!(hit.data.as_deref(), Some(&[1, 2, 3, 4][..]));
        assert_eq!(store.stats().hits, 1);
        store.finish(key, &hit, Some(vec![1, 2, 3, 4]));
        assert_eq!(store.stats().writes, 1);
        let path = root.join(file_name(key));
        let mut bytes = fs::read(&path).expect("the cached pipeline entry reads");
        let last = bytes.len() - 1;
        bytes[last] ^= 0xFF;
        fs::write(&path, bytes).expect("the corrupt entry writes");
        let corrupt = store.open(key);
        assert!(!corrupt.hit);
        assert_eq!(store.stats().invalidated, 1);
        store.finish(key, &corrupt, Some(vec![9, 8, 7]));
        let recovered = store.open(key);
        assert_eq!(recovered.data.as_deref(), Some(&[9, 8, 7][..]));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn versions_and_adapters_isolate_cached_pipelines() {
        let root = temp("isolation");
        let first = PipelineStore::new(Some(root.clone()), String::from("adapter-a"), 1);
        let key = first.key("graphics").text("source").finish();
        let opened = first.open(key);
        first.finish(key, &opened, Some(vec![7; 32]));
        let same_version = PipelineStore::new(Some(root.clone()), String::from("adapter-a"), 1);
        assert_eq!(same_version.open(key).data, Some(vec![7; 32]));
        let next_version = PipelineStore::new(Some(root.clone()), String::from("adapter-a"), 2);
        let next_key = next_version.key("graphics").text("source").finish();
        assert_ne!(key, next_key);
        assert!(next_version.open(next_key).data.is_none());
        let other_adapter = PipelineStore::new(Some(root.clone()), String::from("adapter-b"), 1);
        let other_key = other_adapter.key("graphics").text("source").finish();
        assert_ne!(key, other_key);
        assert!(other_adapter.open(other_key).data.is_none());
        assert_eq!(same_version.open(key).data, Some(vec![7; 32]));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn disabled_stores_never_touch_disk_and_keep_empty_stats() {
        let root = temp("disabled");
        let store = PipelineStore::new(None, String::from("adapter"), 1);
        let key = store.key("compute").finish();
        let opened = store.open(key);
        assert!(!opened.enabled);
        store.finish(key, &opened, Some(vec![1]));
        assert_eq!(store.stats(), PipelineCacheStats::default());
        assert!(!root.exists());
    }
}
