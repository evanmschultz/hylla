//! A file a link points at, pinned so the link always shows the bytes it was
//! made on (DL-644 item 4, DL-650).
//!
//! A file committed in the project's repository is pinned to that commit and
//! read from the commit's own tree, never from disk. A file with no commit to
//! pin to is pinned by its size and SHA-256, and a later change makes the read
//! refuse rather than show other lines. A file outside the project is copied
//! in first, as attaching already does (DL-644 item 7).

use std::path::{Component, Path, PathBuf};

use camino::Utf8PathBuf;
use hylla_ingest::{CheckedOut, PinnedGitError};
use hylla_settings::{FileTrust, SettingsDb};
use serde::{Deserialize, Serialize};

use crate::new_file::{self, NewFileError};
use crate::{AttachPolicy, AttachmentFile, WorkError, WorkGraph};

/// What a linked file's bytes are pinned to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkPin {
    /// A file committed in a repository, read from that commit.
    Git {
        /// The repository's root, absolute.
        repo_root: String,
        /// The file's path inside the repository, `/`-separated.
        repo_path: String,
        /// The commit, 40 hex digits.
        commit: String,
        /// The id of the file's blob at that commit.
        blob: String,
        /// The branch the link was made on; "changed since" compares with
        /// this branch's head, never another's.
        branch: String,
    },
    /// A file no commit holds, pinned by its bytes.
    Content {
        /// Its size in bytes.
        size: u64,
        /// Lowercase hex SHA-256 of its bytes.
        sha256: String,
        /// Where the file was before it was copied into the project, when it
        /// came from outside it; absent for a file pointed at where it lies.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        copied_from: Option<String>,
    },
}

/// A range of lines, 1-based and inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineRange {
    /// The first line.
    pub start: u32,
    /// The last line.
    pub end: u32,
}

impl LineRange {
    /// The range, or why it names no lines.
    ///
    /// # Errors
    /// [`LinkError::BadLines`] when `start` is 0 or after `end`.
    pub fn new(start: u32, end: u32) -> Result<Self, LinkError> {
        if start == 0 || start > end {
            return Err(LinkError::BadLines { start, end });
        }
        Ok(Self { start, end })
    }

    /// Whether the range lies within `bytes`.
    ///
    /// # Errors
    /// [`LinkError::LinesOutOfRange`] when it runs past the last line.
    pub fn check(&self, bytes: &[u8]) -> Result<(), LinkError> {
        let lines = line_count(bytes);
        if self.start == 0 || self.start > self.end || u64::from(self.end) > lines {
            return Err(LinkError::LinesOutOfRange {
                start: self.start,
                end: self.end,
                lines,
            });
        }
        Ok(())
    }
}

/// How many lines `bytes` hold: a final line with no newline counts, and a
/// newline at the very end does not start another. `\r\n` counts once, so a
/// file's line numbers are the same whatever its line endings.
#[must_use]
pub fn line_count(bytes: &[u8]) -> u64 {
    let newlines = bytes.iter().filter(|b| **b == b'\n').count() as u64;
    match bytes.last() {
        None | Some(b'\n') => newlines,
        Some(_) => newlines + 1,
    }
}

/// Why a file cannot be linked or read by its pin.
#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    /// The commit holds only a Git LFS pointer, so the lines are not there.
    #[error("{path} is stored with Git LFS: Hylla can't pin its lines")]
    LfsPointer {
        /// The file.
        path: String,
    },
    /// The file could not be read at the commit it would be pinned to.
    #[error("{path} cannot be read at its commit: {source}")]
    Revision {
        /// The file.
        path: String,
        /// Why.
        #[source]
        source: PinnedGitError,
    },
    /// A range that names no lines.
    #[error("lines {start} to {end} name no lines: the first line is 1 and the range runs forward")]
    BadLines {
        /// The first line given.
        start: u32,
        /// The last line given.
        end: u32,
    },
    /// A range past the file's last line.
    #[error("lines {start} to {end} are not all in the file, which has {lines} lines")]
    LinesOutOfRange {
        /// The first line given.
        start: u32,
        /// The last line given.
        end: u32,
        /// How many lines the file has.
        lines: u64,
    },
    /// The attachment carries no pin, so there is nothing to read it by.
    #[error("{path} was attached, not linked, so it has no pinned version")]
    NotPinned {
        /// The file.
        path: String,
    },
    /// A stored pin that does not agree with itself or with the repository.
    #[error("the pin stored for {path} is not well formed: {reason}")]
    PinMismatch {
        /// The file.
        path: String,
        /// What disagrees.
        reason: String,
    },
}

