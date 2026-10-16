//! A linked file is read by its pin, never as the disk holds it now
//! (DL-644 items 4 and 7, DL-651 items 1 and 3).
//!
//! Real git repositories written through gix, real `work.db` and
//! `settings.db` files, real files on disk.

use std::num::NonZeroU64;
use std::path::{Path, PathBuf};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_ingest::testing::git_opens_on_this_thread;
use hylla_ingest::testing::git_repo::GitRepo;
use hylla_settings::{AttachmentFolderDefault, AttachmentLimits, FileTrust, SettingsDb};
use hylla_work::new_file::NewFileError;
use hylla_work::{
    AttachPolicy, AttachmentFile, Changed, FilePlace, LineRange, LinkError, LinkPin, PinnedFile,
    PinnedRead, RevisionReason, UnknownReason, WorkError, WorkGraph, pin_file,
};

const MAX: u64 = 1024 * 1024;

fn policy() -> AttachPolicy {
    AttachPolicy::new(NonZeroU64::new(MAX).expect("non-zero"))
}

/// A project repository, a folder outside it, and the two databases.
struct World {
    _dir: tempfile::TempDir,
    repo: GitRepo,
    outside: PathBuf,
    work: WorkGraph,
    settings: SettingsDb,
}

impl World {
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = std::fs::canonicalize(dir.path()).expect("canonical");
        let root = base.join("project");
        std::fs::create_dir(&root).expect("project");
        let repo = GitRepo::init(&root);
        let outside = base.join("elsewhere");
        std::fs::create_dir(&outside).expect("outside");
        let data = base.join("data");
        std::fs::create_dir(&data).expect("data");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
        let work_db = Utf8PathBuf::from_path_buf(data.join("work.db")).expect("utf8");
        let work = WorkGraph::open_at(&work_db, &cascade)
            .await
            .expect("work.db");
        let settings =
            SettingsDb::open(Utf8PathBuf::from_path_buf(data.join("settings.db")).expect("utf8"))
                .await
                .expect("settings.db");
        settings
            .attachment_limits_set(&AttachmentLimits {
                max_bytes: NonZeroU64::new(MAX).expect("non-zero"),
            })
            .await
            .expect("limits");
        settings
            .attachment_folder_default_set(&AttachmentFolderDefault {
                in_repo: ".hylla/attachments".to_owned(),
            })
            .await
            .expect("default folder");
        Self {
            _dir: dir,
            repo,
            outside,
            work,
            settings,
        }
    }

    fn root(&self) -> &Path {
        self.repo.root()
    }

    fn project(&self) -> &str {
        self.root().to_str().expect("utf8")
    }

    async fn pin(&self, path: &Path, lines: Option<LineRange>) -> Result<PinnedFile, String> {
        self.pin_typed(path, lines, "main")
            .await
            .map_err(|e| format!("{e:?}"))
    }

    async fn pin_typed(
        &self,
        path: &Path,
        lines: Option<LineRange>,
        detached_branch: &str,
    ) -> Result<PinnedFile, NewFileError> {
        pin_file(
            &self.work,
            &self.settings,
            self.project(),
            path.to_str().expect("utf8"),
            lines,
            Some(detached_branch),
        )
        .await
    }

    /// Every file under the project's attachments folder.
    fn copies(&self) -> Vec<PathBuf> {
        let folder = self.root().join(".hylla/attachments");
        match std::fs::read_dir(&folder) {
            Ok(entries) => {
                let mut all: Vec<PathBuf> = entries.map(|e| e.expect("entry").path()).collect();
                all.sort();
                all
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => panic!("list {}: {e}", folder.display()),
        }
    }
}

/// `n` numbered lines, with `line` holding `text` instead.
fn lines_with(n: usize, line: usize, text: &str) -> Vec<u8> {
    (1..=n)
        .map(|i| {
            if i == line {
                format!("{text}\n")
            } else {
                format!("line {i}\n")
            }
        })
        .collect::<String>()
        .into_bytes()
}

fn range(start: u32, end: u32) -> Option<LineRange> {
    Some(LineRange::new(start, end).expect("range"))
}

