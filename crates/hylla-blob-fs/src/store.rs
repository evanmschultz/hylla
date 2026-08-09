//! The filesystem `BlobStore` adapter: content-addressed bytes under
//! `<root>/blobs/<sha256-hex>`.
//!
//! SPEC §6.6.6 / `docs/archive/RUST_REWRITE_EVALUATION.md` "doc" subsystem: original
//! doc bytes (Layer 0) and rendered page images (Layer 1) must never live in
//! the graph itself — a graph node only ever carries a `{hash, content_type,
//! byte_len}` triple pointing at bytes stored here. Content addressing by
//! `sha256` gives dedup for free: storing the same bytes twice always
//! resolves to the same path, so a second `put` of identical content is a
//! no-op write rather than a second copy on disk.
//!
//! [`FsBlobStore`] implements the real [`hylla_storage::BlobStore`] port
//! against the real [`hylla_model::BlobRef`] — no parallel look-alike types
//! live in this crate.

use async_trait::async_trait;
use camino::Utf8PathBuf;
use hylla_model::BlobRef;
use hylla_storage::{BlobStore, StorageError};
use sha2::{Digest, Sha256};
use thiserror::Error;

/// Internal I/O-level errors this adapter can hit while reading or writing
/// blob bytes on disk.
///
/// This is deliberately narrower than [`StorageError`] — it exists so this
/// crate's own I/O failure sites carry structured, path-and-hash-bearing
/// context (rather than an ad hoc `.map_err(StorageError::Backend)` at every
/// call site), and is converted into the port's [`StorageError`] at the
/// [`BlobStore`] impl boundary via [`Into`] so callers of the trait never
/// need to know this type exists.
#[derive(Debug, Error)]
pub enum BlobFsError {
    /// Failed to create `<root>/blobs` before writing.
    #[error("failed to create blob store directory {path}: {source}")]
    CreateDir {
        /// The directory that could not be created.
        path: Utf8PathBuf,
        /// The underlying I/O failure.
        #[source]
        source: std::io::Error,
    },

    /// Failed to write a blob's bytes to disk.
    #[error("failed to write blob {hash} to {path}: {source}")]
    Write {
        /// The content hash being written.
        hash: String,
        /// The path the write targeted.
        path: Utf8PathBuf,
        /// The underlying I/O failure.
        #[source]
        source: std::io::Error,
    },

    /// Failed to read or stat a blob for a reason other than "not found"
    /// (e.g. a permissions error) — kept distinct from a not-found lookup
    /// so callers never conflate "missing" with "broken".
    #[error("failed to read blob {hash} at {path}: {source}")]
    Read {
        /// The content hash being read.
        hash: String,
        /// The path the read targeted.
        path: Utf8PathBuf,
        /// The underlying I/O failure.
        #[source]
        source: std::io::Error,
    },

    /// `get`/`has` was given a `hash` that is not a well-formed sha256 hex
    /// digest (64 lowercase hex chars) — rejected *before* it is ever joined
    /// onto the store root. A `hash` is caller-supplied input (ultimately
    /// agent/MCP-supplied per this store's callers), and `Utf8PathBuf::join`
    /// silently discards the base path when the joined component is
    /// absolute, so an unvalidated `hash` is an arbitrary-file-read vector,
    /// not just a formatting nicety.
    #[error("blob hash is not a well-formed sha256 hex digest: {hash:?}")]
    InvalidHash {
        /// The malformed hash the caller supplied.
        hash: String,
    },
}

/// Converts an internal I/O failure into the port's [`StorageError`].
///
/// Every variant here is an adapter-internal failure mode the
/// [`hylla_storage::BlobStore`] contract has no dedicated variant for (the
/// port only distinguishes "not found", constructed directly as
/// [`StorageError::BlobNotFound`] at the `get` call site instead of going
/// through this impl) — so each is wrapped opaquely in
/// [`StorageError::Backend`], matching this workspace's rule that
/// adapter-internal failures a caller cannot meaningfully branch on are
/// never given bespoke port-level variants.
impl From<BlobFsError> for StorageError {
    fn from(err: BlobFsError) -> Self {
        StorageError::Backend(Box::new(err))
    }
}

/// Filesystem [`BlobStore`]: bytes live at `<root>/blobs/<sha256-hex>`.
#[derive(Debug, Clone)]
pub struct FsBlobStore {
    root: Utf8PathBuf,
}

