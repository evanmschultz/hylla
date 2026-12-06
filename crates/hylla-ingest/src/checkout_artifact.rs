//! The artifact an ingest of a checkout stores under: the repository's id,
//! the same from every worktree of it, unless the caller names the id, and
//! always the branch the checkout has checked out. No caller names the branch.
//!
//! Reading git is the slow edge: it sits behind [`CheckoutReader`], and the
//! logic is tested with a small fake of it. A folder that is not a git
//! repository is stored under its real path, the home folder written as `~`,
//! and the branch [`NON_GIT_BRANCH`].

use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{ArtifactRef, ModelError};
use thiserror::Error;

use crate::git::{CheckedOut, GitError};
use crate::repository_id::{GitFolder, RepositoryId, RepositoryIdError, local_id, repository_id};

/// The branch a folder that is not a git repository is stored under.
pub const NON_GIT_BRANCH: &str = "main";

/// Why no artifact could be named for a checkout. Callers match the variant.
#[derive(Debug, Error)]
pub enum CheckoutArtifactError {
    /// `HEAD` names a commit, not a branch.
    #[error(
        "ingest refused: the checkout at {root} is on no branch (HEAD is detached at `{commit}`); check a branch out and ingest again"
    )]
    DetachedHead {
        /// The checkout.
        root: Utf8PathBuf,
        /// The commit `HEAD` names.
        commit: String,
    },
    /// `HEAD` names a ref that is not a local branch.
    #[error(
        "ingest refused: the checkout at {root} is on no branch (HEAD names `{reference}`); check a branch out and ingest again"
    )]
    NotOnABranch {
        /// The checkout.
        root: Utf8PathBuf,
        /// The full name of the ref `HEAD` names.
        reference: String,
    },
    /// The repository's id could not be read, and the caller named no
    /// artifact.
    #[error("ingest refused: cannot name the repository at {root}: {source}")]
    Repository {
        /// The checkout.
        root: Utf8PathBuf,
        /// Why.
        #[source]
        source: RepositoryIdError,
    },
    /// The checked-out branch could not be read.
    #[error("ingest refused: cannot read the branch checked out at {root}: {source}")]
    Git {
        /// The checkout.
        root: Utf8PathBuf,
        /// Why.
        #[source]
        source: GitError,
    },
    /// The folder holds a `.git`, but git will not open it, so the branch it
    /// has checked out cannot be read.
    #[error("ingest refused: {root} holds a .git that git will not open: {source}")]
    GitUnopenable {
        /// The checkout.
        root: Utf8PathBuf,
        /// Why.
        #[source]
        source: GitError,
    },
    /// The real path of a folder that is not a git repository, its id,
    /// cannot be read, and the caller named no artifact.
    #[error(
        "ingest refused: cannot read the real path of the folder {root} to store it under ({cause}); name the artifact"
    )]
    RealPathUnreadable {
        /// The folder.
        root: Utf8PathBuf,
        /// Why, for the operator.
        cause: String,
    },
    /// The artifact id or branch, named or read, is not a valid one.
    #[error(transparent)]
    Invalid(#[from] ModelError),
    /// An older client sent a branch other than the one the checkout has
    /// checked out. The branch is never named at ingest, so this is refused
    /// rather than stored under either branch.
    #[error(
        "ingest refused: the request names the branch `{sent}`, but an ingest of {root} is stored under the branch it has checked out, `{checked_out}` (`main` for a folder outside git); leave the branch out of the request"
    )]
    SentBranchDiffers {
        /// The checkout.
        root: Utf8PathBuf,
        /// The branch the request sent.
        sent: String,
        /// The branch the checkout has checked out.
        checked_out: String,
    },
}

/// Where a checkout's repository id and checked-out branch are read.
/// [`GitCheckout`] reads the real git folder; a logic test hands in a fake.
pub trait CheckoutReader {
    /// The id of the repository `root` is a checkout of.
    ///
    /// # Errors
    /// [`RepositoryIdError::NotAGitRepo`] when `root` is not a checkout,
    /// and whatever reading the git folder fails with.
    fn repository_id(&self, root: &Utf8Path) -> Result<RepositoryId, RepositoryIdError>;

    /// What `HEAD` names in `root`.
    ///
    /// # Errors
    /// [`GitError::NotAGitRepo`] when `root` is not a checkout, and
    /// whatever reading `HEAD` fails with.
    fn checked_out(&self, root: &Utf8Path) -> Result<CheckedOut, GitError>;

