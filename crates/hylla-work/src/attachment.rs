//! A file a card or its thread points at: a REFERENCE to bytes on this
//! machine, never a copy of them.
//!
//! The work graph stores where the file is, how big it was and its content
//! hash. Reading it back goes through that record and nothing else, and the
//! bytes handed out are the bytes just hashed, so a file changed or removed
//! since it was attached is refused rather than served as something it is not.

use std::io::Read;
use std::num::NonZeroU64;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::format_description::well_known::Rfc3339;

use crate::WorkError;
use crate::link::{self, Changed, LinkError, LinkPin, PinnedRead, UnknownReason};

/// A failed read at a commit, as the write of a link reports it.
fn git_refusal(path: &str, e: hylla_ingest::PinnedGitError) -> WorkError {
    match e {
        hylla_ingest::PinnedGitError::LfsPointer { .. } => LinkError::LfsPointer {
            path: path.to_owned(),
        }
        .into(),
        hylla_ingest::PinnedGitError::TooLarge {
            size, max_bytes, ..
        } => WorkError::AttachmentTooLarge {
            path: path.to_owned(),
            size,
            max_bytes,
        },
        source => LinkError::Revision {
            path: path.to_owned(),
            source,
        }
        .into(),
    }
}

/// Lowercase hex of a 40-digit object id.
fn is_object_id(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

const SSH_REFUSAL: &str =
    "it is inside ~/.ssh, which holds private keys; Hylla never attaches anything there";

const HOME_HIDDEN_REFUSAL: &str = "it is a hidden file or folder in your home folder, such as ~/.aws or ~/.config, where keys and tokens are kept; Hylla never attaches anything there";

const LIBRARY_REFUSAL: &str = "it is inside ~/Library, where apps keep their data and passwords; Hylla never attaches anything there";

const HYLLA_DATA_REFUSAL: &str = "it is inside Hylla's own data folder, which holds its databases and pairing keys; Hylla never attaches anything there";

/// Why an entry directly in a home folder is never attached. The places
/// secrets live there cannot be listed, since every tool picks its own, so
/// the rule covers the whole class: every hidden entry, and `Library`.
fn home_entry_refusal(name: &std::ffi::OsStr) -> Option<&'static str> {
    let name = name.to_string_lossy();
    if name.starts_with('.') {
        Some(HOME_HIDDEN_REFUSAL)
    } else if name.eq_ignore_ascii_case("Library") {
        Some(LIBRARY_REFUSAL)
    } else {
        None
    }
}

/// What every attach and every read checks before it reads a byte: the
/// declared size limit, and the places whose files are never handed out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachPolicy {
    max_bytes: NonZeroU64,
    /// `~/.ssh` of the account Hylla runs as, and of `$HOME` when that names
    /// another folder. Empty when the account's home is unknown, which refuses
    /// every attach because a key there could not be ruled out.
    ssh_dirs: Vec<PathBuf>,
    /// Each further refused folder, with the reason given for it.
    refused_dirs: Vec<(PathBuf, String)>,
}

impl AttachPolicy {
    /// The policy for a declared `max_bytes`. The user's `~/.ssh` is always
    /// refused, found from the account itself: a process whose `$HOME` points
    /// elsewhere still protects the real keys.
    #[must_use]
    pub fn new(max_bytes: NonZeroU64) -> Self {
        Self::with_ssh_dirs(max_bytes, account_ssh_dir(), hylla_config::user_ssh_dir())
    }

    fn with_ssh_dirs(
        max_bytes: NonZeroU64,
        account: Option<PathBuf>,
        from_env: Option<PathBuf>,
    ) -> Self {
        let ssh_dirs = match account {
            None => Vec::new(),
            Some(account) => std::iter::once(account.clone())
                .chain(from_env.filter(|env| *env != account))
                .collect(),
        };
        Self {
            max_bytes,
            ssh_dirs,
            refused_dirs: Vec::new(),
        }
    }

    /// Also refuses everything under `dir`. It can only refuse more.
    #[must_use]
    pub fn refusing_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        let reason = dir_refusal(&dir);
        self.refused_dirs.push((dir, reason));
        self
    }

    /// Also refuses everything under `dir`, Hylla's own data folder: its
    /// databases, pairing keys and logs are never handed out, wherever a
    /// setting puts that folder.
    #[must_use]
    pub fn refusing_hylla_data(mut self, dir: impl Into<PathBuf>) -> Self {
        self.refused_dirs
            .push((dir.into(), HYLLA_DATA_REFUSAL.to_owned()));
        self
    }

    /// The largest file, in bytes, that may be attached or read.
    #[must_use]
    pub fn max_bytes(&self) -> u64 {
        self.max_bytes.get()
    }

    /// Why `path` may never be attached, judged by its spelling. Checked on
    /// the path as given AND on where it really leads, so neither a symlink
    /// nor a `..` reaches a refused file by name.
    pub(crate) fn refusal(&self, path: &Path) -> Option<String> {
        if path.file_name().is_some_and(is_env_name) {
            return Some("it is a .env file, which holds secrets; Hylla never attaches one".into());
        }
        if self.ssh_dirs.is_empty() {
            return Some(
                "the home folder is unknown, so Hylla cannot tell whether the file is in ~/.ssh"
                    .into(),
            );
        }
        if self.ssh_dirs.iter().any(|ssh| within(path, ssh)) {
            return Some(SSH_REFUSAL.into());
        }
        if let Some(reason) = self
            .homes()
            .find_map(|home| entry_below(path, home).and_then(home_entry_refusal))
        {
            return Some(reason.into());
        }
        self.refused_dirs
            .iter()
            .find(|(dir, _)| within(path, dir))
            .map(|(_, reason)| reason.clone())
    }

    /// Why no file may be written into `folder` to be attached, judged as a
    /// probe of a file there would judge it, before anything is written. The
    /// folder need not exist yet.
    #[must_use]
    pub fn folder_refusal(&self, folder: &Path) -> Option<String> {
        if !folder.is_absolute() {
            return Some("the folder must be an absolute path".to_owned());
        }
        if let Some(reason) = self.refusal(folder) {
            return Some(reason);
        }
        if let Some(reason) = ancestor_refusal(folder, &self.refused_ids()) {
            return Some(reason);
        }
        // Where the nearest folder that exists really leads, so a symlink
        // on the way into a refused place is caught by its real name.
        let existing = folder.ancestors().find(|a| a.exists())?;
        let real = std::fs::canonicalize(existing).ok()?;
        let rest = folder.strip_prefix(existing).ok()?;
        self.refusal(&real.join(rest))
    }

    /// The home folders whose hidden entries and `Library` are refused: the
    /// account's, and `$HOME`'s when that names another.
    fn homes(&self) -> impl Iterator<Item = &Path> {
        self.ssh_dirs.iter().filter_map(|ssh| ssh.parent())
    }

    /// Each refused folder, and each home folder, that exists now, by the
    /// identity of the folder itself. A spelling can be dodged: macOS reaches
    /// every file on the data volume by a second, firmlinked path. The
    /// folder's identity cannot.
    fn refused_ids(&self) -> RefusedIds {
        let id = |dir: &Path| FileId::of(&std::fs::metadata(dir).ok()?);
        let ssh = self.ssh_dirs.iter().map(|d| (d, SSH_REFUSAL.to_owned()));
        let others = self
            .refused_dirs
            .iter()
            .map(|(dir, reason)| (dir, reason.clone()));
        RefusedIds {
            dirs: ssh
                .chain(others)
                .filter_map(|(dir, reason)| Some((id(dir)?, reason)))
                .collect(),
            homes: self.homes().filter_map(id).collect(),
        }
    }
}

/// The refused folders and the home folders, by identity.
#[derive(Debug, Default)]
struct RefusedIds {
    dirs: Vec<(FileId, String)>,
    homes: Vec<FileId>,
}

impl RefusedIds {
    /// Why the folder `meta` describes may never be passed through.
    fn folder(&self, meta: &std::fs::Metadata) -> Option<String> {
        let id = FileId::of(meta)?;
        self.dirs
            .iter()
            .find(|(refused, _)| *refused == id)
            .map(|(_, reason)| reason.clone())
    }

    /// Why the entry `name` inside the folder `parent` describes may never be
    /// attached: `parent` is a home folder, and `name` is hidden or `Library`.
    fn entry(&self, parent: &std::fs::Metadata, name: &std::ffi::OsStr) -> Option<String> {
        let id = FileId::of(parent)?;
        if !self.homes.contains(&id) {
            return None;
        }
        home_entry_refusal(name).map(str::to_owned)
    }
}

/// Whether a file name is an env file, which holds secrets: `.env`, a name
/// ending in `.env` (`prod.env`) or starting with `.env.` (`.env.local`), in
/// any case. `.env.example` is the one exception: it lists names, not values.
fn is_env_name(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy().to_lowercase();
    name != ".env.example" && (name.ends_with(".env") || name.starts_with(".env."))
}

fn dir_refusal(dir: &Path) -> String {
    format!("files under {} are never attached", dir.display())
}

/// A file's identity on this machine: the same folder by every path that
/// reaches it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileId {
    dev: u64,
    ino: u64,
}

