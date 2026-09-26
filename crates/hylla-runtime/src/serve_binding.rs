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

use hylla_config::{DATA_DIR_VAR, DataDirs};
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
    /// [`RuntimeError::Settings`] on the read, including a corrupt recorded profile.
    pub async fn resolve(
        settings: &SettingsDb,
        dirs: &DataDirs,
        artifact_id: &str,
        branch: &str,
    ) -> Result<Self, RuntimeError> {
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