    /// Whether `root` holds a `.git`, a file or a folder.
    fn holds_dot_git(&self, root: &Utf8Path) -> bool;

    /// The real path of `root`: absolute, with every `.`, `..` and symbolic
    /// link resolved, and the home folder written as `~`.
    ///
    /// # Errors
    /// The cause, for the operator, when the path cannot be read.
    fn local_path(&self, root: &Utf8Path) -> Result<String, String>;
}

/// Reads a real checkout: [`GitFolder`] and [`crate::git::checked_out_branch`].
#[derive(Debug, Clone, Copy, Default)]
pub struct GitCheckout;

impl CheckoutReader for GitCheckout {
    fn repository_id(&self, root: &Utf8Path) -> Result<RepositoryId, RepositoryIdError> {
        repository_id(&GitFolder::find(root)?)
    }

    fn checked_out(&self, root: &Utf8Path) -> Result<CheckedOut, GitError> {
        crate::git::checked_out_branch(root)
    }

    fn holds_dot_git(&self, root: &Utf8Path) -> bool {
        std::fs::symlink_metadata(root.join(".git")).is_ok()
    }

    fn local_path(&self, root: &Utf8Path) -> Result<String, String> {
        local_id(root)
    }
}

/// The artifact an ingest of the checkout at `root` stores under. A named
/// `artifact_id` wins; left out, it is the repository's id from
/// [`repository_id`]: its `origin` made uniform, else its main checkout's
/// real path, the same from every worktree. The branch is always what
/// `HEAD` names, so each worktree is a branch of that one artifact. A folder with
/// no `.git` gives its real path (the home folder written as `~`) and
/// [`NON_GIT_BRANCH`].
///
/// # Errors
/// [`CheckoutArtifactError::DetachedHead`] or
/// [`CheckoutArtifactError::NotOnABranch`] when `HEAD` names no local
/// branch; [`CheckoutArtifactError::GitUnopenable`] when the folder holds a
/// `.git` git will not open; the other variants when a value cannot be read,
/// or is not valid.
pub fn checkout_artifact(
    reader: &impl CheckoutReader,
    root: &Utf8Path,
    artifact_id: Option<&str>,
) -> Result<ArtifactRef, CheckoutArtifactError> {
    let artifact_id = match artifact_id {
        Some(named) => named.to_owned(),
        None => match reader.repository_id(root) {
            Ok(id) => id.as_str().to_owned(),
            Err(RepositoryIdError::NotAGitRepo { .. }) => {
                reader.local_path(root).map_err(|cause| {
                    CheckoutArtifactError::RealPathUnreadable {
                        root: root.to_owned(),
                        cause,
                    }
                })?
            }
            Err(source) => {
                return Err(CheckoutArtifactError::Repository {
                    root: root.to_owned(),
                    source,
                });
            }
        },
    };
    let branch = match reader.checked_out(root) {
        Ok(CheckedOut::Branch(name)) => name,
        Ok(CheckedOut::Detached { commit }) => {
            return Err(CheckoutArtifactError::DetachedHead {
                root: root.to_owned(),
                commit,
            });
        }
        Ok(CheckedOut::OtherRef(reference)) => {
            return Err(CheckoutArtifactError::NotOnABranch {
                root: root.to_owned(),
                reference,
            });
        }
        Err(source @ GitError::NotAGitRepo { .. }) => {
            if reader.holds_dot_git(root) {
                return Err(CheckoutArtifactError::GitUnopenable {
                    root: root.to_owned(),
                    source,
                });
            }
            NON_GIT_BRANCH.to_owned()
        }
        Err(source) => {
            return Err(CheckoutArtifactError::Git {
                root: root.to_owned(),
                source,
            });
        }
    };
    Ok(ArtifactRef::new(artifact_id, branch)?)
}

/// The artifact an ingest request for the checkout at `root` stores under:
/// [`checkout_artifact()`], with `sent_branch`, a branch an older client still
/// sends, checked against the branch read. Left out or equal, the sent branch
/// changes nothing.
///
/// # Errors
/// Every error of [`checkout_artifact()`], which comes first, so a checkout on
/// no branch is refused as such; then
/// [`CheckoutArtifactError::SentBranchDiffers`] when the sent branch names
/// another branch.
pub fn artifact_for_ingest(
    reader: &impl CheckoutReader,
    root: &Utf8Path,
    artifact_id: Option<&str>,
    sent_branch: Option<&str>,
) -> Result<ArtifactRef, CheckoutArtifactError> {
    let artifact = checkout_artifact(reader, root, artifact_id)?;
    check_sent_branch(&artifact, root, sent_branch)?;
    Ok(artifact)
}

