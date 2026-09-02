//! Provenance tracking for cascade-resolved config values.
//!
//! Every value the [`crate::Cascade`] resolves remembers exactly which
//! layer produced it, so a diagnostic (e.g. a future `hylla config show`)
//! can always answer "why is this set to X" instead of just "what is X".
//! This is load-bearing for the fail-loud cascade: silently losing
//! provenance would make a misconfigured env var indistinguishable from an
//! intentional file override.

use std::fmt;

use camino::Utf8PathBuf;

/// Identifies the layer that ultimately supplied a resolved config value.
///
/// `Cascade` resolution always prefers the layer pushed *last* (the most
/// specific layer that defines a given key) over earlier ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Provenance {
    /// The crate's built-in default layer (least specific).
    Default,
    /// A TOML config file, identified by its path.
    File(Utf8PathBuf),
    /// A `HYLLA_`-prefixed environment variable, identified by its exact
    /// name (most specific — env always wins over file and default).
    Env(String),
    /// A settings.db row, identified by the exact key it was stored under.
    ///
    /// A stored row SHADOWS the lower layers, so it names its source: an
    /// operator asking why a value changed must be able to reach the row that
    /// changed it rather than be told only that "something overrode this".
    Settings(String),
}

impl fmt::Display for Provenance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Provenance::Default => write!(f, "built-in default"),
            Provenance::File(path) => write!(f, "file:{path}"),
            Provenance::Env(name) => write!(f, "env:{name}"),
            Provenance::Settings(key) => write!(f, "settings:{key}"),
        }
    }
}

/// A resolved value paired with the layer that produced it.
///
/// Kept as a distinct wrapper (rather than discarding provenance after
/// resolution) so every caller of [`crate::Cascade::resolve`] can inspect
/// *why* a value has the value it has, not just the value itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved<T> {
    /// The resolved, deserialized value.
    pub value: T,
    /// The layer that supplied `value`.
    pub provenance: Provenance,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_default() {
        assert_eq!(Provenance::Default.to_string(), "built-in default");
    }

    #[test]
    fn display_file() {
        let p = Provenance::File(Utf8PathBuf::from("/etc/hylla/config.toml"));
        assert_eq!(p.to_string(), "file:/etc/hylla/config.toml");
    }

    #[test]
    fn display_env() {
        let p = Provenance::Env("HYLLA_STORAGE__BACKEND".to_owned());
        assert_eq!(p.to_string(), "env:HYLLA_STORAGE__BACKEND");
    }

    #[test]
    fn display_settings() {
        let p = Provenance::Settings("prompts.rust-project.code.Function.summarize".to_owned());
        assert_eq!(
            p.to_string(),
            "settings:prompts.rust-project.code.Function.summarize"
        );
    }
}