impl FileId {
    #[cfg(unix)]
    #[allow(clippy::unnecessary_wraps)]
    fn of(meta: &std::fs::Metadata) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;
        Some(Self {
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }

    #[cfg(not(unix))]
    fn of(_meta: &std::fs::Metadata) -> Option<Self> {
        None
    }
}

/// Whether any folder `path` passes through, as written, is a refused one,
/// or any entry on the way is a hidden one or `Library` in a home folder.
/// Answers for a file that does not exist too, so a path into `~/.ssh` is
/// refused as such rather than as missing.
fn ancestor_refusal(path: &Path, ids: &RefusedIds) -> Option<String> {
    path.ancestors().find_map(|a| {
        if let Some(reason) = std::fs::metadata(a).ok().and_then(|m| ids.folder(&m)) {
            return Some(reason);
        }
        let (parent, name) = (a.parent()?, a.file_name()?);
        std::fs::metadata(parent)
            .ok()
            .and_then(|m| ids.entry(&m, name))
    })
}

/// `~/.ssh` of the account this process runs as, from the account database
/// rather than `$HOME`, which any launcher can point elsewhere.
#[cfg(unix)]
fn account_ssh_dir() -> Option<PathBuf> {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt;

    // SAFETY: getuid cannot fail and touches no memory of ours.
    let uid = unsafe { libc::getuid() };
    let mut buf = vec![0u8; 4096];
    loop {
        // SAFETY: an all-zero passwd is a valid value of a C struct of
        // pointers and integers; getpwuid_r fills it.
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: every pointer is to live memory of the length passed.
        let rc = unsafe {
            libc::getpwuid_r(
                uid,
                &raw mut pwd,
                buf.as_mut_ptr().cast(),
                buf.len(),
                &raw mut found,
            )
        };
        // A record longer than the buffer asks for a bigger one; the account
        // database bounds it, so the doubling ends.
        if rc == libc::ERANGE {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if rc != 0 || found.is_null() || pwd.pw_dir.is_null() {
            return None;
        }
        // SAFETY: pw_dir points into `buf`, NUL-terminated by getpwuid_r.
        let dir = unsafe { CStr::from_ptr(pwd.pw_dir) };
        let home = PathBuf::from(OsStr::from_bytes(dir.to_bytes()));
        return home.is_absolute().then(|| home.join(".ssh"));
    }
}

#[cfg(not(unix))]
fn account_ssh_dir() -> Option<PathBuf> {
    hylla_config::user_ssh_dir()
}

/// Whether `path` is `dir` or below it, by `dir` as written and by where it
/// really leads. Components compare without case, because the Mac's default
/// file system does too: `~/.SSH` is the same folder.
fn within(path: &Path, dir: &Path) -> bool {
    let under = |dir: &Path| {
        let mut theirs = path.components().filter(|c| *c != Component::CurDir);
        dir.components()
            .filter(|c| *c != Component::CurDir)
            .all(|mine| {
                theirs.next().is_some_and(|c| {
                    c.as_os_str()
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&mine.as_os_str().to_string_lossy())
                })
            })
    };
    under(dir) || std::fs::canonicalize(dir).is_ok_and(|real| under(&real))
}

/// The name of the entry directly inside `dir` that `path` passes through,
/// by `dir` as written and by where it really leads; `None` when `path` is
/// not below `dir`. Compared without case, as [`within`] does.
fn entry_below<'a>(path: &'a Path, dir: &Path) -> Option<&'a std::ffi::OsStr> {
    fn below<'a>(path: &'a Path, dir: &Path) -> Option<&'a std::ffi::OsStr> {
        let mut theirs = path.components().filter(|c| *c != Component::CurDir);
        let inside = dir
            .components()
            .filter(|c| *c != Component::CurDir)
            .all(|mine| {
                theirs.next().is_some_and(|c| {
                    c.as_os_str()
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&mine.as_os_str().to_string_lossy())
                })
            });
        match theirs.next() {
            Some(Component::Normal(name)) if inside => Some(name),
            _ => None,
        }
    }
    below(path, dir).or_else(|| {
        std::fs::canonicalize(dir)
            .ok()
            .and_then(|real| below(path, &real))
    })
}

/// A size a reader takes in at a glance, such as `25.0 MB`.
#[must_use]
pub fn plain_size(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = KIB * 1024;
    const GIB: u64 = MIB * 1024;
    // Display only: the precision lost converting to f64 is far below the one
    // decimal shown.
    #[allow(clippy::cast_precision_loss)]
    let scaled = |unit: u64| bytes as f64 / unit as f64;
    if bytes < KIB {
        format!("{bytes} B")
    } else if bytes < MIB {
        format!("{:.1} KB", scaled(KIB))
    } else if bytes < GIB {
        format!("{:.1} MB", scaled(MIB))
    } else {
        format!("{:.1} GB", scaled(GIB))
    }
}

/// The record an attachment node carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentFile {
    path: String,
    size: u64,
    sha256: String,
    media_type: String,
    /// When the file was attached, RFC 3339 in UTC. `work.db` keeps no clock
    /// time of its own, so the record carries it. Absent on a record written
    /// before it was kept, which a reader says rather than guesses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    added_at: Option<String>,
    /// What a link pinned the file to; absent on a file attached, not
    /// linked, which is read as it is now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pinned: Option<LinkPin>,
}

impl AttachmentFile {
    /// Reads the file at `path` once to size and hash it. `media_type`, when
    /// given, is what the caller declares; otherwise it is read off the bytes.
    ///
    /// Blocking: it reads the whole file, once its size is known to be within
    /// `policy`.
    ///
    /// # Errors
    /// [`WorkError::AttachmentPath`] for a relative path, a path `policy`
    /// refuses, or anything but a readable regular file;
    /// [`WorkError::AttachmentTooLarge`] for a file over the limit;
    /// [`WorkError::AttachmentMediaType`] for a declared type that is not
    /// `type/subtype`.
    pub fn probe(
        path: &Path,
        media_type: Option<&str>,
        policy: &AttachPolicy,
    ) -> Result<Self, WorkError> {
        let refuse = |reason: String| WorkError::AttachmentPath {
            path: path.display().to_string(),
            reason,
        };
        // A relative path names a different file in every process that reads
        // it back.
        if !path.is_absolute() {
            return Err(refuse("the path must be absolute".to_owned()));
        }
        if let Some(reason) = policy.refusal(path) {
            return Err(refuse(reason));
        }
        let ids = policy.refused_ids();
        if let Some(reason) = ancestor_refusal(path, &ids) {
            return Err(refuse(reason));
        }
        let real = std::fs::canonicalize(path).map_err(|e| refuse(io_reason(&e)))?;
        if let Some(reason) = policy.refusal(&real) {
            return Err(refuse(reason));
        }
        let (file, size) = open_regular(&real, &ids).map_err(|e| refuse(e.reason()))?;
        if size > policy.max_bytes() {
            return Err(WorkError::AttachmentTooLarge {
                path: real.display().to_string(),
                size,
                max_bytes: policy.max_bytes(),
            });
        }
        // Bounded by the limit, not the size just read: a file that grows
        // between the two is refused rather than read whole.
        let bytes = read_at_most(file, policy.max_bytes()).map_err(refuse)?;
        if bytes.len() as u64 > policy.max_bytes() {
            return Err(refuse(
                "it grew past the size limit while it was being read".to_owned(),
            ));
        }
        let media_type = match media_type {
            Some(declared) => checked_media_type(declared)?,
            None => sniff(&real, &bytes).to_owned(),
        };
        let path = real
            .to_str()
            .ok_or_else(|| refuse("the path is not valid UTF-8".to_owned()))?
            .to_owned();
        Ok(Self {
            path,
            size: bytes.len() as u64,
            sha256: sha256_hex(&bytes),
            media_type,
            added_at: None,
            pinned: None,
        })
    }

    /// The record for `repo_path` as commit `commit` of the repository at
    /// `repo_root` holds it, pinned there, and those bytes. The bytes come
    /// from the commit's tree: whatever the work tree holds is never read.
    /// `branch` is the branch the link is made on.
    ///
    /// Blocking: it reads the blob, once its size is known to be within
    /// `policy`.
    ///
    /// # Errors
    /// [`WorkError::AttachmentPath`] for a relative or non-UTF-8 root or a
    /// place `policy` refuses; [`WorkError::AttachmentTooLarge`];
    /// [`LinkError::LfsPointer`] for a file stored with Git LFS;
    /// [`LinkError::Revision`] for anything else that stops the read.
    pub fn probe_git(
        repo_root: &Path,
        commit: &str,
        repo_path: &str,
        branch: &str,
        policy: &AttachPolicy,
    ) -> Result<(Self, Vec<u8>), WorkError> {
        let full = repo_root.join(repo_path);
        let refuse = |reason: String| WorkError::AttachmentPath {
            path: full.display().to_string(),
            reason,
        };
        if !repo_root.is_absolute() {
            return Err(refuse("the repository path must be absolute".to_owned()));
        }
        let root = camino::Utf8Path::from_path(repo_root)
            .ok_or_else(|| refuse("the path is not valid UTF-8".to_owned()))?;
        let path = full
            .to_str()
            .ok_or_else(|| refuse("the path is not valid UTF-8".to_owned()))?
            .to_owned();
        if branch.trim().is_empty() {
            return Err(refuse("the branch name is empty".to_owned()));
        }
        if let Some(reason) = policy.refusal(&full) {
            return Err(refuse(reason));
        }
        if let Some(reason) = ancestor_refusal(&full, &policy.refused_ids()) {
            return Err(refuse(reason));
        }
        let blob = hylla_ingest::blob_at(root, commit, repo_path, policy.max_bytes())
            .map_err(|e| git_refusal(&path, e))?;
        let pinned = LinkPin::Git {
            repo_root: root.as_str().to_owned(),
            repo_path: repo_path.to_owned(),
            commit: commit.to_owned(),
            blob: blob.oid,
            branch: branch.to_owned(),
        };
        let file = Self {
            size: blob.bytes.len() as u64,
            sha256: sha256_hex(&blob.bytes),
            media_type: sniff(&full, &blob.bytes).to_owned(),
            path,
            added_at: None,
            pinned: Some(pinned),
        };
        Ok((file, blob.bytes))
    }

