//! The artifact and branch an ingest of a checkout stores under when the
//! caller names neither or only one: the repository's id, the same from every
//! worktree of it, and the branch the checkout has checked out.
//!
//! Reading git is the slow edge: it sits behind [`CheckoutReader`], and the
//! logic is tested with a small fake of it. A folder that is not a git
//! repository is stored under its own name and the branch [`NON_GIT_BRANCH`].

use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{ArtifactRef, ModelError};
use thiserror::Error;

use crate::git::{CheckedOut, GitError};
use crate::repository_id::{GitFolder, RepositoryId, RepositoryIdError, repository_id};

/// The branch a folder that is not a git repository is stored under.
pub const NON_GIT_BRANCH: &str = "main";

/// Why no artifact could be named for a checkout. Callers match the variant.
#[derive(Debug, Error)]
pub enum CheckoutArtifactError {
    /// `HEAD` names a commit, not a branch, and the caller named no branch.
    #[error(
        "ingest refused: the checkout at {root} is on no branch (HEAD is detached at `{commit}`); check a branch out and ingest again"
    )]
    DetachedHead {
        /// The checkout.
        root: Utf8PathBuf,
        /// The commit `HEAD` names.
        commit: String,
    },
    /// `HEAD` names a ref that is not a local branch, and the caller named
    /// no branch.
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
    /// The checked-out branch could not be read, and the caller named no
    /// branch.
    #[error("ingest refused: cannot read the branch checked out at {root}: {source}")]
    Git {
        /// The checkout.
        root: Utf8PathBuf,
        /// Why.
        #[source]
        source: GitError,
    },
    /// The folder holds a `.git`, but git will not open it, so the branch it
    /// has checked out cannot be read, and the caller named no branch.
    #[error("ingest refused: {root} holds a .git that git will not open: {source}")]
    GitUnopenable {
        /// The checkout.
        root: Utf8PathBuf,
        /// Why.
        #[source]
        source: GitError,
    },
    /// A folder that is not a git repository has no name to store it under
    /// (a root such as `/`), and the caller named no artifact.
    #[error("ingest refused: the folder {root} has no name to store it under; name the artifact")]
    NoFolderName {
        /// The folder.
        root: Utf8PathBuf,
    },
    /// The artifact id or branch, named or read, is not a valid one.
    #[error(transparent)]
    Invalid(#[from] ModelError),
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
}

/// The artifact an ingest of the checkout at `root` stores under. A named
/// `artifact_id` or `branch` wins; each one left out is read from git on its
/// own: the id from [`repository_id`], the branch from what `HEAD` names.
/// A folder with no `.git` gives its own name and [`NON_GIT_BRANCH`].
///
/// # Errors
/// [`CheckoutArtifactError::DetachedHead`] or
/// [`CheckoutArtifactError::NotOnABranch`] when no branch is named and
/// `HEAD` names no local branch; [`CheckoutArtifactError::GitUnopenable`]
/// when no branch is named and the folder holds a `.git` git will not open;
/// the other variants when a value left out
/// cannot be read, or a value is not valid.
pub fn checkout_artifact(
    reader: &impl CheckoutReader,
    root: &Utf8Path,
    artifact_id: Option<&str>,
    branch: Option<&str>,
) -> Result<ArtifactRef, CheckoutArtifactError> {
    let artifact_id = match artifact_id {
        Some(named) => named.to_owned(),
        None => match reader.repository_id(root) {
            Ok(id) => id.as_str().to_owned(),
            Err(RepositoryIdError::NotAGitRepo { .. }) => folder_name(root)?,
            Err(source) => {
                return Err(CheckoutArtifactError::Repository {
                    root: root.to_owned(),
                    source,
                });
            }
        },
    };
    let branch = match branch {
        Some(named) => named.to_owned(),
        None => match reader.checked_out(root) {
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
        },
    };
    Ok(ArtifactRef::new(artifact_id, branch)?)
}