fn read(file: &AttachmentFile, trust: FileTrust) -> PinnedRead {
    file.read_pinned(&policy(), trust).expect("read by pin")
}

fn git_pin(file: &AttachmentFile) -> (String, String) {
    match file.pinned() {
        Some(LinkPin::Git { commit, branch, .. }) => (commit.clone(), branch.clone()),
        other => panic!("expected a Git pin, got {other:?}"),
    }
}

/// A record naming `path` at `commit`, written by hand: a row from before a
/// check existed, or edited in the database.
fn hand_built(
    repo: &GitRepo,
    path: &str,
    commit: &str,
    blob: &str,
    bytes: &[u8],
) -> AttachmentFile {
    use sha2::Digest;
    let root = repo.root().to_str().expect("utf8");
    let sha: String = sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    serde_json::from_value(serde_json::json!({
        "path": format!("{root}/{path}"),
        "size": bytes.len(),
        "sha256": sha,
        "media_type": "text/plain",
        "pinned": { "Git": {
            "repo_root": root,
            "repo_path": path,
            "commit": commit,
            "blob": blob,
            "branch": "main",
        }},
    }))
    .expect("record")
}

const FILE: &str = "src/attachment.rs";

/// Test 1: commit A has line 540 = "x"; commit B changes it; the disk holds
/// a third version. The link shows A's bytes and says the file changed.
#[tokio::test]
async fn a_link_shows_its_commit_whatever_the_disk_and_the_branch_hold() {
    let w = World::new().await;
    let a = lines_with(600, 540, "x");
    let commit_a = w.repo.commit("main", None, &[(FILE, &a)]);
    w.repo.checkout("main", &[(FILE, &a)]);
    let pinned = w
        .pin(&w.root().join(FILE), range(540, 585))
        .await
        .expect("pinned");
    assert_eq!(pinned.place, FilePlace::Committed);
    assert_eq!(pinned.lines, 600);
    assert_eq!(git_pin(&pinned.file), (commit_a, "main".to_owned()));

    let b = lines_with(600, 540, "y");
    w.repo.commit("main", None, &[(FILE, &b)]);
    let disk = lines_with(600, 540, "on disk");
    w.repo.write_file(FILE, &disk);
    match read(&pinned.file, FileTrust::Trusted) {
        PinnedRead::Pinned { bytes, changed } => {
            assert_eq!(
                bytes, a,
                "the commit's bytes, not the branch's or the disk's"
            );
            assert_eq!(changed, Changed::Edited);
        }
        other => panic!("{other:?}"),
    }
}

/// Test 2: the commit is gone; the read says so and returns no bytes. In a
/// shallow clone it says the history may stop before it.
#[tokio::test]
async fn a_link_whose_commit_is_gone_returns_no_bytes() {
    let w = World::new().await;
    let a = lines_with(20, 3, "x");
    let commit_a = w.repo.commit("main", None, &[(FILE, &a)]);
    w.repo.checkout("main", &[(FILE, &a)]);
    let pinned = w
        .pin(&w.root().join(FILE), range(3, 3))
        .await
        .expect("pinned");
    w.repo
        .commit("main", None, &[(FILE, &lines_with(20, 3, "y"))]);
    // The disk holds exactly the pinned bytes: only a read of the disk could
    // still answer them.
    w.repo.write_file(FILE, &a);
    w.repo.drop_object(&commit_a);
    match read(&pinned.file, FileTrust::Trusted) {
        PinnedRead::RevisionUnavailable { commit, reason, .. } => {
            assert_eq!(commit, commit_a);
            assert_eq!(reason, RevisionReason::NotInRepo);
        }
        other => panic!("{other:?}"),
    }
    w.repo.mark_shallow(&w.repo.tip("main").expect("tip"));
    assert!(matches!(
        read(&pinned.file, FileTrust::Trusted),
        PinnedRead::RevisionUnavailable {
            reason: RevisionReason::Shallow,
            ..
        }
    ));
}