    /// The same record, pinned by its bytes as recorded: a file no commit
    /// holds. `copied_from` names where a copy came from.
    #[must_use]
    pub fn pin_content(self, copied_from: Option<String>) -> Self {
        Self {
            pinned: Some(LinkPin::Content {
                size: self.size,
                sha256: self.sha256.clone(),
                copied_from,
            }),
            ..self
        }
    }

    /// What a link pinned the file to, if it was linked.
    #[must_use]
    pub fn pinned(&self) -> Option<&LinkPin> {
        self.pinned.as_ref()
    }

    /// Whether `other` pins the same bytes of the same file: one file at one
    /// commit, or one file by one content hash. A link to either reuses one
    /// attachment rather than adding a second.
    #[must_use]
    pub fn same_pin(&self, other: &Self) -> bool {
        match (&self.pinned, &other.pinned) {
            (
                Some(LinkPin::Git {
                    repo_root,
                    repo_path,
                    commit,
                    ..
                }),
                Some(LinkPin::Git {
                    repo_root: root,
                    repo_path: path,
                    commit: at,
                    ..
                }),
            ) => repo_root == root && repo_path == path && commit == at,
            (Some(LinkPin::Content { .. }), Some(LinkPin::Content { .. })) => {
                self.path == other.path && self.size == other.size && self.sha256 == other.sha256
            }
            _ => false,
        }
    }

    /// The bytes an open shows: a file pinned to a commit is read from that
    /// commit, never from disk, so a change on disk never refuses it; any
    /// other file as [`read_verified`](Self::read_verified) reads it. The
    /// caller has checked trust.
    ///
    /// Blocking.
    ///
    /// # Errors
    /// As [`read_verified`](Self::read_verified); for a commit pin,
    /// [`LinkError::RevisionUnavailable`] when the commit cannot be read and
    /// [`LinkError::PinMismatch`] for a pin that disagrees with it.
    pub fn read_as_linked(&self, policy: &AttachPolicy) -> Result<Vec<u8>, WorkError> {
        if !matches!(self.pinned, Some(LinkPin::Git { .. })) {
            return self.read_verified(policy);
        }
        match self.read_pin(policy)? {
            PinnedRead::Pinned { bytes, .. } => Ok(bytes),
            PinnedRead::RevisionUnavailable {
                commit,
                reason,
                detail,
            } => Err(LinkError::RevisionUnavailable {
                path: self.path.clone(),
                commit,
                reason,
                detail,
            }
            .into()),
            // A commit pin reads only the two outcomes above.
            other => Err(LinkError::PinMismatch {
                path: self.path.clone(),
                reason: format!("a commit pin read as {other:?}"),
            }
            .into()),
        }
    }

    /// The file read by its pin. Read in this order, and each step only once
    /// the one before it passed:
    ///
    /// 1. `trust`, the owner's stored decision about this record's path and
    ///    hash: anything but trusted answers [`PinnedRead::TrustRequired`]
    ///    with nothing read, not the repository and not the file;
    /// 2. `policy`: the recorded size, and the places never read;
    /// 3. the pin: a `Git` pin reads the commit's blob and compares the head
    ///    of its own branch, never the work tree, the index or status; a
    ///    `Content` pin reads the file and refuses it if it changed.
    ///
    /// Never falls back to the file on disk for a `Git` pin.
    ///
    /// Blocking.
    ///
    /// # Errors
    /// [`WorkError::AttachmentTooLarge`], [`WorkError::AttachmentRefused`],
    /// [`LinkError::NotPinned`] for an attachment no link pinned, and
    /// [`LinkError::PinMismatch`] for a pin that disagrees with itself or the
    /// repository.
    pub fn read_pinned(
        &self,
        policy: &AttachPolicy,
        trust: hylla_settings::FileTrust,
    ) -> Result<PinnedRead, WorkError> {
        if trust != hylla_settings::FileTrust::Trusted {
            return Ok(PinnedRead::TrustRequired { trust });
        }
        self.read_pin(policy)
    }

    /// [`read_pinned`](Self::read_pinned)'s second and third steps, for a
    /// caller that has already checked trust.
    fn read_pin(&self, policy: &AttachPolicy) -> Result<PinnedRead, WorkError> {
        let Some(pin) = &self.pinned else {
            return Err(LinkError::NotPinned {
                path: self.path.clone(),
            }
            .into());
        };
        if self.size > policy.max_bytes() {
            return Err(WorkError::AttachmentTooLarge {
                path: self.path.clone(),
                size: self.size,
                max_bytes: policy.max_bytes(),
            });
        }
        let path = Path::new(&self.path);
        let refused = |reason: String| WorkError::AttachmentRefused {
            path: self.path.clone(),
            reason,
        };
        if let Some(reason) = policy.refusal(path) {
            return Err(refused(reason));
        }
        if let Some(reason) = ancestor_refusal(path, &policy.refused_ids()) {
            return Err(refused(reason));
        }
        match pin {
            LinkPin::Git {
                repo_root,
                repo_path,
                commit,
                blob,
                branch,
            } => self.read_git(policy, repo_root, repo_path, commit, blob, branch),
            LinkPin::Content { .. } => Ok(match self.read_verified(policy) {
                Ok(bytes) => PinnedRead::Pinned {
                    bytes,
                    changed: Changed::NotTracked,
                },
                Err(WorkError::AttachmentChanged { path }) => PinnedRead::ContentChanged { path },
                Err(WorkError::AttachmentGone { path, reason }) => {
                    PinnedRead::ContentGone { path, reason }
                }
                Err(other) => return Err(other),
            }),
        }
    }

    /// [`read_pinned`](Self::read_pinned)'s third step for a `Git` pin.
    fn read_git(
        &self,
        policy: &AttachPolicy,
        repo_root: &str,
        repo_path: &str,
        commit: &str,
        blob: &str,
        branch: &str,
    ) -> Result<PinnedRead, WorkError> {
        let mismatch = |reason: String| LinkError::PinMismatch {
            path: self.path.clone(),
            reason,
        };
        let root = camino::Utf8Path::new(repo_root);
        let read = match hylla_ingest::blob_at(root, commit, repo_path, policy.max_bytes()) {
            Ok(read) => read,
            Err(hylla_ingest::PinnedGitError::TooLarge {
                size, max_bytes, ..
            }) => {
                return Err(WorkError::AttachmentTooLarge {
                    path: self.path.clone(),
                    size,
                    max_bytes,
                });
            }
            Err(e) => {
                return match link::revision_reason(&e) {
                    Some(reason) => Ok(PinnedRead::RevisionUnavailable {
                        commit: commit.to_owned(),
                        reason,
                        detail: e.to_string(),
                    }),
                    None => Err(mismatch(e.to_string()).into()),
                };
            }
        };
        if read.oid != blob {
            return Err(mismatch(format!(
                "the commit holds blob {} there, not the pinned {blob}",
                read.oid
            ))
            .into());
        }
        if read.bytes.len() as u64 != self.size || sha256_hex(&read.bytes) != self.sha256 {
            return Err(
                mismatch("the blob's size or hash is not the recorded one".to_owned()).into(),
            );
        }
        let changed = match hylla_ingest::blob_oid_at_branch_head(root, branch, repo_path) {
            Ok(Some(today)) if today == blob => Changed::Unchanged,
            Ok(Some(_)) => Changed::Edited,
            Ok(None) => Changed::Gone,
            Err(hylla_ingest::PinnedGitError::BranchGone { .. }) => Changed::Unknown {
                reason: UnknownReason::BranchGone,
            },
            Err(_) => Changed::Unknown {
                reason: UnknownReason::RepoUnreadable,
            },
        };
        Ok(PinnedRead::Pinned {
            bytes: read.bytes,
            changed,
        })
    }

    /// The same record, stamped as attached now.
    ///
    /// # Errors
    /// [`WorkError::AttachmentPath`] when the clock reads as no date RFC 3339
    /// can write.
    pub(crate) fn added_now(self) -> Result<Self, WorkError> {
        let at = crate::now_rfc3339().map_err(|e| WorkError::AttachmentPath {
            path: self.path.clone(),
            reason: format!("the clock cannot be written as a date: {e}"),
        })?;
        Ok(Self {
            added_at: Some(at),
            ..self
        })
    }

