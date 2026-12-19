//! What a RUN hands every `hylla serve` it starts, whatever route started it.
//!
//! A spawned server resolves its state root from its own environment, and every process Hylla
//! spawns starts from a cleared one. Unbound, it would open the platform default — the
//! developer's real store — while the run it serves reads another. So the run passes the root IT
//! resolved, the same way it hands over the run dir: not declared, not overridable, and not a
//! name a route may list (it is one of `hylla_config::RESERVED_ENV_NAMES`, refused on
//! `upstream_env_names`).
//!
//! The prompt profile is the one the run's artifact was INGESTED under — the ingest's
//! declaration, read back, never a compiled default. An artifact with none recorded binds none,
//! and a server asked for a prompt then says so rather than guessing one.
//!
//! A server's embedding features need its embedding provider's key, so the run passes the variable
//! its OWN embedding declaration names (`providers.<p>.key_env_var`), by that name, with the value
//! this process knows when the server environment is built: its environment's, or the one a new
//! terminal gave it. The name comes off
//! the one embedding route every surface embeds by, never compiled; the provider-key parser
//! refuses the root's own name, so it can never shadow the root.
//!
//! A server starts whatever the embedding declaration's state: it names what is off at
//! its own start and refuses each embedding feature when it is used. So neither a route that does
//! not resolve nor a variable this process does not hold stops a run or a spawn; the run passes
//! the variables that exist.

use std::collections::BTreeMap;

use hylla_config::{
    Cascade, DATA_DIR_VAR, DataDirs, EMBED_CONTENT_ALGO, EnvVarName, PathProvenance,
};
use hylla_harness::GateProgram;
use hylla_settings::{HYLLA_PLACEHOLDER, ProfileName, SettingsDb};

use crate::RuntimeError;

/// The `hylla serve` flag the prompt profile rides.
pub const PROMPT_PROFILE_FLAG: &str = "--prompt-profile";

/// One run's binding for every server it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunServe {
    data_dir: String,
    prompt_profile: Option<ProfileName>,
    embedding_key: Option<EnvVarName>,
    program: GateProgram,
}

impl RunServe {
    /// A binding over the resolved state root `data_dir` and an already-resolved
    /// `prompt_profile`, passing no embedding key. `program` is the host's own Hylla binary, which
    /// a route's [`HYLLA_PLACEHOLDER`] upstream resolves to.
    pub fn new(
        data_dir: impl Into<String>,
        prompt_profile: Option<ProfileName>,
        program: GateProgram,
    ) -> Self {
        Self {
            data_dir: data_dir.into(),
            prompt_profile,
            embedding_key: None,
            program,
        }
    }

    /// The program a route's declared `upstream_command` launches with `args`: the host's own
    /// binary for [`HYLLA_PLACEHOLDER`], anything else exactly as declared.
    ///
    /// # Errors
    /// [`RuntimeError::HostUpstreamNotServe`] for a placeholder whose `args` do not start with
    /// [`SERVE_SUBCOMMAND`].
    pub fn upstream_program(
        &self,
        agent_type: &str,
        declared: &str,
        args: &[String],
    ) -> Result<String, RuntimeError> {
        refuse_host_upstream_not_serving(agent_type, declared, args)?;
        Ok(if declared == HYLLA_PLACEHOLDER {
            self.program.path().as_str().to_owned()
        } else {
            declared.to_owned()
        })
    }

    /// Passes the variable `name` to every server this run starts.
    #[must_use]
    pub fn with_embedding_key(mut self, name: EnvVarName) -> Self {
        self.embedding_key = Some(name);
        self
    }