/// Test 3a: the head is unchanged; the work tree is edited and staged. The
/// link is unchanged: only the branch's head counts, never status.
#[tokio::test]
async fn edits_staged_on_disk_do_not_make_a_link_changed() {
    let w = World::new().await;
    let a = lines_with(10, 2, "x");
    w.repo.commit("main", None, &[(FILE, &a)]);
    w.repo.checkout("main", &[(FILE, &a)]);
    let pinned = w
        .pin(&w.root().join(FILE), range(2, 2))
        .await
        .expect("pinned");
    let edited = lines_with(10, 2, "edited");
    w.repo.write_file(FILE, &edited);
    w.repo.stage(&[(FILE, &edited)]);
    assert_eq!(
        read(&pinned.file, FileTrust::Trusted),
        PinnedRead::Pinned {
            bytes: a,
            changed: Changed::Unchanged
        }
    );
}

/// Test 3b: the head changed the file; the work tree and index went back to
/// the pinned bytes. The link is changed.
#[tokio::test]
async fn a_branch_head_that_changed_the_file_makes_a_link_changed_whatever_the_disk() {
    let w = World::new().await;
    let a = lines_with(10, 2, "x");
    w.repo.commit("main", None, &[(FILE, &a)]);
    w.repo.checkout("main", &[(FILE, &a)]);
    let pinned = w
        .pin(&w.root().join(FILE), range(2, 2))
        .await
        .expect("pinned");
    w.repo
        .commit("main", None, &[(FILE, &lines_with(10, 2, "y"))]);
    w.repo.stage(&[(FILE, &a)]);
    w.repo.write_file(FILE, &a);
    assert_eq!(
        read(&pinned.file, FileTrust::Trusted),
        PinnedRead::Pinned {
            bytes: a,
            changed: Changed::Edited
        }
    );
}

/// Test 3c: the head deleted the file, the work tree still has it. Gone.
#[tokio::test]
async fn a_branch_head_without_the_file_makes_a_link_gone_though_the_disk_has_it() {
    let w = World::new().await;
    let a = lines_with(10, 2, "x");
    w.repo
        .commit("main", None, &[(FILE, &a), ("other.txt", b"o\n")]);
    w.repo
        .checkout("main", &[(FILE, &a), ("other.txt", b"o\n")]);
    let pinned = w
        .pin(&w.root().join(FILE), range(2, 2))
        .await
        .expect("pinned");
    w.repo.commit("main", None, &[("other.txt", b"o\n")]);
    assert!(w.root().join(FILE).exists(), "the disk still has it");
    assert_eq!(
        read(&pinned.file, FileTrust::Trusted),
        PinnedRead::Pinned {
            bytes: a,
            changed: Changed::Gone
        }
    );
}

/// Test 4: a committed `.env` is never linked, and a stored pin to one is
/// refused at read though its blob matches.
#[tokio::test]
async fn a_dot_env_file_is_refused_at_link_and_at_read() {
    let w = World::new().await;
    let secret = b"KEY=secret\n";
    let commit = w.repo.commit("main", None, &[(".env", secret)]);
    w.repo.checkout("main", &[(".env", secret)]);
    let err = w
        .pin(&w.root().join(".env"), None)
        .await
        .expect_err("never linked");
    assert!(err.contains(".env file"), "{err}");
    let blob = w.repo.blob_of(&commit, ".env");
    let stored = hand_built(&w.repo, ".env", &commit, &blob, secret);
    let err = stored
        .read_pinned(&policy(), FileTrust::Trusted)
        .expect_err("refused at read");
    assert!(
        matches!(&err, WorkError::AttachmentRefused { reason, .. } if reason.contains(".env file")),
        "{err:?}"
    );
}

