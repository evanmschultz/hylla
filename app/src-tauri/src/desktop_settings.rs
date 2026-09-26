//! The desktop app's declaration file, layered beneath the environment in
//! every cascade the app builds.
//!
//! A launch from Finder or Spotlight inherits no shell environment, so without
//! a file nothing an operator declares can reach it.
//!
//! A data directory with no file gets [`SHIPPED`] written into it once. That is
//! a DEFINITION delivered to disk, not a compiled fallback: resolution still
//! reads only declarations, every value stays a line the operator can edit, and
//! deleting one still refuses the launch by name.

use std::fmt;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_config::{Cascade, ConfigError, Layer};

/// Keys that locate the file itself: one declared inside it would be read only
/// from the directory it says the data does not live in.
const LOCATING_KEYS: [&str; 1] = ["data_dir"];

/// The declaration a fresh install receives, and the ONE text every shipped
/// value lives in — the repository file is what is written, so the documented
/// example and what lands on disk cannot drift.
///
/// `remote_terminal.bind` is commented out in it, so the shipped state is the
/// server OFF with no socket bound; every key that bind makes required is
/// declared beside it, so uncommenting one line is the whole job.
pub const SHIPPED: &str = include_str!("../../../docs/examples/desktop-settings.toml");

/// The shipped declaration of `key`, when it is one line.
///
/// A multi-line value is deliberately not rendered: a refusal an operator has
/// to scroll is one Rule Zero already calls an accessibility failure.
pub fn shipped_line(key: &str) -> Option<&'static str> {
    let leaf = key.rsplit('.').next()?;
    SHIPPED.lines().map(str::trim_end).find(|line| {
        line.strip_prefix(leaf)
            .is_some_and(|rest| rest.trim_start().starts_with('='))
            && !line.ends_with('[')
    })
}

#[derive(Debug, Clone)]
pub struct DesktopSettings {
    path: Utf8PathBuf,
    /// `None` when no file exists: the environment alone declares.
    file: Option<Layer>,
}

#[derive(Debug)]
pub enum DesktopSettingsError {
    Locate(Box<ConfigError>),
    File {
        path: Utf8PathBuf,
        source: Box<ConfigError>,
    },
    Locating {
        path: Utf8PathBuf,
        key: &'static str,
    },
}

impl fmt::Display for DesktopSettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Locate(e) => write!(
                f,
                "the data directory holding the desktop settings file did not resolve: {}",
                chain(e)
            ),
            Self::File { path, source } => {
                write!(f, "desktop settings file {path} is invalid: {}", chain(source))
            }
            Self::Locating { path, key } => write!(
                f,
                "desktop settings file {path} declares {key}, which locates that file; declare it as {} in the launch environment instead",
                env_var(key)
            ),
        }
    }
}

impl std::error::Error for DesktopSettingsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Locate(e) | Self::File { source: e, .. } => Some(e.as_ref()),
            Self::Locating { .. } => None,
        }
    }
}

/// `ConfigError`'s own text names the file but not the fault; the operator
/// needs both on one line.
pub(crate) fn chain(e: &dyn std::error::Error) -> String {
    let mut text = e.to_string();
    let mut next = e.source();
    while let Some(cause) = next {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        next = cause.source();
    }
    text
}

/// The environment spelling of a dotted key, as `Layer::from_env` reads it.
pub fn env_var(key: &str) -> String {
    format!(
        "{}{}",
        hylla_config::ENV_PREFIX,
        key.to_ascii_uppercase().replace('.', "__")
    )
}

/// Writes [`SHIPPED`] to `path` when nothing is there.
///
/// `create_new` is the whole guard: it is one atomic syscall, so two launches
/// racing cannot interleave a half-written file, and an existing file is never
/// reopened for writing — an operator's edits are not ours to revise.
///
/// Not fatal. A read-only or unwritable data directory still launches, because
/// an absent file is a legitimate state: the environment alone then declares.
fn seed(path: &Utf8Path) {
    use std::io::Write;

    if path.exists() {
        return;
    }
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
        })
        .and_then(|mut file| file.write_all(SHIPPED.as_bytes()));
    match written {
        Ok(()) => log::info!("wrote the shipped declaration to {path}"),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => log::warn!("{path} not written ({e}); the environment alone declares"),
    }
}

impl DesktopSettings {
    /// `locate` must carry only what finds the data directory, since the file
    /// cannot help find itself.
    pub fn load(locate: &Cascade) -> Result<Self, DesktopSettingsError> {
        let path = hylla_config::resolve_data_dirs(locate, None)
            .map_err(|e| DesktopSettingsError::Locate(Box::new(e)))?
            .desktop_settings()
            .path;
        seed(&path);
        let file =
            Layer::from_optional_file(&path).map_err(|source| DesktopSettingsError::File {
                path: path.clone(),
                source: Box::new(source),
            })?;
        if let Some(layer) = &file {
            let mut alone = Cascade::new();
            alone.push(layer.clone());
            if let Some(key) = LOCATING_KEYS
                .into_iter()
                .find(|key| alone.resolve_raw(key).is_ok())
            {
                return Err(DesktopSettingsError::Locating { path, key });
            }
        }
        Ok(Self { path, file })
    }

    pub fn path(&self) -> &Utf8Path {
        &self.path
    }

    /// `Some("remote_terminal")` when the file still carries that table. The
    /// phone link is declared in settings.db only, so the table is named to
    /// the operator rather than silently read or silently ignored.
    pub fn remote_terminal_table(&self) -> Option<&'static str> {
        const TABLE: &str = "remote_terminal";
        self.file
            .as_ref()?
            .keys()
            .any(|key| key.split('.').next() == Some(TABLE))
            .then_some(TABLE)
    }

    /// The file, then `env` above it: per-launch input outranks what is on disk.
    pub fn push_with_env(&self, cascade: &mut Cascade, env: Layer) {
        if let Some(file) = &self.file {
            cascade.push(file.clone());
        }
        cascade.push(env);
    }

    pub fn cascade(&self, env: Layer) -> Cascade {
        let mut cascade = Cascade::new();
        self.push_with_env(&mut cascade, env);
        cascade
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_one_line_declaration_is_rendered_and_a_longer_one_is_not() {
        assert_eq!(
            (
                shipped_line("remote_terminal.failed_auths_before_revoke"),
                shipped_line("remote_terminal.keystroke_tick_ms"),
                // The switch is commented out, so there is no line to restore.
                shipped_line("remote_terminal.bind"),
                // A multi-line array would be a wall of text in a dialog.
                shipped_line("remote_terminal.commands"),
                shipped_line("remote_terminal.no_such_key"),
            ),
            (
                Some("failed_auths_before_revoke = 3"),
                Some("keystroke_tick_ms = 20"),
                None,
                None,
                None,
            )
        );
    }

    #[test]
    fn the_seed_writes_the_shipped_text_and_creates_the_directory() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("nested/desktop-settings.toml"))
            .expect("a utf-8 temp dir");

        seed(&path);

        assert_eq!(std::fs::read_to_string(&path).expect("the seed"), SHIPPED);
    }

    /// The seed must not hold a launch: an unwritable data directory is a real
    /// condition, and the environment alone can still declare.
    #[test]
    fn an_unwritable_path_is_survived_rather_than_refused() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path =
            Utf8PathBuf::from_path_buf(dir.path().join("desktop-settings.toml")).expect("utf-8");
        std::fs::create_dir(&path).expect("a directory where the file goes");

        seed(&path);

        assert!(path.is_dir(), "the seed must not have replaced it");
    }
}