/// The name of the folder at `root`, read from its real path when `root`
/// ends in no name (`.`, say).
fn folder_name(root: &Utf8Path) -> Result<String, CheckoutArtifactError> {
    if let Some(name) = root.file_name() {
        return Ok(name.to_owned());
    }
    std::fs::canonicalize(root)
        .ok()
        .and_then(|real| real.file_name()?.to_str().map(str::to_owned))
        .ok_or_else(|| CheckoutArtifactError::NoFolderName {
            root: root.to_owned(),
        })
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

    /// One case: its name, the reader, the id and branch named, and the want.
    type Case = (
        &'static str,
        Fake,
        Option<&'static str>,
        Option<&'static str>,
        Want,
    );

    #[test]
    fn named_values_win_and_each_value_left_out_is_read_on_its_own() {
        let cases: [Case; 13] = [
            (
                "both left out",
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
                "both named: git is not asked",
                Fake {
                    id: Some(Err("?")),
                    head: Some(Err(())),
                    dot_git: true,
                },
                Some("mine"),
                Some("trunk"),
                Want::Artifact("mine", "trunk"),
            ),
            (
                "only the id named",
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
                "only the branch named, on a detached HEAD",
                Fake {
                    id: ORIGIN,
                    head: Some(Ok(CheckedOut::Detached {
                        commit: "abc".into(),
                    })),
                    dot_git: true,
                },
                None,
                Some("trunk"),
                Want::Artifact("github.com/a/b", "trunk"),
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
                "HEAD on a tag",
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
                Want::Artifact("plain-folder", NON_GIT_BRANCH),
            ),
            (
                "not a git repository, both named",
                Fake {
                    id: None,
                    head: None,
                    dot_git: false,
                },
                Some("mine"),
                Some("trunk"),
                Want::Artifact("mine", "trunk"),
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
                "a .git git will not open, the branch named",
                Fake {
                    id: None,
                    head: None,
                    dot_git: true,
                },
                Some("mine"),
                Some("trunk"),
                Want::Artifact("mine", "trunk"),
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
                "an empty named branch",
                Fake {
                    id: ORIGIN,
                    head: on("main"),
                    dot_git: true,
                },
                None,
                Some(""),
                Want::Error(|e| {
                    matches!(e, CheckoutArtifactError::Invalid(ModelError::EmptyBranch))
                }),
            ),
        ];
        let root = Utf8Path::new("/work/plain-folder");
        for (name, fake, id, branch, want) in cases {
            let got = checkout_artifact(&fake, root, id, branch);
            match (want, got) {
                (Want::Artifact(id, branch), Ok(got)) => {
                    assert_eq!(got, ArtifactRef::new(id, branch).unwrap(), "{name}");
                }
                (Want::Error(check), Err(error)) => assert!(check(&error), "{name}: {error:?}"),
                (_, got) => panic!("{name}: got {got:?}"),
            }
        }
    }

    fn temp() -> (tempfile::TempDir, Utf8PathBuf) {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 temp path");
        (dir, root)
    }

    /// A main checkout at `<temp>/checkout` on `main`, with an `origin`, and
    /// a linked worktree of it at `<temp>/lane` on `feature-x`.
    fn repository_with_a_worktree(temp: &Utf8Path) -> (Utf8PathBuf, Utf8PathBuf) {
        let main = temp.join("checkout");
        let repo = crate::testing::git_repo::GitRepo::init(main.as_std_path());
        let files: &[(&str, &[u8])] = &[("README.md", b"# r\n")];
        repo.commit("main", None, files);
        repo.commit("feature-x", Some("main"), files);
        repo.set_origin("https://GitHub.com/a/b.git");
        let lane = temp.join("lane");
        repo.add_worktree(lane.as_std_path(), "feature-x", files);
        (main, lane)
    }

    #[test]
    fn a_checkout_with_an_origin_stores_under_its_id_and_its_branch() {
        let (_dir, temp) = temp();
        let (main, _lane) = repository_with_a_worktree(&temp);
        let got = checkout_artifact(&GitCheckout, &main, None, None).expect("an artifact");
        assert_eq!(got, ArtifactRef::new("github.com/a/b", "main").unwrap());
    }

    #[test]
    fn two_worktrees_store_under_one_id_with_their_own_branches() {
        let (_dir, temp) = temp();
        let (main, lane) = repository_with_a_worktree(&temp);
        let main = checkout_artifact(&GitCheckout, &main, None, None).expect("main");
        let lane = checkout_artifact(&GitCheckout, &lane, None, None).expect("lane");
        assert_eq!(main, ArtifactRef::new("github.com/a/b", "main").unwrap());
        assert_eq!(
            lane,
            ArtifactRef::new("github.com/a/b", "feature-x").unwrap()
        );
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
            match checkout_artifact(&GitCheckout, detached, None, None) {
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
                    assert!(!shown.contains("name the branch"), "{name}: {shown}");
                }
                other => panic!("{name}: expected DetachedHead, got {other:?}"),
            }
            let still = checkout_artifact(&GitCheckout, other, None, None)
                .unwrap_or_else(|e| panic!("{name}: the other checkout: {e}"));
            assert_eq!(
                still,
                ArtifactRef::new("github.com/a/b", other_branch).unwrap(),
                "{name}"
            );
        }
    }

    #[test]
    fn a_folder_that_is_not_a_git_repository_stores_under_its_name_and_main() {
        let (_dir, temp) = temp();
        let folder = temp.join("plain-folder");
        std::fs::create_dir_all(&folder).expect("the folder");
        let got = checkout_artifact(&GitCheckout, &folder, None, None).expect("an artifact");
        assert_eq!(
            got,
            ArtifactRef::new("plain-folder", NON_GIT_BRANCH).unwrap()
        );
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
            assert!(!shown.contains("name the branch"), "{name}: {shown}");
        }
    }

    #[test]
    fn a_git_file_pointing_nowhere_is_a_typed_error_not_the_main_branch() {
        let (_dir, temp) = temp();
        let folder = temp.join("broken");
        std::fs::create_dir_all(&folder).expect("the folder");
        std::fs::write(folder.join(".git"), format!("gitdir: {temp}/nowhere\n"))
            .expect("the .git file");
        match checkout_artifact(&GitCheckout, &folder, Some("mine"), None) {
            Err(error @ CheckoutArtifactError::GitUnopenable { .. }) => {
                assert!(error.to_string().contains(folder.as_str()), "{error}");
            }
            other => panic!("expected GitUnopenable, got {other:?}"),
        }
        let got = checkout_artifact(&GitCheckout, &folder, None, None);
        assert!(
            matches!(got, Err(CheckoutArtifactError::Repository { .. })),
            "{got:?}"
        );
    }

    #[test]
    fn named_values_win_over_the_checkout() {
        let (_dir, temp) = temp();
        let (_main, lane) = repository_with_a_worktree(&temp);
        let cases = [
            ("both", Some("mine"), Some("trunk"), ("mine", "trunk")),
            ("the id", Some("mine"), None, ("mine", "feature-x")),
            (
                "the branch",
                None,
                Some("trunk"),
                ("github.com/a/b", "trunk"),
            ),
        ];
        for (name, id, branch, (want_id, want_branch)) in cases {
            let got = checkout_artifact(&GitCheckout, &lane, id, branch)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(
                got,
                ArtifactRef::new(want_id, want_branch).unwrap(),
                "{name}"
            );
        }
    }
}
