//! `hylla config show` — prints the resolved configuration, with
//! provenance, using the exact same cascade `serve`/`ingest`/`debrief`
//! construct their storage from (see [`crate::cmd::common`]).

use anyhow::Context;
use camino::Utf8Path;
use serde::Serialize;

use crate::cmd::common;

/// The `config` subcommand tree. A single-variant enum today (only `show`
/// exists) rather than a bare struct — this is where a future `config set`/
/// `config path` action would land without reshaping the CLI surface.
#[derive(Debug, clap::Subcommand)]
pub enum ConfigAction {
    /// Prints the resolved configuration.
    Show,
}

/// `hylla config show`'s typed result.
#[derive(Debug, Serialize)]
pub struct ConfigReport {
    /// The resolved `storage.db_path` value.
    pub db_path: String,
    /// Which cascade layer supplied `db_path` (built-in default / a file /
    /// an env var) — the whole point of `config show` existing at all is to
    /// answer "why is this set to X".
    pub db_path_provenance: String,
}

/// Runs `action` against the cascade rooted at `config_path`.
pub fn run(config_path: Option<&Utf8Path>, action: ConfigAction) -> anyhow::Result<ConfigReport> {
    match action {
        ConfigAction::Show => {
            let cascade = common::build_cascade(config_path)?;
            let resolved: hylla_config::Resolved<String> = cascade
                .resolve("storage.db_path")
                .context("resolve storage.db_path")?;
            Ok(ConfigReport {
                db_path: resolved.value,
                db_path_provenance: resolved.provenance.to_string(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn show_resolves_the_built_in_default_db_path_with_no_config_file() {
        let report = run(None, ConfigAction::Show).expect("config show");
        assert_eq!(report.db_path, ".hylla/db.sqlite3");
        assert_eq!(report.db_path_provenance, "built-in default");
    }

    #[test]
    fn show_reflects_a_file_override_and_its_provenance() {
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        std::fs::write(&path, "[storage]\ndb_path = \":memory:\"\n").unwrap();

        let report = run(Some(&path), ConfigAction::Show).expect("config show");
        assert_eq!(report.db_path, ":memory:");
        assert!(report.db_path_provenance.starts_with("file:"));
    }
}
