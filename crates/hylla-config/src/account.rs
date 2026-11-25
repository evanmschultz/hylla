//! The account this process runs as, read from the system's account database, and the `hylla`
//! command a terminal of that account runs.
//!
//! A daemon that took over from another one starts with an empty environment, so `HOME`, `USER`
//! and `SHELL` cannot name the account. The account database names it for the process's own
//! uid, and no variable moves it.

use camino::{Utf8Path, Utf8PathBuf};
use thiserror::Error;

/// The folder under the home that holds the `hylla` link the desktop app installs.
pub const HYLLA_LINK_DIR: &str = ".local/bin";

/// The file name under which the Hylla program answers as the command line.
pub const HYLLA_COMMAND: &str = "hylla";

/// One field of the account's record, as a refusal names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountField {
    /// The home folder.
    Home,
    /// The user name.
    User,
    /// The login shell.
    Shell,
}

impl std::fmt::Display for AccountField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Home => "home folder",
            Self::User => "user name",
            Self::Shell => "login shell",
        })
    }
}

/// Why the account could not be read.
#[derive(Debug, Error)]
pub enum AccountError {
    /// The database holds no record for this uid.
    #[error("the account database has no record for uid {uid}")]
    NoRecord {
        /// The uid looked up.
        uid: u32,
    },
    /// The database could not be read.
    #[error("the account database could not be read for uid {uid}")]
    Unreadable {
        /// The uid looked up.
        uid: u32,
        /// The system's reason.
        #[source]
        source: std::io::Error,
    },
    /// The record leaves a field out or empty.
    #[error("the account's record names no {0}")]
    Missing(AccountField),
    /// A field is not UTF-8, and Hylla's paths and words are UTF-8.
    #[error("the account's {0} is not UTF-8")]
    NotUtf8(AccountField),
    /// A path field is not an absolute path.
    #[error("the account's {0} is not an absolute path")]
    NotAbsolute(AccountField),
    /// This platform has no account database to read.
    #[error("this platform has no account database to read")]
    Unsupported,
}

/// The account this process runs as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// The home folder. Absolute.
    pub home: Utf8PathBuf,
    /// The user name.
    pub user: String,
    /// The login shell. Absolute.
    pub shell: Utf8PathBuf,
}

/// The account of this process's uid, read from the account database. No variable is read.
///
/// # Errors
/// [`AccountError`]: no record, an unreadable database, or a home, user or shell that is
/// missing, not UTF-8, or (for a path) not absolute.
#[cfg(unix)]
pub fn account_from_passwd() -> Result<Account, AccountError> {
    account_from_record(read_record()?)
}

/// The account of this process. This platform has no account database, so it is always
/// refused.
///
/// # Errors
/// Always [`AccountError::Unsupported`].
#[cfg(not(unix))]
pub fn account_from_passwd() -> Result<Account, AccountError> {
    Err(AccountError::Unsupported)
}

/// Where the desktop app links the `hylla` command under `home`. Nothing is read.
#[must_use]
pub fn hylla_link(home: &Utf8Path) -> Utf8PathBuf {
    home.join(HYLLA_LINK_DIR).join(HYLLA_COMMAND)
}

/// Why the installed `hylla` command cannot be run.
#[derive(Debug, Error)]
pub enum HyllaLinkError {
    /// Nothing is there, or the link points at nothing.
    #[cfg_attr(
        target_os = "macos",
        error(
            "the hylla command is not installed at {link}; install it from the About page \
             of the app"
        )
    )]
    #[cfg_attr(
        not(target_os = "macos"),
        error("the hylla command is not installed at {link}")
    )]
    Missing {
        /// The link's path.
        link: Utf8PathBuf,
    },
    /// What the link names is not a file.
    #[error("{link} is not a program file")]
    NotAFile {
        /// The link's path.
        link: Utf8PathBuf,
    },
    /// This account may not run what the link names.
    #[error("{link} is not executable by this account")]
    NotExecutable {
        /// The link's path.
        link: Utf8PathBuf,
    },
    /// The path could not be read.
    #[error("{link} could not be read")]
    Unreadable {
        /// The link's path.
        link: Utf8PathBuf,
        /// The system's reason.
        #[source]
        source: std::io::Error,
    },
}