    /// When the file was attached, RFC 3339 in UTC; `None` on a record
    /// written before the time was kept.
    #[must_use]
    pub fn added_at(&self) -> Option<&str> {
        self.added_at.as_deref()
    }

    /// The folder the file is in on the machine that attached it.
    #[must_use]
    pub fn folder(&self) -> &str {
        Path::new(&self.path)
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or(&self.path)
    }

    /// Absolute path of the file on the machine that attached it.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Size in bytes when attached.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Lowercase hex SHA-256 of the bytes when attached.
    #[must_use]
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// Media type, e.g. `image/png`.
    #[must_use]
    pub fn media_type(&self) -> &str {
        &self.media_type
    }

    /// The last path segment, for a label.
    #[must_use]
    pub fn file_name(&self) -> &str {
        Path::new(&self.path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&self.path)
    }

    /// The file's bytes, exactly as attached.
    ///
    /// Blocking: it reads at most one byte more than the size recorded, which
    /// is within `policy`'s limit.
    ///
    /// # Errors
    /// [`WorkError::AttachmentTooLarge`] when the recorded size is over the
    /// limit declared now, [`WorkError::AttachmentRefused`] when `policy`
    /// refuses where the file now is, [`WorkError::AttachmentGone`] when the
    /// file cannot be read any more, [`WorkError::AttachmentChanged`] when its
    /// size or bytes differ from the ones attached.
    pub fn read_verified(&self, policy: &AttachPolicy) -> Result<Vec<u8>, WorkError> {
        // A limit lowered after attaching binds the read too.
        if self.size > policy.max_bytes() {
            return Err(WorkError::AttachmentTooLarge {
                path: self.path.clone(),
                size: self.size,
                max_bytes: policy.max_bytes(),
            });
        }
        let refused = |reason: String| WorkError::AttachmentRefused {
            path: self.path.clone(),
            reason,
        };
        let path = Path::new(&self.path);
        if let Some(reason) = policy.refusal(path) {
            return Err(refused(reason));
        }
        let ids = policy.refused_ids();
        if let Some(reason) = ancestor_refusal(path, &ids) {
            return Err(refused(reason));
        }
        let (file, _) = open_regular(path, &ids).map_err(|e| match e {
            OpenError::Refused(reason) => refused(reason),
            OpenError::Replaced(_) => WorkError::AttachmentChanged {
                path: self.path.clone(),
            },
            OpenError::Io(reason) => WorkError::AttachmentGone {
                path: self.path.clone(),
                reason,
            },
        })?;
        // Bounded by the recorded size: a file that grew is read only far
        // enough to tell, and the length check below refuses it.
        let bytes = read_at_most(file, self.size).map_err(|reason| WorkError::AttachmentGone {
            path: self.path.clone(),
            reason,
        })?;
        // The bytes returned are the bytes hashed here, so nothing can change
        // between the check and the read.
        if bytes.len() as u64 != self.size || sha256_hex(&bytes) != self.sha256 {
            return Err(WorkError::AttachmentChanged {
                path: self.path.clone(),
            });
        }
        Ok(bytes)
    }

    /// Why this file may never be attached while `dir` is Hylla's own data
    /// folder: it lies under `dir` by spelling, or a folder on its way IS
    /// `dir` by identity, which a second path to the same folder cannot dodge.
    pub(crate) fn hylla_data_refusal(&self, dir: &Path) -> Option<String> {
        let path = Path::new(&self.path);
        if within(path, dir) {
            return Some(HYLLA_DATA_REFUSAL.to_owned());
        }
        let ids = RefusedIds {
            dirs: std::fs::metadata(dir)
                .ok()
                .and_then(|m| FileId::of(&m))
                .map(|id| (id, HYLLA_DATA_REFUSAL.to_owned()))
                .into_iter()
                .collect(),
            homes: Vec::new(),
        };
        ancestor_refusal(path, &ids)
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if !Path::new(&self.path).is_absolute() {
            return Err(format!("attachment path {:?} is not absolute", self.path));
        }
        if self.sha256.len() != 64 || !self.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!(
                "attachment hash {:?} is not SHA-256 hex",
                self.sha256
            ));
        }
        if let Some(at) = &self.added_at
            && time::OffsetDateTime::parse(at, &Rfc3339).is_err()
        {
            return Err(format!("attachment time {at:?} is not RFC 3339"));
        }
        match &self.pinned {
            None | Some(LinkPin::Content { .. }) => {}
            Some(LinkPin::Git {
                repo_root,
                repo_path,
                commit,
                blob,
                branch,
            }) => {
                if !Path::new(repo_root).is_absolute()
                    || Path::new(repo_root).join(repo_path) != Path::new(&self.path)
                {
                    return Err(format!(
                        "pinned file {repo_root:?} + {repo_path:?} is not the attachment path {:?}",
                        self.path
                    ));
                }
                if !is_object_id(commit) || !is_object_id(blob) {
                    return Err(format!(
                        "pinned commit {commit:?} or blob {blob:?} is not a 40-digit object id"
                    ));
                }
                if branch.trim().is_empty() {
                    return Err("pinned branch is empty".to_owned());
                }
            }
        }
        if let Some(LinkPin::Content { size, sha256, .. }) = &self.pinned
            && (*size != self.size || *sha256 != self.sha256)
        {
            return Err("content pin does not match the recorded size and hash".to_owned());
        }
        checked_media_type(&self.media_type)
            .map(drop)
            .map_err(|e| e.to_string())
    }
}

fn io_reason(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "no file exists there".to_owned(),
        std::io::ErrorKind::PermissionDenied => "permission denied".to_owned(),
        _ => e.to_string(),
    }
}

/// Why a file could not be opened.
#[derive(Debug)]
enum OpenError {
    /// A folder on the way is a refused one.
    Refused(String),
    /// A link now stands where the checked path had a real folder or file.
    Replaced(String),
    /// Anything else, in plain words.
    Io(String),
}

impl OpenError {
    fn reason(self) -> String {
        match self {
            Self::Refused(r) | Self::Replaced(r) | Self::Io(r) => r,
        }
    }
}

/// How each folder on the way is opened: to search it, never to list it. The
/// operating system reads a file inside a folder the user may pass through
/// but not list, so the walk must too; opening such a folder for reading is
/// refused. Where no search-only open exists, the folder must be readable.
#[cfg(any(target_vendor = "apple", target_os = "freebsd"))]
const FOLDER_OPEN: libc::c_int = libc::O_SEARCH | libc::O_DIRECTORY;
#[cfg(any(target_os = "linux", target_os = "android"))]
const FOLDER_OPEN: libc::c_int = libc::O_PATH | libc::O_DIRECTORY;
#[cfg(all(
    unix,
    not(any(
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "linux",
        target_os = "android"
    ))
))]
const FOLDER_OPEN: libc::c_int = libc::O_DIRECTORY;

/// The open regular file at `real`, a path with no links in it, and its size.
/// A directory, pipe, socket or device is refused by name rather than read as
/// something else.
///
/// It opens one folder at a time from `/`, never following a link, and checks
/// each folder it holds open against `refused`. So what is read is the file
/// the checks saw: a folder swapped for a link into `~/.ssh` after the checks
/// is refused, not followed. The type is read off the OPEN handle for the
/// same reason. The file is opened non-blocking because opening a named pipe
/// for reading otherwise waits, forever, for a writer; on a regular file the
/// flag changes nothing.
#[cfg(unix)]
fn open_regular(real: &Path, refused: &RefusedIds) -> Result<(std::fs::File, u64), OpenError> {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;

    let at = |dir: Option<&OwnedFd>, name: &std::ffi::OsStr, flags: libc::c_int| {
        let name = std::ffi::CString::new(name.as_bytes())
            .map_err(|_| OpenError::Io("the path holds a NUL byte".to_owned()))?;
        let flags = flags | libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        let fd = match dir {
            // SAFETY: `name` is NUL-terminated and outlives the call.
            None => unsafe { libc::open(name.as_ptr(), flags) },
            // SAFETY: `d` is an open descriptor we own; `name` as above.
            Some(d) => unsafe {
                libc::openat(std::os::fd::AsRawFd::as_raw_fd(d), name.as_ptr(), flags)
            },
        };
        if fd < 0 {
            let err = std::io::Error::last_os_error();
            // `real` held only real folders when it was resolved, so a link or
            // a file where one stood means the path changed since. Which of
            // the two errors a link raises differs by platform.
            return Err(match err.raw_os_error() {
                Some(libc::ELOOP | libc::ENOTDIR) => OpenError::Replaced(
                    "the path changed after it was checked: a link or a file now stands where a folder or the file was"
                        .to_owned(),
                ),
                _ => OpenError::Io(io_reason(&err)),
            });
        }
        // SAFETY: `fd` was just opened and nothing else holds it.
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    };
    let meta = |fd: &OwnedFd| {
        fd.try_clone()
            .map(std::fs::File::from)
            .and_then(|f| f.metadata())
            .map_err(|e| OpenError::Io(io_reason(&e)))
    };

    let mut names = Vec::new();
    for part in real.components() {
        match part {
            Component::RootDir => {}
            Component::Normal(name) => names.push(name),
            _ => {
                return Err(OpenError::Io(
                    "the path is not a plain absolute one".to_owned(),
                ));
            }
        }
    }
    let Some((file_name, folders)) = names.split_last() else {
        return Err(OpenError::Io("it is not a regular file".to_owned()));
    };
    let check = |dir: &OwnedFd, next: &std::ffi::OsStr| {
        let held = meta(dir)?;
        match refused.folder(&held).or_else(|| refused.entry(&held, next)) {
            Some(reason) => Err(OpenError::Refused(reason)),
            None => Ok(()),
        }
    };
    let mut dir = at(None, std::ffi::OsStr::new("/"), FOLDER_OPEN)?;
    for name in folders {
        check(&dir, name)?;
        dir = at(Some(&dir), name, FOLDER_OPEN)?;
    }
    check(&dir, file_name)?;
    // O_NOCTTY: a terminal device named here must never become this process's
    // controlling terminal on the way to being refused.
    let file = std::fs::File::from(at(
        Some(&dir),
        file_name,
        libc::O_NONBLOCK | libc::O_NOCTTY,
    )?);
    let meta = file.metadata().map_err(|e| OpenError::Io(io_reason(&e)))?;
    if !meta.is_file() {
        return Err(OpenError::Io("it is not a regular file".to_owned()));
    }
    Ok((file, meta.len()))
}