    /// The binding for a run over `(artifact_id, branch)`: `dirs`' root, the profile that
    /// pair was ingested under, the key variable `cascade`'s embedding provider names, and
    /// `program`, the host's own Hylla binary.
    ///
    /// # Errors
    /// [`RuntimeError::CorpusDbOverridden`] when `dirs`' corpus db is not the one under the
    /// root; [`RuntimeError::Settings`] on the read, including a corrupt recorded profile. An
    /// embedding route that does not resolve is not one: it binds no key, and each server names
    /// it at its own start.
    pub async fn resolve(
        settings: &SettingsDb,
        dirs: &DataDirs,
        cascade: &Cascade,
        artifact_id: &str,
        branch: &str,
        program: GateProgram,
    ) -> Result<Self, RuntimeError> {
        refuse_corpus_override(dirs)?;
        let prompt_profile = settings
            .artifact_prompt_profile_get(artifact_id, branch)
            .await?;
        let key = embedding_key_name(cascade);
        let serve = Self::new(dirs.root.path.as_str(), prompt_profile, program);
        Ok(match key {
            Some(name) => serve.with_embedding_key(name),
            None => serve,
        })
    }

    /// The embedding key variable every server this run starts is passed, if the provider
    /// declares one.
    pub fn embedding_key(&self) -> Option<&EnvVarName> {
        self.embedding_key.as_ref()
    }

    /// The state root every server this run starts is pointed at.
    pub fn data_dir(&self) -> &str {
        &self.data_dir
    }

    /// The profile bound on every server this run starts, if the artifact recorded one.
    pub fn prompt_profile(&self) -> Option<&ProfileName> {
        self.prompt_profile.as_ref()
    }

    /// The plain environment a server this run starts is launched with. Safe to write down.
    pub fn server_env(&self) -> BTreeMap<String, String> {
        BTreeMap::from([(DATA_DIR_VAR.to_owned(), self.data_dir.clone())])
    }

