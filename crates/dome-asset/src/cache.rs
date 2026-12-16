use crate::digest::Digest;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MAGIC: &[u8; 8] = b"DOMECACH";
const FORMAT: u32 = 1;

static TEMP: AtomicU64 = AtomicU64::new(0);

pub struct CookStore {
    root: PathBuf,
}

impl CookStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn project(root: &Path) -> Self {
        Self::new(root.join(".dome").join("cook"))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn load(&self, key: Digest) -> Option<Vec<u8>> {
        let bytes = fs::read(self.path(key)).ok()?;
        decode(&bytes)
    }

    pub(crate) fn store(&self, key: Digest, payload: &[u8]) -> Result<(), String> {
        if self.load(key).is_some() {
            return Ok(());
        }
        fs::create_dir_all(&self.root).map_err(|error| {
            format!(
                "the cooked cache folder {} opens: {error}",
                self.root.display()
            )
        })?;
        let path = self.path(key);
        let temporary = self.root.join(format!(
            ".{}.{}.{}.tmp",
            key.hex(),
            std::process::id(),
            TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        let bytes = encode(payload);
        if let Err(error) = fs::write(&temporary, &bytes) {
            let _ = fs::remove_file(&temporary);
            return Err(format!(
                "the cooked cache writes {}: {error}",
                temporary.display()
            ));
        }
        match fs::rename(&temporary, &path) {
            Ok(()) => Ok(()),
            Err(_error) => {
                if self.load(key).is_some() {
                    let _ = fs::remove_file(&temporary);
                    return Ok(());
                }
                let _ = fs::remove_file(&path);
                if let Err(error) = fs::rename(&temporary, &path) {
                    let _ = fs::remove_file(&temporary);
                    return Err(format!(
                        "the cooked cache installs {}: {error}",
                        path.display()
                    ));
                }
                Ok(())
            }
        }
    }

    fn path(&self, key: Digest) -> PathBuf {
        self.root.join(format!("{}.cook", key.hex()))
    }
}

fn encode(payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(MAGIC.len() + 12 + payload.len() + 32);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&FORMAT.to_le_bytes());
    bytes.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    bytes.extend_from_slice(payload);
    bytes.extend_from_slice(Digest::of(payload).hex().as_bytes());
    bytes
}

fn decode(bytes: &[u8]) -> Option<Vec<u8>> {
    let header = MAGIC.len() + 4 + 8;
    if bytes.len() < header + 32 || !bytes.starts_with(MAGIC) {
        return None;
    }
    let format = u32::from_le_bytes(bytes[8..12].try_into().ok()?);
    if format != FORMAT {
        return None;
    }
    let len = u64::from_le_bytes(bytes[12..20].try_into().ok()?) as usize;
    let payload_end = header.checked_add(len)?;
    if payload_end.checked_add(32)? != bytes.len() {
        return None;
    }
    let payload = &bytes[header..payload_end];
    let checksum = std::str::from_utf8(&bytes[payload_end..]).ok()?;
    if checksum != Digest::of(payload).hex() {
        return None;
    }
    Some(payload.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("dome-cook-cache-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn store_load_roundtrip_checks_payload_integrity() {
        let root = temp("roundtrip");
        let store = CookStore::new(&root);
        let key = Digest::of(b"mesh-key");
        assert!(store.load(key).is_none());
        store.store(key, b"cooked bytes").unwrap();
        assert_eq!(store.load(key).as_deref(), Some(&b"cooked bytes"[..]));
        store.store(key, b"ignored duplicate").unwrap();
        assert_eq!(store.load(key).as_deref(), Some(&b"cooked bytes"[..]));
        let path = store.path(key);
        let mut bytes = fs::read(&path).unwrap();
        let at = bytes.len() - 40;
        bytes[at] ^= 0xFF;
        fs::write(&path, &bytes).unwrap();
        assert!(store.load(key).is_none());
        store.store(key, b"fresh").unwrap();
        assert_eq!(store.load(key).as_deref(), Some(&b"fresh"[..]));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn content_keys_separate_payloads_and_reject_other_formats() {
        let root = temp("keys");
        let store = CookStore::new(&root);
        let first = Digest::of(b"first");
        let second = Digest::of(b"second");
        store.store(first, b"one").unwrap();
        store.store(second, b"two").unwrap();
        assert_eq!(store.load(first).as_deref(), Some(&b"one"[..]));
        assert_eq!(store.load(second).as_deref(), Some(&b"two"[..]));
        let other = CookStore::project(&root);
        assert!(other.root().ends_with(Path::new(".dome").join("cook")));
        let path = store.path(first);
        let mut bytes = fs::read(&path).unwrap();
        bytes[8..12].copy_from_slice(&2u32.to_le_bytes());
        fs::write(&path, bytes).unwrap();
        assert!(store.load(first).is_none());
        let _ = fs::remove_dir_all(&root);
    }
}