/// Test 5: a file outside the project is copied in and pinned by the copy's
/// bytes; lines past its end are refused before any copy is made; an edit
/// of the copy is refused at read, its bytes never returned.
#[tokio::test]
async fn a_file_outside_the_project_is_copied_in_and_pinned_by_its_bytes() {
    let w = World::new().await;
    w.repo.commit("main", None, &[("a.txt", b"a\n")]);
    w.repo.checkout("main", &[("a.txt", b"a\n")]);
    let notes = w.outside.join("notes.md");
    let eighteen = lines_with(18, 0, "");
    std::fs::write(&notes, &eighteen).expect("outside file");

    let err = w.pin(&notes, range(3, 19)).await.expect_err("past the end");
    assert!(err.contains("LinesOutOfRange"), "{err}");
    assert_eq!(
        w.copies(),
        Vec::<PathBuf>::new(),
        "a refused link copies nothing"
    );

    let pinned = w.pin(&notes, range(3, 18)).await.expect("pinned");
    assert_eq!(pinned.place, FilePlace::CopiedIn);
    let copy = PathBuf::from(pinned.file.path());
    assert_eq!(w.copies(), vec![copy.clone()]);
    assert!(matches!(
        pinned.file.pinned(),
        Some(LinkPin::Content { copied_from: Some(from), .. }) if *from == notes.to_str().expect("utf8")
    ));
    assert_eq!(
        read(&pinned.file, FileTrust::Trusted),
        PinnedRead::Pinned {
            bytes: eighteen,
            changed: Changed::NotTracked
        }
    );

    std::fs::write(&copy, lines_with(18, 5, "edited")).expect("edit copy");
    assert!(matches!(
        read(&pinned.file, FileTrust::Trusted),
        PinnedRead::ContentChanged { .. }
    ));
}

/// Test 6: a file in the project but in no commit is pointed at where it
/// lies: nothing is copied. An edit is refused at read; a delete reads gone.
#[tokio::test]
async fn an_untracked_file_in_the_project_is_pointed_at_never_copied() {
    let w = World::new().await;
    w.repo.commit("main", None, &[("a.txt", b"a\n")]);
    w.repo.checkout("main", &[("a.txt", b"a\n")]);
    let notes = w.repo.write_file("docs/notes.md", &lines_with(8, 0, ""));
    let before = w.copies();
    let pinned = w.pin(&notes, range(2, 8)).await.expect("pinned");
    assert_eq!(pinned.place, FilePlace::Untracked);
    assert_eq!(pinned.file.path(), notes.to_str().expect("utf8"));
    assert!(matches!(
        pinned.file.pinned(),
        Some(LinkPin::Content {
            copied_from: None,
            ..
        })
    ));
    assert_eq!(w.copies(), before, "nothing was copied");

    std::fs::write(&notes, lines_with(8, 4, "edited")).expect("edit");
    assert!(matches!(
        read(&pinned.file, FileTrust::Trusted),
        PinnedRead::ContentChanged { .. }
    ));
    std::fs::remove_file(&notes).expect("delete");
    assert!(matches!(
        read(&pinned.file, FileTrust::Trusted),
        PinnedRead::ContentGone { .. }
    ));
}

/// Test 7: a link made on `feature/x` compares with `feature/x`, never with
/// `main`; with the branch gone it says it cannot tell, bytes still shown.
#[tokio::test]
async fn a_link_compares_with_the_branch_it_was_made_on() {
    let w = World::new().await;
    let a = lines_with(10, 2, "x");
    w.repo.commit("main", None, &[(FILE, &a)]);
    let commit_a = w
        .repo
        .commit("feature/x", Some("main"), &[(FILE, &a), ("f.txt", b"f\n")]);
    w.repo
        .checkout("feature/x", &[(FILE, &a), ("f.txt", b"f\n")]);
    let pinned = w
        .pin(&w.root().join(FILE), range(2, 2))
        .await
        .expect("pinned");
    assert_eq!(git_pin(&pinned.file), (commit_a, "feature/x".to_owned()));

    w.repo
        .commit("main", None, &[(FILE, &lines_with(10, 2, "main moved"))]);
    assert_eq!(
        read(&pinned.file, FileTrust::Trusted),
        PinnedRead::Pinned {
            bytes: a.clone(),
            changed: Changed::Unchanged
        }
    );
    w.repo.commit(
        "feature/x",
        None,
        &[(FILE, &lines_with(10, 2, "x moved")), ("f.txt", b"f\n")],
    );
    assert_eq!(
        read(&pinned.file, FileTrust::Trusted),
        PinnedRead::Pinned {
            bytes: a.clone(),
            changed: Changed::Edited
        }
    );
    w.repo.delete_branch("feature/x");
    assert_eq!(
        read(&pinned.file, FileTrust::Trusted),
        PinnedRead::Pinned {
            bytes: a,
            changed: Changed::Unknown {
                reason: UnknownReason::BranchGone
            }
        }
    );
}