impl FsBlobStore {
    /// Builds a store rooted at `root` — the `blobs/` subdirectory is
    /// created lazily on first `put`, not here, so constructing a store for
    /// a path that does not exist yet (e.g. a fresh `.hylla/`) never fails.
    pub fn new(root: impl Into<Utf8PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The `<root>/blobs` directory this store writes into.
    fn blobs_dir(&self) -> Utf8PathBuf {
        self.root.join("blobs")
    }

    /// The path a given content hash resolves to under this store's root.
    ///
    /// Callers MUST validate `hash` with [`validate_hash`] first — this
    /// function does no validation itself and blindly joins `hash` onto the
    /// store root, which is exactly the traversal vector `validate_hash`
    /// exists to close.
    fn blob_path(&self, hash: &str) -> Utf8PathBuf {
        self.blobs_dir().join(hash)
    }
}

/// Length of a sha256 digest hex-encoded (32 bytes -> 64 hex chars) — the
/// only shape a `hash` this store produced can ever have.
const SHA256_HEX_LEN: usize = 64;

/// Rejects any `hash` that is not a well-formed sha256 hex digest before it
/// is ever used to build a filesystem path.
///
/// This is the sole boundary preventing path traversal / arbitrary-file-read
/// via a crafted `hash` (e.g. an absolute path, or `../../etc/passwd`):
/// `Utf8PathBuf::join` replaces the whole path when the joined component is
/// absolute, and a `..`-laden relative component escapes `<root>/blobs/`
/// entirely. Every hash this store itself produces (`sha256_hex`) is exactly
/// 64 lowercase hex chars, so anything else can only be an adversarial or
/// malformed input, never a legitimate lookup.
fn validate_hash(hash: &str) -> Result<(), BlobFsError> {
    let well_formed = hash.len() == SHA256_HEX_LEN
        && hash
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
    if well_formed {
        Ok(())
    } else {
        Err(BlobFsError::InvalidHash {
            hash: hash.to_string(),
        })
    }
}

/// Hex-encodes a sha256 digest of `bytes`, lowercase — the content-address
/// key this store's layout (`<root>/blobs/<sha256-hex>`) is keyed on.
///
/// Written by hand (rather than pulling in a `hex` crate) since this is the
/// only place this crate needs hex encoding.
fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

#[async_trait]
impl BlobStore for FsBlobStore {
    async fn put(&self, bytes: &[u8], content_type: &str) -> Result<BlobRef, StorageError> {
        let hash = sha256_hex(bytes);
        let dir = self.blobs_dir();
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|source| BlobFsError::CreateDir {
                path: dir.clone(),
                source,
            })?;

        let path = self.blob_path(&hash);
        // Content addressing means the same hash always means the same
        // bytes — skip the write entirely if the file already exists so a
        // duplicate `put` never re-touches disk (the dedup contract this
        // adapter exists to provide).
        let already_present =
            tokio::fs::try_exists(&path)
                .await
                .map_err(|source| BlobFsError::Read {
                    hash: hash.clone(),
                    path: path.clone(),
                    source,
                })?;
        if !already_present {
            tokio::fs::write(&path, bytes)
                .await
                .map_err(|source| BlobFsError::Write {
                    hash: hash.clone(),
                    path: path.clone(),
                    source,
                })?;
        }

        Ok(BlobRef {
            hash: hash.into(),
            content_type: content_type.into(),
            byte_len: bytes.len() as u64,
        })
    }