/// Refuses `sent` when it names a branch other than `artifact`'s.
fn check_sent_branch(
    artifact: &ArtifactRef,
    root: &Utf8Path,
    sent: Option<&str>,
) -> Result<(), CheckoutArtifactError> {
    match sent {
        Some(sent) if sent != artifact.branch.as_str() => {
            Err(CheckoutArtifactError::SentBranchDiffers {
                root: root.to_owned(),
                sent: sent.to_owned(),
                checked_out: artifact.branch.to_string(),
            })
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hand-written [`CheckoutReader`] that answers from memory; `None`
    /// stands for "not a git repository", and `dot_git` for a `.git` in the
    /// folder.
    struct Fake {
        id: Option<Result<&'static str, &'static str>>,
        head: Option<Result<CheckedOut, ()>>,
        dot_git: bool,
    }

    impl CheckoutReader for Fake {
        fn repository_id(&self, root: &Utf8Path) -> Result<RepositoryId, RepositoryIdError> {
            match self.id {
                None => Err(RepositoryIdError::NotAGitRepo {
                    root: root.to_owned(),
                }),
                Some(Ok(address)) => crate::repository_id::normalize_remote(address),
                Some(Err(address)) => Err(RepositoryIdError::UnreadableRemote {
                    address: address.to_owned(),
                }),
            }
        }

        fn checked_out(&self, root: &Utf8Path) -> Result<CheckedOut, GitError> {
            match &self.head {
                None => Err(GitError::NotAGitRepo {
                    root: root.to_owned(),
                }),
                Some(Ok(head)) => Ok(head.clone()),
                Some(Err(())) => Err(GitError::ShallowClone {
                    root: root.to_owned(),
                }),
            }
        }

        fn holds_dot_git(&self, _root: &Utf8Path) -> bool {
            self.dot_git
        }

        /// `/real` before `root`, so a test sees the path came from here;
        /// a root under `/gone` cannot be read.
        fn local_path(&self, root: &Utf8Path) -> Result<String, String> {
            if root.starts_with("/gone") {
                return Err("no such folder".to_owned());
            }
            Ok(format!("/real{root}"))
        }
    }

    const ORIGIN: Option<Result<&str, &str>> = Some(Ok("git@github.com:a/b.git"));

    fn on(branch: &str) -> Option<Result<CheckedOut, ()>> {
        Some(Ok(CheckedOut::Branch(branch.to_owned())))
    }

    /// What one case wants: an artifact, or an error the check accepts.
    enum Want {
        Artifact(&'static str, &'static str),
        Error(fn(&CheckoutArtifactError) -> bool),
    }

    /// One case: its name, the reader, the id named, the branch sent, and the
    /// want.
    type Case = (
        &'static str,
        Fake,
        Option<&'static str>,
        Option<&'static str>,
        Want,
    );

    #[test]
    fn a_named_id_wins_and_the_branch_is_always_read_from_the_checkout() {
        let cases: [Case; 11] = [
            (
                "the id left out",
                Fake {
                    id: ORIGIN,
                    head: on("feature-x"),
                    dot_git: true,
                },
                None,
                None,
                Want::Artifact("github.com/a/b", "feature-x"),
            ),
            (
                "the id named: git is not asked for it",
                Fake {
                    id: Some(Err("?")),
                    head: on("feature-x"),
                    dot_git: true,
                },
                Some("mine"),
                None,
                Want::Artifact("mine", "feature-x"),
            ),
            (
                "a detached HEAD",
                Fake {
                    id: ORIGIN,
                    head: Some(Ok(CheckedOut::Detached {
                        commit: "abc".into(),
                    })),
                    dot_git: true,
                },
                None,
                None,
                Want::Error(
                    |e| matches!(e, CheckoutArtifactError::DetachedHead { commit, .. } if commit == "abc"),
                ),
            ),
            (
                "HEAD on a tag, the id named",
                Fake {
                    id: ORIGIN,
                    head: Some(Ok(CheckedOut::OtherRef("refs/tags/v1".into()))),
                    dot_git: true,
                },
                Some("mine"),
                None,
                Want::Error(
                    |e| matches!(e, CheckoutArtifactError::NotOnABranch { reference, .. } if reference == "refs/tags/v1"),
                ),
            ),
            (
                "not a git repository",
                Fake {
                    id: None,
                    head: None,
                    dot_git: false,
                },
                None,
                None,
                Want::Artifact("/real/work/plain-folder", NON_GIT_BRANCH),
            ),
            (
                "not a git repository, the id named",
                Fake {
                    id: None,
                    head: None,
                    dot_git: false,
                },
                Some("mine"),
                None,
                Want::Artifact("mine", NON_GIT_BRANCH),
            ),
            (
                "a .git git will not open, the id named",
                Fake {
                    id: Some(Err("?")),
                    head: None,
                    dot_git: true,
                },
                Some("mine"),
                None,
                Want::Error(|e| {
                    matches!(
                        e,
                        CheckoutArtifactError::GitUnopenable {
                            source: GitError::NotAGitRepo { .. },
                            ..
                        }
                    )
                }),
            ),
            (
                "an origin address that cannot be read",
                Fake {
                    id: Some(Err("/srv/b.git")),
                    head: on("main"),
                    dot_git: true,
                },
                None,
                None,
                Want::Error(|e| {
                    matches!(
                        e,
                        CheckoutArtifactError::Repository {
                            source: RepositoryIdError::UnreadableRemote { .. },
                            ..
                        }
                    )
                }),
            ),
            (
                "HEAD that cannot be read",
                Fake {
                    id: ORIGIN,
                    head: Some(Err(())),
                    dot_git: true,
                },
                None,
                None,
                Want::Error(|e| matches!(e, CheckoutArtifactError::Git { .. })),
            ),
            (
                "an empty named id",
                Fake {
                    id: ORIGIN,
                    head: on("main"),
                    dot_git: true,
                },
                Some(""),
                None,
                Want::Error(|e| {
                    matches!(
                        e,
                        CheckoutArtifactError::Invalid(ModelError::EmptyArtifactId)
                    )
                }),
            ),
            (
                "a detached HEAD and a sent branch: the detached refusal wins",
                Fake {
                    id: ORIGIN,
                    head: Some(Ok(CheckedOut::Detached {
                        commit: "abc".into(),
                    })),
                    dot_git: true,
                },
                None,
                Some("main"),
                Want::Error(|e| matches!(e, CheckoutArtifactError::DetachedHead { .. })),
            ),
        ];
        let root = Utf8Path::new("/work/plain-folder");
        for (name, fake, id, sent, want) in cases {
            let got = artifact_for_ingest(&fake, root, id, sent);
            match (want, got) {
                (Want::Artifact(id, branch), Ok(got)) => {
                    assert_eq!(got, ArtifactRef::new(id, branch).unwrap(), "{name}");
                }
                (Want::Error(check), Err(error)) => assert!(check(&error), "{name}: {error:?}"),
                (_, got) => panic!("{name}: got {got:?}"),
            }
        }
    }

    #[test]
    fn a_sent_branch_is_ignored_when_it_is_the_checkouts_and_refused_otherwise() {
        let root = Utf8Path::new("/work/r");
        let artifact = ArtifactRef::new("github.com/a/b", "feature-x").unwrap();
        // (name, the branch sent, whether it is refused)
        let cases = [
            ("none sent", None, false),
            ("the checkout's", Some("feature-x"), false),
            ("another", Some("main"), true),
            ("an empty one", Some(""), true),
        ];
        for (name, sent, refused) in cases {
            match (check_sent_branch(&artifact, root, sent), refused) {
                (Ok(()), false) => {}
                (Err(error @ CheckoutArtifactError::SentBranchDiffers { .. }), true) => {
                    let shown = error.to_string();
                    for want in ["/work/r", "`feature-x`", "leave the branch out"] {
                        assert!(shown.contains(want), "{name}: {want:?} not in {shown}");
                    }
                }
                (got, _) => panic!("{name}: got {got:?}"),
            }
        }
    }

    fn temp() -> (tempfile::TempDir, Utf8PathBuf) {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 temp path");
        (dir, root)
    }

    const FILES: &[(&str, &[u8])] = &[("README.md", b"# r\n")];

    /// A main checkout at `<temp>/checkout` on `main`, with an `origin`, and
    /// a linked worktree of it at `<temp>/lane` on `feature-x`.
    fn repository_with_a_worktree(temp: &Utf8Path) -> (Utf8PathBuf, Utf8PathBuf) {
        let main = temp.join("checkout");
        let repo = crate::testing::git_repo::GitRepo::init(main.as_std_path());
        repo.commit("main", None, FILES);
        repo.commit("feature-x", Some("main"), FILES);
        repo.set_origin("https://GitHub.com/a/b.git");
        let lane = temp.join("lane");
        repo.add_worktree(lane.as_std_path(), "feature-x", FILES);
        (main, lane)
    }

    /// A checkout at `<temp>/<folder>` with `branch` checked out and `origin`
    /// at `origin`.
    fn checkout_on(temp: &Utf8Path, folder: &str, branch: &str, origin: &str) -> Utf8PathBuf {
        let root = temp.join(folder);
        let repo = crate::testing::git_repo::GitRepo::init(root.as_std_path());
        repo.commit(branch, None, FILES);
        repo.checkout(branch, FILES);
        repo.set_origin(origin);
        root
    }

    #[test]
    fn every_kind_of_checkout_stores_under_the_branch_it_has_checked_out() {
        let (_dir, temp) = temp();
        let (main, lane) = repository_with_a_worktree(&temp);
        let master = checkout_on(&temp, "old", "master", "https://github.com/c/old.git");
        let fork = checkout_on(&temp, "fork", "feature-y", "git@github.com:me/b.git");
        // (name, the checkout, the artifact it stores under)
        let cases = [
            ("a main checkout on main", &main, ("github.com/a/b", "main")),
            (
                "a checkout on master",
                &master,
                ("github.com/c/old", "master"),
            ),
            (
                "a fork's checkout on a feature branch",
                &fork,
                ("github.com/me/b", "feature-y"),
            ),
            ("a linked worktree", &lane, ("github.com/a/b", "feature-x")),
        ];
        for (name, root, (id, branch)) in cases {
            let got = checkout_artifact(&GitCheckout, root, None)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(got, ArtifactRef::new(id, branch).unwrap(), "{name}");
        }
    }

    /// A repository with no remote is one artifact: every worktree of it
    /// stores under the main checkout's real path and its own branch.
    #[test]
    fn every_worktree_of_a_repository_with_no_remote_stores_under_the_main_checkouts_path() {
        let (_dir, temp) = temp();
        let main = temp.join("checkout");
        let repo = crate::testing::git_repo::GitRepo::init(main.as_std_path());
        repo.commit("main", None, FILES);
        repo.checkout("main", FILES);
        repo.commit("feature-x", Some("main"), FILES);
        let lane = temp.join("lane");
        repo.add_worktree(lane.as_std_path(), "feature-x", FILES);
        let id = local_id(&main).expect("the main checkout's real path");
        // (name, the folder the ingest is given, the branch)
        let cases = [
            ("the main checkout", main.clone(), "main"),
            ("a linked worktree", lane.clone(), "feature-x"),
            (
                "the worktree through a ..",
                temp.join("checkout/../lane"),
                "feature-x",
            ),
        ];
        for (name, root, branch) in cases {
            let got = checkout_artifact(&GitCheckout, &root, None)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(
                got,
                ArtifactRef::new(id.as_str(), branch).unwrap(),
                "{name}"
            );
        }
    }

    #[test]
    fn a_detached_head_is_a_typed_error_naming_the_commit() {
        // (name, the HEAD file to detach, whether the lane is the one detached)
        let cases = [
            ("main detached", ".git/HEAD", false),
            ("lane detached", ".git/worktrees/lane/HEAD", true),
        ];
        let commit = "0123456789abcdef0123456789abcdef01234567";
        for (name, head, lane_detached) in cases {
            let (_dir, temp) = temp();
            let (main, lane) = repository_with_a_worktree(&temp);
            std::fs::write(main.join(head), format!("{commit}\n"))
                .unwrap_or_else(|e| panic!("{name}: detach HEAD: {e}"));
            let (detached, other, other_branch) = if lane_detached {
                (&lane, &main, "main")
            } else {
                (&main, &lane, "feature-x")
            };
            match checkout_artifact(&GitCheckout, detached, None) {
                Err(error @ CheckoutArtifactError::DetachedHead { .. }) => {
                    let CheckoutArtifactError::DetachedHead { root, commit: got } = &error else {
                        unreachable!()
                    };
                    assert_eq!(root, detached, "{name}");
                    assert_eq!(got, commit, "{name}");
                    let shown = error.to_string();
                    for want in [
                        commit,
                        "is on no branch",
                        "check a branch out and ingest again",
                    ] {
                        assert!(shown.contains(want), "{name}: {want:?} not in {shown}");
                    }
                    assert!(!shown.contains("--branch"), "{name}: {shown}");
                }
                other => panic!("{name}: expected DetachedHead, got {other:?}"),
            }
            let still = checkout_artifact(&GitCheckout, other, None)
                .unwrap_or_else(|e| panic!("{name}: the other checkout: {e}"));
            assert_eq!(
                still,
                ArtifactRef::new("github.com/a/b", other_branch).unwrap(),
                "{name}"
            );
        }
    }

    #[test]
    fn a_folder_that_is_not_a_git_repository_stores_under_its_real_path_and_main() {
        let (_dir, temp) = temp();
        let folder = temp.join("plain-folder");
        std::fs::create_dir_all(&folder).expect("the folder");
        let real = std::fs::canonicalize(&folder).expect("the real path");
        let real = Utf8PathBuf::from_path_buf(real).expect("a UTF-8 path");
        let real =
            crate::repository_id::path_id(&real, crate::repository_id::real_home().as_deref());
        // (name, the path the ingest is given)
        let cases = [
            ("as given", folder.clone()),
            ("through a ..", temp.join("plain-folder/../plain-folder")),
        ];
        for (name, given) in cases {
            let got = checkout_artifact(&GitCheckout, &given, None)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(
                got,
                ArtifactRef::new(real.as_str(), NON_GIT_BRANCH).unwrap(),
                "{name}"
            );
        }
    }

    #[test]
    fn a_folder_whose_real_path_cannot_be_read_is_refused_unless_the_id_is_named() {
        let fake = Fake {
            id: None,
            head: None,
            dot_git: false,
        };
        let root = Utf8Path::new("/gone/plain-folder");
        match checkout_artifact(&fake, root, None) {
            Err(error @ CheckoutArtifactError::RealPathUnreadable { .. }) => {
                let shown = error.to_string();
                for want in ["/gone/plain-folder", "no such folder", "name the artifact"] {
                    assert!(shown.contains(want), "{want:?} not in {shown}");
                }
            }
            other => panic!("expected RealPathUnreadable, got {other:?}"),
        }
        let named = checkout_artifact(&fake, root, Some("mine")).expect("an artifact");
        assert_eq!(named, ArtifactRef::new("mine", NON_GIT_BRANCH).unwrap());
    }

    #[test]
    fn a_checkout_on_no_branch_is_told_to_check_a_branch_out() {
        let root = Utf8PathBuf::from("/work/r");
        let cases = [
            (
                "detached",
                CheckoutArtifactError::DetachedHead {
                    root: root.clone(),
                    commit: "abc".into(),
                },
                "abc",
            ),
            (
                "on a tag",
                CheckoutArtifactError::NotOnABranch {
                    root: root.clone(),
                    reference: "refs/tags/v1".into(),
                },
                "refs/tags/v1",
            ),
        ];
        for (name, error, names) in cases {
            let shown = error.to_string();
            for want in [
                "/work/r is on no branch",
                names,
                "check a branch out and ingest again",
            ] {
                assert!(shown.contains(want), "{name}: {want:?} not in {shown}");
            }
            assert!(!shown.contains("--branch"), "{name}: {shown}");
        }
    }

    #[test]
    fn a_git_file_pointing_nowhere_is_a_typed_error_not_the_main_branch() {
        let (_dir, temp) = temp();
        let folder = temp.join("broken");
        std::fs::create_dir_all(&folder).expect("the folder");
        std::fs::write(folder.join(".git"), format!("gitdir: {temp}/nowhere\n"))
            .expect("the .git file");
        match checkout_artifact(&GitCheckout, &folder, Some("mine")) {
            Err(error @ CheckoutArtifactError::GitUnopenable { .. }) => {
                assert!(error.to_string().contains(folder.as_str()), "{error}");
            }
            other => panic!("expected GitUnopenable, got {other:?}"),
        }
        let got = checkout_artifact(&GitCheckout, &folder, None);
        assert!(
            matches!(got, Err(CheckoutArtifactError::Repository { .. })),
            "{got:?}"
        );
    }

    #[test]
    fn a_named_id_wins_over_the_repository_and_the_branch_stays_the_checkouts() {
        let (_dir, temp) = temp();
        let (_main, lane) = repository_with_a_worktree(&temp);
        let got = checkout_artifact(&GitCheckout, &lane, Some("mine")).expect("an artifact");
        assert_eq!(got, ArtifactRef::new("mine", "feature-x").unwrap());
    }
}
