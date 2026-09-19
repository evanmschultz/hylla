//! The desktop app's declaration file, layered beneath the environment in
//! every cascade the app builds.
//!
//! A launch from Finder or Spotlight inherits no shell environment, so without
//! a file nothing an operator declares can reach it.

use std::fmt;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_config::{Cascade, ConfigError, Layer};

/// Keys that locate the file itself: one declared inside it would be read only
/// from the directory it says the data does not live in.
const LOCATING_KEYS: [&str; 1] = ["data_dir"];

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

impl DesktopSettings {
    /// `locate` must carry only what finds the data directory, since the file
    /// cannot help find itself.
    pub fn load(locate: &Cascade) -> Result<Self, DesktopSettingsError> {
        let path = hylla_config::resolve_data_dirs(locate, None)
            .map_err(|e| DesktopSettingsError::Locate(Box::new(e)))?
            .desktop_settings()
            .path;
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