const LFS_POINTER: &[u8] = b"version https://git-lfs.github.com/spec/v1\noid sha256:4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393\nsize 12345\n";

/// Test 8: a file stored with Git LFS is refused at link; a pin to its blob
/// written by hand reads as unavailable, never as the pointer's text.
#[tokio::test]
async fn a_git_lfs_file_is_refused_at_link_and_never_read_as_its_pointer() {
    let w = World::new().await;
    let commit = w.repo.commit("main", None, &[("big.bin", LFS_POINTER)]);
    w.repo.checkout("main", &[("big.bin", LFS_POINTER)]);
    let err = w
        .pin(&w.root().join("big.bin"), None)
        .await
        .expect_err("refused");
    assert!(err.contains("LfsPointer"), "{err}");
    let direct = AttachmentFile::probe_git(w.root(), &commit, "big.bin", "main", &policy())
        .expect_err("refused");
    assert!(
        matches!(direct, WorkError::Link(LinkError::LfsPointer { .. })),
        "{direct:?}"
    );
    assert_eq!(
        direct.to_string(),
        format!(
            "{} is stored with Git LFS: Hylla can't pin its lines",
            w.root().join("big.bin").display()
        )
    );

    let blob = w.repo.blob_of(&commit, "big.bin");
    let stored = hand_built(&w.repo, "big.bin", &commit, &blob, LFS_POINTER);
    match read(&stored, FileTrust::Trusted) {
        PinnedRead::RevisionUnavailable { reason, .. } => {
            assert_eq!(reason, RevisionReason::LfsPointer);
        }
        other => panic!("the pointer must never be returned as the file: {other:?}"),
    }
}

/// Test 9: with `* text=auto` and CRLF on disk, lines are counted on the
/// committed blob, and lines 3-5 read from it are the disk's lines 3-5
/// without their `\r`.
#[tokio::test]
async fn lines_are_counted_on_the_blob_whatever_the_disks_line_endings() {
    let w = World::new().await;
    let lf = b"l1\nl2\nl3\nl4\nl5\nl6\n";
    let crlf = b"l1\r\nl2\r\nl3\r\nl4\r\nl5\r\nl6\r\n";
    let attrs = b"* text=auto\n";
    w.repo
        .commit("main", None, &[(".gitattributes", attrs), ("t.txt", lf)]);
    w.repo
        .checkout("main", &[(".gitattributes", attrs), ("t.txt", lf)]);
    w.repo.write_file("t.txt", crlf);
    let pinned = w
        .pin(&w.root().join("t.txt"), range(3, 5))
        .await
        .expect("pinned");
    assert_eq!(pinned.lines, hylla_work::line_count(crlf));
    assert!(
        !pinned.uncommitted_edits,
        "a checkout's own line endings are not an uncommitted edit"
    );
    let PinnedRead::Pinned { bytes, .. } = read(&pinned.file, FileTrust::Trusted) else {
        panic!("pinned bytes");
    };
    let pick = |b: &[u8]| -> Vec<String> {
        String::from_utf8(b.to_vec())
            .expect("utf8")
            .lines()
            .skip(2)
            .take(3)
            .map(|l| l.trim_end_matches('\r').to_owned())
            .collect()
    };
    assert_eq!(pick(&bytes), pick(crlf));
    assert_eq!(bytes, lf, "the blob's own line endings");
}

