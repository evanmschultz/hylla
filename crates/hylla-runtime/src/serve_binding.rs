//! What a RUN hands every `hylla serve` it starts, whatever route started it.
//!
//! A spawned server resolves its state root from its own environment, and every process Hylla
//! spawns starts from a cleared one. Unbound, it would open the platform default — the
//! developer's real store — while the run it serves reads another. So the run passes the root IT
//! resolved, the same way it hands over the run dir: not declared, not overridable, and not a
//! name a route may list (the reserved `HYLLA_` prefix is refused on `upstream_env_names`).
//!
//! The prompt profile is the one the run's artifact was INGESTED under — the ingest's
//! declaration, read back, never a compiled default. An artifact with none recorded binds none,
//! and a server asked for a prompt then says so rather than guessing one.

use std::collections::BTreeMap;

use hylla_config::{DATA_DIR_VAR, DataDirs, PathProvenance};
use hylla_settings::{ProfileName, SettingsDb};

use crate::RuntimeError;

/// The `hylla serve` flag the prompt profile rides.
pub const PROMPT_PROFILE_FLAG: &str = "--prompt-profile";

/// One run's binding for every server it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunServe {
    data_dir: String,
    prompt_profile: Option<ProfileName>,
}

impl RunServe {
    /// A binding over the resolved state root `data_dir` and an already-resolved
    /// `prompt_profile`.
    pub fn new(data_dir: impl Into<String>, prompt_profile: Option<ProfileName>) -> Self {
        Self {
            data_dir: data_dir.into(),
            prompt_profile,
        }
    }

    /// The binding for a run over `(artifact_id, branch)`: `dirs`' root, and the profile that
    /// pair was ingested under.
    ///
    /// # Errors
    /// [`RuntimeError::CorpusDbOverridden`] when `dirs`' corpus db is not the one under the
    /// root; [`RuntimeError::Settings`] on the read, including a corrupt recorded profile.
    pub async fn resolve(
        settings: &SettingsDb,
        dirs: &DataDirs,
        artifact_id: &str,
        branch: &str,
    ) -> Result<Self, RuntimeError> {
        refuse_corpus_override(dirs)?;
        let prompt_profile = settings
            .artifact_prompt_profile_get(artifact_id, branch)
            .await?;
        Ok(Self::new(dirs.root.path.as_str(), prompt_profile))
    }

    /// The state root every server this run starts is pointed at.
    pub fn data_dir(&self) -> &str {
        &self.data_dir
    }

    /// The profile bound on every server this run starts, if the artifact recorded one.
    pub fn prompt_profile(&self) -> Option<&ProfileName> {
        self.prompt_profile.as_ref()
    }

    /// The environment a server this run starts is launched with.
    pub fn server_env(&self) -> BTreeMap<String, String> {
        BTreeMap::from([(DATA_DIR_VAR.to_owned(), self.data_dir.clone())])
    }

    /// Appends the run's own server flags to a route's upstream `args`.
    ///
    /// # Errors
    /// [`RuntimeError::UpstreamRunBinding`] when `args` already names one.
    pub(crate) fn bind_args(
        &self,
        agent_type: &str,
        args: &mut Vec<String>,
    ) -> Result<(), RuntimeError> {
        refuse_run_bindings(agent_type, args)?;
        if let Some(profile) = &self.prompt_profile {
            args.extend([PROMPT_PROFILE_FLAG.to_owned(), profile.as_str().to_owned()]);
        }
        Ok(())
    }
}

/// Refuses a corpus db resolved anywhere but under the root: the root is all a server is handed,
/// so any other corpus splits the run from its agents.
///
/// # Errors
/// [`RuntimeError::CorpusDbOverridden`], naming where the override came from.
pub fn refuse_corpus_override(dirs: &DataDirs) -> Result<(), RuntimeError> {
    let source_layer = match &dirs.corpus_db.provenance {
        PathProvenance::UnderRoot => return Ok(()),
        PathProvenance::DbPathOverride(layer) => layer.to_string(),
        PathProvenance::Memory => ":memory:".to_owned(),
        other => format!("{other:?}"),
    };
    Err(RuntimeError::CorpusDbOverridden { source_layer })
}

