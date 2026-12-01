//! The release side of an ingest: the committed snapshot it takes, and the
//! snapshot↔version mapping it publishes beside the graph head.
//!
//! Every host (the command line, MCP and the front end) takes these from here,
//! so one ingest of one artifact lands on the same band and records the same
//! release whichever host started it.

use std::collections::HashSet;

use camino::Utf8Path;
use hylla_model::{ArtifactRef, ModelError, ReleaseStamp, Snapshot};
use hylla_storage::{SnapshotVersion, Storage, StorageError};

use crate::git::{CommitDates, CommitProvenance, GitError, head_provenance, open_worktree};

/// Why [`next_committed_snapshot`] could not name a snapshot. Each host maps
/// it into its own error type.
#[derive(Debug, thiserror::Error)]
pub enum NextSnapshotError {
    /// Reading the artifact's latest committed band failed.
    #[error(transparent)]
    Storage(StorageError),
    /// The next band does not fit a snapshot.
    #[error(transparent)]
    Snapshot(ModelError),
}

/// Next COMMITTED ingest snapshot for `artifact`: band `N+1` where `N` is the
/// artifact's currently-recorded max committed band, or band `1` for a first
/// ingest (no artifact row yet). Repeat ingests advance by exactly one dense
/// band, so no ingest writes a raw sub-`SCALE` band-0 snapshot that a GDD edit
/// or a reconcile sweep would treat as working-band residue. Fail-loud on any
/// storage read error or band overflow; never a coerced snapshot. The result is
/// strictly forward of `latest_version`, so the pipeline's own forward-only
/// guard always admits it.
///
/// # Errors
/// [`NextSnapshotError::Storage`] when the artifact read fails for any reason
/// but a missing artifact; [`NextSnapshotError::Snapshot`] when the next band
/// overflows or is negative.
pub async fn next_committed_snapshot<S>(
    storage: &S,
    artifact: &ArtifactRef,
) -> Result<Snapshot, NextSnapshotError>
where
    S: Storage + ?Sized,
{
    let next = match storage.get_artifact(artifact).await {
        Ok(meta) => meta.latest_version.next_committed(),
        Err(StorageError::ArtifactNotFound(_)) => Snapshot::committed(1),
        Err(other) => return Err(NextSnapshotError::Storage(other)),
    };
    next.map_err(NextSnapshotError::Snapshot)
}

/// The snapshot↔version mapping a git-aware ingest of `repo` publishes, or
/// `None` when there is no release identity to claim.
///
/// A non-git root carries no provenance.
///
/// # Errors
/// Any [`GitError`] but [`GitError::NotAGitRepo`], before any write.
pub fn release_mapping(
    snapshot: Snapshot,
    repo: &Utf8Path,
    release_version: Option<i64>,
    release_label: Option<String>,
) -> Result<Option<SnapshotVersion>, GitError> {
    let provenance = match head_provenance(repo) {
        Ok(prov) => Some(prov),
        Err(GitError::NotAGitRepo { .. }) => None,
        Err(other) => return Err(other),
    };
    Ok(build_release_mapping(
        snapshot,
        release_version,
        release_label,
        provenance.as_ref(),
    ))
}