/// T1 at the pin: an untrusted file answers `TrustRequired` before anything
/// is read. The repository is made unreadable; a git read would fail.
#[cfg(unix)]
#[tokio::test]
async fn trust_is_checked_before_the_repository_is_touched() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new().await;
    let a = lines_with(10, 2, "x");
    w.repo.commit("main", None, &[(FILE, &a)]);
    w.repo.checkout("main", &[(FILE, &a)]);
    let pinned = w
        .pin(&w.root().join(FILE), range(2, 2))
        .await
        .expect("pinned");
    std::fs::set_permissions(w.root(), std::fs::Permissions::from_mode(0o000)).expect("chmod");
    let listed = std::fs::read_dir(w.root()).is_ok();
    let outcome = (
        read(&pinned.file, FileTrust::Unknown),
        read(&pinned.file, FileTrust::Denied),
        read(&pinned.file, FileTrust::Trusted),
    );
    std::fs::set_permissions(w.root(), std::fs::Permissions::from_mode(0o755)).expect("restore");
    // Judged on the listing taken while the mode was 000; the check runs
    // after the restore, so a failure here never leaves the folder locked.
    let locked = tempfile::tempdir().expect("tempdir");
    std::fs::set_permissions(locked.path(), std::fs::Permissions::from_mode(0o000)).expect("chmod");
    let enforced = hylla_test_support::file_modes::unreadable_or_skip(
        "trust_is_checked_before_the_repository_is_touched",
        locked.path(),
    );
    std::fs::set_permissions(locked.path(), std::fs::Permissions::from_mode(0o755))
        .expect("restore");
    if !enforced {
        return;
    }
    assert!(!listed, "modes are obeyed here, yet the repository listed");
    assert_eq!(
        outcome.0,
        PinnedRead::TrustRequired {
            trust: FileTrust::Unknown
        }
    );
    assert_eq!(
        outcome.1,
        PinnedRead::TrustRequired {
            trust: FileTrust::Denied
        }
    );
    assert!(
        matches!(outcome.2, PinnedRead::RevisionUnavailable { .. }),
        "control: trusted, the read reaches the unreadable repository: {:?}",
        outcome.2
    );
}

/// T1b, which holds under any user: with `.git` moved away a git read would
/// say "not a repository"; untrusted, the answer is still `TrustRequired`.
#[tokio::test]
async fn trust_is_checked_first_even_with_the_repository_gone() {
    let w = World::new().await;
    let a = lines_with(10, 2, "x");
    w.repo.commit("main", None, &[(FILE, &a)]);
    w.repo.checkout("main", &[(FILE, &a)]);
    let pinned = w
        .pin(&w.root().join(FILE), range(2, 2))
        .await
        .expect("pinned");
    std::fs::rename(w.root().join(".git"), w.root().join("moved-git")).expect("move .git");
    assert_eq!(
        read(&pinned.file, FileTrust::Unknown),
        PinnedRead::TrustRequired {
            trust: FileTrust::Unknown
        }
    );
    assert!(matches!(
        read(&pinned.file, FileTrust::Trusted),
        PinnedRead::RevisionUnavailable {
            reason: RevisionReason::NotAGitRepo,
            ..
        }
    ));
}

/// T1 by count: untrusted, a Git pin's read never even tries to open the
/// repository. Trusted, the same read does, which shows the count sees opens.
#[tokio::test]
async fn an_untrusted_git_pin_never_opens_the_repository() {
    let w = World::new().await;
    let a = lines_with(10, 2, "x");
    w.repo.commit("main", None, &[(FILE, &a)]);
    w.repo.checkout("main", &[(FILE, &a)]);
    let pinned = w
        .pin(&w.root().join(FILE), range(2, 2))
        .await
        .expect("pinned");
    for trust in [FileTrust::Unknown, FileTrust::Denied] {
        let before = git_opens_on_this_thread();
        assert_eq!(
            read(&pinned.file, trust),
            PinnedRead::TrustRequired { trust }
        );
        assert_eq!(
            git_opens_on_this_thread() - before,
            0,
            "{trust:?}: no repository open before trust"
        );
    }
    let before = git_opens_on_this_thread();
    assert!(matches!(
        read(&pinned.file, FileTrust::Trusted),
        PinnedRead::Pinned { .. }
    ));
    assert!(
        git_opens_on_this_thread() > before,
        "control: a trusted read opens the repository, and the count sees it"
    );
}