/// Refuses route-declared upstream `args` naming a flag the run binds, in either spelling.
///
/// # Errors
/// [`RuntimeError::UpstreamRunBinding`].
pub(crate) fn refuse_run_bindings(agent_type: &str, args: &[String]) -> Result<(), RuntimeError> {
    let inline = format!("{PROMPT_PROFILE_FLAG}=");
    if args
        .iter()
        .any(|a| a == PROMPT_PROFILE_FLAG || a.starts_with(&inline))
    {
        return Err(RuntimeError::UpstreamRunBinding {
            agent_type: agent_type.to_owned(),
            flag: PROMPT_PROFILE_FLAG,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs_with_corpus(provenance: PathProvenance) -> DataDirs {
        let at = |path: &str, provenance: PathProvenance| hylla_config::ResolvedPath {
            path: path.to_owned().into(),
            provenance,
        };
        DataDirs {
            root: at("/r", PathProvenance::PlatformDefault),
            corpus_db: at("/corpus.db", provenance),
            settings_db: at("/r/settings.db", PathProvenance::UnderRoot),
            blobs: at("/r/blobs", PathProvenance::UnderRoot),
        }
    }

    /// Only the corpus under the root passes; every override is refused naming its source.
    #[test]
    fn only_the_corpus_under_the_root_is_accepted() {
        refuse_corpus_override(&dirs_with_corpus(PathProvenance::UnderRoot))
            .expect("the root's own corpus");
        for (provenance, named) in [
            (
                PathProvenance::DbPathOverride(hylla_config::Provenance::Env(
                    "HYLLA_STORAGE__DB_PATH".to_owned(),
                )),
                "env:HYLLA_STORAGE__DB_PATH",
            ),
            (
                PathProvenance::DbPathOverride(hylla_config::Provenance::File(
                    "/etc/hylla.toml".to_owned().into(),
                )),
                "file:/etc/hylla.toml",
            ),
            (PathProvenance::Memory, ":memory:"),
        ] {
            let err = refuse_corpus_override(&dirs_with_corpus(provenance))
                .expect_err("an override must refuse");
            assert!(
                matches!(&err, RuntimeError::CorpusDbOverridden { source_layer } if source_layer == named),
                "{err:?}"
            );
            let shown = err.to_string();
            assert!(
                shown.contains("storage.db_path") && shown.contains(named),
                "{shown}"
            );
        }
    }

    #[test]
    fn a_route_naming_the_prompt_profile_flag_is_refused_in_both_spellings() {
        for args in [
            vec![
                "serve".to_owned(),
                "--prompt-profile".to_owned(),
                "x".to_owned(),
            ],
            vec!["serve".to_owned(), "--prompt-profile=x".to_owned()],
        ] {
            assert!(matches!(
                refuse_run_bindings("enrichment", &args),
                Err(RuntimeError::UpstreamRunBinding { .. })
            ));
        }
        refuse_run_bindings("enrichment", &["serve".to_owned()]).expect("unbound serve passes");
    }

    #[test]
    fn the_bound_profile_is_appended_and_none_appends_nothing() {
        let profile = ProfileName::parse("math-books").expect("profile");
        let serve = RunServe::new("/scratch/root", Some(profile));
        let mut args = vec!["serve".to_owned()];
        serve.bind_args("enrichment", &mut args).expect("bind");
        assert_eq!(args, ["serve", "--prompt-profile", "math-books"]);
        assert_eq!(
            serve.server_env(),
            BTreeMap::from([(DATA_DIR_VAR.to_owned(), "/scratch/root".to_owned())])
        );

        let mut bare = vec!["serve".to_owned()];
        RunServe::new("/r", None)
            .bind_args("enrichment", &mut bare)
            .expect("bind");
        assert_eq!(bare, ["serve"]);
    }
}
