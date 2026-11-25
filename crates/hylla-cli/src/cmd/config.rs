//! `hylla config show` — prints the resolved configuration, with
//! provenance, using the exact same cascade `serve`/`ingest`/`skill`
//! construct their storage from (see [`crate::cmd::common`]).

use hylla_config::{DataDirs, PathProvenance};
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

/// `hylla config show`'s typed result: every resolved on-disk location
/// (every resolved value records its layer) paired with a human
/// string explaining WHY it has that value
/// — the whole point of `config show` is to answer "where does my state
/// live, and what set it there" (an explicit `data_dir`/`HYLLA_DATA_DIR`,
/// the platform default, a `storage.db_path` override, …).
#[derive(Debug, Serialize)]
pub struct ConfigReport {
    /// The resolved data root all default state lives under.
    pub root: String,
    /// Why `root` has its value (data_dir key / platform default / …).
    pub root_provenance: String,
    /// The resolved corpus db (`hylla.db` under root, or an override).
    pub corpus_db: String,
    /// Why `corpus_db` has its value.
    pub corpus_db_provenance: String,
    /// The resolved settings db (`settings.db`, always under root).
    pub settings_db: String,
    /// Why `settings_db` has its value.
    pub settings_db_provenance: String,
    /// The resolved content-addressed blob root (`blobs/` under root).
    pub blobs: String,
    /// Why `blobs` has its value.
    pub blobs_provenance: String,
}

impl ConfigReport {
    /// Flatten a resolved [`DataDirs`] into the printable report, rendering
    /// each field's [`PathProvenance`] via [`describe_provenance`].
    fn from_dirs(dirs: &DataDirs) -> Self {
        Self {
            root: dirs.root.path.to_string(),
            root_provenance: describe_provenance(&dirs.root.provenance),
            corpus_db: dirs.corpus_db.path.to_string(),
            corpus_db_provenance: describe_provenance(&dirs.corpus_db.provenance),
            settings_db: dirs.settings_db.path.to_string(),
            settings_db_provenance: describe_provenance(&dirs.settings_db.provenance),
            blobs: dirs.blobs.path.to_string(),
            blobs_provenance: describe_provenance(&dirs.blobs.provenance),
        }
    }
}

/// Render a [`PathProvenance`] as the short human string `config show`
/// prints. Inner cascade [`hylla_config::Provenance`] (Display: `env:…` /
/// `settings:…` / `built-in default`) is nested so an override reports its
/// originating layer.
fn describe_provenance(p: &PathProvenance) -> String {
    match p {
        PathProvenance::DataDirKey(inner) => format!("data_dir key ({inner})"),
        PathProvenance::FedBase => "tauri-fed base".to_string(),
        PathProvenance::PlatformDefault => "platform default".to_string(),
        PathProvenance::UnderRoot => "under data root".to_string(),
        PathProvenance::GivenRoot => "given root".to_string(),
        PathProvenance::DbPathOverride(inner) => format!("storage.db_path override ({inner})"),
        PathProvenance::Memory => "in-memory sentinel".to_string(),
    }
}

/// Runs `action` against every declaration `env` and its `settings.db` hold.
pub async fn run(env: &common::HostEnv, action: ConfigAction) -> anyhow::Result<ConfigReport> {
    match action {
        ConfigAction::Show => {
            let dirs = common::resolve_dirs(env).await?;
            Ok(ConfigReport::from_dirs(&dirs))
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// (a-equivalent, hermetic) An explicit `data_dir` roots every default
    /// path under it — corpus/settings/blobs all resolve to that dir with
    /// `under data root` provenance, and NO `.hylla/` under cwd. The root is
    /// injected rather than set in the real env, to stay deterministic.
    #[tokio::test]
    async fn show_roots_all_paths_under_an_explicit_data_dir() {
        let dir = tempfile::tempdir().unwrap();
        let root = camino::Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();

        let report = run(&common::HostEnv::with_data_dir(&root), ConfigAction::Show)
            .await
            .expect("config show");
        assert_eq!(report.root, root.as_str());
        assert!(report.root_provenance.starts_with("data_dir key"));
        assert_eq!(report.corpus_db, root.join("hylla.db").as_str());
        assert_eq!(report.corpus_db_provenance, "under data root");
        assert_eq!(report.settings_db, root.join("settings.db").as_str());
        assert_eq!(report.settings_db_provenance, "under data root");
        assert_eq!(report.blobs, root.join("blobs").as_str());
        assert_eq!(report.blobs_provenance, "under data root");
    }

    /// (c) A `storage` row moves the corpus db verbatim (naming the row)
    /// while settings/blobs stay under root.
    #[tokio::test]
    async fn show_reflects_a_storage_row_moving_corpus_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = camino::Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let db = hylla_settings::SettingsDb::open(&root.join("settings.db"))
            .await
            .expect("open settings.db");
        db.setting_set(
            hylla_config::STORAGE_ROW,
            &serde_json::json!({"db_path": "/elsewhere/hylla.db"}),
        )
        .await
        .expect("write the row");

        let env = common::HostEnv::with_data_dir(&root);
        let report = run(&env, ConfigAction::Show).await.expect("config show");
        assert_eq!(report.corpus_db, "/elsewhere/hylla.db");
        assert_eq!(
            report.corpus_db_provenance,
            "storage.db_path override (settings:storage)"
        );
        // settings/blobs unaffected by the corpus override.
        assert_eq!(report.settings_db, root.join("settings.db").as_str());
        assert_eq!(report.blobs, root.join("blobs").as_str());

        db.setting_set(
            hylla_config::STORAGE_ROW,
            &serde_json::json!({"db_path": ":memory:"}),
        )
        .await
        .expect("write the row");
        let report = run(&env, ConfigAction::Show).await.expect("config show");
        assert_eq!(report.corpus_db, ":memory:");
        assert_eq!(report.corpus_db_provenance, "in-memory sentinel");
    }
}
