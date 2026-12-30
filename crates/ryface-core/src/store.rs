//! Encrypted template store: one file per user under the state directory.
//!
//! Layout (`/var/lib/ryface` by default, mode 0700, owned by the daemon user):
//! - `host.key`: 32 random bytes, 0600, created on first use;
//! - `users/<uid>.ryt`: `RYFT1` magic, 12-byte nonce, ChaCha20-Poly1305 ciphertext of the
//!   JSON template document; the uid is bound as associated data, so a file copied to
//!   another user's name does not decrypt.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 5] = b"RYFT1";
pub const FORMAT: u32 = 1;

/// All face models of one user.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserTemplates {
    pub format: u32,
    pub uid: u32,
    pub sets: Vec<TemplateSet>,
}

/// One enrolment ("face model"), possibly several embeddings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateSet {
    pub id: String,
    pub label: String,
    /// Unix seconds.
    pub created: u64,
    /// Recognizer that produced the embeddings (`ryface_models::SFACE.id`).
    pub model: String,
    /// Stable name of the camera used.
    pub camera: String,
    pub embeddings: Vec<Vec<f32>>,
    /// Screen-looking attention baseline captured during enrolment (absent in older models).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attention: Option<crate::attention::Baseline>,
}

impl UserTemplates {
    pub fn empty(uid: u32) -> Self {
        Self {
            format: FORMAT,
            uid,
            sets: Vec::new(),
        }
    }

    /// Embeddings usable with `model`.
    pub fn embeddings_for<'a>(&'a self, model: &'a str) -> impl Iterator<Item = &'a [f32]> + 'a {
        self.sets
            .iter()
            .filter(move |s| s.model == model)
            .flat_map(|s| s.embeddings.iter().map(|e| e.as_slice()))
    }

    /// Embeddings usable with `model`, paired with their set's optional attention baseline.
    pub fn entries_for<'a>(
        &'a self,
        model: &'a str,
    ) -> Vec<(&'a [f32], Option<crate::attention::Baseline>)> {
        self.sets
            .iter()
            .filter(|s| s.model == model)
            .flat_map(|s| {
                s.embeddings
                    .iter()
                    .map(move |e| (e.as_slice(), s.attention))
            })
            .collect()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{0}: not a ryface template file or corrupted")]
    Corrupt(PathBuf),
    #[error("{0}: cannot be decrypted (wrong host key, or copied from another user)")]
    Decrypt(PathBuf),
}

fn io(path: &Path) -> impl Fn(std::io::Error) -> StoreError + '_ {
    move |source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// The store rooted at a state directory.
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn user_path(&self, uid: u32) -> PathBuf {
        self.root.join("users").join(format!("{uid}.ryt"))
    }

    fn key(&self) -> Result<Key, StoreError> {
        let path = self.root.join("host.key");
        match fs::read(&path) {
            Ok(b) if b.len() == 32 => return Ok(*Key::from_slice(&b)),
            Ok(_) => return Err(StoreError::Corrupt(path)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io(&path)(e)),
        }
        fs::create_dir_all(&self.root).map_err(io(&self.root))?;
        let mut k = [0u8; 32];
        getrandom::fill(&mut k).map_err(|e| io(&path)(std::io::Error::other(e.to_string())))?;
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(io(&path))?;
        f.write_all(&k)
            .and_then(|_| f.sync_all())
            .map_err(io(&path))?;
        Ok(*Key::from_slice(&k))
    }

    /// Loads a user's templates; a missing file means no enrolment.
    pub fn load(&self, uid: u32) -> Result<UserTemplates, StoreError> {
        let path = self.user_path(uid);
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(UserTemplates::empty(uid));
            }
            Err(e) => return Err(io(&path)(e)),
        };
        if bytes.len() < MAGIC.len() + 12 + 16 || &bytes[..5] != MAGIC {
            return Err(StoreError::Corrupt(path));
        }
        let key = self.key()?;
        let cipher = ChaCha20Poly1305::new(&key);
        let nonce = Nonce::from_slice(&bytes[5..17]);
        let aad = uid.to_le_bytes();
        let plain = cipher
            .decrypt(
                nonce,
                Payload {
                    msg: &bytes[17..],
                    aad: &aad,
                },
            )
            .map_err(|_| StoreError::Decrypt(path.clone()))?;
        let t: UserTemplates =
            serde_json::from_slice(&plain).map_err(|_| StoreError::Corrupt(path.clone()))?;
        if t.uid != uid {
            return Err(StoreError::Corrupt(path));
        }
        Ok(t)
    }

    /// Saves atomically (write to a temporary file, fsync, rename). Removes the file when
    /// no template set is left.
    pub fn save(&self, t: &UserTemplates) -> Result<(), StoreError> {
        let path = self.user_path(t.uid);
        let dir = self.root.join("users");
        fs::create_dir_all(&dir).map_err(io(&dir))?;
        let _ = fs::set_permissions(&self.root, fs::Permissions::from_mode(0o700));
        if t.sets.is_empty() {
            return match fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io(&path)(e)),
                _ => Ok(()),
            };
        }
        let key = self.key()?;
        let cipher = ChaCha20Poly1305::new(&key);
        let mut nonce = [0u8; 12];
        getrandom::fill(&mut nonce).map_err(|e| io(&path)(std::io::Error::other(e.to_string())))?;
        let plain = serde_json::to_vec(t).map_err(|e| io(&path)(std::io::Error::other(e)))?;
        let aad = t.uid.to_le_bytes();
        let ct = cipher
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &plain,
                    aad: &aad,
                },
            )
            .map_err(|_| StoreError::Corrupt(path.clone()))?;
        let tmp = path.with_extension("tmp");
        {
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)
                .map_err(io(&tmp))?;
            f.write_all(MAGIC)
                .and_then(|_| f.write_all(&nonce))
                .and_then(|_| f.write_all(&ct))
                .and_then(|_| f.sync_all())
                .map_err(io(&tmp))?;
        }
        fs::rename(&tmp, &path).map_err(io(&path))
    }

    /// Uids that have templates.
    pub fn users(&self) -> Vec<u32> {
        let mut v: Vec<u32> = fs::read_dir(self.root.join("users"))
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| e.file_name().to_str()?.strip_suffix(".ryt")?.parse().ok())
                    .collect()
            })
            .unwrap_or_default();
        v.sort_unstable();
        v
    }
}

