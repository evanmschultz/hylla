//! `hylla policy mint` — pins a lagom projection for a session YOU launch by hand.
//!
//! A workflow spawn is minted by the runtime; a hand-launched harness (an orchestrating
//! Claude Code session) has no spawner, so without this its `.mcp.json` names a shared
//! ceiling with nothing pinned. This runs the SAME compiler and persist guards the spawner
//! runs, against the live `tools/list` of the exact upstream the session will launch, and
//! prints the `mcpServers` entry that has this `hylla` binary's built-in gate replay the
//! persisted record. No separate `lagom` is involved.
//!
//! A board session names no corpus: its pins are minted only when the ceiling keeps a tool
//! that takes them. `--board-channel` binds the session's name, both as the serve's channel
//! and as the `author` of every kept write.
//!
//! CLI-only for the reason `capability mint` is: a mint reachable over MCP would let the
//! pinned agent mint itself a wider one.
//!
//! Stdout carries ONLY the JSON entry, so it can be redirected into a config file; every
//! diagnostic goes to stderr.

use std::num::NonZeroU32;
use std::time::Duration;

use anyhow::{Context, bail};
use camino::Utf8PathBuf;
use clap::builder::NonEmptyStringValueParser;
use clap::{Args, ValueEnum};
use hylla_harness::{
    CardReach, CorpusScope, RunDir, SessionScope, SnapshotPin, UpstreamCommand,
    compile_session_overlay, kept_tools, load_mint, materialize_authority_upstream, mint_and_seed,
    verify_narrows, verify_session_pins, verify_upstream_authority,
};
use hylla_mcp::VersionPin;
use hylla_model::{ArtifactRef, NodeQuery, Scope, SnapshotPredicate};
use serde_json::{Map, Value, json};

use crate::cmd::common;

/// Who declares an upstream env NAME, as it appears in a refusal.
const UPSTREAM_ENV_DECLARED_BY: &str = "hylla policy mint --upstream-env";

/// Whether the served `hylla serve` binds the authority tuple itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ServeBinding {
    /// The serve refuses any call outside the tuple too. Orchestrator-only tools are then
    /// refused, so a ceiling keeping them cannot use this.
    Bound,
    /// Only lagom's pins confine the session. Required for an orchestrator ceiling.
    Unbound,
}

/// How kept card tools reach cards when no card is pinned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CardScopeArg {
    /// Kept card tools name any card the serve lets this session reach. Recorded in the
    /// mint. Without it, a ceiling keeping a card tool is refused.
    Free,
}

/// CLI arguments for `hylla policy mint`.
#[derive(Debug, Args)]
pub struct PolicyMintArgs {
    /// Name of the sealed lagom ceiling to narrow, e.g. `orchestrator`. `hylla settings list`
    /// shows the declared names.
    #[arg(long, value_parser = NonEmptyStringValueParser::new())]
    pub ceiling: String,
    /// Artifact every kept corpus tool is pinned to. Given with `--branch` and
    /// `--version-pin`, and only for a ceiling that keeps a corpus tool.
    #[arg(long, value_parser = NonEmptyStringValueParser::new(), requires_all = ["branch", "version_pin"])]
    pub artifact_id: Option<String>,
    /// Branch every kept corpus tool is pinned to.
    #[arg(long, value_parser = NonEmptyStringValueParser::new(), requires_all = ["artifact_id", "version_pin"])]
    pub branch: Option<String>,
    /// `@LATEST` | `snapshot:<n>` | `release:<x.y.z>` | `git_hash:<hash>`; resolved to one
    /// concrete snapshot now.
    #[arg(long, requires_all = ["artifact_id", "branch"])]
    pub version_pin: Option<VersionPin>,
    /// `bound` or `unbound` — see the values' help. No default: it decides what refuses.
    #[arg(long, value_enum)]
    pub serve: ServeBinding,
    /// Unique run id for the kept mint. Omit to generate a fresh id on each launch.
    /// An explicit id cannot be reused; the board name is set by `--board-channel`.
    #[arg(long, value_parser = NonEmptyStringValueParser::new())]
    pub session: Option<String>,
    /// The board name the session is addressed as and writes as: its serve runs with
    /// `--board-channel <name>`, and every kept tool's `author` is pinned to it. An older
    /// name resolves to the name it means.
    #[arg(long)]
    pub board_channel: Option<String>,
    /// `free` lets kept card tools name their card. Omitted, a ceiling keeping a card tool
    /// is refused, since this mint binds no card.
    #[arg(long, value_enum)]
    pub card_scope: Option<CardScopeArg>,
    /// Key of the printed `mcpServers` entry.
    #[arg(long, default_value = "hylla", value_parser = NonEmptyStringValueParser::new())]
    pub server_name: String,
    /// Env var NAME the upstream needs. Its value is read for the probe only and never
    /// written; the entry carries `${NAME}` for the harness to expand.
    #[arg(long = "upstream-env")]
    pub upstream_env: Vec<String>,
    /// Ceiling on the live `tools/list` probe, in milliseconds.
    #[arg(long, default_value_t = 30_000)]
    pub probe_timeout_ms: u64,
}

