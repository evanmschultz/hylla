//! The filesystem `BlobStore` adapter: content-addressed bytes under
//! `<root>/blobs/<sha256-hex>`.
//!
//! Original doc bytes (Layer 0) and rendered page images (Layer 1) never
//! live in the graph itself — a graph node only ever carries a `{hash, content_type,
//! byte_len}` triple pointing at bytes stored here. Content addressing by
//! `sha256` gives dedup for free: storing the same bytes twice always
//! resolves to the same path, so a second `put` of identical content is a
//! no-op write rather than a second copy on disk.
//!
//! [`FsBlobStore`] implements the real [`hylla_storage::BlobStore`] port
//! against the real [`hylla_model::BlobRef`] — no parallel look-alike types
//! live in this crate.

use std::io::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

use async_trait::async_trait;
use camino::{Utf8Path, Utf8PathBuf};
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

    /// Failed to move a complete temp file onto its blob path.
    #[error("failed to publish blob {hash} from {from} to {to}: {source}")]
    Publish {
        /// The content hash being published.
        hash: String,
        /// The temp file holding the complete bytes.
        from: Utf8PathBuf,
        /// The blob path the rename targeted.
        to: Utf8PathBuf,
        /// The underlying I/O failure.
        #[source]
        source: std::io::Error,
    },

    /// Failed to flush `<root>/blobs` after a blob was renamed into it, so
    /// the new name may not survive a power loss.
    #[error("failed to sync blob directory {path}: {source}")]
    SyncDir {
        /// The directory that could not be synced.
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

/// Writes all of `bytes` into `file`; the step a fault test replaces.
type WriteBytes = fn(&mut std::fs::File, &[u8]) -> std::io::Result<()>;

fn write_all_bytes(file: &mut std::fs::File, bytes: &[u8]) -> std::io::Result<()> {
    file.write_all(bytes)
}

/// Gives each temp file of this process its own name.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A temp name in `blobs/` that no blob lookup can reach: the leading dot
/// and the suffix make it fail [`validate_hash`].
fn temp_name(hash: &str) -> String {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!(".{hash}.{}.{n}.tmp", std::process::id())
}

/// Puts `bytes` at `path` only once they are whole on disk.
///
/// The bytes go to a temp file in `dir`, are synced, and only then are
/// renamed onto `path`. A rename within one directory is atomic, so a reader
/// sees either no blob or the complete one, never a partial write. A failed
/// step removes the temp file.
fn publish(
    dir: &Utf8Path,
    path: &Utf8Path,
    hash: &str,
    bytes: &[u8],
    write: WriteBytes,
) -> Result<(), BlobFsError> {
    let temp = dir.join(temp_name(hash));
    if let Err(source) = write_synced(&temp, bytes, write) {
        discard(&temp);
        return Err(BlobFsError::Write {
            hash: hash.to_string(),
            path: temp,
            source,
        });
    }
    if let Err(source) = std::fs::rename(&temp, path) {
        discard(&temp);
        return Err(BlobFsError::Publish {
            hash: hash.to_string(),
            from: temp,
            to: path.to_path_buf(),
            source,
        });
    }
    std::fs::File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(|source| BlobFsError::SyncDir {
            path: dir.to_path_buf(),
            source,
        })
}

/// Writes `bytes` to a new file at `temp` and syncs it to disk.
fn write_synced(temp: &Utf8Path, bytes: &[u8], write: WriteBytes) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temp)?;
    write(&mut file, bytes)?;
    file.sync_all()
}

/// Removes a temp file after a failed step. The step's own error is the one
/// reported, so a failure here is dropped; the temp name is never read as a
/// blob.
fn discard(temp: &Utf8Path) {
    let _ = std::fs::remove_file(temp);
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
        // bytes, and `publish` only ever renames whole files onto a blob
        // path — so a file already there is complete, and a duplicate `put`
        // skips the write (the dedup contract this adapter exists to provide).
        let already_present =
            tokio::fs::try_exists(&path)
                .await
                .map_err(|source| BlobFsError::Read {
                    hash: hash.clone(),
                    path: path.clone(),
                    source,
                })?;
        if !already_present {
            let owned = bytes.to_vec();
            let task_hash = hash.clone();
            let task_path = path.clone();
            tokio::task::spawn_blocking(move || {
                publish(&dir, &task_path, &task_hash, &owned, write_all_bytes)
            })
            .await
            .map_err(|join| BlobFsError::Write {
                hash: hash.clone(),
                path: path.clone(),
                source: std::io::Error::other(join),
            })??;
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

    fn blob_files(dir: &TempDir) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir.path().join("blobs"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn write_half_then_fail(file: &mut std::fs::File, bytes: &[u8]) -> std::io::Result<()> {
        file.write_all(&bytes[..bytes.len() / 2])?;
        Err(std::io::Error::other("write interrupted"))
    }

    #[tokio::test]
    async fn an_interrupted_write_publishes_nothing() {
        let (store, dir) = store();
        let bytes = b"bytes that must arrive whole or not at all";
        let hash = sha256_hex(bytes);
        let blobs = store.blobs_dir();
        std::fs::create_dir_all(&blobs).unwrap();

        let err = publish(
            &blobs,
            &store.blob_path(&hash),
            &hash,
            bytes,
            write_half_then_fail,
        )
        .unwrap_err();
        assert!(matches!(err, BlobFsError::Write { .. }));

        assert!(!as_port(&store).has(&hash).await.unwrap());
        let err = as_port(&store).get(&hash).await.unwrap_err();
        assert!(matches!(err, StorageError::BlobNotFound { .. }));
        assert_eq!(blob_files(&dir), Vec::<String>::new(), "no file is left");

        let blob_ref = as_port(&store).put(bytes, "text/plain").await.unwrap();
        assert_eq!(as_port(&store).get(&blob_ref.hash).await.unwrap(), bytes);
        assert_eq!(blob_files(&dir), vec![hash]);
    }

    #[tokio::test]
    async fn a_failed_rename_leaves_no_temp_file() {
        let (store, dir) = store();
        let bytes = b"renamed onto a blocked path";
        let hash = sha256_hex(bytes);
        let blobs = store.blobs_dir();
        // A non-empty directory at the blob path makes the rename fail.
        let blocked = store.blob_path(&hash);
        std::fs::create_dir_all(blocked.join("inside")).unwrap();

        let err = publish(&blobs, &blocked, &hash, bytes, write_all_bytes).unwrap_err();
        assert!(matches!(err, BlobFsError::Publish { .. }));
        assert_eq!(blob_files(&dir), vec![hash]);
        assert!(blocked.is_dir());
    }

    #[tokio::test]
    async fn a_stale_temp_file_is_never_read_as_a_blob() {
        let (store, dir) = store();
        let bytes = b"left behind by a crash";
        let hash = sha256_hex(bytes);
        let blobs = store.blobs_dir();
        std::fs::create_dir_all(&blobs).unwrap();
        let stale = format!(".{hash}.1.0.tmp");
        std::fs::write(blobs.join(&stale), &bytes[..4]).unwrap();

        assert!(!as_port(&store).has(&hash).await.unwrap());
        let err = as_port(&store).get(&hash).await.unwrap_err();
        assert!(matches!(err, StorageError::BlobNotFound { .. }));

        as_port(&store).put(bytes, "text/plain").await.unwrap();
        assert_eq!(as_port(&store).get(&hash).await.unwrap(), bytes);
        let mut expected = vec![stale, hash];
        expected.sort();
        assert_eq!(blob_files(&dir), expected);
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