/// Composes the write-once snapshot↔version mapping row (pure, no I/O), or
/// `None` when there is no release identity to claim (a non-git ingest with no
/// `--release-version`/`--release-label`).
///
/// SCHEME-TAGGED `version` ([`ReleaseStamp`]). The recorded release
/// value is one of two scheme-tagged encodings, chosen by precedence:
/// - EXPLICIT `--release-version` ⇒ a `SemverBitpack` stamp of the value the
///   caller has already bit-packed. An explicit release WINS even on a git repo, so the git ordinal is
///   NOT recorded — only `git_hash` rides along as raw provenance.
/// - AUTO-GIT (git provenance present, no explicit release) ⇒ a `GitOrdinal`
///   stamp of the HEAD first-parent `ordinal`. The ordinal is a first-class
///   range-queryable version WITHIN the `GitOrdinal` scheme; the persisted
///   per-row `scheme` discriminator keeps it from ever cross-comparing against
///   a `SemverBitpack` value: the release resolver folds only the rows of the
///   scheme it was asked for, so an ordinal and a semver are never ordered
///   against each other, and the ordinal need not be dropped to avoid that.
/// - NO provenance + no explicit release ⇒ `version: None` (a label-only row, or
///   nothing to claim).
#[must_use]
pub fn build_release_mapping(
    snapshot: Snapshot,
    release_version: Option<i64>,
    release_label: Option<String>,
    provenance: Option<&CommitProvenance>,
) -> Option<SnapshotVersion> {
    let git_hash = provenance.map(|p| p.hash.clone());
    // Precedence and recording. An explicit `--release-version` WINS as
    // a `SemverBitpack` stamp (the git ordinal, if any, is dropped — only its
    // `git_hash` is kept below). With no explicit release, an auto-git ingest
    // stamps the HEAD first-parent `ordinal` as a `GitOrdinal` release value; its
    // scheme tag keeps it range-queryable WITHIN its own scheme, never cross-
    // compared against a `SemverBitpack` value. A non-git ingest (no provenance)
    // with no explicit release has no version to claim.
    let version = match (release_version, provenance) {
        (Some(packed), _) => Some(ReleaseStamp::semver_bitpack(packed)),
        (None, Some(prov)) => Some(ReleaseStamp::git_ordinal(prov.ordinal)),
        (None, None) => None,
    };
    if version.is_none() && release_label.is_none() && git_hash.is_none() {
        return None;
    }
    Some(SnapshotVersion {
        snapshot,
        version,
        label: release_label,
        git_hash,
    })
}

/// The mapping an ingest with an explicit release and nothing else publishes:
/// the release stamp alone, with no label and no git hash.
#[must_use]
pub fn exact_release_mapping(snapshot: Snapshot, release: ReleaseStamp) -> SnapshotVersion {
    SnapshotVersion {
        snapshot,
        version: Some(release),
        label: None,
        git_hash: None,
    }
}

/// True when `mapping` is exactly what [`exact_release_mapping`] builds for
/// `release`, whatever its snapshot.
#[must_use]
pub fn release_matches(mapping: &SnapshotVersion, release: ReleaseStamp) -> bool {
    mapping.version == Some(release) && mapping.label.is_none() && mapping.git_hash.is_none()
}

/// Where the commit a branch names stands against the commits already
/// ingested on that branch line, judged by first-parent lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ancestry {
    /// No recorded mapping names a commit, the root is not a git work tree,
    /// or the newest ingested commit is on the tip's first-parent line.
    Follows,
    /// The tip is on the newest ingested commit's first-parent line, below it.
    Older {
        /// The commit the branch names.
        tip: String,
        /// The newest commit ingested on the branch line.
        newest: String,
    },
    /// The tip's history holds the newest ingested commit only through a
    /// merged side: the tip came from a side line, not from that commit.
    Side {
        /// The commit the branch names.
        tip: String,
        /// The newest commit ingested on the branch line.
        newest: String,
    },
    /// The tip's history no longer holds the newest ingested commit: the
    /// branch was amended, rebased or reset past it.
    Rewritten {
        /// The commit the branch names.
        tip: String,
        /// Every ingested commit off the tip's first-parent line, in the
        /// order they were ingested.
        lost: Vec<String>,
    },
}