/// A session name becomes one path segment under the run root, so it may not name a parent,
/// a separator, or anything a shell would reinterpret.
fn check_session(session: &str) -> anyhow::Result<()> {
    let segment_safe = session
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !segment_safe || session == "." || session == ".." {
        bail!("session `{session}` must be one path segment of [A-Za-z0-9._-]");
    }
    Ok(())
}

/// The concrete snapshot `pin` names on `artifact_id@branch`, resolved through the same gate
/// every bounded read uses, so a pin the served tools would refuse is refused here first.
///
/// A pin that sees no node is refused: a mistyped branch otherwise resolves to an empty
/// snapshot and mints a session that answers every read with nothing.
async fn resolve_snapshot(
    env: &common::HostEnv,
    artifact_id: &str,
    branch: &str,
    version_pin: &VersionPin,
) -> anyhow::Result<i64> {
    let storage = common::open_storage(env).await?;
    let read = hylla_mcp::resolve_bounded_read(
        Some(artifact_id.to_owned()),
        Some(branch.to_owned()),
        Some(version_pin.clone()),
        None,
        None,
        &storage,
    )
    .await
    .with_context(|| format!("resolve the version pin on {artifact_id}@{branch}"))?;
    let snapshot = match read.at {
        SnapshotPredicate::At(snapshot) => snapshot.value(),
        other => bail!("the version pin resolved to {other:?}, not one snapshot"),
    };
    let artifact = ArtifactRef::new(artifact_id.to_owned(), branch.to_owned())
        .with_context(|| format!("name {artifact_id}@{branch}"))?;
    // A membership probe, not a read: one row answers "is anything there".
    let probe = storage
        .nodes_page(
            NodeQuery {
                scope: Some(Scope::Artifact(artifact)),
                snapshot: Some(read.at),
                ..NodeQuery::default()
            },
            NonZeroU32::MIN,
            None,
        )
        .await
        .with_context(|| format!("read {artifact_id}@{branch}"))?;
    if probe.items.is_empty() {
        bail!(
            "{artifact_id}@{branch} holds nothing at snapshot {snapshot}. Check the artifact id \
             and branch; nothing was minted."
        );
    }
    Ok(snapshot)
}

/// The corpus the session is pinned to, when the flags name one.
async fn resolve_corpus(
    env: &common::HostEnv,
    args: &PolicyMintArgs,
) -> anyhow::Result<Option<CorpusScope>> {
    // clap demands all three together, so any other shape is none of them.
    let (Some(artifact_id), Some(branch), Some(version_pin)) =
        (&args.artifact_id, &args.branch, &args.version_pin)
    else {
        return Ok(None);
    };
    let snapshot = resolve_snapshot(env, artifact_id, branch, version_pin).await?;
    Ok(Some(CorpusScope {
        artifact_id: artifact_id.clone(),
        branch: branch.clone(),
        snapshot: SnapshotPin::Concrete(snapshot),
    }))
}