/// T1 for files pinned by their bytes, in the project and copied in: each is
/// edited, then deleted, so a read of either would answer differently from
/// `TrustRequired`. Trusted, the same reads show it.
#[tokio::test]
async fn an_untrusted_content_pin_reads_nothing_whatever_the_disk() {
    let w = World::new().await;
    w.repo.commit("main", None, &[("a.txt", b"a\n")]);
    w.repo.checkout("main", &[("a.txt", b"a\n")]);
    let notes = w.repo.write_file("docs/notes.md", &lines_with(8, 0, ""));
    let untracked = w.pin(&notes, range(2, 8)).await.expect("untracked");
    assert_eq!(untracked.place, FilePlace::Untracked);
    let outside = w.outside.join("o.md");
    std::fs::write(&outside, lines_with(6, 0, "")).expect("outside");
    let copied = w.pin(&outside, range(1, 6)).await.expect("copied");
    assert_eq!(copied.place, FilePlace::CopiedIn);

    for pinned in [&untracked, &copied] {
        let path = PathBuf::from(pinned.file.path());
        std::fs::write(&path, lines_with(8, 3, "edited")).expect("edit");
        for trust in [FileTrust::Unknown, FileTrust::Denied] {
            assert_eq!(
                read(&pinned.file, trust),
                PinnedRead::TrustRequired { trust }
            );
        }
        assert!(
            matches!(
                read(&pinned.file, FileTrust::Trusted),
                PinnedRead::ContentChanged { .. }
            ),
            "control: trusted, the edit shows"
        );
        std::fs::remove_file(&path).expect("delete");
        for trust in [FileTrust::Unknown, FileTrust::Denied] {
            assert_eq!(
                read(&pinned.file, trust),
                PinnedRead::TrustRequired { trust }
            );
        }
        assert!(
            matches!(
                read(&pinned.file, FileTrust::Trusted),
                PinnedRead::ContentGone { .. }
            ),
            "control: trusted, the delete shows"
        );
    }
}

/// A stored pin whose blob id, or whose size and hash, disagree with what
/// its commit holds is refused as a mismatch, never shown.
#[tokio::test]
async fn a_pin_that_disagrees_with_its_commit_is_refused() {
    let w = World::new().await;
    let a = lines_with(10, 2, "x");
    let commit = w
        .repo
        .commit("main", None, &[(FILE, &a), ("other.txt", b"o\n")]);
    let blob = w.repo.blob_of(&commit, FILE);
    let other = w.repo.blob_of(&commit, "other.txt");

    let right = hand_built(&w.repo, FILE, &commit, &blob, &a);
    assert!(
        matches!(read(&right, FileTrust::Trusted), PinnedRead::Pinned { .. }),
        "control: the record as linked reads"
    );

    let wrong_blob = hand_built(&w.repo, FILE, &commit, &other, &a);
    let err = wrong_blob
        .read_pinned(&policy(), FileTrust::Trusted)
        .expect_err("blob mismatch");
    assert!(
        matches!(err, WorkError::Link(LinkError::PinMismatch { .. })),
        "{err:?}"
    );

    // Same size, other bytes: only the hash can tell.
    let same_size = lines_with(10, 2, "y");
    assert_eq!(same_size.len(), a.len());
    let wrong_hash = hand_built(&w.repo, FILE, &commit, &blob, &same_size);
    let err = wrong_hash
        .read_pinned(&policy(), FileTrust::Trusted)
        .expect_err("hash mismatch");
    assert!(
        matches!(err, WorkError::Link(LinkError::PinMismatch { .. })),
        "{err:?}"
    );
}