/// The `hylla` command installed under `home`, as the path of its link, after a check that the
/// link leads to a file this account may run. The link's own path is given, never its target:
/// the app's program answers as the command line only under the name `hylla`.
///
/// # Errors
/// [`HyllaLinkError`] when nothing is there, the target is not a file, this account may not run
/// it, or the path cannot be read.
pub fn installed_hylla(home: &Utf8Path) -> Result<Utf8PathBuf, HyllaLinkError> {
    let link = hylla_link(home);
    let target = match std::fs::metadata(&link) {
        Ok(target) => target,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(HyllaLinkError::Missing { link });
        }
        Err(source) => return Err(HyllaLinkError::Unreadable { link, source }),
    };
    if !target.is_file() {
        return Err(HyllaLinkError::NotAFile { link });
    }
    #[cfg(unix)]
    may_run(&link)?;
    Ok(link)
}

/// Refuses `link` unless this account may run what it names. The system decides, so the owner,
/// group and other bits each count only for the accounts they cover.
#[cfg(unix)]
fn may_run(link: &Utf8Path) -> Result<(), HyllaLinkError> {
    let Ok(path) = std::ffi::CString::new(link.as_str()) else {
        return Err(HyllaLinkError::Unreadable {
            link: link.to_owned(),
            source: std::io::Error::from(std::io::ErrorKind::InvalidInput),
        });
    };
    // SAFETY: `path` is a live NUL-terminated string; access reads it and keeps nothing.
    if unsafe { libc::access(path.as_ptr(), libc::X_OK) } == 0 {
        return Ok(());
    }
    let source = std::io::Error::last_os_error();
    Err(if source.raw_os_error() == Some(libc::EACCES) {
        HyllaLinkError::NotExecutable {
            link: link.to_owned(),
        }
    } else {
        HyllaLinkError::Unreadable {
            link: link.to_owned(),
            source,
        }
    })
}

/// The raw fields of one record. A field is `None` when the record holds no pointer for it.
#[cfg(unix)]
pub(crate) struct Record {
    pub(crate) name: Option<std::ffi::OsString>,
    pub(crate) home: Option<std::ffi::OsString>,
    pub(crate) shell: Option<std::ffi::OsString>,
}

/// The record of this process's uid.
#[cfg(unix)]
pub(crate) fn read_record() -> Result<Record, AccountError> {
    // SAFETY: getuid cannot fail and touches no memory of ours.
    let uid = unsafe { libc::getuid() };
    read_record_for(uid)
}

/// The record of `uid`, read with `getpwuid_r`.
#[cfg(unix)]
fn read_record_for(uid: libc::uid_t) -> Result<Record, AccountError> {
    // A record never needs this much; past it the database is broken.
    const MAX_BUF: usize = 1 << 20;
    // SAFETY: sysconf reads a system constant and touches no memory of ours.
    let suggested = unsafe { libc::sysconf(libc::_SC_GETPW_R_SIZE_MAX) };
    // -1 means the system names no size.
    let mut len = usize::try_from(suggested)
        .ok()
        .filter(|n| *n > 0)
        .unwrap_or(4096);
    loop {
        let mut buf = vec![0u8; len];
        // SAFETY: an all-zero passwd is a valid value of a C struct of pointers and integers;
        // getpwuid_r fills it.
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: every pointer is to live memory of the length passed, and `buf` outlives every
        // read of the strings `pwd` points into.
        let rc = unsafe {
            libc::getpwuid_r(
                uid,
                &raw mut pwd,
                buf.as_mut_ptr().cast(),
                buf.len(),
                &raw mut found,
            )
        };
        // A record longer than the buffer asks for a bigger one.
        if rc == libc::ERANGE && len < MAX_BUF {
            len *= 2;
            continue;
        }
        // Some systems answer a uid with no record by one of these instead of an empty result.
        if rc == libc::ENOENT || rc == libc::ESRCH {
            return Err(AccountError::NoRecord { uid });
        }
        if rc != 0 {
            return Err(AccountError::Unreadable {
                uid,
                source: std::io::Error::from_raw_os_error(rc),
            });
        }
        if found.is_null() {
            return Err(AccountError::NoRecord { uid });
        }
        // SAFETY: each field is null or points into `buf`, NUL-terminated by getpwuid_r, and
        // `buf` is alive here.
        let record = unsafe {
            Record {
                name: c_field(pwd.pw_name),
                home: c_field(pwd.pw_dir),
                shell: c_field(pwd.pw_shell),
            }
        };
        return Ok(record);
    }
}