/// Resolve aliases before compiling the channel pin, without registering a mint that
/// may still be refused. Answers the open `settings.db` with the current name, so the
/// name's claim reads the same store.
async fn bind_board_channel(
    env: &common::HostEnv,
    name: &str,
) -> anyhow::Result<(hylla_settings::SettingsDb, String)> {
    hylla_config::validate_board_channel_author(name).context("bind --board-channel")?;
    let settings = common::open_settings_db(env).await?;
    let given = hylla_work::Author::named(name.to_owned())
        .with_context(|| format!("--board-channel {name:?} is not a board name"))?;
    let names = settings.board_names().await.context("read board names")?;
    let current = session_channel_name(&names, given.as_str())?;
    if name != current {
        eprintln!(
            "hylla: --board-channel {name} is an older name of {current}; this session is \
             addressed as {current}"
        );
    }
    Ok((settings, current.to_owned()))
}

fn session_channel_name<'a>(
    names: &'a hylla_settings::BoardNames,
    name: &'a str,
) -> anyhow::Result<&'a str> {
    let current = names.current(name);
    if name == hylla_work::DEVELOPER
        || current == hylla_work::DEVELOPER
        || current == names.current(hylla_work::DEVELOPER)
    {
        bail!("--board-channel {name} is the person, not a session");
    }
    if !hylla_config::is_board_name(current) {
        bail!("resolved --board-channel {current:?} is not a valid board name");
    }
    Ok(current)
}

/// A mint claims its own tree so a failed launch cannot remove another run's record.
async fn claim_run_dir(
    runs: &camino::Utf8Path,
    session: &str,
) -> anyhow::Result<hylla_harness::SeededRunDir> {
    let run = RunDir::new(runs, format!("session-{session}"));
    match run.seed().await {
        Ok(seeded) => Ok(seeded),
        Err(err @ hylla_harness::RunDirError::RunDirExists { .. }) => Err(anyhow::Error::new(err)
            .context(format!(
                "session `{session}` was minted before; omit --session to mint a fresh run"
            ))),
        Err(err) => Err(anyhow::Error::new(err).context("claim the session run dir")),
    }
}

/// Kept tools a bound serve refuses on every call: the orchestrator-only class.
fn orchestrator_only(kept: &std::collections::BTreeSet<String>) -> Vec<&str> {
    kept.iter()
        .map(String::as_str)
        .filter(|name| {
            hylla_mcp::registry::find(name)
                .is_some_and(|spec| spec.authority == hylla_mcp::AuthorityClass::Sm)
        })
        .collect()
}

/// Parses one `--upstream-env` NAME, naming the flag in the refusal. The rejected text is
/// never echoed: a pasted secret value lands here as readily as a name.
fn upstream_env_name(name: &str) -> anyhow::Result<hylla_config::EnvVarName> {
    hylla_config::EnvVarName::parse(UPSTREAM_ENV_DECLARED_BY, name.to_owned()).map_err(|err| {
        match err {
            hylla_config::ConfigError::InvalidProviderKeyEnvVar { reason, .. } => {
                anyhow::anyhow!("--upstream-env: the name {reason}")
            }
            other => anyhow::Error::new(other).context("--upstream-env"),
        }
    })
}

/// The ceiling `name` as a spawn would resolve it: its `settings.db` row, else the shipped
/// definition. Reads only; a missing `settings.db` is not created.
async fn resolve_ceiling(
    env: &common::HostEnv,
    name: &str,
) -> anyhow::Result<hylla_harness::Policy> {
    let db = common::settings_for_read(env).await?;
    db.lagom_policy(name)
        .await
        .with_context(|| format!("read the lagom ceiling `{name}`"))?
        .map(|entry| entry.policy)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "no lagom ceiling named `{name}`; `hylla settings list` shows the declared names. \
                 Nothing was minted."
            )
        })
}