/// Lines past the end are refused for a committed file and for one in no
/// commit, counted on the bytes that would be pinned.
#[tokio::test]
async fn lines_past_the_end_are_refused_for_committed_and_untracked_files() {
    let w = World::new().await;
    let a = lines_with(10, 2, "x");
    w.repo.commit("main", None, &[(FILE, &a)]);
    w.repo.checkout("main", &[(FILE, &a)]);
    let notes = w.repo.write_file("docs/notes.md", &lines_with(8, 0, ""));
    for (path, lines) in [(w.root().join(FILE), 10_u32), (notes, 8)] {
        assert!(
            w.pin_typed(&path, range(1, lines), "main").await.is_ok(),
            "control: the last line is in range"
        );
        let err = w
            .pin_typed(&path, range(2, lines + 1), "main")
            .await
            .expect_err("past the end");
        assert!(
            matches!(
                &err,
                NewFileError::Work(WorkError::Link(LinkError::LinesOutOfRange { lines: l, .. }))
                    if *l == u64::from(lines)
            ),
            "{}: {err:?}",
            path.display()
        );
    }
}

/// DL-651 item 1: a committed file with uncommitted edits is pinned to the
/// commit, and the pin says the edits are not in it. A `HEAD` on no branch
/// records the fallback branch, and says so.
#[tokio::test]
async fn a_link_says_when_edits_are_left_out_and_when_the_branch_is_a_fallback() {
    let w = World::new().await;
    let a = lines_with(10, 2, "x");
    let commit = w.repo.commit("main", None, &[(FILE, &a)]);
    w.repo.checkout("main", &[(FILE, &a)]);
    let path = w.root().join(FILE);

    let clean = w
        .pin_typed(&path, range(2, 2), "declared")
        .await
        .expect("clean");
    assert!(!clean.uncommitted_edits);
    assert!(!clean.branch_is_fallback);
    assert_eq!(git_pin(&clean.file), (commit.clone(), "main".to_owned()));

    w.repo.write_file(FILE, &lines_with(12, 2, "edited"));
    let edited = w
        .pin_typed(&path, range(2, 2), "declared")
        .await
        .expect("edited");
    assert_eq!(edited.place, FilePlace::Committed);
    assert!(edited.uncommitted_edits, "the edits are not in the link");
    assert_eq!(edited.lines, 10, "the commit's lines, not the disk's");
    assert_eq!(edited.file.sha256(), clean.file.sha256());

    std::fs::write(w.root().join(".git/HEAD"), format!("{commit}\n")).expect("detach");
    let detached = w
        .pin_typed(&path, range(2, 2), "declared")
        .await
        .expect("detached");
    assert!(detached.branch_is_fallback);
    assert_eq!(git_pin(&detached.file), (commit, "declared".to_owned()));
    // With no branch named, a committed file on a detached HEAD has nothing
    // to compare "changed since" with, so the link is refused, not guessed.
    let unnamed = pin_file(
        &w.work,
        &w.settings,
        w.project(),
        path.to_str().expect("utf8"),
        range(2, 2),
        None,
    )
    .await;
    assert!(
        matches!(
            unnamed,
            Err(NewFileError::Work(WorkError::Link(
                LinkError::NoBranch { .. }
            )))
        ),
        "{unnamed:?}"
    );

    let notes = w.repo.write_file("docs/notes.md", &lines_with(8, 0, ""));
    let untracked = w
        .pin_typed(&notes, None, "declared")
        .await
        .expect("untracked");
    assert!(!untracked.uncommitted_edits);
    assert!(!untracked.branch_is_fallback);
    // An untracked file is pinned by its bytes, so it needs no branch.
    let bytes_only = pin_file(
        &w.work,
        &w.settings,
        w.project(),
        notes.to_str().expect("utf8"),
        None,
        None,
    )
    .await
    .expect("an untracked file needs no branch");
    assert_eq!(bytes_only.place, FilePlace::Untracked);
}

/// A record written before pins existed decodes unchanged and writes back
/// without one; an attachment no link pinned is not read by a pin.
#[test]
fn an_unpinned_record_round_trips_and_is_not_read_by_a_pin() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "x").expect("write");
    let file = AttachmentFile::probe(&path, None, &policy()).expect("probe");
    let json = serde_json::to_value(&file).expect("json");
    assert!(json.get("pinned").is_none(), "{json}");
    let back: AttachmentFile = serde_json::from_value(json).expect("decode");
    assert_eq!(back, file);
    assert!(matches!(
        file.read_pinned(&policy(), FileTrust::Trusted),
        Err(WorkError::Link(LinkError::NotPinned { .. }))
    ));
}
