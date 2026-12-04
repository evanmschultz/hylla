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
    /// The `origin` address names a host but has a form this function does
    /// not read: no path, an empty host, an id that would keep an `@`, a
    /// `?`, a `#` or a space, or a user and password no one can tell from a
    /// query. No id is guessed. The address is kept redacted: nothing left of
    /// its last `@`, and no query or fragment.
    #[error("cannot read the origin address {address:?} as a host and a path")]
    UnreadableRemote {
        /// The address as the config holds it, redacted.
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
/// it has no `origin` or an `origin` that names no host (a local path or a
/// `file://` address).
///
/// # Errors
/// Whatever `source` fails with, and [`RepositoryIdError::UnreadableRemote`]
/// for an `origin` address with a host of a form [`normalize_remote`]
/// refuses.
pub fn repository_id(source: &impl OriginSource) -> Result<RepositoryId, RepositoryIdError> {
    let from_origin = match source.origin()? {
        Some(address) => read_remote(&address)?,
        None => None,
    };
    match from_origin {
        Some(id) => Ok(id),
        None => Ok(RepositoryId(source.main_checkout_folder_name()?)),
    }
}

/// An `origin` address made uniform: the host in lower case, then the path,
/// with no scheme, no user, no query, no fragment, no trailing slash and no
/// trailing `.git`. A port is kept after the host.
/// `https://github.com/a/b.git`, `git@github.com:a/b` and
/// `ssh://git@GitHub.com/a/b/` all give `github.com/a/b`. The case of the
/// path is kept: a server may tell paths apart by case.
///
/// The user and password end at the LAST `@` after the scheme, so a password
/// that holds a `:` or a raw `/` never reaches the id. When a `?` or a `#`
/// stands left of that `@`, no one can tell a password from a query, and the
/// address is refused. Right of it, the query and fragment start at the first
/// `?` or `#` and are dropped.
///
/// # Errors
/// [`RepositoryIdError::UnreadableRemote`] for an address with no host or no
/// path, a local path, a `file://` address, or an id that would still hold an
/// `@`, a `?`, a `#` or a space.
pub fn normalize_remote(address: &str) -> Result<RepositoryId, RepositoryIdError> {
    read_remote(address)?.ok_or_else(|| unreadable(address))
}

/// As [`normalize_remote`], but `Ok(None)` for an address that names no
/// host: a local path or a `file://` address.
fn read_remote(address: &str) -> Result<Option<RepositoryId>, RepositoryIdError> {
    let text = address.trim();
    if text.is_empty() {
        return Err(unreadable(address));
    }
    let (scheme, rest) = split_scheme(text);
    match scheme {
        Some(scheme) if scheme.eq_ignore_ascii_case("file") => return Ok(None),
        Some(_) => {}
        // The scp-like form `[user@]host:path` has a colon before any slash;
        // with no such colon the address is a local path.
        None => {
            if rest.find([':', '/']).map(|at| rest.as_bytes()[at]) != Some(b':') {
                return Ok(None);
            }
        }
    }
    let rest = match rest.rfind('@') {
        Some(at) if rest[..at].contains(['?', '#']) => return Err(unreadable(address)),
        Some(at) => &rest[at + 1..],
        None => rest,
    };
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let separator = if scheme.is_some() { '/' } else { ':' };
    let (host, path) = rest
        .split_once(separator)
        .ok_or_else(|| unreadable(address))?;
    let path = path.trim_matches('/');
    let path = path
        .strip_suffix(".git")
        .unwrap_or(path)
        .trim_end_matches('/');
    if host.is_empty() || host.contains('/') || path.is_empty() {
        return Err(unreadable(address));
    }
    let id = format!("{}/{path}", host.to_ascii_lowercase());
    if id.contains(['@', '?', '#']) || id.contains(char::is_whitespace) {
        return Err(unreadable(address));
    }
    Ok(Some(RepositoryId(id)))
}

/// The scheme of a URL-form address and the rest after its `://`, or no
/// scheme and the whole address. A scheme is a letter, then letters, digits,
/// `+`, `-` or `.`, so text of a password is never read as one.
fn split_scheme(text: &str) -> (Option<&str>, &str) {
    match text.split_once("://") {
        Some((scheme, rest))
            if scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) =>
        {
            (Some(scheme), rest)
        }
        _ => (None, text),
    }
}

fn unreadable(address: &str) -> RepositoryIdError {
    RepositoryIdError::UnreadableRemote {
        address: redacted(address),
    }
}