/// Why a pinned commit cannot be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevisionReason {
    /// The commit is not in the repository.
    NotInRepo,
    /// The repository's folder is gone.
    RepoMissing,
    /// The folder holds no readable repository.
    NotAGitRepo,
    /// A shallow clone that may stop before the commit.
    Shallow,
    /// The commit holds a Git LFS pointer, not the file.
    LfsPointer,
    /// The repository could not be read for another reason, given in the
    /// outcome's detail.
    Unreadable,
}

/// Why "changed since" cannot be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnknownReason {
    /// The branch the link was made on no longer exists.
    BranchGone,
    /// The repository could not be read.
    RepoUnreadable,
}

/// Whether the file differs today from the pinned bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Changed {
    /// The head of the pin's branch holds the same blob.
    Unchanged,
    /// The head of the pin's branch holds a different blob there.
    Edited,
    /// The head of the pin's branch holds no file there; a rename reads so.
    Gone,
    /// Nothing can be compared, for the reason given. Never a guess.
    Unknown {
        /// Why.
        reason: UnknownReason,
    },
    /// The file is pinned by its bytes, not a commit.
    NotTracked,
}

/// What reading a linked file by its pin gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinnedRead {
    /// The pinned bytes.
    Pinned {
        /// The bytes, exactly as pinned.
        bytes: Vec<u8>,
        /// Whether today's file differs.
        changed: Changed,
    },
    /// The pinned commit cannot be read. No bytes, and never today's file.
    RevisionUnavailable {
        /// The pinned commit.
        commit: String,
        /// Why.
        reason: RevisionReason,
        /// The full reason, for "More".
        detail: String,
    },
    /// A file pinned by its bytes has changed; other lines are never shown
    /// in their place.
    ContentChanged {
        /// The file.
        path: String,
    },
    /// A file pinned by its bytes is gone.
    ContentGone {
        /// The file.
        path: String,
        /// Why it cannot be read.
        reason: String,
    },
    /// The owner has not trusted the file. Nothing was read: not the
    /// repository, not the file.
    TrustRequired {
        /// What the stored decisions say.
        trust: FileTrust,
    },
}

/// Where a linked file was found, which says how it is pinned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilePlace {
    /// Committed in the project's repository: pinned to `HEAD`'s commit.
    Committed,
    /// In the project, but in no commit: pointed at where it lies, pinned
    /// by its bytes.
    Untracked,
    /// Outside the project: copied in, then pinned by the copy's bytes.
    CopiedIn,
}

/// A file resolved for a link: its pinned record, not yet written.
#[derive(Debug, Clone)]
pub struct PinnedFile {
    /// The attachment record, with its pin.
    pub file: AttachmentFile,
    /// Where it was found.
    pub place: FilePlace,
    /// How many lines the pinned bytes hold.
    pub lines: u64,
}

pub(crate) fn revision_reason(e: &PinnedGitError) -> Option<RevisionReason> {
    Some(match e {
        PinnedGitError::RepoMissing { .. } => RevisionReason::RepoMissing,
        PinnedGitError::NotAGitRepo { .. } => RevisionReason::NotAGitRepo,
        PinnedGitError::Shallow { .. } => RevisionReason::Shallow,
        PinnedGitError::NotInRepo { .. } => RevisionReason::NotInRepo,
        PinnedGitError::LfsPointer { .. } => RevisionReason::LfsPointer,
        PinnedGitError::Unreadable { .. } => RevisionReason::Unreadable,
        PinnedGitError::NotInCommit { .. }
        | PinnedGitError::NotAFile { .. }
        | PinnedGitError::TooLarge { .. }
        | PinnedGitError::BranchGone { .. }
        | PinnedGitError::Malformed { .. } => return None,
    })
}

