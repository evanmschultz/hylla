//! The artifact an ingest of a checkout stores under: the repository's id,
//! the same from every worktree of it, unless the caller names the id, and
//! always the branch the checkout has checked out. No caller names the branch.
//!
//! Reading git is the slow edge: it sits behind [`CheckoutReader`], and the
//! logic is tested with a small fake of it. A place on this disk is never an
//! id: a folder with no git origin, in git or not, is refused unless the
//! caller names the id. A folder that is not a git repository is stored under
//! the branch [`NON_GIT_BRANCH`].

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
    /// The caller named no artifact, and the folder has no git origin to
    /// take its id from. A place on this disk is never an id, so the caller
    /// gives the name.
    #[error(
        "ingest refused: {root} {cause}, and a place on this disk is never an id; give the ingest a name in its artifact id and ingest again{hint}", hint = earlier_id.as_ref().map(|id| format!(". To use data stored under the earlier path-derived id, give the name `{id}`")).unwrap_or_default()
    )]
    NoName {
        /// The folder.
        root: Utf8PathBuf,
        /// Why it has no origin.
        cause: NoOriginCause,
        /// The id an older ingest would have used, when it can be determined.
        earlier_id: Option<String>,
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

/// Why a folder has no git origin to take an artifact id from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoOriginCause {
    /// The folder holds no `.git` of its own; it may still sit inside
    /// another checkout.
    NotAGitRepo,
    /// The folder is in git, but its repository has no `origin` remote that
    /// names a host.
    NoOrigin,
}

impl std::fmt::Display for NoOriginCause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotAGitRepo => {
                "holds no .git of its own, so it has no origin to take an id from"
            }
            Self::NoOrigin => {
                "is in a git repository with no `origin` remote that names a host, so it has no origin to take an id from"
            }
        })
    }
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

    /// Diagnostic only: never select this id in place of the caller's name.
    fn earlier_path_id(&self, _root: &Utf8Path, _cause: NoOriginCause) -> Option<String> {
        None
    }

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

    fn earlier_path_id(&self, root: &Utf8Path, cause: NoOriginCause) -> Option<String> {
        let real = match cause {
            NoOriginCause::NotAGitRepo => root.canonicalize_utf8().ok()?,
            NoOriginCause::NoOrigin => {
                let folder = GitFolder::find(root).ok()?;
                let common = folder.common();
                if common.file_name() != Some(".git") {
                    return None;
                }
                common.parent()?.canonicalize_utf8().ok()?
            }
        };
        let home = hylla_config::account_database_home()
            .and_then(|p| std::fs::canonicalize(p).ok())
            .and_then(|p| Utf8PathBuf::from_path_buf(p).ok());
        Some(
            match home.as_ref().and_then(|h| real.strip_prefix(h).ok()) {
                Some(rest) if rest.as_str().is_empty() => "~".to_owned(),
                Some(rest) => format!("~/{rest}"),
                None => real.into_string(),
            },
        )
    }

    fn holds_dot_git(&self, root: &Utf8Path) -> bool {
        std::fs::symlink_metadata(root.join(".git")).is_ok()
    }
}