/// A copy of the C string at `ptr`, or `None` for a null pointer.
///
/// # Safety
/// `ptr` is null or points to a live NUL-terminated string.
#[cfg(unix)]
unsafe fn c_field(ptr: *const libc::c_char) -> Option<std::ffi::OsString> {
    use std::os::unix::ffi::OsStrExt;
    if ptr.is_null() {
        return None;
    }
    // SAFETY: the caller's contract.
    let text = unsafe { std::ffi::CStr::from_ptr(ptr) };
    Some(std::ffi::OsStr::from_bytes(text.to_bytes()).to_os_string())
}

/// The account a record names, or the first field that fails.
#[cfg(unix)]
fn account_from_record(record: Record) -> Result<Account, AccountError> {
    Ok(Account {
        home: absolute_field(record.home, AccountField::Home)?,
        user: text_field(record.name, AccountField::User)?,
        shell: absolute_field(record.shell, AccountField::Shell)?,
    })
}

/// A field as UTF-8 text. An empty field counts as missing.
#[cfg(unix)]
fn text_field(
    value: Option<std::ffi::OsString>,
    field: AccountField,
) -> Result<String, AccountError> {
    value
        .filter(|value| !value.is_empty())
        .ok_or(AccountError::Missing(field))?
        .into_string()
        .map_err(|_| AccountError::NotUtf8(field))
}