#[cfg(not(unix))]
fn open_regular(real: &Path, _refused: &RefusedIds) -> Result<(std::fs::File, u64), OpenError> {
    let file = std::fs::File::open(real).map_err(|e| OpenError::Io(io_reason(&e)))?;
    let meta = file.metadata().map_err(|e| OpenError::Io(io_reason(&e)))?;
    if !meta.is_file() {
        return Err(OpenError::Io("it is not a regular file".to_owned()));
    }
    Ok((file, meta.len()))
}

/// At most `limit + 1` bytes of `file`: one past the limit is how a caller
/// learns the file is longer than it may be, without reading the rest.
fn read_at_most(file: std::fs::File, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| io_reason(&e))?;
    Ok(bytes)
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn checked_media_type(declared: &str) -> Result<String, WorkError> {
    let refuse = || WorkError::AttachmentMediaType {
        media_type: declared.to_owned(),
    };
    let (kind, sub) = declared.split_once('/').ok_or_else(refuse)?;
    let token = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&b))
    };
    if token(kind) && token(sub) {
        Ok(declared.to_ascii_lowercase())
    } else {
        Err(refuse())
    }
}

/// The media type the bytes themselves declare. The signatures are the
/// formats' own magic numbers; the extension only tells Markdown from other
/// text, which no byte can.
fn sniff(path: &Path, bytes: &[u8]) -> &'static str {
    const SIGNATURES: [(&[u8], &str); 5] = [
        (b"\x89PNG\r\n\x1a\n", "image/png"),
        (b"\xFF\xD8\xFF", "image/jpeg"),
        (b"GIF87a", "image/gif"),
        (b"GIF89a", "image/gif"),
        (b"%PDF-", "application/pdf"),
    ];
    if let Some((_, t)) = SIGNATURES.iter().find(|(sig, _)| bytes.starts_with(sig)) {
        return t;
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "image/webp";
    }
    if let Some(t) = sniff_heif(bytes) {
        return t;
    }
    if std::str::from_utf8(bytes).is_ok() {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        return if ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown") {
            "text/markdown"
        } else {
            "text/plain"
        };
    }
    "application/octet-stream"
}

/// HEIC and HEIF photos, from the ISO-BMFF `ftyp` box that opens them (ISO/IEC
/// 23008-12). The MAJOR brand decides: AVIF lists `mif1` among its compatible
/// brands too, so reading any `mif1` as HEIF would mislabel it. Only under a
/// plain HEIF major brand do the compatible brands say whether the images
/// inside are HEVC, which is what makes the file HEIC.
fn sniff_heif(bytes: &[u8]) -> Option<&'static str> {
    const HEVC: [&[u8]; 4] = [b"heic", b"heix", b"hevc", b"hevx"];
    if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
        return None;
    }
    let major = &bytes[8..12];
    if HEVC.contains(&major) {
        return Some("image/heic");
    }
    if major != b"mif1" && major != b"msf1" {
        return None;
    }
    // Compatible brands start after the minor version and end with the box;
    // bytes past its declared size belong to the next box.
    let declared = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let end = usize::try_from(declared).map_or(bytes.len(), |d| d.min(bytes.len()));
    let compatible = bytes.get(16..end).unwrap_or_default();
    let (brands, _) = compatible.as_chunks::<4>();
    if brands.iter().any(|b| HEVC.contains(&b.as_slice())) {
        Some("image/heic")
    } else {
        Some("image/heif")
    }
}