/// `path` relative to `root`, `/`-separated, when it lies below it.
fn repo_relative(path: &Path, root: &Path) -> Option<String> {
    let rest = path.strip_prefix(root).ok()?;
    let parts: Option<Vec<&str>> = rest
        .components()
        .map(|c| match c {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    let parts = parts?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn refused(path: &Path, reason: impl Into<String>) -> NewFileError {
    NewFileError::Work(WorkError::AttachmentPath {
        path: path.display().to_string(),
        reason: reason.into(),
    })
}

fn stopped(path: &Path, e: &tokio::task::JoinError) -> NewFileError {
    refused(path, format!("the read stopped: {e}"))
}

/// The pinned record for a link to `path` from the project `project_dir` is
/// in, with `lines` checked against the pinned bytes. Nothing is stored:
/// the caller writes the record with the item that links it.
///
/// - Committed in the project's repository: pinned to `HEAD`'s commit and
///   read from it, whatever the work tree holds now. The branch recorded is
///   the one `HEAD` is on, or `detached_branch` when `HEAD` is on none.
/// - In the project but in no commit, ignored files included: pointed at
///   where it lies and pinned by its bytes. Nothing is copied.
/// - Outside the project: copied into the project's attachments folder as
///   attaching does, then pinned by the copy's bytes. The lines are checked
///   before the copy is made, so a refused link leaves no file behind.
///
/// # Errors
/// [`LinkError`] for a Git LFS file, an unreadable commit or lines outside
/// the file; every refusal attaching or copying the file would make.
pub async fn pin_file(
    work: &WorkGraph,
    settings: &SettingsDb,
    project_dir: &str,
    path: &str,
    lines: Option<LineRange>,
    detached_branch: &str,
) -> Result<PinnedFile, NewFileError> {
    let given = PathBuf::from(path);
    if !given.is_absolute() {
        return Err(refused(&given, "the path must be absolute"));
    }
    let (root, repo) = new_file::project_root(Path::new(project_dir))?;
    let real = std::fs::canonicalize(&given).map_err(|e| {
        refused(
            &given,
            match e.kind() {
                std::io::ErrorKind::NotFound => "no file exists there".to_owned(),
                _ => e.to_string(),
            },
        )
    })?;
    let policy = work.attach_policy(AttachPolicy::new(new_file::max_bytes(settings).await?));
    if !real.starts_with(&root) {
        return copy_in(work, settings, project_dir, path, lines, policy).await;
    }
    let detached = detached_branch.to_owned();
    let from = real.clone();
    tokio::task::spawn_blocking(move || {
        pin_inside(&from, repo.as_deref(), lines, &detached, &policy)
    })
    .await
    .map_err(|e| stopped(&real, &e))?
}

/// [`pin_file`] for a file inside the project.
fn pin_inside(
    real: &Path,
    repo: Option<&Path>,
    lines: Option<LineRange>,
    detached_branch: &str,
    policy: &AttachPolicy,
) -> Result<PinnedFile, NewFileError> {
    if let Some(repo_root) = repo
        && let Some(repo_path) = repo_relative(real, repo_root)
        && let Some(pinned) = pin_committed(real, repo_root, &repo_path, detached_branch, policy)?
    {
        let (file, bytes) = pinned;
        return finish(file, &bytes, lines, FilePlace::Committed);
    }
    let file = AttachmentFile::probe(real, None, policy)?;
    let bytes = file.read_verified(policy)?;
    finish(file.pin_content(None), &bytes, lines, FilePlace::Untracked)
}

/// The Git-pinned record for `repo_path`, when `HEAD`'s commit holds it.
fn pin_committed(
    real: &Path,
    repo_root: &Path,
    repo_path: &str,
    detached_branch: &str,
    policy: &AttachPolicy,
) -> Result<Option<(AttachmentFile, Vec<u8>)>, NewFileError> {
    let link = |source: PinnedGitError| {
        NewFileError::Work(WorkError::Link(LinkError::Revision {
            path: real.display().to_string(),
            source,
        }))
    };
    let root = Utf8PathBuf::from_path_buf(repo_root.to_path_buf())
        .map_err(|_| refused(repo_root, "the path is not valid UTF-8"))?;
    let Some(commit) = hylla_ingest::head_commit(&root).map_err(link)? else {
        return Ok(None);
    };
    let branch = match hylla_ingest::checked_out_branch(&root) {
        Ok(CheckedOut::Branch(name)) => name,
        Ok(CheckedOut::Detached { .. } | CheckedOut::OtherRef(_)) => detached_branch.to_owned(),
        Err(e) => {
            return Err(link(PinnedGitError::Unreadable {
                root,
                op: "read HEAD".to_owned(),
                cause: e.to_string(),
            }));
        }
    };
    match AttachmentFile::probe_git(repo_root, &commit, repo_path, &branch, policy) {
        Ok(found) => Ok(Some(found)),
        Err(WorkError::Link(LinkError::Revision {
            source: PinnedGitError::NotInCommit { .. },
            ..
        })) => Ok(None),
        Err(other) => Err(other.into()),
    }
}

fn finish(
    file: AttachmentFile,
    bytes: &[u8],
    lines: Option<LineRange>,
    place: FilePlace,
) -> Result<PinnedFile, NewFileError> {
    if let Some(range) = lines {
        range.check(bytes).map_err(WorkError::Link)?;
    }
    Ok(PinnedFile {
        file,
        place,
        lines: line_count(bytes),
    })
}

/// [`pin_file`] for a file outside the project: copied in, as attaching
/// copies one, after its lines are checked.
async fn copy_in(
    work: &WorkGraph,
    settings: &SettingsDb,
    project_dir: &str,
    path: &str,
    lines: Option<LineRange>,
    policy: AttachPolicy,
) -> Result<PinnedFile, NewFileError> {
    let (name, bytes) = new_file::read_for_copy(work, settings, path).await?;
    if let Some(range) = lines {
        range.check(&bytes).map_err(WorkError::Link)?;
    }
    let admitted = new_file::admit(work, settings, project_dir, &name, bytes.len() as u64).await?;
    let from = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let saved = new_file::save(&admitted, &bytes)?;
        // The copy as it now lies on disk is what the pin names, so its own
        // bytes are what the lines are counted on.
        let copy = saved.read_verified(&policy)?;
        finish(
            saved.pin_content(Some(from)),
            &copy,
            None,
            FilePlace::CopiedIn,
        )
    })
    .await
    .map_err(|e| stopped(Path::new(path), &e))?
}

impl WorkGraph {
    /// The attachment `id` read by its pin, after the trust check: see
    /// [`AttachmentFile::read_pinned`].
    ///
    /// # Errors
    /// As [`attachment`](Self::attachment) and
    /// [`AttachmentFile::read_pinned`].
    pub async fn read_pinned_attachment(
        &self,
        id: &hylla_model::NodeId,
        policy: &AttachPolicy,
        trust: FileTrust,
    ) -> Result<(crate::WorkNode, PinnedRead), WorkError> {
        let node = self.attachment(id).await?;
        let file = node
            .attachment
            .clone()
            .ok_or_else(|| WorkError::UnknownAttachment {
                id: id.as_str().to_owned(),
            })?;
        let policy = self.attach_policy(policy.clone());
        let read = tokio::task::spawn_blocking(move || file.read_pinned(&policy, trust))
            .await
            .map_err(|e| WorkError::AttachmentGone {
                path: node.body.clone(),
                reason: format!("read task failed: {e}"),
            })??;
        Ok((node, read))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_counted_the_same_whatever_the_line_endings() {
        assert_eq!(line_count(b""), 0);
        assert_eq!(line_count(b"a"), 1);
        assert_eq!(line_count(b"a\n"), 1);
        assert_eq!(line_count(b"a\nb"), 2);
        assert_eq!(line_count(b"a\r\nb\r\n"), 2);
        assert_eq!(line_count(b"\n\n"), 2);
    }

    #[test]
    fn a_range_must_start_at_one_or_later_and_run_forward() {
        assert!(matches!(
            LineRange::new(0, 3),
            Err(LinkError::BadLines { .. })
        ));
        assert!(matches!(
            LineRange::new(4, 3),
            Err(LinkError::BadLines { .. })
        ));
        let range = LineRange::new(2, 3).expect("range");
        assert!(range.check(b"1\n2\n3\n").is_ok());
        assert!(matches!(
            range.check(b"1\n2\n"),
            Err(LinkError::LinesOutOfRange { lines: 2, .. })
        ));
    }
}