/// A field as an absolute UTF-8 path.
#[cfg(unix)]
fn absolute_field(
    value: Option<std::ffi::OsString>,
    field: AccountField,
) -> Result<Utf8PathBuf, AccountError> {
    let path = Utf8PathBuf::from(text_field(value, field)?);
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(AccountError::NotAbsolute(field))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::fs::Permissions;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::PermissionsExt;

    fn record(name: &str, home: &str, shell: &str) -> Record {
        Record {
            name: Some(name.into()),
            home: Some(home.into()),
            shell: Some(shell.into()),
        }
    }

    fn utf8(path: &std::path::Path) -> Utf8PathBuf {
        Utf8PathBuf::from_path_buf(path.to_path_buf()).expect("the temp folder is UTF-8")
    }

    /// It fails when the account is read from `HOME`, `USER` or `SHELL` rather than from the
    /// account database.
    #[test]
    fn the_account_comes_from_the_database_and_never_from_the_environment() {
        let _lock = crate::lock_env();
        let _home = crate::RestoreVar::set("HOME", "/hylla-not-the-home");
        let _user = crate::RestoreVar::set("USER", "hylla-not-the-user");
        let _shell = crate::RestoreVar::set("SHELL", "/hylla-not-the-shell");
        let account = account_from_passwd().expect("this process's account has a record");
        assert_ne!(account.home.as_str(), "/hylla-not-the-home");
        assert_ne!(account.user.as_str(), "hylla-not-the-user");
        assert_ne!(account.shell.as_str(), "/hylla-not-the-shell");
        assert!(account.home.is_absolute());
        assert!(account.shell.is_absolute());
        assert!(!account.user.is_empty());
    }

    /// It fails when a uid with no record reads as an account or as a broken database.
    #[test]
    fn a_uid_with_no_record_is_refused_as_no_record() {
        let uid = 4_000_000_001;
        let err = read_record_for(uid)
            .err()
            .expect("no account holds this uid");
        assert!(
            matches!(err, AccountError::NoRecord { uid: got } if got == uid),
            "{err}"
        );
    }

    /// It fails when a whole record does not become the account it names.
    #[test]
    fn a_whole_record_becomes_its_account() {
        let account = account_from_record(record("ada", "/Users/ada", "/bin/zsh"))
            .expect("a whole record is an account");
        assert_eq!(
            account,
            Account {
                home: "/Users/ada".into(),
                user: "ada".into(),
                shell: "/bin/zsh".into(),
            }
        );
    }

    /// It fails when a missing, empty, relative or non-UTF-8 field passes, or is named as
    /// another field.
    #[test]
    fn each_bad_field_is_refused_by_its_own_name() {
        let mut no_home = record("ada", "/Users/ada", "/bin/zsh");
        no_home.home = None;
        assert!(matches!(
            account_from_record(no_home),
            Err(AccountError::Missing(AccountField::Home))
        ));
        assert!(matches!(
            account_from_record(record("", "/Users/ada", "/bin/zsh")),
            Err(AccountError::Missing(AccountField::User))
        ));
        assert!(matches!(
            account_from_record(record("ada", "/Users/ada", "")),
            Err(AccountError::Missing(AccountField::Shell))
        ));
        assert!(matches!(
            account_from_record(record("ada", "Users/ada", "/bin/zsh")),
            Err(AccountError::NotAbsolute(AccountField::Home))
        ));
        assert!(matches!(
            account_from_record(record("ada", "/Users/ada", "zsh")),
            Err(AccountError::NotAbsolute(AccountField::Shell))
        ));
        let mut not_text = record("ada", "/Users/ada", "/bin/zsh");
        not_text.name = Some(OsString::from_vec(vec![b'a', 0xff]));
        assert!(matches!(
            account_from_record(not_text),
            Err(AccountError::NotUtf8(AccountField::User))
        ));
    }

    /// It fails when the link's path is not `<home>/.local/bin/hylla`.
    #[test]
    fn the_link_is_under_the_home() {
        assert_eq!(
            hylla_link(Utf8Path::new("/Users/ada")).as_str(),
            "/Users/ada/.local/bin/hylla"
        );
    }

    /// It fails when an installed link is refused, or when its target is given in place of the
    /// link.
    #[test]
    fn an_installed_link_to_a_program_gives_the_link() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let home = utf8(dir.path());
        let program = home.join("Hylla");
        std::fs::write(&program, b"#!/bin/sh\n").expect("the program is written");
        std::fs::set_permissions(&program, Permissions::from_mode(0o755))
            .expect("the program is made executable");
        std::fs::create_dir_all(home.join(HYLLA_LINK_DIR)).expect("the link folder is made");
        std::os::unix::fs::symlink(&program, hylla_link(&home)).expect("the link is made");
        assert_eq!(
            installed_hylla(&home).expect("the link leads to a program"),
            hylla_link(&home)
        );
    }

    /// It fails when no link, a link to nothing, a folder or a file that may not run passes.
    #[test]
    fn a_link_that_cannot_run_is_refused_by_its_cause() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let home = utf8(dir.path());
        assert!(matches!(
            installed_hylla(&home),
            Err(HyllaLinkError::Missing { .. })
        ));

        std::fs::create_dir_all(home.join(HYLLA_LINK_DIR)).expect("the link folder is made");
        let link = hylla_link(&home);
        std::os::unix::fs::symlink(home.join("gone"), &link).expect("the link is made");
        assert!(matches!(
            installed_hylla(&home),
            Err(HyllaLinkError::Missing { .. })
        ));
        std::fs::remove_file(&link).expect("the link is removed");

        std::fs::create_dir(&link).expect("a folder in its place");
        assert!(matches!(
            installed_hylla(&home),
            Err(HyllaLinkError::NotAFile { .. })
        ));
        std::fs::remove_dir(&link).expect("the folder is removed");

        std::fs::write(&link, b"#!/bin/sh\n").expect("a plain file in its place");
        std::fs::set_permissions(&link, Permissions::from_mode(0o644))
            .expect("the file is made not executable");
        assert!(matches!(
            installed_hylla(&home),
            Err(HyllaLinkError::NotExecutable { .. })
        ));
    }

    /// It fails when a file only its group may run passes for its owner, so any execute bit
    /// counts in place of the one that covers this account.
    #[test]
    fn a_file_only_its_group_may_run_is_refused_to_its_owner() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let home = utf8(dir.path());
        std::fs::create_dir_all(home.join(HYLLA_LINK_DIR)).expect("the link folder is made");
        let link = hylla_link(&home);
        std::fs::write(&link, b"#!/bin/sh\n").expect("a plain file in its place");
        std::fs::set_permissions(&link, Permissions::from_mode(0o670))
            .expect("only the group may run the file");
        assert!(matches!(
            installed_hylla(&home),
            Err(HyllaLinkError::NotExecutable { .. })
        ));
    }

    /// It fails when a path the system cannot walk reads as a missing command.
    #[test]
    fn a_path_through_a_file_is_refused_as_unreadable() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let home = utf8(dir.path());
        std::fs::write(home.join(".local"), b"").expect("a file where the folder goes");
        assert!(matches!(
            installed_hylla(&home),
            Err(HyllaLinkError::Unreadable { .. })
        ));
    }
}
