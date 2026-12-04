//! The id of a repository: the address of its `origin` remote made uniform,
//! or the main checkout's folder name when it has no `origin`.
//!
//! The remote is read from the config file of the shared git folder, so every
//! worktree of one repository gives the same id. Reading that folder is the
//! slow edge: it sits behind [`OriginSource`], and the logic is tested with a
//! small fake of it. The config file is only parsed, without its includes; no
//! git process runs and no config value is acted on.

use camino::{Utf8Path, Utf8PathBuf};
use thiserror::Error;

/// The id of a repository, the same from every worktree of it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RepositoryId(String);

impl RepositoryId {
    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for RepositoryId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Why no repository id could be given. Callers match the variant.
#[derive(Debug, Error)]
pub enum RepositoryIdError {
    /// The folder holds no `.git` folder or `.git` file.
    #[error("not a git repository: {root}")]
    NotAGitRepo {
        /// The folder probed.
        root: Utf8PathBuf,
    },
    /// A file of the git folder could not be read, or names a folder that
    /// does not exist.
    #[error("cannot read the git folder at {path}: {cause}")]
    GitFolder {
        /// The file or folder that failed.
        path: Utf8PathBuf,
        /// What went wrong, for the operator.
        cause: String,
    },
    /// The shared git folder's config file could not be parsed.
    #[error("cannot read the git config {path}: {cause}")]
    Config {
        /// The config file.
        path: Utf8PathBuf,
        /// The parse error, for the operator.
        cause: String,
    },
    /// The `origin` address has a form this function does not read: no host,
    /// no path, a local path or a `file://` address. No id is guessed.
    #[error("cannot read the origin address {address:?} as a host and a path")]
    UnreadableRemote {
        /// The address as the config holds it.
        address: String,
    },
    /// The shared git folder is not a folder named `.git` (a bare repository
    /// or a separate git folder), so it has no main checkout folder whose name
    /// could be the id of a repository with no `origin`.
    #[error("the shared git folder {common} has no main checkout folder")]
    NoMainCheckout {
        /// The shared git folder.
        common: Utf8PathBuf,
    },
}

/// Where a repository's `origin` address and main checkout folder are read.
/// [`GitFolder`] reads the real git folder; a logic test hands in a fake.
pub trait OriginSource {
    /// The address of the `origin` remote as the config holds it, or `None`
    /// when the repository has no `origin` address.
    ///
    /// # Errors
    /// Whatever reading the config fails with.
    fn origin(&self) -> Result<Option<String>, RepositoryIdError>;

    /// The name of the main checkout's folder.
    ///
    /// # Errors
    /// [`RepositoryIdError::NoMainCheckout`] when the repository has none.
    fn main_checkout_folder_name(&self) -> Result<String, RepositoryIdError>;
}

/// The id of the repository `source` reads: its `origin` address made
/// uniform by [`normalize_remote`], or the main checkout's folder name when
/// it has no `origin`.
///
/// # Errors
/// Whatever `source` fails with, and [`RepositoryIdError::UnreadableRemote`]
/// for an `origin` address of a form [`normalize_remote`] refuses.
pub fn repository_id(source: &impl OriginSource) -> Result<RepositoryId, RepositoryIdError> {
    match source.origin()? {
        Some(address) => normalize_remote(&address),
        None => Ok(RepositoryId(source.main_checkout_folder_name()?)),
    }
}

/// An `origin` address made uniform: the host in lower case, then the path,
/// with no scheme, no user, no trailing slash and no trailing `.git`. A port
/// is kept after the host. `https://github.com/a/b.git`,
/// `git@github.com:a/b` and `ssh://git@GitHub.com/a/b/` all give
/// `github.com/a/b`. The case of the path is kept: a server may tell paths
/// apart by case.
///
/// # Errors
/// [`RepositoryIdError::UnreadableRemote`] for an address with no host or no
/// path, a local path or a `file://` address.
pub fn normalize_remote(address: &str) -> Result<RepositoryId, RepositoryIdError> {
    let unreadable = || RepositoryIdError::UnreadableRemote {
        address: address.to_owned(),
    };
    let text = address.trim();
    let (authority, path) = if let Some((scheme, rest)) = text.split_once("://") {
        if scheme.is_empty() || scheme.eq_ignore_ascii_case("file") {
            return Err(unreadable());
        }
        rest.split_once('/').ok_or_else(unreadable)?
    } else {
        // The scp-like form `[user@]host:path`: a colon before any slash.
        let (authority, path) = text.split_once(':').ok_or_else(unreadable)?;
        if authority.contains('/') {
            return Err(unreadable());
        }
        (authority, path)
    };
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let path = path.trim_matches('/');
    let path = path
        .strip_suffix(".git")
        .unwrap_or(path)
        .trim_end_matches('/');
    if host.is_empty() || path.is_empty() {
        return Err(unreadable());
    }
    Ok(RepositoryId(format!(
        "{}/{path}",
        host.to_ascii_lowercase()
    )))
}

/// A repository's real shared git folder, found from one of its checkouts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitFolder {
    common: Utf8PathBuf,
}