/// The artifact an ingest of the checkout at `root` stores under. A named
/// `artifact_id` wins; left out, it is the repository's id from
/// [`repository_id`]: its `origin` made uniform, the same from every
/// worktree. The branch is always what `HEAD` names, so each worktree is a
/// branch of that one artifact. A folder with no `.git` gets
/// [`NON_GIT_BRANCH`].
///
/// # Errors
/// [`CheckoutArtifactError::NoName`] when no id is named and the folder has
/// no git origin to take one from; [`CheckoutArtifactError::DetachedHead`] or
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
                return Err(no_name(reader, root, NoOriginCause::NotAGitRepo));
            }
            Err(RepositoryIdError::NoOrigin) => {
                return Err(no_name(reader, root, NoOriginCause::NoOrigin));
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

fn no_name(
    reader: &impl CheckoutReader,
    root: &Utf8Path,
    cause: NoOriginCause,
) -> CheckoutArtifactError {
    CheckoutArtifactError::NoName {
        root: root.to_owned(),
        cause,
        earlier_id: reader.earlier_path_id(root, cause),
    }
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

    /// What the fake reads as the repository's id.
    #[derive(Clone, Copy)]
    enum Id {
        /// Not a git repository.
        NotGit,
        /// A repository with no `origin` that names a host.
        NoOrigin,
        /// An `origin` with this address.
        Origin(&'static str),
        /// An `origin` with this address that cannot be read.
        Unreadable(&'static str),
    }

    /// A hand-written [`CheckoutReader`] that answers from memory; a `head`
    /// of `None` stands for "not a git repository", and `dot_git` for a
    /// `.git` in the folder.
    struct Fake {
        id: Id,
        head: Option<Result<CheckedOut, ()>>,
        dot_git: bool,
    }

    impl CheckoutReader for Fake {
        fn repository_id(&self, root: &Utf8Path) -> Result<RepositoryId, RepositoryIdError> {
            match self.id {
                Id::NotGit => Err(RepositoryIdError::NotAGitRepo {
                    root: root.to_owned(),
                }),
                Id::NoOrigin => Err(RepositoryIdError::NoOrigin),
                Id::Origin(address) => crate::repository_id::normalize_remote(address),
                Id::Unreadable(address) => Err(RepositoryIdError::UnreadableRemote {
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

    const ORIGIN: Id = Id::Origin("git@github.com:a/b.git");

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

    /// No id the core reads holds a place on this disk. A named id is the
    /// caller's, so only a case with the id left out is checked.
    fn assert_no_disk_path(artifact: &ArtifactRef, name: &str) {
        let id = artifact.artifact_id.to_string();
        assert!(
            !id.starts_with(['~', '/']),
            "{name}: the id {id:?} is a place on this disk"
        );
    }

    #[test]
    fn a_named_id_wins_and_the_branch_is_always_read_from_the_checkout() {
        let cases: [Case; 14] = [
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
                    id: Id::Unreadable("?"),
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
                "not a git repository, no name",
                Fake {
                    id: Id::NotGit,
                    head: None,
                    dot_git: false,
                },
                None,
                None,
                Want::Error(|e| {
                    matches!(
                        e,
                        CheckoutArtifactError::NoName {
                            cause: NoOriginCause::NotAGitRepo,
                            ..
                        }
                    )
                }),
            ),
            (
                "git with no origin, no name",
                Fake {
                    id: Id::NoOrigin,
                    head: on("main"),
                    dot_git: true,
                },
                None,
                None,
                Want::Error(|e| {
                    matches!(
                        e,
                        CheckoutArtifactError::NoName {
                            cause: NoOriginCause::NoOrigin,
                            ..
                        }
                    )
                }),
            ),
            (
                "git with no origin, no name, on a feature branch with a sent branch",
                Fake {
                    id: Id::NoOrigin,
                    head: on("feature-x"),
                    dot_git: true,
                },
                None,
                Some("other"),
                Want::Error(|e| matches!(e, CheckoutArtifactError::NoName { .. })),
            ),
            (
                "git with no origin, the id named",
                Fake {
                    id: Id::NoOrigin,
                    head: on("feature-x"),
                    dot_git: true,
                },
                Some("mine"),
                None,
                Want::Artifact("mine", "feature-x"),
            ),
            (
                "not a git repository, the id named",
                Fake {
                    id: Id::NotGit,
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
                    id: Id::Unreadable("?"),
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
                    id: Id::Unreadable("/srv/b.git"),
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
            if let (None, Ok(got)) = (id, &got) {
                assert_no_disk_path(got, name);
            }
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
            assert_no_disk_path(&got, name);
            assert_eq!(got, ArtifactRef::new(id, branch).unwrap(), "{name}");
        }
    }

    /// A repository with no remote has no id to take: from every worktree
    /// of it, an ingest with no name is refused, and a named one stores
    /// under the name and its own branch.
    #[test]
    fn every_worktree_of_a_repository_with_no_remote_is_refused_unless_named() {
        let (_dir, temp) = temp();
        let main = temp.join("checkout");
        let repo = crate::testing::git_repo::GitRepo::init(main.as_std_path());
        repo.commit("main", None, FILES);
        repo.checkout("main", FILES);
        repo.commit("feature-x", Some("main"), FILES);
        let lane = temp.join("lane");
        repo.add_worktree(lane.as_std_path(), "feature-x", FILES);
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
            match checkout_artifact(&GitCheckout, &root, None) {
                Err(CheckoutArtifactError::NoName {
                    root: refused,
                    cause: NoOriginCause::NoOrigin,
                    ..
                }) => assert_eq!(refused, root, "{name}"),
                other => panic!("{name}: expected NoName, got {other:?}"),
            }
            let got = checkout_artifact(&GitCheckout, &root, Some("mine"))
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(got, ArtifactRef::new("mine", branch).unwrap(), "{name}");
        }
    }

    #[test]
    fn linked_worktrees_no_name_refusal_identifies_the_earlier_main_checkout_id() {
        let (_dir, temp) = temp();
        let main = temp.join("prior-id");
        let repo = crate::testing::git_repo::GitRepo::init(main.as_std_path());
        repo.commit("main", None, FILES);
        repo.checkout("main", FILES);
        repo.commit("feature", Some("main"), FILES);
        let linked = temp.join("different-worktree");
        repo.add_worktree(linked.as_std_path(), "feature", FILES);
        let earlier = main.canonicalize_utf8().expect("canonical main checkout");
        let refusal = checkout_artifact(&GitCheckout, &linked, None).expect_err("no name");
        assert!(matches!(refusal, CheckoutArtifactError::NoName { .. }));
        let shown = refusal.to_string();
        assert!(
            shown.contains(earlier.as_str()),
            "missing earlier ID {earlier} in {shown}"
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
    fn a_folder_that_is_not_a_git_repository_is_refused_unless_named_and_stores_under_main() {
        let (_dir, temp) = temp();
        let folder = temp.join("plain-folder");
        std::fs::create_dir_all(&folder).expect("the folder");
        // (name, the path the ingest is given)
        let cases = [
            ("as given", folder.clone()),
            ("through a ..", temp.join("plain-folder/../plain-folder")),
        ];
        for (name, given) in cases {
            match checkout_artifact(&GitCheckout, &given, None) {
                Err(CheckoutArtifactError::NoName {
                    root,
                    cause: NoOriginCause::NotAGitRepo,
                    ..
                }) => assert_eq!(root, given, "{name}"),
                other => panic!("{name}: expected NoName, got {other:?}"),
            }
            let got = checkout_artifact(&GitCheckout, &given, Some("mine"))
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(
                got,
                ArtifactRef::new("mine", NON_GIT_BRANCH).unwrap(),
                "{name}"
            );
        }
    }

    #[test]
    fn a_refusal_for_no_name_names_the_folder_says_why_and_says_to_give_a_name() {
        // (name, the cause, the words that say why)
        let cases = [
            (
                "no .git of its own",
                NoOriginCause::NotAGitRepo,
                "holds no .git of its own",
            ),
            (
                "no origin",
                NoOriginCause::NoOrigin,
                "no `origin` remote that names a host",
            ),
        ];
        for (name, cause, why) in cases {
            let shown = CheckoutArtifactError::NoName {
                root: Utf8PathBuf::from("/work/plain-folder"),
                cause,
                earlier_id: None,
            }
            .to_string();
            for want in [
                "ingest refused: /work/plain-folder ",
                why,
                "a place on this disk is never an id",
                "give the ingest a name in its artifact id",
            ] {
                assert!(shown.contains(want), "{name}: {want:?} not in {shown}");
            }
        }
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