/// A short random id for a template set.
pub fn new_id() -> String {
    let mut b = [0u8; 4];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let mut b = [0u8; 8];
        getrandom::fill(&mut b).expect("rand");
        let p = std::env::temp_dir().join(format!(
            "ryface-store-{}",
            b.iter().map(|x| format!("{x:02x}")).collect::<String>()
        ));
        fs::create_dir_all(&p).expect("mkdir");
        p
    }

    fn set() -> TemplateSet {
        TemplateSet {
            id: new_id(),
            label: "default".into(),
            created: 1,
            model: "sface-2021dec".into(),
            camera: "by-path:x".into(),
            embeddings: vec![vec![0.5; 128]],
            attention: None,
        }
    }

    #[test]
    fn roundtrip_and_permissions() {
        let root = tmp();
        let s = Store::new(&root);
        assert!(s.load(1000).expect("load").sets.is_empty());
        let mut t = UserTemplates::empty(1000);
        t.sets.push(set());
        s.save(&t).expect("save");
        assert_eq!(s.load(1000).expect("load"), t);
        assert_eq!(s.users(), vec![1000]);
        let mode = fs::metadata(root.join("host.key"))
            .expect("key")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        let raw = fs::read(root.join("users/1000.ryt")).expect("raw");
        assert!(!raw.windows(5).any(|w| w == b"sface"), "plaintext leaked");
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn copied_file_does_not_decrypt_for_another_user() {
        let root = tmp();
        let s = Store::new(&root);
        let mut t = UserTemplates::empty(1000);
        t.sets.push(set());
        s.save(&t).expect("save");
        fs::copy(root.join("users/1000.ryt"), root.join("users/1001.ryt")).expect("copy");
        assert!(matches!(s.load(1001), Err(StoreError::Decrypt(_))));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn empty_set_removes_file() {
        let root = tmp();
        let s = Store::new(&root);
        let mut t = UserTemplates::empty(5);
        t.sets.push(set());
        s.save(&t).expect("save");
        t.sets.clear();
        s.save(&t).expect("save");
        assert!(s.users().is_empty());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn legacy_json_without_attention_deserialises() {
        let legacy = r#"{"format":1,"uid":1000,"sets":[{"id":"abcd","label":"default","created":1,"model":"sface-2021dec","camera":"by-path:x","embeddings":[[0.5,0.5]]}]}"#;
        let t: UserTemplates = serde_json::from_str(legacy).expect("legacy parses");
        assert_eq!(t.sets.len(), 1);
        assert_eq!(t.sets[0].attention, None);
    }
}