impl GitFolder {
    /// The shared git folder of the checkout at `root`.
    ///
    /// # Errors
    /// [`RepositoryIdError::NotAGitRepo`] when `root` holds no `.git`;
    /// [`RepositoryIdError::GitFolder`] when a `.git` file or `commondir`
    /// file cannot be read or names no folder.
    pub fn find(root: &Utf8Path) -> Result<Self, RepositoryIdError> {
        let dot_git = root.join(".git");
        let meta = match std::fs::metadata(&dot_git) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(RepositoryIdError::NotAGitRepo {
                    root: root.to_owned(),
                });
            }
            Err(e) => return Err(folder_fault(&dot_git, e)),
        };
        let git = if meta.is_dir() {
            dot_git
        } else {
            let text = std::fs::read_to_string(&dot_git).map_err(|e| folder_fault(&dot_git, e))?;
            let named = text
                .lines()
                .next()
                .and_then(|line| line.strip_prefix("gitdir:"))
                .map(str::trim)
                .filter(|named| !named.is_empty())
                .ok_or_else(|| folder_fault(&dot_git, "has no `gitdir:` line"))?;
            root.join(named)
        };
        let commondir = git.join("commondir");
        let common = match std::fs::read_to_string(&commondir) {
            Ok(text) => {
                let named = text.trim_end();
                if named.is_empty() {
                    return Err(folder_fault(&commondir, "is empty"));
                }
                git.join(named)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => git,
            Err(e) => return Err(folder_fault(&commondir, e)),
        };
        let real = std::fs::canonicalize(&common).map_err(|e| folder_fault(&common, e))?;
        let real = Utf8PathBuf::from_path_buf(real)
            .map_err(|_| folder_fault(&common, "is not a UTF-8 path"))?;
        if !real.is_dir() {
            return Err(folder_fault(&real, "is not a folder"));
        }
        Ok(Self { common: real })
    }

    /// The real path of the shared git folder.
    #[must_use]
    pub fn common(&self) -> &Utf8Path {
        &self.common
    }
}

fn folder_fault(path: &Utf8Path, cause: impl std::fmt::Display) -> RepositoryIdError {
    RepositoryIdError::GitFolder {
        path: path.to_owned(),
        cause: cause.to_string(),
    }
}