/// `address` as an error may keep and show it: an address may carry a token
/// in its user and password or in its query. Nothing left of the last `@`
/// and no query or fragment is kept; when a `?` or a `#` stands left of
/// that `@`, only the scheme is.
fn redacted(address: &str) -> String {
    let text = address.trim();
    let (prefix, rest) = match split_scheme(text) {
        (Some(scheme), rest) => (format!("{scheme}://"), rest),
        (None, rest) => (String::new(), rest),
    };
    let rest = match rest.rfind('@') {
        Some(at) if rest[..at].contains(['?', '#']) => return format!("{prefix}<hidden>"),
        Some(at) => &rest[at + 1..],
        None => rest,
    };
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    format!("{prefix}{rest}")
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

    /// Text a test address carries that no id and no error may show.
    const SECRETS: [&str; 8] = [
        "token",
        "user",
        "git@",
        "pa/ss",
        "pa?ss",
        "private_token",
        "X",
        "email",
    ];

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
            (
                "https with a user and a token",
                "https://user:token@github.com/a/b",
            ),
            (
                "scp-like with a user and a token",
                "user:token@github.com:a/b",
            ),
            (
                "https with a slash in the password",
                "https://user:pa/ss@github.com/a/b",
            ),
            (
                "https with a query",
                "https://github.com/a/b?private_token=X",
            ),
            (
                "https with .git and a query",
                "https://github.com/a/b.git?private_token=X",
            ),
            ("https with a fragment", "https://github.com/a/b#frag"),
            (
                "scp-like with a query",
                "git@github.com:a/b.git?private_token=X",
            ),
        ];
        for (name, address) in cases {
            let id = from_origin(address).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(id.as_str(), "github.com/a/b", "{name}");
            for secret in SECRETS {
                assert!(!id.as_str().contains(secret), "{name}: {secret:?} in {id}");
            }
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

    /// Each case: its name, the address, and the address the error keeps,
    /// which never holds the user or the password.
    #[test]
    fn an_address_with_no_host_or_no_path_is_refused_not_guessed() {
        let cases = [
            ("empty", "", ""),
            ("only spaces", "  ", ""),
            ("no path", "https://github.com", "https://github.com"),
            (
                "only a slash for a path",
                "https://github.com/",
                "https://github.com/",
            ),
            (
                "only .git for a path",
                "https://github.com/.git",
                "https://github.com/.git",
            ),
            ("no host", "https:///a/b", "https:///a/b"),
            ("scp-like with no path", "git@github.com:", "github.com:"),
            ("a user and no host", "ssh://git@/a/b", "ssh:///a/b"),
            (
                "a user and a token and no path",
                "https://user:token@host",
                "https://host",
            ),
            (
                "a user and a token and only a slash for a path",
                "https://user:token@host/",
                "https://host/",
            ),
            (
                "scp-like with a user and a token and no path",
                "user:token@host:",
                "host:",
            ),
            (
                "a slash in the password and no path",
                "https://user:pa/ss@host",
                "https://host",
            ),
            (
                "a query and no path",
                "https://host?private_token=X",
                "https://host",
            ),
            (
                "an @ in the query",
                "https://host/a/b?email=a@b",
                "https://<hidden>",
            ),
            (
                "a ? in the password",
                "https://user:pa?ss@host/a/b",
                "https://<hidden>",
            ),
            (
                "a space in the path",
                "https://host/a b/c",
                "https://host/a b/c",
            ),
        ];
        for (name, address, kept) in cases {
            match from_origin(address) {
                Err(error @ RepositoryIdError::UnreadableRemote { .. }) => {
                    let RepositoryIdError::UnreadableRemote { address: got } = &error else {
                        unreachable!()
                    };
                    assert_eq!(got, kept, "{name}");
                    let shown = error.to_string();
                    for secret in SECRETS {
                        assert!(
                            !shown.contains(secret),
                            "{name}: {secret:?} shown in {shown}"
                        );
                    }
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
    fn an_origin_with_no_host_gives_the_main_checkout_folder_name() {
        let cases = [
            ("local absolute path", "/srv/git/b.git"),
            ("local relative path", "../b"),
            ("a slash before the colon", "./a:b"),
            ("file url", "file:///srv/git/b.git"),
            ("file url in upper case", "FILE:///srv/git/b.git"),
        ];
        for (name, address) in cases {
            let id = repository_id(&Fake {
                origin: Some(address),
                folder: Some("hylla"),
            })
            .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(id.as_str(), "hylla", "{name}");
            let got = repository_id(&Fake {
                origin: Some(address),
                folder: None,
            });
            assert!(
                matches!(got, Err(RepositoryIdError::NoMainCheckout { .. })),
                "{name}, no main checkout: {got:?}"
            );
        }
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
    fn a_repository_whose_origin_is_a_local_path_gives_its_main_checkout_folder_name() {
        let (_dir, temp) = temp();
        let (main, lane) = repository_with_a_worktree(&temp, "my-project");
        let config = main.join(".git/config");
        let mut text = std::fs::read_to_string(&config).expect("the config");
        text.push_str(&format!(
            "[remote \"origin\"]\n\turl = {temp}/upstream.git\n"
        ));
        std::fs::write(&config, text).expect("write the config");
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