/// The upstream the session launches: this binary, `serve`, bound to `board_channel` when
/// the session has one. An absolute path, because the harness launches it from its own cwd.
/// It carries no settings of its own: the served process reads the same `settings.db` rows
/// under the data root the gate hands it.
fn static_upstream(board_channel: Option<&str>) -> anyhow::Result<UpstreamCommand> {
    let exe: Utf8PathBuf = common::own_binary()?;
    let mut args = vec!["serve".to_owned()];
    if let Some(name) = board_channel {
        args.extend(["--board-channel".to_owned(), name.to_owned()]);
    }
    Ok(UpstreamCommand {
        command: exe.into_string(),
        args,
        env: Vec::new(),
    })
}

async fn verify_and_register(
    env: &common::HostEnv,
    scope: &SessionScope,
    base: &hylla_harness::Policy,
    tools: &[hylla_harness::ToolDef],
    persisted: &hylla_harness::MintRecord,
    board_channel: Option<&str>,
) -> anyhow::Result<()> {
    verify_narrows(tools, base, &persisted.resolved.policy)?;
    verify_session_pins(scope, base, tools, persisted)?;
    if let Some(name) = board_channel {
        let settings = common::open_settings_db(env).await?;
        let author = hylla_work::Author::named(name.to_owned())?;
        hylla_mcp::board_channel::bind_board_name(&settings, &author)
            .await
            .context("register the verified mint's board name")?;
    }
    Ok(())
}