/// Where `branch`'s tip in `root` stands against the commits `recorded` names
/// for its branch line. Reads no git when no recorded row names a commit.
///
/// # Errors
/// Any [`GitError`] but [`GitError::NotAGitRepo`], a shallow clone included:
/// a cut history cannot say which line a commit is on.
pub fn ancestry(
    root: &Utf8Path,
    branch: &str,
    recorded: &[SnapshotVersion],
) -> Result<Ancestry, GitError> {
    let Some(newest) = recorded
        .iter()
        .filter(|row| row.git_hash.is_some())
        .max_by_key(|row| row.snapshot)
        .and_then(|row| row.git_hash.as_deref())
    else {
        return Ok(Ancestry::Follows);
    };
    let mut dates = match CommitDates::open(root) {
        Ok(dates) => dates,
        Err(GitError::NotAGitRepo { .. }) => return Ok(Ancestry::Follows),
        Err(other) => return Err(other),
    };
    let line = dates.first_parent_dates(&format!("refs/heads/{branch}"))?;
    let on_line: HashSet<&str> = line.iter().map(|commit| commit.hash.as_str()).collect();
    if on_line.contains(newest) {
        return Ok(Ancestry::Follows);
    }
    let tip = line
        .last()
        .expect("a first-parent line holds its tip")
        .hash
        .clone();

    let git = open_worktree(root)?;
    let held = gix::ObjectId::from_hex(newest.as_bytes())
        .ok()
        .filter(|id| git.has_object(id));
    if let Some(newest_id) = held {
        if dates.is_on_first_parent_line(newest, &tip)? {
            return Ok(Ancestry::Older {
                tip,
                newest: newest.to_owned(),
            });
        }
        if reaches(&git, &tip, newest_id)? {
            return Ok(Ancestry::Side {
                tip,
                newest: newest.to_owned(),
            });
        }
    }

    let mut ingested: Vec<&SnapshotVersion> = recorded.iter().collect();
    ingested.sort_by_key(|row| row.snapshot);
    let mut lost: Vec<String> = Vec::new();
    for hash in ingested.iter().filter_map(|row| row.git_hash.as_deref()) {
        if !on_line.contains(hash) && !lost.iter().any(|seen| seen == hash) {
            lost.push(hash.to_owned());
        }
    }
    Ok(Ancestry::Rewritten { tip, lost })
}