    /// Joins the parent's bounded initial key read at child launch. A value rides only the
    /// process environment. A parent refusal or timeout omits the variable so children can
    /// recover independently. Each child may make one bounded initial read; after a refusal,
    /// its next read requires a request after its own 30-second retry interval.
    pub async fn server_secrets(&self) -> BTreeMap<String, String> {
        let mut secrets = BTreeMap::new();
        if let Some(name) = self.embedding_key()
            && let Some(value) = hylla_ingest::content_runtime::key_for_child(name).await
        {
            secrets.insert(name.as_str().to_owned(), value);
        }
        secrets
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

/// The key variable `cascade`'s embedding provider names, off the one embedding route. A route
/// that does not resolve, declared or not, passes none.
fn embedding_key_name(cascade: &Cascade) -> Option<EnvVarName> {
    // The refusal is dropped here, not lost: the server resolves the same declaration at its own
    // start, says why on stderr, and refuses each embedding feature with it.
    hylla_ingest::declared_key_variable(cascade, EMBED_CONTENT_ALGO)
        .ok()
        .flatten()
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

/// The first argument a Hylla host answers by serving MCP on its stdio; every other argv is the
/// host's own (the desktop app opens its window).
pub const SERVE_SUBCOMMAND: &str = "serve";

/// Refuses a [`HYLLA_PLACEHOLDER`] upstream whose `args` do not start with [`SERVE_SUBCOMMAND`].
///
/// # Errors
/// [`RuntimeError::HostUpstreamNotServe`].
pub(crate) fn refuse_host_upstream_not_serving(
    agent_type: &str,
    command: &str,
    args: &[String],
) -> Result<(), RuntimeError> {
    if command != HYLLA_PLACEHOLDER || args.first().is_some_and(|a| a == SERVE_SUBCOMMAND) {
        return Ok(());
    }
    Err(RuntimeError::HostUpstreamNotServe {
        agent_type: agent_type.to_owned(),
        first: args.first().cloned(),
    })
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
                PathProvenance::DbPathOverride(hylla_config::Provenance::Settings(
                    "storage".to_owned(),
                )),
                "settings:storage",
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

    fn embedding_cascade(provider: &str) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(&format!(
                "[models.embed_content]\nmodel = \"fx/m\"\n\n[providers.fx]\n{provider}"
            ))
            .expect("fixture toml"),
        );
        cascade
    }

    /// The key a server needs is the one the run's own embedding provider names; a keyless
    /// provider, an undeclared model and a route that does not resolve pass none, so no run
    /// fails for the embedding declaration's state.
    #[test]
    fn the_embedding_key_name_comes_from_the_declared_provider() {
        let keyed = embedding_cascade(
            "base_url = \"http://127.0.0.1:1/v1\"\nauth_mode = \"api_key\"\n\
             key_env_var = \"FX_EMBED_KEY\"\ntimeout_ms = 1000\nconnect_timeout_ms = 1000\n",
        );
        assert_eq!(
            embedding_key_name(&keyed).map(|n| n.as_str().to_owned()),
            Some("FX_EMBED_KEY".to_owned())
        );
        let keyless = embedding_cascade(
            "base_url = \"http://127.0.0.1:1/v1\"\nauth_mode = \"none\"\n\
             timeout_ms = 1000\nconnect_timeout_ms = 1000\n",
        );
        assert_eq!(embedding_key_name(&keyless), None);
        assert_eq!(embedding_key_name(&Cascade::new()), None);
        let broken = embedding_cascade("auth_mode = \"api_key\"\n");
        assert_eq!(embedding_key_name(&broken), None);
    }

    /// The key is a server secret under its declared name, never part of the plain environment;
    /// one this process does not hold is left out, and the server is started without it.
    #[tokio::test]
    async fn an_unset_embedding_key_is_left_out() {
        const UNSET: &str = "FX_EMBED_KEY_NEVER_SET_7C1";
        assert!(std::env::var_os(UNSET).is_none(), "{UNSET} must be unset");
        let name = EnvVarName::parse("test", UNSET.to_owned()).expect("name");
        let serve = RunServe::new("/r", None, program()).with_embedding_key(name);
        assert!(!serve.server_env().contains_key(UNSET));
        assert!(serve.server_secrets().await.is_empty());
    }

    mod real_program {
        use super::*;

        #[cfg(unix)]
        #[tokio::test]
        async fn child_servers_join_the_pending_parent_key_read() {
            use futures::FutureExt;
            use hylla_config::login_shell::EnvThenLoginShell;
            use hylla_ingest::content_runtime::{ask_key_off_runtime, read_keys_from_terminal};

            const KEY: &str = "FX_PENDING_PARENT_KEY_937";
            static FORK: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let dir = tempfile::tempdir().expect("fixture directory");
            let shell = dir.path().join("fixture-shell");
            let starts = dir.path().join("starts");
            hylla_test_support::warm_up::write_admitted_script(
                &shell,
                &format!(
                    "#!/bin/sh\nprintf 'start\\n' >> '{}'\nexport {KEY}=fixture\nwhile [ \"$1\" != -c ]; do shift; done\nexec /bin/sh \"$@\"\n",
                    starts.display()
                ),
            );
            read_keys_from_terminal(EnvThenLoginShell::shell(shell.to_str().unwrap()), &FORK);
            let cascade = embedding_cascade(&format!(
                "base_url = \"http://127.0.0.1:1/v1\"\nauth_mode = \"api_key\"\nkey_env_var = \"{KEY}\"\ntimeout_ms = 1000\nconnect_timeout_ms = 1000"
            ));
            let serve = RunServe::new("/r", None, program())
                .with_embedding_key(embedding_key_name(&cascade).expect("fixture key"));
            let mut parent = Box::pin(ask_key_off_runtime(&cascade, EMBED_CONTENT_ALGO));
            let mut child = Box::pin(serve.server_secrets());
            {
                let _held = FORK.lock().unwrap();
                assert!(parent.as_mut().now_or_never().is_none());
                assert!(
                    child.as_mut().now_or_never().is_none(),
                    "child missed the pending read"
                );
            }
            parent.await;
            for keys in [child.await, serve.server_secrets().await] {
                assert!(keys.get(KEY).is_some_and(|v| v == "fixture"));
            }
            assert!(!serve.server_env().contains_key(KEY));
            assert_eq!(std::fs::read_to_string(starts).unwrap(), "start\n");
        }
    }

    /// A key this process holds is handed on under its declared name. `PATH` is held by every
    /// process a test runs in, so no variable is written.
    #[tokio::test]
    async fn a_held_embedding_key_is_handed_on() {
        let name = EnvVarName::parse("test", "PATH".to_owned()).expect("name");
        let serve = RunServe::new("/r", None, program()).with_embedding_key(name);
        let secrets = serve.server_secrets().await;
        assert_eq!(secrets.keys().collect::<Vec<_>>(), ["PATH"]);
        assert!(!secrets["PATH"].is_empty());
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

    #[tokio::test]
    async fn the_bound_profile_is_appended_and_none_appends_nothing() {
        let profile = ProfileName::parse("math-books").expect("profile");
        let serve = RunServe::new("/scratch/root", Some(profile), program());
        let mut args = vec!["serve".to_owned()];
        serve.bind_args("enrichment", &mut args).expect("bind");
        assert_eq!(args, ["serve", "--prompt-profile", "math-books"]);
        assert_eq!(
            serve.server_env(),
            BTreeMap::from([(DATA_DIR_VAR.to_owned(), "/scratch/root".to_owned())])
        );
        assert!(serve.server_secrets().await.is_empty());

        let mut bare = vec!["serve".to_owned()];
        RunServe::new("/r", None, program())
            .bind_args("enrichment", &mut bare)
            .expect("bind");
        assert_eq!(bare, ["serve"]);
    }

    const PROGRAM: &str = "/Applications/Hylla.app/Contents/MacOS/hylla-app";

    fn program() -> GateProgram {
        GateProgram::new(PROGRAM).expect("absolute")
    }

    /// Only the whole placeholder names the host's binary; a bare `hylla`, a path, and a
    /// placeholder inside a longer word stay as declared.
    #[test]
    fn only_the_placeholder_resolves_to_the_hosts_own_binary() {
        let serve = RunServe::new("/r", None, program());
        let args = ["serve".to_owned()];
        assert_eq!(
            serve
                .upstream_program("enrichment", HYLLA_PLACEHOLDER, &args)
                .expect("serve first"),
            PROGRAM
        );
        for declared in ["hylla", "/usr/local/bin/hylla", "{hylla}-dev", " {hylla}"] {
            assert_eq!(
                serve
                    .upstream_program("enrichment", declared, &args)
                    .expect("as declared"),
                declared
            );
        }
    }

    /// The host answers only `serve` in first place as a server, so a placeholder with anything
    /// else there is refused naming it; a declared program takes whatever argv it declares.
    #[test]
    fn a_placeholder_not_starting_with_serve_is_refused() {
        let serve = RunServe::new("/r", None, program());
        let args = |tokens: &[&str]| tokens.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
        for (declared, first) in [
            (args(&["--json", "serve"]), Some("--json")),
            (args(&[]), None),
            (args(&["serves"]), Some("serves")),
            (args(&["mcp", "serve"]), Some("mcp")),
        ] {
            match serve.upstream_program("enrichment", HYLLA_PLACEHOLDER, &declared) {
                Err(RuntimeError::HostUpstreamNotServe {
                    agent_type,
                    first: named,
                }) => {
                    assert_eq!(agent_type, "enrichment");
                    assert_eq!(named.as_deref(), first, "{declared:?}");
                }
                other => panic!("{declared:?}: {other:?}"),
            }
            assert_eq!(
                serve
                    .upstream_program("enrichment", "/usr/local/bin/hylla", &declared)
                    .expect("a declared program is not the host"),
                "/usr/local/bin/hylla"
            );
        }
        assert_eq!(
            serve
                .upstream_program(
                    "enrichment",
                    HYLLA_PLACEHOLDER,
                    &args(&["serve", "--prompt-profile", "x"])
                )
                .expect("options after serve"),
            PROGRAM
        );
    }
}
