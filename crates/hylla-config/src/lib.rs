//! Layered, fail-loud configuration for Hylla — the ONLY crate that reads
//! `std::env` or config files.
//!
//! Every other crate that needs a configuration value goes through a
//! [`Cascade`] built here, never `std::env::var`/`std::fs::read` directly.
//! Centralizing the read means:
//!
//! - Precedence is uniform everywhere: built-in defaults < a TOML file <
//!   the process environment (most-specific-wins), and every resolved
//!   value keeps [`Provenance`] recording which layer set it.
//! - A required key that is missing from every layer is a typed
//!   [`ConfigError::MissingKey`], never a silently-assumed default — Hylla
//!   fails loud rather than running with a guessed value.
//! - Per-model analogy thresholds ([`ThresholdTable`]) are read from one
//!   place, so nobody accidentally hardcodes a universal constant
//!   (§1.1.25 PER-MODEL THRESHOLDS is a hard product invariant: different
//!   embedding/judge models have different score distributions).

pub mod cascade;
pub mod layers;
pub mod provenance;
pub mod thresholds;

pub use cascade::Cascade;
pub use layers::Layer;
pub use provenance::{Provenance, Resolved};
pub use thresholds::{ModelThresholds, ThresholdTable};

use camino::Utf8PathBuf;
use thiserror::Error;

/// Every way config resolution can fail.
///
/// All variants are typed and loud on purpose — callers branch on the
/// variant, never on a formatted message, and none of them represent a
/// silently-assumed default.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// A required dotted key was not present in any layer of the cascade.
    #[error("required config key `{0}` was not set in any layer (no silent default)")]
    MissingKey(String),

    /// A per-model threshold lookup found no entry for the given model id.
    #[error(
        "no thresholds configured for model `{0}` (per-model thresholds are required, \
         there is no universal fallback)"
    )]
    MissingModelThresholds(String),

    /// A config file could not be read from disk.
    #[error("failed to read config file {path}")]
    ReadFile {
        path: Utf8PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// A config file (or the built-in defaults string) was not valid TOML.
    #[error("failed to parse TOML in {path}")]
    ParseToml {
        path: Utf8PathBuf,
        #[source]
        source: toml::de::Error,
    },

    /// A resolved raw TOML value could not be deserialized into the type
    /// the caller requested.
    #[error("failed to deserialize config key `{key}` into the requested type")]
    Deserialize {
        key: String,
        #[source]
        source: toml::de::Error,
    },
}