impl OriginSource for GitFolder {
    /// The first `remote.origin.url` of the shared config file, as git's
    /// fetch reads it. Includes are not followed.
    fn origin(&self) -> Result<Option<String>, RepositoryIdError> {
        let path = self.common.join("config");
        if !path.is_file() {
            return Ok(None);
        }
        let config_fault = |cause: &dyn std::fmt::Display| RepositoryIdError::Config {
            path: path.clone(),
            cause: cause.to_string(),
        };
        let config = gix::config::File::from_path_no_includes(
            path.clone().into_std_path_buf(),
            gix::config::Source::Local,
        )
        .map_err(|e| config_fault(&e))?;
        let Some(first) = config
            .strings("remote.origin.url")
            .and_then(|urls| urls.into_iter().next())
        else {
            return Ok(None);
        };
        String::from_utf8(first.to_vec())
            .map(Some)
            .map_err(|e| config_fault(&e))
    }

    fn main_checkout_folder_name(&self) -> Result<String, RepositoryIdError> {
        let no_main = || RepositoryIdError::NoMainCheckout {
            common: self.common.clone(),
        };
        if self.common.file_name() != Some(".git") {
            return Err(no_main());
        }
        self.common
            .parent()
            .and_then(Utf8Path::file_name)
            .map(str::to_owned)
            .ok_or_else(no_main)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hand-written [`OriginSource`] that answers from memory.
    struct Fake {
        origin: Option<&'static str>,
        folder: Option<&'static str>,
    }

    impl OriginSource for Fake {
        fn origin(&self) -> Result<Option<String>, RepositoryIdError> {
            Ok(self.origin.map(str::to_owned))
        }

        fn main_checkout_folder_name(&self) -> Result<String, RepositoryIdError> {
            self.folder
                .map(str::to_owned)
                .ok_or_else(|| RepositoryIdError::NoMainCheckout {
                    common: Utf8PathBuf::from("/bare.git"),
                })
        }
    }

    fn from_origin(origin: &'static str) -> Result<RepositoryId, RepositoryIdError> {
        repository_id(&Fake {
            origin: Some(origin),
            folder: Some("checkout"),
        })
    }

    #[test]
    fn every_form_of_one_origin_address_gives_one_id() {
        let cases = [
            ("https with .git", "https://github.com/a/b.git"),
            ("https without .git", "https://github.com/a/b"),
            ("https with a trailing slash", "https://github.com/a/b/"),
            (
                "https with .git and a trailing slash",
                "https://github.com/a/b.git/",
            ),
            ("https with a user", "https://user@github.com/a/b"),
            (
                "https with a user and a password",
                "https://user:secret@github.com/a/b.git",
            ),
            ("http", "http://github.com/a/b"),
            ("scp-like ssh", "git@github.com:a/b"),
            ("scp-like ssh with .git", "git@github.com:a/b.git"),
            ("scp-like ssh with no user", "github.com:a/b.git"),
            (
                "scp-like ssh with a slash after the colon",
                "git@github.com:/a/b.git",
            ),
            ("ssh url with a trailing slash", "ssh://git@GitHub.com/a/b/"),
            ("ssh url with .git", "ssh://git@github.com/a/b.git"),
            ("git protocol", "git://github.com/a/b.git"),
            ("host in upper case", "https://GITHUB.COM/a/b"),
            (
                "spaces around the address",
                "  https://github.com/a/b.git\n",
            ),
        ];
        for (name, address) in cases {
            let id = from_origin(address).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(id.as_str(), "github.com/a/b", "{name}");
        }
    }

    #[test]
    fn the_path_keeps_its_case_and_a_port_stays_with_the_host() {
        let cases = [
            (
                "path case",
                "https://github.com/Owner/Repo.git",
                "github.com/Owner/Repo",
            ),
            (
                "port",
                "ssh://git@Host.example:2222/a/b.git",
                "host.example:2222/a/b",
            ),
            (
                "deep path",
                "https://gitlab.com/group/sub/b.git",
                "gitlab.com/group/sub/b",
            ),
        ];
        for (name, address, want) in cases {
            let id = from_origin(address).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(id.as_str(), want, "{name}");
        }
    }

    #[test]
    fn an_address_with_no_host_or_no_path_is_refused_not_guessed() {
        let cases = [
            ("empty", ""),
            ("local absolute path", "/srv/git/b.git"),
            ("local relative path", "../b"),
            ("file url", "file:///srv/git/b.git"),
            ("no path", "https://github.com"),
            ("only a slash for a path", "https://github.com/"),
            ("only .git for a path", "https://github.com/.git"),
            ("no host", "https:///a/b"),
            ("scp-like with no path", "git@github.com:"),
            ("a user and no host", "ssh://git@/a/b"),
        ];
        for (name, address) in cases {
            match from_origin(address) {
                Err(RepositoryIdError::UnreadableRemote { address: got }) => {
                    assert_eq!(got, address, "{name}");
                }
                other => panic!("{name}: expected UnreadableRemote, got {other:?}"),
            }
        }
    }

    #[test]
    fn no_origin_gives_the_main_checkout_folder_name() {
        let id = repository_id(&Fake {
            origin: None,
            folder: Some("hylla"),
        })
        .expect("an id");
        assert_eq!(id.as_str(), "hylla");
    }

    #[test]
    fn no_origin_and_no_main_checkout_is_a_typed_error() {
        let got = repository_id(&Fake {
            origin: None,
            folder: None,
        });
        assert!(
            matches!(got, Err(RepositoryIdError::NoMainCheckout { .. })),
            "{got:?}"
        );
    }

    /// A main checkout at `<temp>/<name>` and a linked worktree of it at
    /// `<temp>/lane`, laid out on disk as `git worktree add` lays them out.
    fn repository_with_a_worktree(temp: &Utf8Path, name: &str) -> (Utf8PathBuf, Utf8PathBuf) {
        let main = temp.join(name);
        gix::init(main.as_std_path()).expect("gix init");
        let admin = main.join(".git/worktrees/lane");
        std::fs::create_dir_all(&admin).expect("the worktree's git folder");
        std::fs::write(admin.join("commondir"), "../..\n").expect("its commondir");
        let lane = temp.join("lane");
        std::fs::create_dir_all(&lane).expect("the worktree");
        std::fs::write(lane.join(".git"), format!("gitdir: {admin}\n"))
            .expect("the worktree's .git file");
        (main, lane)
    }

    fn temp() -> (tempfile::TempDir, Utf8PathBuf) {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 temp path");
        (dir, root)
    }

    fn id_at(root: &Utf8Path) -> RepositoryId {
        repository_id(&GitFolder::find(root).expect("the git folder")).expect("an id")
    }

    #[test]
    fn two_worktrees_of_one_repository_give_one_id_from_its_origin() {
        let (_dir, temp) = temp();
        let (main, lane) = repository_with_a_worktree(&temp, "checkout");
        let config = main.join(".git/config");
        let mut text = std::fs::read_to_string(&config).expect("the config");
        text.push_str(
            "[remote \"upstream\"]\n\turl = https://example.com/other/repo.git\n\
             [remote \"origin\"]\n\turl = git@GitHub.com:a/b.git\n\
             \tfetch = +refs/heads/*:refs/remotes/origin/*\n",
        );
        std::fs::write(&config, text).expect("write the config");
        assert_eq!(id_at(&main).as_str(), "github.com/a/b");
        assert_eq!(id_at(&lane).as_str(), "github.com/a/b");
    }

    #[test]
    fn a_repository_with_no_origin_gives_its_main_checkout_folder_name() {
        let (_dir, temp) = temp();
        let (main, lane) = repository_with_a_worktree(&temp, "my-project");
        assert_eq!(id_at(&main).as_str(), "my-project");
        assert_eq!(id_at(&lane).as_str(), "my-project");
    }

    #[test]
    fn a_folder_with_no_git_folder_is_not_a_git_repo() {
        let (_dir, temp) = temp();
        assert!(
            matches!(
                GitFolder::find(&temp),
                Err(RepositoryIdError::NotAGitRepo { .. })
            ),
            "a plain folder"
        );
    }
}