/// Paths the caller named, probed off the async runtime.
///
/// # Errors
/// As [`AttachmentFile::probe`], for the first path that fails.
pub async fn probe_all(
    paths: Vec<PathBuf>,
    policy: AttachPolicy,
) -> Result<Vec<AttachmentFile>, WorkError> {
    tokio::task::spawn_blocking(move || {
        paths
            .iter()
            .map(|p| AttachmentFile::probe(p, None, &policy))
            .collect()
    })
    .await
    .map_err(|e| WorkError::AttachmentPath {
        path: String::new(),
        reason: format!("probe task failed: {e}"),
    })?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit(max_bytes: u64) -> AttachPolicy {
        AttachPolicy::new(NonZeroU64::new(max_bytes).expect("non-zero"))
    }

    fn policy() -> AttachPolicy {
        limit(1024 * 1024)
    }

    /// Runs `f` on its own thread and fails the test if it has not answered
    /// within five seconds: a read of a huge file, rather than a refusal of
    /// it, is what takes that long.
    fn answers_quickly<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(f()));
        rx.recv_timeout(std::time::Duration::from_secs(5))
            .expect("answered within five seconds")
    }

    #[test]
    fn a_file_over_the_limit_is_refused_by_its_size_before_it_is_read() {
        let dir = tempfile::tempdir().expect("dir");
        let small = dir.path().join("small.txt");
        std::fs::write(&small, "12345").expect("write");
        let err = AttachmentFile::probe(&small, None, &limit(4)).unwrap_err();
        assert!(
            matches!(
                err,
                WorkError::AttachmentTooLarge {
                    size: 5,
                    max_bytes: 4,
                    ..
                }
            ),
            "{err:?}"
        );
        assert!(err.to_string().contains("\"Largest attachment\""), "{err}");
        assert!(AttachmentFile::probe(&small, None, &limit(5)).is_ok());

        // Sparse: 64 GiB on paper, nothing on disk. Refused by its size, it
        // answers at once; read whole, it would not.
        let huge = dir.path().join("huge.bin");
        std::fs::File::create(&huge)
            .expect("create")
            .set_len(64 << 30)
            .expect("sparse length");
        let err = answers_quickly(move || AttachmentFile::probe(&huge, None, &policy()))
            .expect_err("a 64 GiB file is refused");
        assert!(
            matches!(err, WorkError::AttachmentTooLarge { .. }),
            "{err:?}"
        );
        assert!(
            err.to_string()
                .contains("is 64.0 GB, larger than the 1.0 MB"),
            "{err}"
        );
    }

    #[test]
    fn a_read_checks_the_size_before_the_bytes_and_obeys_a_lowered_limit() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "one").expect("write");
        let file = AttachmentFile::probe(&path, None, &policy()).expect("probe");

        let lowered = file.read_verified(&limit(2)).unwrap_err();
        assert!(
            matches!(lowered, WorkError::AttachmentTooLarge { size: 3, .. }),
            "{lowered:?}"
        );

        // Grown to 64 GiB after attaching: refused by its size, never read.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("open")
            .set_len(64 << 30)
            .expect("grow");
        let grown = answers_quickly(move || file.read_verified(&policy())).unwrap_err();
        assert!(
            matches!(grown, WorkError::AttachmentChanged { .. }),
            "{grown:?}"
        );
    }

    #[test]
    fn a_dot_env_file_is_never_attached_by_any_name_that_leads_to_it() {
        let dir = tempfile::tempdir().expect("dir");
        for name in [".env", ".ENV"] {
            let env = dir.path().join(name);
            std::fs::write(&env, "KEY=secret").expect("write");
            let err = AttachmentFile::probe(&env, None, &policy()).unwrap_err();
            assert!(err.to_string().contains(".env file"), "{name}: {err}");
            std::fs::remove_file(&env).expect("remove");
        }
        let example = dir.path().join(".env.example");
        std::fs::write(&example, "KEY=").expect("write");
        assert!(
            AttachmentFile::probe(&example, None, &policy()).is_ok(),
            ".env.example is not a secret"
        );

        #[cfg(unix)]
        {
            let env = dir.path().join(".env");
            std::fs::write(&env, "KEY=secret").expect("write");
            let innocent = dir.path().join("notes.txt");
            std::os::unix::fs::symlink(&env, &innocent).expect("symlink");
            let err = AttachmentFile::probe(&innocent, None, &policy()).unwrap_err();
            assert!(err.to_string().contains(".env file"), "{err}");
        }
    }

    /// The real `~/.ssh` is refused by its path alone: nothing there is
    /// opened, so the test reads none of the developer's keys.
    #[test]
    fn nothing_under_the_users_ssh_folder_is_attached() {
        let ssh = hylla_config::user_ssh_dir().expect("this host has a home folder");
        for inside in [
            ssh.join("hylla-never-a-real-key"),
            ssh.join("sub").join("id_ed25519"),
        ] {
            let err = AttachmentFile::probe(&inside, None, &policy()).unwrap_err();
            assert!(err.to_string().contains("~/.ssh"), "{err}");
        }
        let shouted = ssh
            .parent()
            .expect("home")
            .join(".SSH")
            .join("hylla-never-a-real-key");
        let err = AttachmentFile::probe(&shouted, None, &policy()).unwrap_err();
        assert!(err.to_string().contains("~/.ssh"), "{err}");
    }

    /// A refused folder is refused through a symlink, a `..` and the folder's
    /// own real location, and a sibling folder with a longer name is not.
    #[cfg(unix)]
    #[test]
    fn a_refused_folder_is_refused_by_every_path_that_reaches_it() {
        let dir = tempfile::tempdir().expect("dir");
        let keys = dir.path().join("keys");
        std::fs::create_dir(&keys).expect("keys");
        let key = keys.join("id");
        std::fs::write(&key, "private").expect("key");
        let sibling = dir.path().join("keys-public");
        std::fs::create_dir(&sibling).expect("sibling");
        let public = sibling.join("id.pub");
        std::fs::write(&public, "public").expect("pub");
        let policy = policy().refusing_dir(&keys);

        let link = dir.path().join("looks-harmless");
        std::os::unix::fs::symlink(&key, &link).expect("symlink");
        let dotted = sibling.join("..").join("keys").join("id");
        for path in [&key, &link, &dotted] {
            let err = AttachmentFile::probe(path, None, &policy).unwrap_err();
            assert!(
                matches!(err, WorkError::AttachmentPath { .. }),
                "{}: {err:?}",
                path.display()
            );
        }
        assert!(AttachmentFile::probe(&public, None, &policy).is_ok());
    }

    mod real_program {
        use super::*;

        /// `$HOME` can point anywhere; the account's own `~/.ssh` is refused
        /// whatever it says. Run in a child process whose `$HOME` is a scratch
        /// folder, since a test may not change this process's environment. The
        /// name probed exists nowhere, so nothing in the real `~/.ssh` is opened.
        #[cfg(unix)]
        #[test]
        fn the_accounts_ssh_folder_is_refused_whatever_home_says() {
            const CHILD: &str = "HYLLA_TEST_ATTACH_HOME_CHILD";
            const NAME: &str = "attachment::tests::real_program::the_accounts_ssh_folder_is_refused_whatever_home_says";
            let account = account_ssh_dir().expect("this account has a home folder");
            if std::env::var_os(CHILD).is_some() {
                let err =
                    AttachmentFile::probe(&account.join("hylla-never-a-real-key"), None, &policy())
                        .unwrap_err();
                assert!(err.to_string().contains("~/.ssh"), "{err}");
                println!("child-checked-the-account-ssh-folder");
                return;
            }
            let home = tempfile::tempdir().expect("scratch home");
            let out = std::process::Command::new(std::env::current_exe().expect("test binary"))
                .args(["--exact", NAME, "--nocapture", "--test-threads=1"])
                .env(CHILD, "1")
                .env("HOME", home.path())
                .output()
                .expect("child runs");
            let said = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(out.status.success(), "{said}");
            assert!(
                said.contains("child-checked-the-account-ssh-folder"),
                "the child must run the check, not filter it out: {said}"
            );
        }
    }

    #[test]
    fn an_unknown_account_home_refuses_everything_and_home_adds_its_own_ssh() {
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "x").expect("write");
        let max = NonZeroU64::new(1024).expect("non-zero");
        let err = AttachmentFile::probe(
            &file,
            None,
            &AttachPolicy::with_ssh_dirs(max, None, Some(dir.path().join(".ssh"))),
        )
        .unwrap_err();
        assert!(err.to_string().contains("home folder is unknown"), "{err}");

        let env_ssh = dir.path().join("env-home").join(".ssh");
        std::fs::create_dir_all(&env_ssh).expect("env ssh");
        std::fs::write(env_ssh.join("id"), "k").expect("key");
        let both = AttachPolicy::with_ssh_dirs(
            max,
            Some(dir.path().join("acct/.ssh")),
            Some(env_ssh.clone()),
        );
        let err = AttachmentFile::probe(&env_ssh.join("id"), None, &both).unwrap_err();
        assert!(err.to_string().contains("~/.ssh"), "{err}");
        assert!(AttachmentFile::probe(&file, None, &both).is_ok());
    }

    /// A policy whose home folder is `home`, so a test can plant token files
    /// without touching the real ones.
    fn with_home(home: &Path) -> AttachPolicy {
        AttachPolicy::with_ssh_dirs(
            NonZeroU64::new(1024 * 1024).expect("non-zero"),
            Some(home.join(".ssh")),
            None,
        )
    }

    /// Where tools keep tokens cannot be listed, so every hidden entry in the
    /// home folder, and `~/Library`, is refused, by name and through a link.
    /// Hidden folders deeper down, such as a project's own, are not.
    #[test]
    fn every_hidden_entry_and_library_in_the_home_folder_is_refused() {
        let dir = tempfile::tempdir().expect("dir");
        let home = std::fs::canonicalize(dir.path())
            .expect("canonical")
            .join("home");
        // Judged by spelling first: with no home on disk to check by identity,
        // the refusal still names the rule, never a missing file.
        let err = AttachmentFile::probe(
            &home.join(".aws").join("credentials"),
            None,
            &with_home(&home),
        )
        .unwrap_err();
        assert!(err.to_string().contains("hidden file or folder"), "{err}");
        let policy = with_home(&home);
        let refused = [
            home.join(".aws").join("credentials"),
            home.join(".config").join("gh").join("hosts.yml"),
            home.join(".netrc"),
            home.join(".gnupg").join("private-keys-v1.d").join("k.key"),
            home.join(".Docker").join("config.json"),
            home.join("Library").join("Keychains").join("login.txt"),
            home.join("library").join("Cookies").join("c.txt"),
        ];
        for path in &refused {
            std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
            std::fs::write(path, "token=secret").expect("token");
            let err = AttachmentFile::probe(path, None, &policy).unwrap_err();
            assert!(
                matches!(err, WorkError::AttachmentPath { .. }),
                "{}: {err:?}",
                path.display()
            );
            let said = err.to_string();
            assert!(
                said.contains("hidden file or folder in your home folder")
                    || said.contains("inside ~/Library"),
                "{}: {said}",
                path.display()
            );
        }
        // A name that exists nowhere is refused as such, not as missing.
        let err =
            AttachmentFile::probe(&home.join(".nowhere").join("x"), None, &policy).unwrap_err();
        assert!(err.to_string().contains("hidden file or folder"), "{err}");

        #[cfg(unix)]
        {
            let desk = home.join("Desktop");
            std::fs::create_dir_all(&desk).expect("desktop");
            let link = desk.join("notes.txt");
            std::os::unix::fs::symlink(&refused[0], &link).expect("file link");
            let err = AttachmentFile::probe(&link, None, &policy).unwrap_err();
            assert!(err.to_string().contains("hidden file or folder"), "{err}");
            let alias = dir.path().join("alias");
            std::os::unix::fs::symlink(&home, &alias).expect("home link");
            let err = AttachmentFile::probe(&alias.join(".netrc"), None, &policy).unwrap_err();
            assert!(err.to_string().contains("hidden file or folder"), "{err}");
        }

        let shot = home.join("Desktop").join("shot.png");
        std::fs::create_dir_all(shot.parent().expect("parent")).expect("desktop");
        std::fs::write(&shot, b"\x89PNG\r\n\x1a\n").expect("shot");
        let project = home
            .join("code")
            .join("app")
            .join(".playwright-mcp")
            .join("page.png");
        std::fs::create_dir_all(project.parent().expect("parent")).expect("project");
        std::fs::write(&project, b"\x89PNG\r\n\x1a\n").expect("page");
        for fine in [&shot, &project] {
            let file = AttachmentFile::probe(fine, None, &policy).expect("attached");
            assert!(file.read_verified(&policy).is_ok(), "{}", fine.display());
        }
    }

    /// A file attached before a policy refused its place is refused on read
    /// back, and the open itself checks the home folder by identity, so the
    /// firmlinked spelling of a hidden entry is refused there too.
    #[cfg(unix)]
    #[test]
    fn the_read_and_the_open_refuse_a_hidden_home_entry_by_identity() {
        let dir = tempfile::tempdir().expect("dir");
        let home = std::fs::canonicalize(dir.path())
            .expect("canonical")
            .join("home");
        let token = home.join(".config").join("token.txt");
        std::fs::create_dir_all(token.parent().expect("parent")).expect("dirs");
        std::fs::write(&token, "token=secret").expect("token");
        let before = AttachmentFile::probe(&token, None, &policy()).expect("no home rule yet");
        let policy = with_home(&home);
        let err = before.read_verified(&policy).unwrap_err();
        assert!(
            matches!(err, WorkError::AttachmentRefused { .. }),
            "{err:?}"
        );

        let ids = policy.refused_ids();
        let err = open_regular(&token, &ids).unwrap_err();
        assert!(matches!(err, OpenError::Refused(_)), "{err:?}");
        let netrc = home.join(".netrc");
        std::fs::write(&netrc, "machine x password y").expect("netrc");
        let err = open_regular(&netrc, &ids).unwrap_err();
        assert!(matches!(err, OpenError::Refused(_)), "{err:?}");
        #[cfg(target_os = "macos")]
        {
            let firm =
                Path::new("/System/Volumes/Data").join(token.strip_prefix("/").expect("absolute"));
            assert!(
                ancestor_refusal(&firm, &ids).is_some(),
                "{}",
                firm.display()
            );
            let err = open_regular(&firm, &ids).unwrap_err();
            assert!(matches!(err, OpenError::Refused(_)), "{err:?}");
        }
    }

    /// A file pinned in a repository that lies in a hidden home folder is
    /// refused at read by the policy in force, though its blob still matches.
    #[test]
    fn a_pinned_file_in_a_hidden_home_folder_is_refused_at_read() {
        use hylla_ingest::testing::git_repo::GitRepo;
        let dir = tempfile::tempdir().expect("dir");
        let home = std::fs::canonicalize(dir.path())
            .expect("canonical")
            .join("home");
        let root = home.join(".config").join("project");
        std::fs::create_dir_all(&root).expect("dirs");
        let repo = GitRepo::init(&root);
        let commit = repo.commit("main", None, &[("token.txt", b"token=secret\n")]);
        let (file, _) = AttachmentFile::probe_git(&root, &commit, "token.txt", "main", &policy())
            .expect("no home rule yet");
        assert!(matches!(
            file.read_pinned(&policy(), hylla_settings::FileTrust::Trusted),
            Ok(PinnedRead::Pinned { .. })
        ));
        let err = file
            .read_pinned(&with_home(&home), hylla_settings::FileTrust::Trusted)
            .unwrap_err();
        assert!(
            matches!(&err, WorkError::AttachmentRefused { reason, .. } if reason.contains("hidden file or folder")),
            "{err:?}"
        );
        let err = AttachmentFile::probe_git(&root, &commit, "token.txt", "main", &with_home(&home))
            .unwrap_err();
        assert!(matches!(err, WorkError::AttachmentPath { .. }), "{err:?}");
    }

    /// A stored pin that disagrees with its own record is a malformed row.
    #[test]
    fn a_pin_that_disagrees_with_its_record_is_refused_as_malformed() {
        let hash = sha256_hex(b"x");
        let oid = "a".repeat(40);
        let record = |pinned: serde_json::Value| -> AttachmentFile {
            serde_json::from_value(serde_json::json!({
                "path": "/repo/src/a.rs",
                "size": 1,
                "sha256": hash,
                "media_type": "text/plain",
                "pinned": pinned,
            }))
            .expect("record")
        };
        let git = |root: &str, path: &str, commit: &str, branch: &str| {
            serde_json::json!({ "Git": {
                "repo_root": root, "repo_path": path, "commit": commit,
                "blob": oid, "branch": branch,
            }})
        };
        assert_eq!(
            record(git("/repo", "src/a.rs", &oid, "main")).validate(),
            Ok(())
        );
        for bad in [
            git("/repo", "src/b.rs", &oid, "main"),
            git("repo", "src/a.rs", &oid, "main"),
            git("/repo", "src/a.rs", "HEAD", "main"),
            git("/repo", "src/a.rs", &oid, " "),
            serde_json::json!({ "Content": { "size": 2, "sha256": hash } }),
        ] {
            assert!(record(bad.clone()).validate().is_err(), "{bad}");
        }
        assert_eq!(
            record(serde_json::json!({ "Content": { "size": 1, "sha256": hash } })).validate(),
            Ok(())
        );
    }

    /// The real home folder's token files are refused by their path alone:
    /// nothing there is opened, so the test reads none of the developer's.
    #[test]
    fn nothing_hidden_in_the_users_home_folder_is_attached() {
        let home = hylla_config::user_ssh_dir()
            .and_then(|ssh| ssh.parent().map(Path::to_path_buf))
            .expect("this host has a home folder");
        for inside in [
            home.join(".aws").join("hylla-never-a-real-credential"),
            home.join(".config")
                .join("gh")
                .join("hylla-never-a-real-token"),
            home.join(".hylla-never-a-real-netrc"),
            home.join("Library").join("hylla-never-a-real-keychain"),
        ] {
            let err = AttachmentFile::probe(&inside, None, &policy()).unwrap_err();
            let said = err.to_string();
            assert!(
                said.contains("hidden file or folder") || said.contains("~/Library"),
                "{}: {said}",
                inside.display()
            );
        }
    }

    /// Every env file is refused, in any case: `.env`, a name ending in `.env`
    /// and a name starting with `.env.`. `.env.example` and a name merely
    /// containing `env` are not.
    #[test]
    fn every_env_file_is_refused_in_any_case_but_the_example() {
        let dir = tempfile::tempdir().expect("dir");
        for name in [
            "prod.env",
            "App.Env",
            "x.ENV",
            ".env",
            ".env.local",
            ".ENV.Production",
            ".env.example.local",
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, "K=v").expect("write");
            let err = AttachmentFile::probe(&path, None, &policy()).unwrap_err();
            assert!(err.to_string().contains(".env file"), "{name}: {err}");
        }
        for name in [
            ".env.example",
            ".ENV.Example",
            "environment.txt",
            "env",
            "my.env.txt",
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, "K=").expect("write");
            assert!(
                AttachmentFile::probe(&path, None, &policy()).is_ok(),
                "{name}"
            );
        }
    }

    /// The open never follows a link, so a folder swapped for a link after
    /// the checks cannot lead the read somewhere else.
    #[cfg(unix)]
    #[test]
    fn the_open_refuses_a_link_where_the_checked_path_had_a_folder() {
        let dir = tempfile::tempdir().expect("dir");
        let real = std::fs::canonicalize(dir.path()).expect("canonical");
        let elsewhere = real.join("elsewhere");
        std::fs::create_dir(&elsewhere).expect("elsewhere");
        std::fs::write(elsewhere.join("id"), "private").expect("key");
        std::os::unix::fs::symlink(&elsewhere, real.join("swapped")).expect("symlink");
        let none = RefusedIds::default();
        let err = open_regular(&real.join("swapped").join("id"), &none).unwrap_err();
        assert!(matches!(err, OpenError::Replaced(_)), "{err:?}");
        assert!(open_regular(&elsewhere.join("id"), &none).is_ok());
    }

    /// The open itself checks each folder it holds against the refused ones
    /// by identity, so a refused folder reached after the path checks, by
    /// any spelling, is refused there too.
    #[cfg(unix)]
    #[test]
    fn the_open_refuses_a_refused_folder_by_its_identity() {
        let dir = tempfile::tempdir().expect("dir");
        let keys = std::fs::canonicalize(dir.path())
            .expect("canonical")
            .join("keys");
        std::fs::create_dir(&keys).expect("keys");
        std::fs::write(keys.join("id"), "private").expect("key");
        std::fs::create_dir(keys.join("sub")).expect("sub");
        std::fs::write(keys.join("sub").join("id"), "private").expect("deep key");
        let ids = policy().refusing_dir(&keys).refused_ids();
        for inside in [keys.join("id"), keys.join("sub").join("id")] {
            let err = open_regular(&inside, &ids).unwrap_err();
            assert!(
                matches!(err, OpenError::Refused(_)),
                "{}: {err:?}",
                inside.display()
            );
        }

        #[cfg(target_os = "macos")]
        {
            let firm = Path::new("/System/Volumes/Data")
                .join(keys.strip_prefix("/").expect("absolute"))
                .join("id");
            let err = open_regular(&firm, &ids).unwrap_err();
            assert!(matches!(err, OpenError::Refused(_)), "{err:?}");
        }
    }

    /// A read-back refuses a file that now lies in a refused folder, even
    /// though its bytes still match.
    #[cfg(unix)]
    #[test]
    fn a_read_refuses_an_attachment_now_under_a_refused_folder() {
        let dir = tempfile::tempdir().expect("dir");
        let keys = dir.path().join("keys");
        std::fs::create_dir(&keys).expect("keys");
        let path = keys.join("note.txt");
        std::fs::write(&path, "same").expect("write");
        let file = AttachmentFile::probe(&path, None, &policy()).expect("probe");
        let err = file
            .read_verified(&policy().refusing_dir(&keys))
            .unwrap_err();
        assert!(
            matches!(err, WorkError::AttachmentRefused { .. }),
            "{err:?}"
        );
    }

    /// A stored record naming an env file is refused on read-back by its
    /// name, even though the bytes still match: a record written before the
    /// rule, or edited in the database, must not hand the secrets out.
    #[test]
    fn a_stored_record_naming_an_env_file_is_refused_on_read_back() {
        let dir = tempfile::tempdir().expect("dir");
        for name in ["prod.env", ".env.local"] {
            let path = std::fs::canonicalize(dir.path())
                .expect("canonical")
                .join(name);
            std::fs::write(&path, "KEY=secret").expect("write");
            let record = AttachmentFile {
                path: path.to_str().expect("utf8").to_owned(),
                size: 10,
                sha256: sha256_hex(b"KEY=secret"),
                media_type: "text/plain".to_owned(),
                added_at: None,
                pinned: None,
            };
            let err = record.read_verified(&policy()).unwrap_err();
            assert!(
                matches!(&err, WorkError::AttachmentRefused { reason, .. } if reason.contains(".env file")),
                "{name}: {err:?}"
            );
        }
    }

    /// A record written before the time was kept still reads, with no time,
    /// and writes back without inventing one; a time that is not RFC 3339 is
    /// refused as a malformed record.
    #[test]
    fn a_record_without_a_time_reads_back_and_a_bad_time_is_refused() {
        let hash = sha256_hex(b"x");
        let older = serde_json::json!({
            "path": "/tmp/shot.png",
            "size": 1,
            "sha256": hash,
            "media_type": "image/png",
        });
        let file: AttachmentFile = serde_json::from_value(older.clone()).expect("older record");
        assert_eq!(file.added_at(), None);
        assert_eq!(file.validate(), Ok(()));
        assert_eq!(serde_json::to_value(&file).expect("write"), older);

        let mut stamped = older;
        stamped["added_at"] = "2026-10-05T16:25:16Z".into();
        let file: AttachmentFile = serde_json::from_value(stamped.clone()).expect("stamped");
        assert_eq!(file.added_at(), Some("2026-10-05T16:25:16Z"));
        assert_eq!(file.validate(), Ok(()));

        stamped["added_at"] = "yesterday".into();
        let file: AttachmentFile = serde_json::from_value(stamped).expect("parses as text");
        let err = file.validate().unwrap_err();
        assert!(err.contains("not RFC 3339"), "{err}");
    }

    #[test]
    fn a_png_is_read_as_one_by_its_signature_whatever_its_name() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("shot.txt");
        std::fs::write(&path, b"\x89PNG\r\n\x1a\nrest").expect("write");
        let file = AttachmentFile::probe(&path, None, &policy()).expect("probe");
        assert_eq!(file.media_type(), "image/png");
        assert_eq!(file.size(), 12);
        assert_eq!(file.sha256().len(), 64);
    }

    #[test]
    fn markdown_and_plain_text_and_binary_are_told_apart() {
        let dir = tempfile::tempdir().expect("dir");
        let md = dir.path().join("notes.MD");
        let txt = dir.path().join("log");
        let bin = dir.path().join("blob");
        std::fs::write(&md, "# hi").expect("md");
        std::fs::write(&txt, "hi").expect("txt");
        std::fs::write(&bin, [0xff, 0xfe, 0x00, 0x80]).expect("bin");
        let kind = |p: &Path| {
            AttachmentFile::probe(p, None, &policy())
                .expect("probe")
                .media_type
        };
        assert_eq!(kind(&md), "text/markdown");
        assert_eq!(kind(&txt), "text/plain");
        assert_eq!(kind(&bin), "application/octet-stream");
    }

    #[test]
    fn a_missing_relative_or_directory_path_is_refused_by_name() {
        let dir = tempfile::tempdir().expect("dir");
        let missing = dir.path().join("nope.png");
        let err = AttachmentFile::probe(&missing, None, &policy()).unwrap_err();
        assert!(
            matches!(&err, WorkError::AttachmentPath { reason, .. } if reason == "no file exists there"),
            "{err:?}"
        );
        assert!(err.to_string().contains("nope.png"), "{err}");
        let relative = AttachmentFile::probe(Path::new("shot.png"), None, &policy()).unwrap_err();
        assert!(relative.to_string().contains("absolute"), "{relative}");
        let directory = AttachmentFile::probe(dir.path(), None, &policy()).unwrap_err();
        assert!(
            directory.to_string().contains("regular file"),
            "{directory}"
        );
    }

    #[test]
    fn a_declared_media_type_must_be_type_slash_subtype() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("a");
        std::fs::write(&path, "x").expect("write");
        let declared =
            AttachmentFile::probe(&path, Some("Image/SVG+XML"), &policy()).expect("declared");
        assert_eq!(declared.media_type(), "image/svg+xml");
        for bad in ["png", "image/", "/png", "image/png; x=1", "a/b/c"] {
            assert!(
                matches!(
                    AttachmentFile::probe(&path, Some(bad), &policy()),
                    Err(WorkError::AttachmentMediaType { .. })
                ),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_changed_or_removed_file_is_refused_and_an_unchanged_one_reads_back() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "one").expect("write");
        let file = AttachmentFile::probe(&path, None, &policy()).expect("probe");
        assert_eq!(file.read_verified(&policy()).expect("read"), b"one");

        // Same size, different bytes: only the hash can tell.
        std::fs::write(&path, "two").expect("rewrite");
        let changed = file.read_verified(&policy()).unwrap_err();
        assert!(
            matches!(changed, WorkError::AttachmentChanged { .. }),
            "{changed:?}"
        );
        assert!(changed.to_string().contains("changed since"), "{changed}");

        std::fs::remove_file(&path).expect("remove");
        let gone = file.read_verified(&policy()).unwrap_err();
        assert!(matches!(gone, WorkError::AttachmentGone { .. }), "{gone:?}");
    }

    /// The first 48 bytes of a real 8x8 HEIC that `sips -s format heic` wrote
    /// on macOS: the same `ftyp` layout an iPhone photo carries.
    const SIPS_HEIC: &[u8] = b"\x00\x00\x00\x28ftypheic\x00\x00\x00\x00\
        mif1MiHEMiPrmiafMiHBheic\x00\x00\x02\xb2meta";

    /// The first 40 bytes of a real AVIF from `sips -s format avif`. It lists
    /// `mif1` too, so a sniff that read any `mif1` as HEIF would mislabel it.
    const SIPS_AVIF: &[u8] = b"\x00\x00\x00\x20ftypavif\x00\x00\x00\x00\
        MiPravifmiafmif1\x00\x00\x01\xe8meta";

    fn ftyp(major: &[u8; 4], compatible: &[&[u8; 4]]) -> Vec<u8> {
        let size = u32::try_from(16 + 4 * compatible.len()).expect("small box");
        let mut b = size.to_be_bytes().to_vec();
        b.extend_from_slice(b"ftyp");
        b.extend_from_slice(major);
        b.extend_from_slice(&[0; 4]);
        for c in compatible {
            b.extend_from_slice(*c);
        }
        b.extend_from_slice(b"\x00\x00\x00\x08meta");
        b
    }

    #[test]
    fn a_heic_photo_is_sniffed_as_heic_by_its_ftyp_brand() {
        let p = Path::new("IMG_0001");
        assert_eq!(sniff(p, SIPS_HEIC), "image/heic");
        for major in [b"heic", b"heix", b"hevc", b"hevx"] {
            assert_eq!(
                sniff(p, &ftyp(major, &[b"mif1"])),
                "image/heic",
                "{major:?}"
            );
        }
        // A plain HEIF major brand that lists an HEVC brand holds HEVC images.
        assert_eq!(sniff(p, &ftyp(b"mif1", &[b"mif1", b"heic"])), "image/heic");
        assert_eq!(sniff(p, &ftyp(b"msf1", &[b"hevc"])), "image/heic");
    }

    #[test]
    fn a_webp_is_sniffed_only_with_both_its_riff_and_webp_marks() {
        let p = Path::new("x");
        assert_eq!(sniff(p, b"RIFF\x24\x00\x00\x00WEBPVP8 "), "image/webp");
        assert_ne!(sniff(p, b"RIFX\x24\x00\x00\x00WEBPVP8 "), "image/webp");
        assert_ne!(sniff(p, b"RIFF\x24\x00\x00\x00WAVEfmt "), "image/webp");
    }

    #[test]
    fn a_plain_heif_is_sniffed_as_heif_and_other_iso_bmff_files_are_not() {
        let p = Path::new("still");
        assert_eq!(sniff(p, &ftyp(b"mif1", &[b"mif1", b"miaf"])), "image/heif");
        assert_eq!(sniff(p, &ftyp(b"msf1", &[b"msf1"])), "image/heif");
        // AVIF and MP4 share the box layout and are neither. An all-ASCII
        // header falls through to the text rule, so only "not HEIF" is asserted.
        let not_heif = |b: &[u8]| !sniff(p, b).starts_with("image/hei");
        assert_eq!(sniff(p, SIPS_AVIF), "application/octet-stream");
        assert!(not_heif(&ftyp(b"isom", &[b"isom", b"mp41"])));
        assert!(not_heif(&ftyp(b"avif", &[b"mif1", b"heic"])));
        // A brand past the box's own size belongs to the next box, not this one.
        let mut short = ftyp(b"mif1", &[b"mif1"]);
        short.splice(20..20, *b"heic");
        short[3] = 20;
        assert_eq!(sniff(p, &short[..24]), "image/heif");
        // A box that claims more bytes than the file holds reads what is there.
        assert_eq!(sniff(p, &SIPS_HEIC[..20]), "image/heic");
        // Exactly long enough for the major brand, then one byte short of it,
        // or `ftyp` in the wrong place.
        assert_eq!(sniff(p, &SIPS_HEIC[..12]), "image/heic");
        assert!(not_heif(&SIPS_HEIC[..11]));
        let mut moved = SIPS_HEIC.to_vec();
        moved.insert(0, 0);
        assert!(not_heif(&moved));
    }
}
