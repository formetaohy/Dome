use crate::pipeline::{PipelinePrewarm, PipelineSlot};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

pub const PIPELINE_CACHE_VERSION: u32 = 1;
pub const PIPELINE_CACHE_LIMIT: u64 = 64 << 20;

const MAGIC: &[u8; 8] = b"DOMEPIP1";
const OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;
const CHECKSUM_BYTES: usize = 16;
const HEADER_BYTES: usize = MAGIC.len() + 4 + 16 + 8;
const FILE_HEADER_BYTES: usize = MAGIC.len() + 4;

static TEMP: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PipelineCacheStats {
    pub hits: u64,
    pub misses: u64,
    pub invalidated: u64,
    pub writes: u64,
    pub failures: u64,
    pub registered: u64,
    pub created: u64,
    pub prewarmed: u64,
    pub reclaimed: u64,
    pub evicted: u64,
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
    limit: u64,
    stats: Mutex<PipelineCacheStats>,
    slots: Mutex<HashMap<u128, Weak<PipelineSlot>>>,
    prewarm: Arc<PipelinePrewarm>,
    disk: Mutex<()>,
}

impl PipelineStore {
    pub(crate) fn new(root: Option<PathBuf>, namespace: String, version: u32, limit: u64) -> Self {
        let store = Self {
            root,
            namespace,
            version,
            limit,
            stats: Mutex::new(PipelineCacheStats::default()),
            slots: Mutex::new(HashMap::new()),
            prewarm: Arc::new(PipelinePrewarm::new()),
            disk: Mutex::new(()),
        };
        store.reclaim();
        if let Ok(evicted) = store.evict_to_limit()
            && evicted > 0
        {
            store.record(|stats| stats.evicted = stats.evicted.saturating_add(evicted));
        }
        store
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

    pub(crate) fn slot(&self, key: u128, make: impl FnOnce() -> PipelineSlot) -> Arc<PipelineSlot> {
        let mut slots = self
            .slots
            .lock()
            .expect("a pipeline slot register is never poisoned");
        slots.retain(|_, held| held.strong_count() > 0);
        if let Some(slot) = slots.get(&key).and_then(Weak::upgrade) {
            return slot;
        }
        let slot = Arc::new(make());
        slots.insert(key, Arc::downgrade(&slot));
        drop(slots);
        self.record(|stats| stats.registered = stats.registered.saturating_add(1));
        self.prewarm.enqueue(Arc::downgrade(&slot));
        slot
    }

    pub(crate) fn record_demand(&self) {
        self.record(|stats| stats.created = stats.created.saturating_add(1));
    }

    pub(crate) fn record_prewarmed(&self) {
        self.record(|stats| stats.prewarmed = stats.prewarmed.saturating_add(1));
    }

    pub(crate) fn start_prewarm(&self) {
        self.prewarm.start();
    }

    pub(crate) fn wait_prewarm(&self) {
        self.prewarm.wait_idle();
    }

    #[cfg(feature = "testing")]
    pub(crate) fn pause_prewarm(&self) {
        self.prewarm.pause();
    }

    #[cfg(feature = "testing")]
    pub(crate) fn resume_prewarm(&self) {
        self.prewarm.resume();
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
                    touch(&path);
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
        if self.limit == 0 {
            return;
        }
        let encoded = encode(key, self.version, &data);
        if encoded.len() as u64 > self.limit {
            return;
        }
        let _disk = self
            .disk
            .lock()
            .expect("a pipeline cache disk lock is never poisoned");
        match self.write(key, &encoded) {
            Ok(true) => {
                self.record(|stats| stats.writes = stats.writes.saturating_add(1));
                match self.evict_to_limit() {
                    Ok(evicted) => {
                        self.record(|stats| stats.evicted = stats.evicted.saturating_add(evicted))
                    }
                    Err(_) => {
                        self.record(|stats| stats.failures = stats.failures.saturating_add(1))
                    }
                }
            }
            Ok(false) => {}
            Err(_) => self.record(|stats| stats.failures = stats.failures.saturating_add(1)),
        }
    }

    fn write(&self, key: u128, encoded: &[u8]) -> std::io::Result<bool> {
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
        if let Err(error) = fs::write(&temporary, encoded) {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
        match fs::rename(&temporary, &path) {
            Ok(()) => Ok(true),
            Err(error) => {
                if let Ok(existing) = fs::read(&path)
                    && existing == encoded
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

    fn reclaim(&self) {
        let Some(root) = &self.root else {
            return;
        };
        let Ok(entries) = fs::read_dir(root) else {
            return;
        };
        let mut reclaimed = 0u64;
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.extension() != Some(OsStr::new("pipeline")) {
                continue;
            }
            let mut header = [0u8; FILE_HEADER_BYTES];
            let stale =
                match fs::File::open(&path).and_then(|mut file| file.read_exact(&mut header)) {
                    Ok(()) => {
                        &header[..MAGIC.len()] != MAGIC
                            || u32::from_le_bytes(
                                header[MAGIC.len()..]
                                    .try_into()
                                    .expect("a file header holds a version word"),
                            ) != self.version
                    }
                    Err(_) => true,
                };
            if stale && fs::remove_file(&path).is_ok() {
                reclaimed += 1;
            }
        }
        if reclaimed > 0 {
            self.record(|stats| stats.reclaimed = stats.reclaimed.saturating_add(reclaimed));
        }
    }

    fn evict_to_limit(&self) -> std::io::Result<u64> {
        let Some(root) = &self.root else {
            return Ok(0);
        };
        let entries = fs::read_dir(root)?;
        let mut files = Vec::new();
        let mut total = 0u64;
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.extension() != Some(OsStr::new("pipeline")) {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if !metadata.is_file() {
                continue;
            }
            let bytes = metadata.len();
            total = total.saturating_add(bytes);
            let modified = metadata
                .modified()
                .unwrap_or(SystemTime::UNIX_EPOCH)
                .duration_since(UNIX_EPOCH)
                .map_or(0, |held| held.as_nanos());
            files.push((modified, path, bytes));
        }
        if total <= self.limit {
            return Ok(0);
        }
        files.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
        let mut evicted = 0u64;
        for (_, path, bytes) in files {
            if total <= self.limit {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(bytes);
                evicted += 1;
            }
        }
        Ok(evicted)
    }

    fn record(&self, change: impl FnOnce(&mut PipelineCacheStats)) {
        let mut stats = self
            .stats
            .lock()
            .expect("a pipeline cache register is never poisoned");
        change(&mut stats);
    }
}

impl Drop for PipelineStore {
    fn drop(&mut self) {
        self.prewarm.shutdown();
    }
}

fn touch(path: &Path) {
    let _ = fs::OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(SystemTime::now()));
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
    use std::time::Duration;

    fn temp(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("dome-pipeline-cache-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        root
    }

    fn open_store(root: &Path, namespace: &str, version: u32, limit: u64) -> PipelineStore {
        PipelineStore::new(
            Some(root.to_path_buf()),
            String::from(namespace),
            version,
            limit,
        )
    }

    #[test]
    fn keys_separate_content_and_namespace() {
        let first = open_store(&temp("keys-a"), "adapter", 1, PIPELINE_CACHE_LIMIT);
        let second = open_store(&temp("keys-b"), "adapter", 2, PIPELINE_CACHE_LIMIT);
        let third = open_store(&temp("keys-c"), "other", 1, PIPELINE_CACHE_LIMIT);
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
        let store = open_store(&root, "adapter", 1, PIPELINE_CACHE_LIMIT);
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
    fn versions_reclaim_and_adapters_stay_isolated() {
        let root = temp("isolation");
        let first = open_store(&root, "adapter-a", 1, PIPELINE_CACHE_LIMIT);
        let key = first.key("graphics").text("source").finish();
        let opened = first.open(key);
        first.finish(key, &opened, Some(vec![7; 32]));
        let same_version = open_store(&root, "adapter-a", 1, PIPELINE_CACHE_LIMIT);
        assert_eq!(same_version.open(key).data, Some(vec![7; 32]));
        let other_adapter = open_store(&root, "adapter-b", 1, PIPELINE_CACHE_LIMIT);
        let other_key = other_adapter.key("graphics").text("source").finish();
        assert_ne!(key, other_key);
        assert!(other_adapter.open(other_key).data.is_none());
        assert_eq!(same_version.open(key).data, Some(vec![7; 32]));
        let next_version = open_store(&root, "adapter-a", 2, PIPELINE_CACHE_LIMIT);
        assert!(next_version.stats().reclaimed >= 1);
        assert!(same_version.open(key).data.is_none());
        let next_key = next_version.key("graphics").text("source").finish();
        assert_ne!(key, next_key);
        assert!(next_version.open(next_key).data.is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn store_limits_disk_bytes_and_evicts_oldest_entries() {
        let root = temp("budget");
        let payload = vec![3u8; 96];
        let per_entry = (HEADER_BYTES + payload.len() + CHECKSUM_BYTES) as u64;
        let store = open_store(&root, "adapter", 1, per_entry * 2);
        let keys = (0..3)
            .map(|index| {
                let mut builder = store.key("compute");
                builder.number(index);
                builder.finish()
            })
            .collect::<Vec<_>>();
        for key in &keys {
            let opened = store.open(*key);
            store.finish(*key, &opened, Some(payload.clone()));
            std::thread::sleep(Duration::from_millis(5));
        }
        let files = fs::read_dir(&root)
            .expect("the pipeline cache directory opens")
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension() == Some(OsStr::new("pipeline")))
            .count();
        assert_eq!(files, 2, "the byte budget keeps only the newest entries");
        assert!(!root.join(file_name(keys[0])).exists());
        assert!(root.join(file_name(keys[2])).exists());
        let stats = store.stats();
        assert!(stats.evicted >= 1, "{stats:?}");
        let oversized_key = {
            let mut builder = store.key("compute");
            builder.text("oversized");
            builder.finish()
        };
        let opened = store.open(oversized_key);
        store.finish(oversized_key, &opened, Some(vec![5u8; 4096]));
        assert!(!root.join(file_name(oversized_key)).exists());
        let tightened = open_store(&root, "adapter", 1, per_entry);
        assert!(tightened.stats().evicted >= 1);
        let files = fs::read_dir(&root)
            .expect("the pipeline cache directory opens")
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension() == Some(OsStr::new("pipeline")))
            .count();
        assert_eq!(
            files, 1,
            "reopening trims entries beyond the tightened budget"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn disabled_stores_never_touch_disk_and_keep_empty_stats() {
        let root = temp("disabled");
        let store = PipelineStore::new(None, String::from("adapter"), 1, PIPELINE_CACHE_LIMIT);
        let key = store.key("compute").finish();
        let opened = store.open(key);
        assert!(!opened.enabled);
        store.finish(key, &opened, Some(vec![1]));
        assert_eq!(store.stats(), PipelineCacheStats::default());
        assert!(!root.exists());
    }
}