/// Mints, persists and verifies the pinned projection, prints the `mcpServers` entry on
/// stdout, and returns it.
///
/// # Errors
/// An undeclared or corrupt ceiling, an unresolvable pin or one that sees no node, a board
/// name the board cannot hold, a bound serve over a ceiling keeping orchestrator-only tools
/// or binding no corpus, a failed probe, any gate refusal (partial authority tool, corpus
/// tool with no corpus, corpus pins no kept tool uses, card tool with no card and no free
/// reach, drift), or a reused explicit run id.
pub async fn run(env: &common::HostEnv, args: PolicyMintArgs) -> anyhow::Result<Value> {
    let session = args
        .session
        .clone()
        .unwrap_or_else(hylla_harness::fresh_run_id);
    check_session(&session)?;
    let base = resolve_ceiling(env, &args.ceiling).await?;
    hylla_harness::gate::verify_archive_reach(&base)?;
    let corpus = resolve_corpus(env, &args).await?;
    if args.serve == ServeBinding::Bound && corpus.is_none() {
        bail!(
            "--serve bound binds the corpus tuple on the serve, and this mint names none. Use \
             --serve unbound, or pass --artifact-id, --branch and --version-pin. Nothing was \
             minted."
        );
    }
    let bound = match &args.board_channel {
        Some(given) => Some((given.as_str(), bind_board_channel(env, given).await?)),
        None => None,
    };

    let dirs = common::resolve_dirs(env).await?;
    // Held until the mint returns, and taken before the run folder is made or any name is
    // registered: a live serve under this session's name refuses the mint with nothing left
    // behind. An agent record is metadata and refuses nothing here.
    let _board_claim = match &bound {
        Some((given, (settings, current))) => Some(
            hylla_settings::claim_living_board_name(
                settings,
                dirs.board_sessions().path.as_std_path(),
                given,
                current,
            )
            .await?,
        ),
        None => None,
    };
    let board_channel = bound.map(|(_, (_, current))| current);
    // The root this mint resolved, which the session's server must open: it reads its settings
    // from the rows under that root, and the server starts from an environment of its own.
    let root = dirs.root.path.to_string();
    let upstream = static_upstream(board_channel.as_deref())?;
    // Tool discovery must not start the contributor channel or register its name.
    let mut probed = static_upstream(None)?;
    probed
        .env
        .push((hylla_config::DATA_DIR_VAR.to_owned(), root.clone()));
    for name in &args.upstream_env {
        let var = upstream_env_name(name)?;
        let value = hylla_config::resolve_secret_from_env(&var)?;
        probed.env.push((var.as_str().to_owned(), value));
    }
    // Claimed before the probe, so the probed server runs in the session's own workspace rather
    // than wherever this command was typed.
    let run = claim_run_dir(&dirs.agent_runs().path, &session).await?;
    let tools = hylla_runtime::upstream::probe_upstream_tools(
        &probed,
        run.workspace().as_std_path(),
        Duration::from_millis(args.probe_timeout_ms),
    )?;

    let scope = SessionScope {
        session: session.clone(),
        corpus,
        card: match args.card_scope {
            Some(CardScopeArg::Free) => CardReach::Free,
            None => CardReach::Unbound,
        },
        author: board_channel.clone(),
    };
    // A bound serve is refused above unless a corpus is named, so this is that corpus.
    let spawn_scope = scope.spawn_scope();
    if args.serve == ServeBinding::Bound {
        let kept = kept_tools(&tools, &base);
        let refused = orchestrator_only(&kept);
        if !refused.is_empty() {
            bail!(
                "--serve bound cannot serve this ceiling: it keeps orchestrator-only tools ({}), \
                 and a bound serve refuses them on every call. Use --serve unbound, or a ceiling \
                 without them. Nothing was minted.",
                refused.join(", ")
            );
        }
    }
    let compiled = compile_session_overlay(&scope, &base, &tools)?;
    let served = match (args.serve, &spawn_scope) {
        (ServeBinding::Bound, Some(bound)) => {
            materialize_authority_upstream(bound, &upstream, None)?
        }
        (ServeBinding::Bound, None) => bail!("--serve bound names no corpus"),
        (ServeBinding::Unbound, _) => upstream.clone(),
    };

    let gate = mint_and_seed(
        &run,
        session.clone(),
        &base,
        Some(&compiled.overlay),
        served,
        &args.server_name,
        &common::own_gate()?,
    )
    .await?;
    // Checked against the bytes on disk, which are what the gate will read.
    let persisted = load_mint(&gate.record_path).await?;
    if let (ServeBinding::Bound, Some(bound)) = (args.serve, &spawn_scope) {
        verify_upstream_authority(bound, &upstream, None, &persisted)?;
    }
    verify_and_register(
        env,
        &scope,
        &base,
        &tools,
        &persisted,
        board_channel.as_deref(),
    )
    .await?;
    let kept = run.into_kept();

    let mut entry = gate.mcp_seed;
    // The data root is a location, never a secret, so it rides as its value: the session then
    // serves the root it was minted against whatever environment the harness starts it in.
    let env: Map<String, Value> =
        std::iter::once((hylla_config::DATA_DIR_VAR.to_owned(), json!(root)))
            .chain(
                args.upstream_env
                    .iter()
                    .map(|name| (name.clone(), json!(format!("${{{name}}}")))),
            )
            .collect();
    entry["mcpServers"][&args.server_name]["env"] = Value::Object(env);
    let reach = match &scope.corpus {
        Some(CorpusScope {
            artifact_id,
            branch,
            snapshot: SnapshotPin::Concrete(snapshot),
        }) => format!("at {artifact_id}@{branch} snapshot {snapshot}"),
        Some(CorpusScope { .. }) | None => "with no corpus".to_owned(),
    };
    let name = board_channel
        .as_deref()
        .map_or_else(String::new, |name| format!(" as {name}"));
    eprintln!(
        "hylla: minted {}{name} {reach}, serve {:?}; record {}; run dir {}",
        session,
        args.serve,
        gate.record_path,
        kept.root(),
    );
    println!(
        "{}",
        serde_json::to_string_pretty(&entry).context("render the mcpServers entry")?
    );
    Ok(entry)
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[test]
    fn session_channel_excludes_the_persons_current_name() {
        let names = hylla_settings::BoardNames::new(
            hylla_settings::BoardAliases {
                aliases: [("developer".to_owned(), "person-fixture".to_owned())].into(),
            },
            Vec::new(),
        );
        let refusal = session_channel_name(&names, "person-fixture").unwrap_err();
        assert!(refusal.to_string().contains("is the person, not a session"));
        assert_eq!(session_channel_name(&names, "builder").unwrap(), "builder");
    }

    #[derive(Debug, Parser)]
    struct Harness {
        #[command(flatten)]
        args: PolicyMintArgs,
    }

    const FULL: [&str; 13] = [
        "mint",
        "--ceiling",
        "orchestrator",
        "--artifact-id",
        "a",
        "--branch",
        "main",
        "--version-pin",
        "@LATEST",
        "--serve",
        "unbound",
        "--session",
        "s1",
    ];

    /// `FULL` without `flag` and the value after it.
    fn without(flag: &str) -> Vec<&'static str> {
        let at = FULL.iter().position(|a| *a == flag).expect("flag present");
        FULL.iter()
            .enumerate()
            .filter(|(i, _)| *i != at && *i != at + 1)
            .map(|(_, a)| *a)
            .collect()
    }

    /// The flags that decide what is reachable are demanded, never defaulted, and the corpus
    /// pins come all together or not at all.
    #[test]
    fn scope_and_serve_binding_are_never_defaulted() {
        assert!(Harness::try_parse_from(FULL).is_ok());
        for flag in [
            "--ceiling",
            "--artifact-id",
            "--branch",
            "--version-pin",
            "--serve",
        ] {
            let err = Harness::try_parse_from(without(flag)).expect_err(flag);
            assert_eq!(
                err.kind(),
                clap::error::ErrorKind::MissingRequiredArgument,
                "{flag}"
            );
        }
        let no_corpus: Vec<&str> = FULL
            .iter()
            .copied()
            .filter(|a| {
                ![
                    "--artifact-id",
                    "a",
                    "--branch",
                    "main",
                    "--version-pin",
                    "@LATEST",
                ]
                .contains(a)
            })
            .collect();
        let parsed = Harness::try_parse_from(no_corpus).expect("a mint with no corpus parses");
        assert_eq!(parsed.args.artifact_id, None);
        assert_eq!(parsed.args.session.as_deref(), Some("s1"));
        assert!(
            Harness::try_parse_from(without("--session"))
                .expect("generated id")
                .args
                .session
                .is_none()
        );
        assert_eq!(parsed.args.card_scope, None);
    }

    #[tokio::test]
    async fn a_post_seed_verification_refusal_registers_no_board_identity() {
        let temp = tempfile::tempdir().unwrap();
        let root = Utf8PathBuf::from_path_buf(temp.path().to_owned()).unwrap();
        let env = common::HostEnv::with_data_dir(&root);
        let scope = SessionScope {
            session: "verify-refusal".into(),
            corpus: None,
            card: CardReach::Free,
            author: Some("builder-verify".into()),
        };
        let base: hylla_harness::Policy = serde_json::from_value(json!({
            "default_presence": "drop", "tools": {"hylla_card_archive": {"presence": "keep"}}
        }))
        .unwrap();
        let tools = vec![hylla_harness::ToolDef::new(
            "hylla_card_archive",
            None,
            json!({"type":"object","properties":{"card_key":{"type":"string"},"author":{"type":"string"}}}),
        )];
        let compiled = compile_session_overlay(&scope, &base, &tools).unwrap();
        let run = RunDir::new(root.join("runs"), "verify-refusal")
            .seed()
            .await
            .unwrap();
        let gate = mint_and_seed(
            &run,
            scope.session.clone(),
            &base,
            Some(&compiled.overlay),
            UpstreamCommand {
                command: "/fixture/hylla".into(),
                args: vec!["serve".into()],
                env: vec![],
            },
            "hylla",
            &common::own_gate().unwrap(),
        )
        .await
        .unwrap();
        let mut persisted = load_mint(&gate.record_path).await.unwrap();
        persisted
            .resolved
            .policy
            .tools
            .get_mut("hylla_card_archive")
            .unwrap()
            .args
            .insert(
                "author".into(),
                serde_json::from_value(json!("passthrough")).unwrap(),
            );
        let err = verify_and_register(
            &env,
            &scope,
            &base,
            &tools,
            &persisted,
            Some("builder-verify"),
        )
        .await
        .expect_err("authority drift after seed must refuse");
        assert!(
            matches!(
                err.downcast_ref::<hylla_harness::GateError>(),
                Some(hylla_harness::GateError::AuthorityDrift { .. })
            ),
            "{err:?}"
        );
        let settings = common::open_settings_db(&env).await.unwrap();
        assert!(
            settings
                .board_identity("builder-verify")
                .await
                .unwrap()
                .is_none()
        );
    }

    /// The minted upstream is this binary serving, and nothing more: no
    /// settings file rides along, because the served process reads its rows.
    #[test]
    fn the_minted_upstream_carries_no_settings_file() {
        let upstream = static_upstream(None).expect("this binary is locatable");
        assert_eq!(upstream.args, vec!["serve".to_owned()]);
        assert!(upstream.env.is_empty());
        assert!(camino::Utf8Path::new(&upstream.command).is_absolute());
    }

    /// A board session's upstream is the serve bound to its name.
    #[test]
    fn a_board_session_upstream_carries_its_channel() {
        let upstream = static_upstream(Some("builder-a")).expect("this binary is locatable");
        assert_eq!(upstream.args, ["serve", "--board-channel", "builder-a"]);
    }

    #[test]
    fn a_session_name_is_one_safe_path_segment() {
        for bad in ["..", ".", "a/b", "a b", "$(id)"] {
            assert!(check_session(bad).is_err(), "{bad:?} accepted");
        }
        assert!(check_session("orch-2026.1_a").is_ok());
    }

    #[test]
    fn an_empty_server_name_is_refused() {
        let argv: Vec<&str> = FULL.iter().copied().chain(["--server-name", ""]).collect();
        let err = Harness::try_parse_from(argv).expect_err("empty server name accepted");
        assert_eq!(err.kind(), clap::error::ErrorKind::InvalidValue);
    }

    #[test]
    fn a_reserved_upstream_env_name_is_refused_naming_the_flag() {
        let err =
            upstream_env_name(hylla_config::DATA_DIR_VAR).expect_err("reserved name accepted");
        let text = err.to_string();
        assert!(
            text.starts_with("--upstream-env:") && text.contains("Hylla sets itself"),
            "{text}"
        );
        assert!(!text.contains("provider"), "{text}");
        assert_eq!(
            upstream_env_name("HYLLA_TOKEN")
                .expect("a HYLLA_ name is a name")
                .as_str(),
            "HYLLA_TOKEN"
        );
    }

    #[test]
    fn a_pasted_upstream_env_value_is_refused_without_echo() {
        let pasted = "sk-or-v1-0123456789abcdef0123456789abcdef";
        let text = upstream_env_name(pasted)
            .expect_err("a value is not a name")
            .to_string();
        assert!(text.starts_with("--upstream-env:"), "{text}");
        assert!(
            !text.contains(pasted),
            "the rejected text is echoed: {text}"
        );
    }

    #[test]
    fn only_orchestrator_only_tools_block_a_bound_serve() {
        let kept: std::collections::BTreeSet<String> =
            ["hylla_board_get", "hylla_search", "hylla_node_full"]
                .map(String::from)
                .into();
        assert_eq!(orchestrator_only(&kept), ["hylla_board_get"]);
    }
}