/// Whether `wanted` is in the history of `tip`, through any parent.
fn reaches(git: &gix::Repository, tip: &str, wanted: gix::ObjectId) -> Result<bool, GitError> {
    let walk_failed = |cause: &dyn std::fmt::Display| GitError::Command {
        args: format!("rev-walk {tip}"),
        code: None,
        stderr: cause.to_string(),
    };
    let tip = gix::ObjectId::from_hex(tip.as_bytes()).map_err(|e| walk_failed(&e))?;
    let walk = git.rev_walk([tip]).all().map_err(|e| walk_failed(&e))?;
    for info in walk {
        if info.map_err(|e| walk_failed(&e))?.id == wanted {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    use hylla_model::Version;
    use hylla_storage::ArtifactMeta;
    use hylla_storage_sqlite::SqliteStorage;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/release", "main").unwrap()
    }

    /// A work tree on `main` whose commits are written by hand, so a test
    /// shapes any history and moves the branch anywhere.
    struct History {
        _dir: tempfile::TempDir,
        root: camino::Utf8PathBuf,
        repo: gix::Repository,
        clock: i64,
    }

    impl History {
        fn new() -> Self {
            let dir = tempfile::TempDir::new().unwrap();
            let root = camino::Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
            let repo = gix::init(root.as_std_path()).unwrap();
            std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
            Self {
                _dir: dir,
                root,
                repo,
                clock: 1_700_000_000,
            }
        }

        /// A new commit with `parents`, each one a second later than the last.
        fn commit(&mut self, parents: &[gix::ObjectId]) -> gix::ObjectId {
            self.clock += 1;
            let who = gix::actor::Signature {
                name: "T".into(),
                email: "t@t.test".into(),
                time: gix::date::Time {
                    seconds: self.clock,
                    offset: 0,
                },
            };
            let tree = self
                .repo
                .write_object(gix::objs::Tree::empty())
                .unwrap()
                .detach();
            let commit = gix::objs::Commit {
                message: format!("at {}", self.clock).into(),
                tree,
                author: who.clone(),
                committer: who,
                encoding: None,
                parents: parents.iter().copied().collect(),
                extra_headers: Vec::new(),
            };
            self.repo.write_object(&commit).unwrap().detach()
        }

        /// Points `main` at `tip`, whatever it pointed at before.
        fn main_at(&self, tip: gix::ObjectId) {
            self.repo
                .reference(
                    "refs/heads/main",
                    tip,
                    gix::refs::transaction::PreviousValue::Any,
                    "test",
                )
                .unwrap();
        }

        fn ancestry(&self, recorded: &[SnapshotVersion]) -> Ancestry {
            ancestry(&self.root, "main", recorded).unwrap()
        }
    }

    /// The rows an ingest of each commit in turn records, band 1 first.
    fn ingested(commits: &[gix::ObjectId]) -> Vec<SnapshotVersion> {
        commits
            .iter()
            .zip(1..)
            .map(|(commit, band)| SnapshotVersion {
                snapshot: Snapshot::committed(band).unwrap(),
                version: None,
                label: None,
                git_hash: Some(commit.to_string()),
            })
            .collect()
    }

    /// A commit after the newest ingested one on its first-parent line
    /// follows it, a merge whose first parent is that line included.
    #[test]
    fn a_descendant_on_the_first_parent_line_follows() {
        let mut h = History::new();
        let c1 = h.commit(&[]);
        let c2 = h.commit(&[c1]);
        let side = h.commit(&[c1]);
        let merge = h.commit(&[c2, side]);
        let c3 = h.commit(&[merge]);
        h.main_at(c3);
        for recorded in [ingested(&[c1]), ingested(&[c1, c2]), ingested(&[c3])] {
            assert_eq!(h.ancestry(&recorded), Ancestry::Follows, "{recorded:?}");
        }
    }

    /// With no recorded commit there is nothing to follow, and no git is read:
    /// a root that is no repository at all follows too.
    #[test]
    fn nothing_recorded_or_no_repository_follows() {
        let mut h = History::new();
        let c1 = h.commit(&[]);
        h.main_at(c1);
        let unhashed = SnapshotVersion {
            git_hash: None,
            ..ingested(&[c1])[0].clone()
        };
        assert_eq!(h.ancestry(&[]), Ancestry::Follows);
        assert_eq!(h.ancestry(&[unhashed]), Ancestry::Follows);
        let plain = tempfile::TempDir::new().unwrap();
        let plain = camino::Utf8Path::from_path(plain.path()).unwrap();
        assert_eq!(
            ancestry(plain, "main", &ingested(&[c1])).unwrap(),
            Ancestry::Follows
        );
    }

    /// A tip that reaches the newest ingested commit only through a merge's
    /// second parent came from a side line, and is named.
    #[test]
    fn a_side_commit_is_named() {
        let mut h = History::new();
        let c1 = h.commit(&[]);
        let c2 = h.commit(&[c1]);
        let feature = h.commit(&[c1]);
        let merged_in = h.commit(&[feature, c2]);
        h.main_at(merged_in);
        assert_eq!(
            h.ancestry(&ingested(&[c1, c2])),
            Ancestry::Side {
                tip: merged_in.to_string(),
                newest: c2.to_string(),
            }
        );
    }

    /// An amended or rebased tip names every ingested commit that left its
    /// first-parent line, in the order they were ingested.
    #[test]
    fn an_amended_tip_names_the_lost_commits() {
        let mut h = History::new();
        let c1 = h.commit(&[]);
        let c2 = h.commit(&[c1]);
        let c3 = h.commit(&[c2]);
        let amended = h.commit(&[c1]);
        h.main_at(amended);
        assert_eq!(
            h.ancestry(&ingested(&[c1, c2, c3])),
            Ancestry::Rewritten {
                tip: amended.to_string(),
                lost: vec![c2.to_string(), c3.to_string()],
            }
        );
    }

    /// An ingested commit this repository no longer holds has left the line.
    #[test]
    fn an_ingested_commit_the_repository_no_longer_holds_is_lost() {
        let mut h = History::new();
        let c1 = h.commit(&[]);
        h.main_at(c1);
        let gone = "0123456789abcdef0123456789abcdef01234567".to_owned();
        let mut recorded = ingested(&[c1]);
        recorded.push(SnapshotVersion {
            snapshot: Snapshot::committed(2).unwrap(),
            version: None,
            label: None,
            git_hash: Some(gone.clone()),
        });
        assert_eq!(
            h.ancestry(&recorded),
            Ancestry::Rewritten {
                tip: c1.to_string(),
                lost: vec![gone],
            }
        );
    }

    /// A tip below the newest ingested commit on its own line is older.
    #[test]
    fn an_older_ancestor_is_older() {
        let mut h = History::new();
        let c1 = h.commit(&[]);
        let c2 = h.commit(&[c1]);
        let c3 = h.commit(&[c2]);
        h.main_at(c1);
        assert_eq!(
            h.ancestry(&ingested(&[c3])),
            Ancestry::Older {
                tip: c1.to_string(),
                newest: c3.to_string(),
            }
        );
    }

    /// A first ingest finds no artifact row and takes band 1.
    #[tokio::test]
    async fn first_ingest_takes_band_one() {
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        let snapshot = next_committed_snapshot(&storage, &artifact())
            .await
            .unwrap();
        assert_eq!(snapshot, Snapshot::committed(1).unwrap());
    }

    /// A repeat ingest takes the band after the artifact's recorded one.
    #[tokio::test]
    async fn repeat_ingest_takes_the_next_band() {
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        Storage::upsert_artifact(
            &storage,
            &artifact(),
            &ArtifactMeta {
                display_name: "release".to_string(),
                latest_version: Snapshot::committed(4).unwrap(),
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .unwrap();
        let snapshot = next_committed_snapshot(&storage, &artifact())
            .await
            .unwrap();
        assert_eq!(snapshot, Snapshot::committed(5).unwrap());
    }

    /// A read that fails for any reason but a missing artifact is an error,
    /// never band 1: a database with no schema cannot answer the read.
    #[tokio::test]
    async fn a_failed_artifact_read_is_a_storage_error_never_band_one() {
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        let got = next_committed_snapshot(&storage, &artifact()).await;
        assert!(
            matches!(
                got,
                Err(NextSnapshotError::Storage(ref err))
                    if !matches!(err, StorageError::ArtifactNotFound(_))
            ),
            "a failed read is refused: {got:?}"
        );
    }

    /// An AUTO-GIT ingest (git provenance present, NO explicit
    /// `--release-version`) records the first-parent `ordinal` as a `GitOrdinal`
    /// [`ReleaseStamp`] AND keeps `git_hash`. A synthetic [`CommitProvenance`]
    /// stands in for `head_provenance`, so the version choice is tested with no
    /// git fixture.
    #[test]
    fn auto_git_ingest_records_git_ordinal_stamp_keeping_git_hash() {
        let prov = CommitProvenance {
            ordinal: 42,
            hash: "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef".to_string(),
        };
        let mapping = build_release_mapping(
            Snapshot::committed(1).unwrap(),
            None, // no explicit --release-version
            None, // no --release-label
            Some(&prov),
        )
        .expect("git provenance ⇒ a row is recorded");
        assert_eq!(
            mapping.version,
            Some(ReleaseStamp::git_ordinal(42)),
            "auto git ordinal is recorded as a GitOrdinal-scheme release value"
        );
        assert_eq!(
            mapping.version.map(|s| s.scheme),
            Some(hylla_model::VersionScheme::GitOrdinal),
            "the stamp's scheme discriminator is GitOrdinal, never SemverBitpack"
        );
        assert_eq!(
            mapping.git_hash.as_deref(),
            Some("deadbeefdeadbeefdeadbeefdeadbeefdeadbeef"),
            "git_hash is kept alongside the ordinal as raw provenance"
        );
        assert_eq!(mapping.label, None);
    }

    /// Label-only ON a git repo: no `--release-version` but a
    /// `--release-label` present with git provenance still records the
    /// `GitOrdinal` ordinal stamp (the commit IS a real release position),
    /// carrying the order-neutral label. Distinguishes the git label-only path
    /// (ordinal recorded) from the NON-git label-only path (version None), which
    /// `non_git_label_only_records_no_version` locks.
    #[test]
    fn auto_git_label_only_still_records_ordinal_stamp() {
        let prov = CommitProvenance {
            ordinal: 5,
            hash: "0011223344556677889900112233445566778899".to_string(),
        };
        let mapping = build_release_mapping(
            Snapshot::committed(2).unwrap(),
            None,
            Some("rc.1".to_string()),
            Some(&prov),
        )
        .expect("git provenance ⇒ a row");
        assert_eq!(mapping.version, Some(ReleaseStamp::git_ordinal(5)));
        assert_eq!(mapping.label.as_deref(), Some("rc.1"));
        assert_eq!(
            mapping.git_hash.as_deref(),
            Some("0011223344556677889900112233445566778899")
        );
    }

    /// Precedence: an EXPLICIT `--release-version` (already bit-packed) WINS
    /// even with git provenance present — a `SemverBitpack` stamp is recorded, the
    /// git ordinal is DROPPED (never leaks into the value under either scheme),
    /// the hash still kept. Records byte-identically to the model bit-pack.
    #[test]
    fn explicit_release_version_wins_precedence_dropping_ordinal_keeping_hash() {
        let prov = CommitProvenance {
            ordinal: 7,
            hash: "cafebabecafebabecafebabecafebabecafebabe".to_string(),
        };
        let packed = Version::from_semver(1, 2, 3).unwrap().value();
        let mapping = build_release_mapping(
            Snapshot::committed(1).unwrap(),
            Some(packed),
            None,
            Some(&prov),
        )
        .expect("explicit release ⇒ a row");
        assert_eq!(
            mapping.version,
            Some(ReleaseStamp::semver_bitpack(packed)),
            "explicit bit-packed semver is the recorded value (SemverBitpack scheme)"
        );
        assert_eq!(
            mapping.version.map(|s| s.scheme),
            Some(hylla_model::VersionScheme::SemverBitpack),
            "explicit release records SemverBitpack, never GitOrdinal"
        );
        assert_ne!(
            mapping.version.map(|s| s.value),
            Some(prov.ordinal),
            "the git ordinal (7) is dropped, never recorded as the value"
        );
        assert_eq!(
            mapping.git_hash.as_deref(),
            Some("cafebabecafebabecafebabecafebabecafebabe"),
            "hash still recorded alongside the explicit version"
        );
    }

    /// A non-git ingest with no release flags claims NOTHING → no row composed.
    #[test]
    fn non_git_no_flags_composes_no_mapping_row() {
        assert!(
            build_release_mapping(Snapshot::committed(1).unwrap(), None, None, None).is_none(),
            "nothing to claim ⇒ no row"
        );
    }

    /// A label with no git provenance and no explicit release records the
    /// label alone, with no version and no hash.
    #[test]
    fn non_git_label_only_records_no_version() {
        let mapping = build_release_mapping(
            Snapshot::committed(3).unwrap(),
            None,
            Some("rc.1".to_string()),
            None,
        )
        .expect("a label is something to claim");
        assert_eq!(mapping.snapshot, Snapshot::committed(3).unwrap());
        assert_eq!(mapping.version, None);
        assert_eq!(mapping.label.as_deref(), Some("rc.1"));
        assert_eq!(mapping.git_hash, None);
    }

    /// The exact mapping carries the release stamp alone, and
    /// `release_matches` accepts exactly that shape at any snapshot.
    #[test]
    fn exact_release_mapping_is_the_shape_release_matches_accepts() {
        let release = ReleaseStamp::semver(Version::from_semver(1, 2, 3).unwrap());
        let mapping = exact_release_mapping(Snapshot::committed(2).unwrap(), release);
        assert_eq!(
            mapping,
            SnapshotVersion {
                snapshot: Snapshot::committed(2).unwrap(),
                version: Some(release),
                label: None,
                git_hash: None,
            }
        );
        assert!(release_matches(&mapping, release));
        let elsewhere = exact_release_mapping(Snapshot::committed(9).unwrap(), release);
        assert!(
            release_matches(&elsewhere, release),
            "the snapshot is not compared"
        );

        let other = ReleaseStamp::semver(Version::from_semver(1, 2, 4).unwrap());
        assert!(!release_matches(&mapping, other), "another release");
        let labelled = SnapshotVersion {
            label: Some("rc.1".to_string()),
            ..mapping.clone()
        };
        assert!(!release_matches(&labelled, release), "a label");
        let hashed = SnapshotVersion {
            git_hash: Some("cafe".to_string()),
            ..mapping.clone()
        };
        assert!(!release_matches(&hashed, release), "a git hash");
        let unversioned = SnapshotVersion {
            version: None,
            ..mapping
        };
        assert!(!release_matches(&unversioned, release), "no version");
    }
}