    async fn get(&self, hash: &str) -> Result<Vec<u8>, StorageError> {
        validate_hash(hash)?;
        let path = self.blob_path(hash);
        match tokio::fs::read(&path).await {
            Ok(bytes) => Ok(bytes),
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
                Err(StorageError::BlobNotFound {
                    hash: hash.to_string(),
                })
            }
            Err(source) => Err(BlobFsError::Read {
                hash: hash.to_string(),
                path,
                source,
            }
            .into()),
        }
    }

    async fn has(&self, hash: &str) -> Result<bool, StorageError> {
        validate_hash(hash)?;
        let path = self.blob_path(hash);
        tokio::fs::try_exists(&path).await.map_err(|source| {
            BlobFsError::Read {
                hash: hash.to_string(),
                path,
                source,
            }
            .into()
        })
    }
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use pretty_assertions::assert_eq;
    use tempfile::TempDir;

    use super::*;

    fn store() -> (FsBlobStore, TempDir) {
        let dir = TempDir::new().expect("tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        (FsBlobStore::new(root), dir)
    }

    /// Every prior test still goes through `&dyn hylla_storage::BlobStore`
    /// here — this is the trait-conformance test the acceptance spec calls
    /// for: `FsBlobStore` really does implement the real port trait, not a
    /// structurally-similar local look-alike.
    fn as_port(store: &FsBlobStore) -> &dyn BlobStore {
        store
    }

    #[tokio::test]
    async fn put_writes_under_root_blobs_sha256_hex() {
        let (store, dir) = store();
        let bytes = b"hello hylla";
        let blob_ref = as_port(&store).put(bytes, "text/plain").await.unwrap();

        assert_eq!(blob_ref.hash, sha256_hex(bytes));
        assert_eq!(blob_ref.content_type, "text/plain");
        assert_eq!(blob_ref.byte_len, bytes.len() as u64);

        let expected_path = dir.path().join("blobs").join(blob_ref.hash.as_str());
        assert!(expected_path.is_file());
    }

    #[tokio::test]
    async fn get_round_trips_the_exact_bytes() {
        let (store, _dir) = store();
        let bytes = b"round trip me";
        let blob_ref = as_port(&store)
            .put(bytes, "application/octet-stream")
            .await
            .unwrap();

        let fetched = as_port(&store).get(&blob_ref.hash).await.unwrap();
        assert_eq!(fetched, bytes);
    }

    #[tokio::test]
    async fn same_bytes_dedupe_to_one_file() {
        let (store, dir) = store();
        let bytes = b"identical content";

        let first = as_port(&store).put(bytes, "text/plain").await.unwrap();
        let second = as_port(&store).put(bytes, "text/plain").await.unwrap();

        assert_eq!(first.hash, second.hash);
        let blobs_dir = dir.path().join("blobs");
        let entries: Vec<_> = std::fs::read_dir(&blobs_dir).unwrap().collect();
        assert_eq!(entries.len(), 1, "expected exactly one file on disk");
    }

    #[tokio::test]
    async fn different_bytes_produce_different_files() {
        let (store, dir) = store();
        as_port(&store).put(b"one", "text/plain").await.unwrap();
        as_port(&store).put(b"two", "text/plain").await.unwrap();

        let blobs_dir = dir.path().join("blobs");
        let entries: Vec<_> = std::fs::read_dir(&blobs_dir).unwrap().collect();
        assert_eq!(entries.len(), 2);
    }

    #[tokio::test]
    async fn get_missing_hash_is_typed_not_found() {
        let (store, _dir) = store();
        let well_formed_but_absent = sha256_hex(b"never stored");
        let err = as_port(&store)
            .get(&well_formed_but_absent)
            .await
            .unwrap_err();
        assert!(
            matches!(err, StorageError::BlobNotFound { hash } if hash == well_formed_but_absent)
        );
    }

    #[tokio::test]
    async fn get_rejects_malformed_hash_before_touching_disk() {
        let (store, _dir) = store();
        let err = as_port(&store).get("does-not-exist").await.unwrap_err();
        assert!(matches!(err, StorageError::Backend(_)));
    }

    #[tokio::test]
    async fn get_rejects_absolute_path_traversal_attempt() {
        let (store, root_dir) = store();

        // A secret file living OUTSIDE the store root — the traversal
        // vector this test proves is closed.
        let secret_path = root_dir.path().join("secret.txt");
        std::fs::write(&secret_path, b"TOP SECRET, NOT A BLOB").unwrap();
        let secret_path = secret_path.to_str().unwrap();

        let err = as_port(&store).get(secret_path).await.unwrap_err();
        assert!(matches!(err, StorageError::Backend(_)));
    }

    #[tokio::test]
    async fn get_rejects_relative_dot_dot_traversal_attempt() {
        let (store, _dir) = store();
        let err = as_port(&store)
            .get("../../../etc/passwd")
            .await
            .unwrap_err();
        assert!(matches!(err, StorageError::Backend(_)));
    }

    #[tokio::test]
    async fn has_rejects_malformed_hash() {
        let (store, _dir) = store();
        let err = as_port(&store).has("not-a-hash").await.unwrap_err();
        assert!(matches!(err, StorageError::Backend(_)));
    }

    #[tokio::test]
    async fn has_reports_presence_without_fetching_bytes() {
        let (store, _dir) = store();
        let well_formed_but_absent = sha256_hex(b"never stored");
        assert!(!as_port(&store).has(&well_formed_but_absent).await.unwrap());

        let blob_ref = as_port(&store).put(b"present", "text/plain").await.unwrap();
        assert!(as_port(&store).has(&blob_ref.hash).await.unwrap());
    }
}
