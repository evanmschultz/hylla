//! Board connection: the MCP entry an agent Hylla starts reaches the board through, minted from
//! its agent type's lagom limit.
//!
//! The limit is the one the type stores, read by the type's id, so a caller names no policy. The
//! entry launches the host's own gate, which replays the minted record in front of
//! `hylla serve --board-channel <name>`: the gate refuses every tool outside the limit, and every
//! kept write is pinned to the agent's name.
//!
//! The written file holds the gate's command and arguments and the data root, a path. No secret
//! value is in it, so a copy of it grants nothing the record and the name's lock do not.
//!
//! The board limit cannot carry corpus tools. A saved launch gets a separate read-only gate
//! for its checkout when a graph is published. That gate never claims a board name.

use std::future::Future;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;

use hylla_config::{DATA_DIR_VAR, DataDirs};
use hylla_harness::{
    CardReach, GateError, GateProgram, Policy, RunDir, RunDirError, SeededRunDir, SessionScope,
    ToolDef, UpstreamCommand, compile_session_overlay, load_mint, mint_and_seed, verify_narrows,
    verify_session_pins,
};
use hylla_settings::{
    AgentState, BoardIdentity, BoardNameClaim, BoardNameClaimError, HeldBindError, SettingsDb,
    SettingsError, ShortId,
};
use serde_json::{Map, Value, json};

use crate::RuntimeError;
use crate::routes::resolve_base_policy;
use crate::serve_binding::SERVE_SUBCOMMAND;

/// The serve flag that binds the session's board name.
const BOARD_CHANNEL_FLAG: &str = "--board-channel";

/// The file the connection is written to, under the run's `claude/` folder.
pub const BOARD_CONFIG_FILE: &str = "board.json";

/// What one mint needs. Every value is the caller's: the type's id, the agent's typed name and
/// short id, and the host's own Hylla program, which is both the gate and the serve.
#[derive(Clone, Copy)]
pub struct BoardConnectionRequest<'a> {
    /// The open `settings.db` the type, the names and the records are read from.
    pub settings: &'a SettingsDb,
    /// The resolved data root, its run folder and its board-name locks.
    pub dirs: &'a DataDirs,
    /// The id of the stored agent type whose lagom limit the connection holds.
    pub type_id: &'a str,
    /// The board name as given. An older name resolves to the name it means.
    pub name: &'a str,
    /// The agent's short id. It names the run folder, `agent-<short id>`.
    pub short_id: &'a ShortId,
    /// The host's own Hylla program: the entry launches its gate, and the gate its serve.
    pub program: &'a GateProgram,
    /// The key of the entry under `mcpServers`. It is the server name the start line's channel
    /// component names.
    pub server_name: &'a str,
    /// The ceiling on the live `tools/list` probe.
    pub probe_timeout: Duration,
}

/// A minted connection. The run folder is kept: it holds the record the gate replays.
#[derive(Debug)]
pub struct BoardConnection {
    /// The written entry, the value of the start line's `{board_config}` slot.
    pub config_path: PathBuf,
    /// The run folder the record and the entry live in.
    pub run: RunDir,
    /// The current board name the connection is bound to and writes as.
    pub name: String,
}

/// Why no connection was minted.
#[derive(Debug, thiserror::Error)]
pub enum BoardConnectionError {
    /// No stored agent type has the id.
    #[error("no agent type has id {type_id:?}. Nothing was minted.")]
    UnknownAgentType {
        /// The id asked for.
        type_id: String,
    },
    /// The name cannot be a board session's name.
    #[error("{name:?} cannot be a board session's name: {reason}. Nothing was minted.")]
    InvalidName {
        /// The name as given, or the name it resolved to.
        name: String,
        /// What is wrong with it.
        reason: String,
    },
    /// The entry's server name is empty.
    #[error("the board connection's server name is empty. Nothing was minted.")]
    BlankServerName,
    /// The name is, or resolves to, the person.
    #[error("{name} is the person, not a session. Nothing was minted.")]
    Person {
        /// The name as given.
        name: String,
    },
    /// The type's limit keeps a tool that reads or writes the corpus, and this mint binds no
    /// corpus.
    #[error(
        "agent type {agent_type:?}: its lagom limit keeps {tool}, which reads or writes the \
         corpus. Keep corpus tools out of the board limit. Graph reads use a separate \
         connection. Nothing was minted."
    )]
    CorpusTypeNotServed {
        /// The type's name.
        agent_type: String,
        /// The kept corpus tool.
        tool: String,
    },
    /// The name is held by a live serve, or it could not be claimed.
    #[error(transparent)]
    Claim(#[from] BoardNameClaimError),
    /// A settings read or the identity write failed.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// The limit did not resolve, or the probe failed.
    #[error(transparent)]
    Runtime(Box<RuntimeError>),
    /// The run folder could not be made, or one already has this run's name.
    #[error("make the connection's run folder")]
    RunDir(#[from] RunDirError),
    /// The gate refused the limit, the mint or its verification.
    #[error(transparent)]
    Gate(Box<GateError>),
    /// The entry could not be rendered.
    #[error("render the board connection")]
    Render(#[from] serde_json::Error),
    /// The entry could not be written and synced.
    #[error("write the board connection {path}")]
    ConfigWrite {
        /// Where it was to be written.
        path: String,
        /// The write's own fault.
        #[source]
        source: std::io::Error,
    },
    /// The caller stopped waiting for the mint, so its run folder was removed.
    #[error("the caller stopped waiting for the board connection; its run folder was removed")]
    Abandoned,
    /// The mint's own task panicked or was cancelled, so no answer exists.
    #[error("the board connection's mint stopped before it finished")]
    Stopped(#[source] tokio::task::JoinError),
}

impl From<RuntimeError> for BoardConnectionError {
    fn from(err: RuntimeError) -> Self {
        Self::Runtime(Box::new(err))
    }
}

impl From<GateError> for BoardConnectionError {
    fn from(err: GateError) -> Self {
        Self::Gate(Box::new(err))
    }
}

/// Mints the board connection of one agent from its type's lagom limit and writes it to
/// `<run>/claude/board.json`.
///
/// The order: read the type; check the name and resolve it to its current name, refusing the
/// person by either; resolve the limit; take the name's claim; make the run folder; probe the
/// serve's tools with no board name; compile, mint and verify the pins; write and sync the entry;
/// bind the board identity last.
///
/// The name is not tied to the agent: any name no live serve holds is minted, and a name bound
/// before keeps its identity. The caller passes the agent's own name.
///
/// On success the caller holds the written entry, the kept run folder, and a bound identity.
///
/// From the claim on, the work runs in a task of its own, which this call awaits. Dropping this
/// call's future does not stop the task. The bind hands the run folder and the name's claim to
/// the store's database closure, which holds them from before its write transaction begins
/// until that transaction has ended, so neither is let go while the transaction runs, even
/// when the task or the whole runtime is gone by then. As the last step before the commit,
/// inside that transaction, the bind asks whether this call still waits:
///
/// - A drop the check observes rolls the transaction back: no identity is bound, and the run
///   folder is removed and the name let go after the rollback.
/// - A drop after a true check can come before the physical commit, and the identity of a fresh
///   name is still committed, since nothing deletes an identity by name. The name and the folder
///   are held until that commit has finished. Then the folder is removed and the name let go:
///   by the mint's task when it still runs, else by the database closure as it ends.
///
/// A name bound before keeps its identity in every case.
///
/// On a refusal or failure: before the run folder is made (type, name, limit, claim, a run
/// folder of that name already there), nothing was written but the name's lock file, whose hold
/// ends when this returns. From the run folder on (probe, a corpus type, compile, mint, verify,
/// entry write, identity bind), no identity is bound, since the bind is the last step and stores
/// its row in one transaction. If seeding returns an error after claiming a new folder, the
/// harness attempts to remove that folder and returns the original error. After seeding succeeds,
/// dropping the unkept folder also attempts removal. An absent folder is harmless; other removal
/// errors trigger a best-effort warning with the path and error. Cancellation during seeding may
/// leave a partial folder. This call does not remove a pre-existing run folder or identity.
///
/// # Errors
/// [`BoardConnectionError::BlankServerName`], [`BoardConnectionError::UnknownAgentType`],
/// [`BoardConnectionError::InvalidName`],
/// [`BoardConnectionError::Person`], [`BoardConnectionError::Claim`] (a name a live serve
/// holds, the person's name, or a claim that failed), [`BoardConnectionError::RunDir`],
/// [`BoardConnectionError::CorpusTypeNotServed`], [`BoardConnectionError::Runtime`] (an
/// unknown limit, a failed probe), [`BoardConnectionError::Gate`],
/// [`BoardConnectionError::ConfigWrite`], [`BoardConnectionError::Settings`],
/// [`BoardConnectionError::Stopped`] when the mint's task panicked.
pub async fn mint_board_connection(
    request: &BoardConnectionRequest<'_>,
) -> Result<BoardConnection, BoardConnectionError> {
    mint_for_checkout(request, None)
        .await
        .map(|(connection, _)| connection)
}

async fn mint_for_checkout(
    request: &BoardConnectionRequest<'_>,
    checkout: Option<(&Path, Option<&str>)>,
) -> Result<(BoardConnection, String), BoardConnectionError> {
    if request.server_name.is_empty() {
        return Err(BoardConnectionError::BlankServerName);
    }
    let settings = request.settings;
    let row = settings
        .agent_type_get(request.type_id)
        .await?
        .ok_or_else(|| BoardConnectionError::UnknownAgentType {
            type_id: request.type_id.to_owned(),
        })?;
    let agent_type = row.declaration.name.as_str();
    let name = resolve_name(settings, request.name).await?;
    let limit = &row.declaration.lagom_limit;
    let base = resolve_base_policy(settings, agent_type, limit).await?;
    hylla_harness::gate::verify_archive_reach(&base)?;

    // Held until the bind has ended: a live serve holding this session's name refuses the mint
    // before anything is made. An agent record is metadata and refuses nothing here.
    let claim = hylla_settings::claim_living_agent_name(
        settings,
        request.dirs.board_sessions().path.as_std_path(),
        &name.given,
        &name.current,
    )
    .await?;

    let run_id = format!("agent-{}", request.short_id);
    let run = RunDir::new(request.dirs.agent_runs().path, run_id)
        .seed()
        .await?;
    let root = request.dirs.root.path.to_string();
    // Tool discovery must not start the board channel or take the name.
    let mut probed = upstream(request.program, None);
    probed.env.push((DATA_DIR_VAR.to_owned(), root.clone()));
    let cwd = run.workspace().as_std_path().to_path_buf();
    let ceiling = request.probe_timeout;
    let command = probed.command.clone();
    // A blocking stdio exchange: on the async worker it would stall every task sharing it for
    // as long as the serve takes to answer.
    let tools = tokio::task::spawn_blocking(move || {
        crate::upstream::probe_upstream_tools(&probed, &cwd, ceiling)
    })
    .await
    .map_err(|err| RuntimeError::UpstreamProbe {
        command,
        fault: crate::upstream::UpstreamProbeFault::Stopped(err),
    })??;

    let (graph, message) = match checkout {
        None => (None, String::new()),
        Some(_) if request.server_name == "hylla_graph" => (
            None,
            "No graph: the board already uses the graph server name.".to_owned(),
        ),
        Some((path, artifact_id)) => {
            let connect = async {
                let mut host = hylla_config::Cascade::new();
                hylla_config::push_shipped_defaults(&mut host).map_err(|e| e.to_string())?;
                host.push(hylla_config::Layer::from_pairs(std::iter::once((
                    DATA_DIR_VAR.to_owned(),
                    root.clone(),
                ))));
                let cascade = settings
                    .current_cascade(&host)
                    .await
                    .map_err(|e| e.to_string())?;
                let dirs =
                    hylla_config::resolve_data_dirs(&cascade, None).map_err(|e| e.to_string())?;
                let target = crate::graph_target::resolve(
                    dirs.corpus_db.path.as_std_path(),
                    path,
                    artifact_id,
                    &cascade,
                )
                .await
                .map_err(crate::graph_target::ResolveError::launch_message)?;
                let entry = crate::graph_connection::graph_entry(
                    run.as_ref(),
                    request.program,
                    &root,
                    &tools,
                    &target,
                )
                .await?;
                Ok::<_, String>((entry, target.message))
            };
            match tokio::time::timeout(request.probe_timeout, connect).await {
                Ok(Ok((entry, message))) => (Some(entry), message),
                Ok(Err(reason)) => (None, format!("No graph: {reason}")),
                Err(_) => (None, "No graph: the connection timed out.".to_owned()),
            }
        }
    };
    let owned = Owned {
        graph,
        agent_type: agent_type.to_owned(),
        upstream: upstream(request.program, Some(&name.current)),
        name: name.current,
        base,
        tools,
        server_name: request.server_name.to_owned(),
        program: request.program.clone(),
        root,
    };
    let (db, bound) = (settings.clone(), owned.name.clone());
    let connection = mint_tail(claim, run, owned, store_bind(db, bound, Wanted::still), ()).await?;
    Ok((connection, message))
}

/// Whether the caller still waits for its mint: it holds the one strong count while it does.
#[derive(Debug, Clone)]
struct Wanted(Weak<()>);

impl Wanted {
    fn still(&self) -> bool {
        self.0.strong_count() > 0
    }
}

/// What the mint's task owns beside the claim and the run folder: every value [`Publish`]
/// borrows. `SettingsDb` is a handle whose clones share one connection, so its clone is cheap.
struct Owned {
    graph: Option<Value>,
    agent_type: String,
    name: String,
    base: Policy,
    tools: Vec<ToolDef>,
    upstream: UpstreamCommand,
    server_name: String,
    program: GateProgram,
    root: String,
}

impl Owned {
    fn publishing(&self) -> Publish<'_> {
        Publish {
            graph: self.graph.as_ref(),
            agent_type: &self.agent_type,
            name: &self.name,
            base: &self.base,
            tools: &self.tools,
            upstream: self.upstream.clone(),
            server_name: &self.server_name,
            program: &self.program,
            root: &self.root,
        }
    }
}

/// What the bind holds until its transaction has ended: the run folder, then `rest`, let go
/// in that order.
#[derive(Debug)]
struct Held<X> {
    run: SeededRunDir,
    rest: X,
}

/// The store's answer to a held bind: the identity, or `None` when the caller no longer waits,
/// and what it held.
type HeldBound<X> = Result<(Option<BoardIdentity>, Held<X>), HeldBindError<Held<X>>>;

/// A held bind in flight.
type BindFuture<X> = std::pin::Pin<Box<dyn Future<Output = HeldBound<X>> + Send>>;

/// The mint's own bind: the store's bind of `name` under a fresh id, holding the run folder
/// and `rest` until its transaction has ended. `check` answers, inside that transaction as its
/// last step before the commit, whether the caller still waits; the mint passes
/// [`Wanted::still`]. The tests run this same bind.
fn store_bind<X, C>(
    settings: SettingsDb,
    name: String,
    check: C,
) -> impl FnOnce(Wanted, Held<X>) -> BindFuture<X> + Send + 'static
where
    X: Send + 'static,
    C: FnOnce(&Wanted) -> bool + Send + 'static,
{
    move |wanted: Wanted, held: Held<X>| -> BindFuture<X> {
        Box::pin(async move {
            let id = uuid::Uuid::new_v4().to_string();
            settings
                .board_identity_bind_holding(&name, &id, held, move || check(&wanted))
                .await
        })
    }
}

/// Runs [`publish_with`] in a task that owns `owned`, and awaits it. The run folder, `claim`
/// and `ended` go into one [`Held`], which the bind hands to the database closure and gets
/// back once its transaction has ended. They are let go in that order, never while the
/// transaction runs: by the task, when the work failed or the caller is gone by its end, and
/// the claim and `ended` alone when the connection is minted; by the database closure, when
/// the task is gone before the transaction has ended. A test reads that end by `ended`. A
/// caller gone after the task's last check leaves an unkept answer, whose folder goes when the
/// runtime drops it, after the claim.
async fn mint_tail<B, BFut, W>(
    claim: BoardNameClaim,
    run: SeededRunDir,
    owned: Owned,
    bind: B,
    ended: W,
) -> Result<BoardConnection, BoardConnectionError>
where
    B: FnOnce(Wanted, Held<(BoardNameClaim, W)>) -> BFut + Send + 'static,
    BFut: Future<Output = HeldBound<(BoardNameClaim, W)>> + Send + 'static,
    W: Send + 'static,
{
    let caller = Arc::new(());
    let wanted = Wanted(Arc::downgrade(&caller));
    let held = Held {
        run,
        rest: (claim, ended),
    };
    let task = tokio::spawn(async move {
        let asked = wanted.clone();
        let published = publish_with(held, &owned.publishing(), |h| bind(asked, h)).await;
        match published {
            // Gone after the commit: the identity stays bound; the folder, then the name, go now.
            Ok(minted) if !wanted.still() => {
                drop(minted);
                Err(BoardConnectionError::Abandoned)
            }
            Ok(minted) => Ok(minted.unheld()),
            Err(err) => Err(err),
        }
    });
    let published = task.await.map_err(BoardConnectionError::Stopped)?;
    drop(caller);
    published.map(Published::keep)
}

/// A typed board name and the current name it means.
#[derive(Debug, Clone, PartialEq, Eq)]
struct BoardName {
    given: String,
    current: String,
}

/// The current name `given` means, refused when either names the person, under its own name or
/// the current name the person goes by.
///
/// The alias rule is read here from `settings` directly, beside its copy in
/// `hylla_mcp::board_channel::board_name`: the core calls no client crate. Its move into
/// `hylla-settings` is carded:
/// move-the-board-name-rule-from-hylla-mcp-to-hylla-settings-2026-11-23.
async fn resolve_name(
    settings: &SettingsDb,
    given: &str,
) -> Result<BoardName, BoardConnectionError> {
    let invalid = |name: &str, reason: String| BoardConnectionError::InvalidName {
        name: name.to_owned(),
        reason,
    };
    hylla_config::validate_board_channel_author(given)
        .map_err(|_| invalid(given, "it is blank or padded".to_owned()))?;
    hylla_work::Author::named(given.to_owned()).map_err(|err| invalid(given, err.to_string()))?;
    let names = settings.board_names().await?;
    let current = names.current(given).to_owned();
    if let Some(reason) = hylla_config::board_name_refusal(&current) {
        return Err(invalid(&current, reason.to_owned()));
    }
    if given == hylla_work::DEVELOPER
        || current == hylla_work::DEVELOPER
        || current == names.current(hylla_work::DEVELOPER)
    {
        return Err(BoardConnectionError::Person {
            name: given.to_owned(),
        });
    }
    Ok(BoardName {
        given: given.to_owned(),
        current,
    })
}

/// The host's serve, bound to `name` when one is given. It carries no environment: the gate
/// hands the serve the data root the entry names.
fn upstream(program: &GateProgram, name: Option<&str>) -> UpstreamCommand {
    let mut args = vec![SERVE_SUBCOMMAND.to_owned()];
    if let Some(name) = name {
        args.extend([BOARD_CHANNEL_FLAG.to_owned(), name.to_owned()]);
    }
    UpstreamCommand {
        command: program.path().as_str().to_owned(),
        args,
        env: Vec::new(),
    }
}

/// What [`publish_with`] needs beside the run folder.
struct Publish<'a> {
    graph: Option<&'a Value>,
    agent_type: &'a str,
    /// The current board name: the session's `author` pin and the identity bound.
    name: &'a str,
    base: &'a Policy,
    tools: &'a [ToolDef],
    upstream: UpstreamCommand,
    server_name: &'a str,
    program: &'a GateProgram,
    root: &'a str,
}

/// A published connection whose run folder is not kept yet: dropped, it removes the folder,
/// then lets go of what else it holds.
#[derive(Debug)]
struct Published<X> {
    config_path: PathBuf,
    held: Held<X>,
    name: String,
}

impl<X> Published<X> {
    /// The same connection, holding nothing beside its run folder.
    fn unheld(self) -> Published<()> {
        let Published {
            config_path,
            held: Held { run, rest },
            name,
        } = self;
        drop(rest);
        Published {
            config_path,
            held: Held { run, rest: () },
            name,
        }
    }

    /// The connection, its run folder kept; what else it holds goes now.
    fn keep(self) -> BoardConnection {
        BoardConnection {
            config_path: self.config_path,
            run: self.held.run.into_kept(),
            name: self.name,
        }
    }
}

/// Compiles, mints and verifies the pins over the probed `tools`, writes the entry, and runs
/// `bind` last, so a test can make the bind fail once the entry is written. `held` is consumed:
/// on a failure before the bind it drops here, and the harness removes the run folder's tree as
/// best effort; the bind holds it until its transaction has ended and hands it back, and it
/// drops here on a refusal or failure then. A bind that answers `None`, refused because the
/// caller is gone, is [`BoardConnectionError::Abandoned`].
async fn publish_with<X, B, BFut>(
    held: Held<X>,
    p: &Publish<'_>,
    bind: B,
) -> Result<Published<X>, BoardConnectionError>
where
    B: FnOnce(Held<X>) -> BFut,
    BFut: Future<Output = HeldBound<X>>,
{
    let run = &held.run;
    let scope = SessionScope {
        session: run.run_id().to_owned(),
        corpus: None,
        card: CardReach::Free,
        author: Some(p.name.to_owned()),
    };
    let compiled = compile_session_overlay(&scope, p.base, p.tools).map_err(|err| match err {
        GateError::UnboundCorpusTool { tool } => BoardConnectionError::CorpusTypeNotServed {
            agent_type: p.agent_type.to_owned(),
            tool,
        },
        other => other.into(),
    })?;
    let gate = mint_and_seed(
        run,
        scope.session.clone(),
        p.base,
        Some(&compiled.overlay),
        p.upstream.clone(),
        p.server_name,
        p.program,
    )
    .await?;
    // Checked against the bytes on disk, which are what the gate will read.
    let persisted = load_mint(&gate.record_path).await?;
    verify_narrows(p.tools, p.base, &persisted.resolved.policy)?;
    verify_session_pins(&scope, p.base, p.tools, &persisted)?;

    let mut entry = gate.mcp_seed;
    if let Some(graph) = p.graph {
        entry["mcpServers"]["hylla_graph"] = graph.clone();
    }
    // The data root is a location, never a secret, so it rides as its value.
    let env: Map<String, Value> =
        std::iter::once((DATA_DIR_VAR.to_owned(), json!(p.root))).collect();
    entry["mcpServers"][p.server_name]["env"] = Value::Object(env);
    let claude = run.claude();
    let config_path = claude.join(BOARD_CONFIG_FILE);
    write_synced(
        config_path.as_std_path(),
        claude.as_std_path(),
        &serde_json::to_vec_pretty(&entry)?,
    )
    .map_err(|source| BoardConnectionError::ConfigWrite {
        path: config_path.to_string(),
        source,
    })?;

    // Last, so a failure before it leaves no identity behind. A name bound before keeps its id,
    // and a bind that fails or is refused stores nothing.
    let (identity, held) = match bind(held).await {
        Ok(bound) => bound,
        Err(failed) => return Err(failed.error.into()),
    };
    if identity.is_none() {
        return Err(BoardConnectionError::Abandoned);
    }
    Ok(Published {
        config_path: config_path.into_std_path_buf(),
        held,
        name: p.name.to_owned(),
    })
}

/// Writes `bytes` to a new file at `path` and syncs it and its folder `dir`. An existing file
/// is refused, never replaced.
fn write_synced(path: &Path, dir: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    std::fs::File::open(dir)?.sync_all()
}

/// What one mint from a saved start needs. The name, the type and the short id are read from the
/// agent's record, never given here.
#[derive(Clone, Copy)]
pub struct MintSaved<'a> {
    /// Graph name for this mint only. Independent of the agent's name.
    pub artifact_id: Option<&'a str>,
    /// The open `settings.db` the record, the type and the names are read from.
    pub settings: &'a SettingsDb,
    /// The resolved data root, its run folder and its board-name locks.
    pub dirs: &'a DataDirs,
    /// The short id of the saved record. A short id is never given twice, so it names one start.
    pub short_id: &'a ShortId,
    /// The host's own Hylla program: the entry launches its gate, and the gate its serve.
    pub program: &'a GateProgram,
    /// The key of the entry under `mcpServers`.
    pub server_name: &'a str,
    /// The ceiling on the live `tools/list` probe.
    pub probe_timeout: Duration,
}

/// A board entry minted from a saved start: the record's facts and the connection made for them.
#[derive(Debug)]
pub struct SavedConnection {
    /// The record's short id. It names the run folder, `agent-<short id>`.
    pub short_id: ShortId,
    /// The name the record holds. The connection is bound to it.
    pub name: String,
    /// The id of the record's agent type, whose lagom limit the connection holds.
    pub type_id: String,
    /// The folder the agent starts in, as the record holds it.
    pub start_folder: PathBuf,
    /// The folder the agent works in, when the record names one.
    pub working_folder: Option<PathBuf>,
    /// The selected graph and revision, or why the connection is board-only.
    pub graph: String,
    /// The minted connection: its entry, its kept run folder and its bound name.
    pub connection: BoardConnection,
}

/// What a stopped mint did with the saved record.
#[derive(Debug)]
pub enum RecordLeft {
    /// The record was removed, and its name is free. Its short id stays given.
    Removed,
    /// The record could not be removed. It may still read as starting and hold its name.
    NotRemoved(Box<SettingsError>),
    /// The record was left as found: a run folder of its short id already exists, so the record
    /// belongs to a launch that is already running.
    LeftAsFound,
}

impl std::fmt::Display for RecordLeft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Removed => f.write_str("the saved record was removed and its name is free"),
            Self::NotRemoved(err) => write!(
                f,
                "the saved record could not be removed ({err}); it may still hold its name"
            ),
            Self::LeftAsFound => f.write_str(
                "the saved record was left as found, since a launch of it is already running",
            ),
        }
    }
}

/// What a stopped mint did with the run folder it made.
#[derive(Debug)]
pub enum FolderLeft {
    /// The run folder was removed.
    Removed,
    /// The run folder could not be removed, and is still there.
    NotRemoved(std::io::Error),
}

impl std::fmt::Display for FolderLeft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Removed => f.write_str("its run folder was removed"),
            Self::NotRemoved(err) => {
                write!(
                    f,
                    "its run folder could not be removed ({err}) and is still there"
                )
            }
        }
    }
}

/// Why no board entry was minted from a saved start. Each stop after the record was read says
/// what it left.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MintSavedError {
    /// The record could not be read. Nothing was minted or removed.
    #[error("the saved agent record could not be read, so nothing was minted")]
    Read(#[source] SettingsError),
    /// No record has the short id. Nothing was minted.
    #[error(
        "no agent record has short id {short_id}, so nothing was minted. Start the agent again"
    )]
    NotFound {
        /// The short id asked for.
        short_id: ShortId,
    },
    /// The record is not starting, so its start is over. Nothing was minted or removed.
    #[error(
        "agent {short_id} is {}, not starting, so its board entry is not minted again. Nothing \
         was changed",
        .state.as_str()
    )]
    NotStarting {
        /// The short id asked for.
        short_id: ShortId,
        /// The state the record was found in.
        state: AgentState,
    },
    /// The mint refused or failed.
    #[error("the board entry was not minted: {source}. Then {record}")]
    Mint {
        /// Why the mint stopped.
        source: BoardConnectionError,
        /// What was done with the saved record.
        record: RecordLeft,
    },
    /// The mint bound another name than the record holds, so the entry was not kept.
    #[error(
        "the board entry was minted for {minted}, but the saved record holds {saved}, so it was \
         not kept: {folder}, and {record}. Start the agent again"
    )]
    NameDiffers {
        /// The name the record holds.
        saved: String,
        /// The name the mint bound.
        minted: String,
        /// What was done with the saved record.
        record: RecordLeft,
        /// What was done with the run folder.
        folder: FolderLeft,
    },
}

/// Mints the board entry of one saved start, read by its short id, so the entry's name and short
/// id are always the record's.
///
/// The steps:
/// 1. Read the record by its short id. It must be starting.
/// 2. Mint with the record's name, type id and short id ([`mint_board_connection`]).
/// 3. Check that the minted name is the record's name. On a mismatch, remove the run folder and
///    the record.
///
/// A failed mint removes the record with [`SettingsDb::agent_record_remove_failed_start`], so
/// its name is free again, except when a run folder of the short id already exists: that record
/// belongs to a launch already running, and is left as found. The mint removes its own run
/// folder on a failure inside it. Nothing here starts a process, marks the record living or
/// ends it.
///
/// # Errors
/// [`MintSavedError::Read`] when the record could not be read;
/// [`MintSavedError::NotFound`] when no record has the short id;
/// [`MintSavedError::NotStarting`] when the record is living, ended or lost;
/// [`MintSavedError::Mint`] when the mint refused or failed, with what was done with the
/// record; [`MintSavedError::NameDiffers`] when the mint bound another name, with what was done
/// with the record and the run folder.
pub async fn mint_saved(ask: MintSaved<'_>) -> Result<SavedConnection, MintSavedError> {
    let record = ask
        .settings
        .agent_record_get(ask.short_id)
        .await
        .map_err(MintSavedError::Read)?
        .ok_or_else(|| MintSavedError::NotFound {
            short_id: ask.short_id.clone(),
        })?;
    if record.state != AgentState::Starting {
        return Err(MintSavedError::NotStarting {
            short_id: ask.short_id.clone(),
            state: record.state,
        });
    }
    let agent = record.agent;
    let request = BoardConnectionRequest {
        settings: ask.settings,
        dirs: ask.dirs,
        type_id: &agent.type_id,
        name: &agent.name,
        short_id: &agent.short_id,
        program: ask.program,
        server_name: ask.server_name,
        probe_timeout: ask.probe_timeout,
    };
    let checkout = agent
        .working_folder
        .as_deref()
        .unwrap_or(&agent.start_folder);
    let target = (Path::new(checkout), ask.artifact_id);
    let (connection, graph) = match mint_for_checkout(&request, Some(target)).await {
        Ok(connection) => connection,
        Err(source) => {
            let record = if matches!(
                source,
                BoardConnectionError::RunDir(RunDirError::RunDirExists { .. })
            ) {
                RecordLeft::LeftAsFound
            } else {
                remove_saved(ask.settings, &agent.short_id).await
            };
            return Err(MintSavedError::Mint { source, record });
        }
    };
    if connection.name != agent.name {
        let folder = match tokio::fs::remove_dir_all(connection.run.root()).await {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => FolderLeft::NotRemoved(err),
            _ => FolderLeft::Removed,
        };
        let record = remove_saved(ask.settings, &agent.short_id).await;
        return Err(MintSavedError::NameDiffers {
            saved: agent.name,
            minted: connection.name,
            record,
            folder,
        });
    }
    Ok(SavedConnection {
        graph,
        short_id: agent.short_id,
        name: agent.name,
        type_id: agent.type_id,
        start_folder: PathBuf::from(agent.start_folder),
        working_folder: agent.working_folder.map(PathBuf::from),
        connection,
    })
}

/// Removes the saved record of a start whose entry was not minted, and says what was done.
async fn remove_saved(settings: &SettingsDb, short_id: &ShortId) -> RecordLeft {
    match settings.agent_record_remove_failed_start(short_id).await {
        Ok(()) => RecordLeft::Removed,
        Err(err) => RecordLeft::NotRemoved(Box::new(err)),
    }
}

#[cfg(test)]
mod tests {
    use hylla_config::{Cascade, Layer, resolve_data_dirs};
    use hylla_harness::{GATE_ACTION, GATE_SUBCOMMAND};
    use hylla_settings::BOARD_ALIASES_KEY;

    use super::*;

    const SERVER: &str = "hylla_board";

    fn data_dirs(temp: &tempfile::TempDir) -> DataDirs {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(std::iter::once((
            DATA_DIR_VAR.to_owned(),
            temp.path().to_str().expect("utf8").to_owned(),
        ))));
        resolve_data_dirs(&cascade, None).expect("data dirs")
    }

    fn program() -> GateProgram {
        GateProgram::new("/fixture/hylla").expect("an absolute program")
    }

    /// A limit keeping one card tool, and that tool's live schema.
    fn board_limit() -> (Policy, Vec<ToolDef>) {
        let base = serde_json::from_value(json!({
            "default_presence": "drop", "tools": {"hylla_card_archive": {"presence": "keep"}}
        }))
        .expect("a policy");
        let tools = vec![ToolDef::new(
            "hylla_card_archive",
            None,
            json!({"type": "object", "properties": {
                "card_key": {"type": "string"}, "author": {"type": "string"}
            }}),
        )];
        (base, tools)
    }

    async fn seeded(temp: &tempfile::TempDir, run_id: &str) -> SeededRunDir {
        RunDir::new(temp.path().to_str().expect("utf8"), run_id.to_owned())
            .seed()
            .await
            .expect("a run folder")
    }

    fn publishing<'a>(
        name: &'a str,
        base: &'a Policy,
        tools: &'a [ToolDef],
        program: &'a GateProgram,
    ) -> Publish<'a> {
        Publish {
            graph: None,
            agent_type: "builder",
            name,
            base,
            tools,
            upstream: upstream(program, Some(name)),
            server_name: SERVER,
            program,
            root: "/data/root",
        }
    }

    /// [`publish_with`] with the store's own bind, for a caller that waits for it.
    async fn publish(
        settings: &SettingsDb,
        run: SeededRunDir,
        p: &Publish<'_>,
    ) -> Result<BoardConnection, BoardConnectionError> {
        let caller = Arc::new(());
        let wanted = Wanted(Arc::downgrade(&caller));
        let bind = store_bind(settings.clone(), p.name.to_owned(), Wanted::still);
        let published = publish_with(Held { run, rest: () }, p, |h| bind(wanted, h)).await;
        drop(caller);
        published.map(Published::keep)
    }

    /// What the mint's task owns for `name` under [`board_limit`].
    fn owning(name: &str) -> Owned {
        let (base, tools) = board_limit();
        let program = program();
        let upstream = upstream(&program, Some(name));
        Owned {
            graph: None,
            agent_type: "builder".to_owned(),
            name: name.to_owned(),
            base,
            tools,
            upstream,
            server_name: SERVER.to_owned(),
            program,
            root: "/data/root".to_owned(),
        }
    }

    /// Whether a holder has `name`'s lock in `dir` now. Tries it once and lets it go.
    fn held(dir: &Path, name: &str) -> bool {
        let path = dir.join(format!("{name}.lock"));
        let file = std::fs::File::open(&path).expect("the lock file");
        match file.try_lock() {
            Ok(()) => false,
            Err(std::fs::TryLockError::WouldBlock) => true,
            Err(std::fs::TryLockError::Error(err)) => panic!("lock {name}: {err}"),
        }
    }

    /// What the mint's bind holds: the run folder, the name's claim and the test's end witness.
    type Guards<W> = Held<(BoardNameClaim, W)>;

    /// Polls `caller` until the bind says it has `reached` its start, so the task is spawned and
    /// in the bind. Panics when the mint ends first.
    async fn until_reached<F: Future + Unpin>(
        caller: &mut F,
        reached: tokio::sync::oneshot::Receiver<()>,
    ) {
        tokio::select! {
            biased;
            got = reached => got.expect("the bind says it is reached"),
            _ = caller => panic!("the mint ended before its bind"),
        }
    }

    /// The person is refused by the name typed and by the name it resolves to, and an older
    /// name resolves to the current one. Fails when the check reads only the typed name, or
    /// misses the name a renamed person goes by.
    #[tokio::test]
    async fn the_person_is_refused_by_the_name_it_resolves_to() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .setting_set(
                BOARD_ALIASES_KEY,
                &json!({"aliases": {"the-person": "developer", "orchestrator": "orch"}}),
            )
            .await
            .expect("aliases");
        for person in ["developer", "the-person"] {
            let err = resolve_name(&settings, person)
                .await
                .expect_err("the person is no session");
            assert!(
                matches!(&err, BoardConnectionError::Person { name } if name == person),
                "{person}: {err:?}"
            );
        }
        for bad in [" padded", "", "Not A Name"] {
            let err = resolve_name(&settings, bad).await.expect_err(bad);
            assert!(
                matches!(err, BoardConnectionError::InvalidName { .. }),
                "{bad:?}: {err:?}"
            );
        }
        // The person renamed: the name the person now goes by is refused too.
        let renamed = SettingsDb::open_in_memory().await.expect("settings");
        renamed
            .setting_set(
                BOARD_ALIASES_KEY,
                &json!({"aliases": {"developer": "evan"}}),
            )
            .await
            .expect("aliases");
        let err = resolve_name(&renamed, "evan")
            .await
            .expect_err("the person's current name is no session");
        assert!(
            matches!(&err, BoardConnectionError::Person { name } if name == "evan"),
            "{err:?}"
        );
        assert_eq!(
            resolve_name(&settings, "orchestrator")
                .await
                .expect("an older name"),
            BoardName {
                given: "orchestrator".to_owned(),
                current: "orch".to_owned(),
            }
        );
    }

    #[tokio::test]
    async fn reserved_system_name_cannot_start_a_board_session() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dirs = data_dirs(&temp);
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_start_rows()
            .await
            .expect("start rows");
        settings
            .seed_default_agent_types()
            .await
            .expect("agent types");
        let builder = settings
            .agent_type_list(None)
            .await
            .expect("agent types")
            .items
            .into_iter()
            .find(|row| row.declaration.name == "builder")
            .expect("builder");
        let err = mint_board_connection(&BoardConnectionRequest {
            settings: &settings,
            dirs: &dirs,
            type_id: &builder.id,
            name: "system",
            short_id: &ShortId::parse("aaaaaa").expect("short id"),
            program: &program(),
            server_name: SERVER,
            probe_timeout: Duration::from_secs(1),
        })
        .await
        .expect_err("the core writer cannot start a board session");
        assert!(err.to_string().contains("system"), "{err:?}");
        assert!(!dirs.agent_runs().path.exists());
        assert!(!dirs.board_sessions().path.exists());
        assert!(
            settings
                .board_identity("system")
                .await
                .expect("identity")
                .is_none()
        );
    }

    /// A type id no row has is refused before the claim and the run folder. Fails when anything
    /// is made before the type is read. It shows nothing of a type whose limit is unknown: the
    /// store refuses to save a type whose limit no asset declares, so no such row can be made.
    #[tokio::test]
    async fn an_unknown_type_is_refused_with_nothing_made() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dirs = data_dirs(&temp);
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let short_id = ShortId::parse("aaaaaa").expect("a short id");
        let program = program();
        let err = mint_board_connection(&BoardConnectionRequest {
            settings: &settings,
            dirs: &dirs,
            type_id: "no-such-type",
            name: "builder-unknown",
            short_id: &short_id,
            program: &program,
            server_name: SERVER,
            probe_timeout: Duration::from_secs(1),
        })
        .await
        .expect_err("an unknown type");
        assert!(
            matches!(
                &err,
                BoardConnectionError::UnknownAgentType { type_id } if type_id == "no-such-type"
            ),
            "{err:?}"
        );
        assert!(!dirs.agent_runs().path.exists(), "no run folder is made");
        assert!(
            !dirs.board_sessions().path.exists(),
            "no name lock is taken"
        );
        assert!(
            settings
                .board_identity("builder-unknown")
                .await
                .expect("identity")
                .is_none()
        );
    }

    /// A limit keeping a corpus tool is refused naming it, the run folder this call made is
    /// removed, and no identity is bound. Fails when a corpus type is minted with no corpus.
    #[tokio::test]
    async fn a_corpus_tool_in_the_limit_is_refused_and_removes_the_run() {
        let temp = tempfile::tempdir().expect("tempdir");
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let base: Policy = serde_json::from_value(json!({
            "default_presence": "drop", "tools": {"hylla_search": {"presence": "keep"}}
        }))
        .expect("a policy");
        let tools = vec![ToolDef::new(
            "hylla_search",
            None,
            json!({"type": "object", "properties": {
                "query": {"type": "string"}, "artifact_id": {"type": "string"},
                "branch": {"type": "string"}, "version_pin": {"type": "string"}
            }}),
        )];
        let program = program();
        let run = seeded(&temp, "agent-corpus").await;
        let root = run.root().to_owned();
        let err = publish(
            &settings,
            run,
            &publishing("builder-corpus", &base, &tools, &program),
        )
        .await
        .expect_err("a corpus tool with no corpus");
        assert!(
            matches!(
                &err,
                BoardConnectionError::CorpusTypeNotServed { tool, .. } if tool == "hylla_search"
            ),
            "{err:?}"
        );
        assert!(!root.exists(), "the run folder this call made is removed");
        assert!(
            settings
                .board_identity("builder-corpus")
                .await
                .expect("identity")
                .is_none()
        );
    }

    /// A failed entry write, the last step before the bind, binds no identity, removes the run
    /// folder this call made, and leaves an identity bound before untouched. Fails when the
    /// identity is bound before the entry is written, or the run folder is kept on failure.
    #[tokio::test]
    async fn a_failed_entry_write_binds_no_identity_and_removes_the_run() {
        let temp = tempfile::tempdir().expect("tempdir");
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let before = settings
            .board_identity_bind("builder-before", &uuid::Uuid::new_v4().to_string())
            .await
            .expect("an identity bound before");
        let (base, tools) = board_limit();
        let program = program();
        for name in ["builder-fresh", "builder-before"] {
            let run = seeded(&temp, &format!("agent-{name}")).await;
            let root = run.root().to_owned();
            // A folder where the entry goes: the write's `create_new` is refused.
            std::fs::create_dir(run.claude().join(BOARD_CONFIG_FILE).as_std_path())
                .expect("a folder in the entry's place");
            let err = publish(&settings, run, &publishing(name, &base, &tools, &program))
                .await
                .expect_err("the entry cannot be written");
            assert!(
                matches!(err, BoardConnectionError::ConfigWrite { .. }),
                "{name}: {err:?}"
            );
            assert!(!root.exists(), "{name}: the run folder is removed");
        }
        assert!(
            settings
                .board_identity("builder-fresh")
                .await
                .expect("identity")
                .is_none(),
            "no identity is bound"
        );
        assert_eq!(
            settings
                .board_identity("builder-before")
                .await
                .expect("identity"),
            Some(before),
            "the identity bound before is untouched"
        );
    }

    /// A bind refused at its boundary, once the entry is written, leaves no identity for a fresh
    /// name in the database file, leaves a name bound before with its identity as it was, and
    /// drops the run folder this call made. Fails when the bind runs before the entry is written,
    /// or the run folder is kept when the bind fails. The bind's own one-transaction rule is
    /// guarded in the settings crate, not here.
    #[tokio::test]
    async fn a_bind_refused_after_the_entry_is_written_leaves_no_identity() {
        let temp = tempfile::tempdir().expect("tempdir");
        let file = temp.path().join("settings.db");
        let file = file.to_str().expect("utf8").to_owned();
        let settings = SettingsDb::open(&file).await.expect("settings");
        let before = settings
            .board_identity_bind("builder-before", &uuid::Uuid::new_v4().to_string())
            .await
            .expect("an identity bound before");
        let (base, tools) = board_limit();
        let program = program();
        for name in ["builder-fresh", "builder-before"] {
            let run = seeded(&temp, &format!("agent-{name}")).await;
            let root = run.root().to_owned();
            let entry = run.claude().join(BOARD_CONFIG_FILE);
            let db = &settings;
            let err = publish_with(
                Held { run, rest: () },
                &publishing(name, &base, &tools, &program),
                move |held| async move {
                    assert!(
                        entry.exists(),
                        "{name}: the entry is written before the bind"
                    );
                    // The store's own bind, refused: a blank id is no id.
                    db.board_identity_bind_holding(name, " ", held, || true)
                        .await
                },
            )
            .await
            .expect_err("the bind is refused");
            assert!(
                matches!(
                    err,
                    BoardConnectionError::Settings(SettingsError::InvalidBoardNames { .. })
                ),
                "{name}: {err:?}"
            );
            assert!(!root.exists(), "{name}: the run folder is removed");
        }
        drop(settings);
        let reopened = SettingsDb::open(file).await.expect("settings again");
        assert!(
            reopened
                .board_identity("builder-fresh")
                .await
                .expect("identity")
                .is_none(),
            "no identity is stored for the fresh name"
        );
        assert_eq!(
            reopened
                .board_identity("builder-before")
                .await
                .expect("identity"),
            Some(before),
            "the identity bound before keeps its id"
        );
    }

    /// A caller whose future is dropped while the bind runs: the task runs the bind to its commit
    /// with the name's claim still held and the run folder still there, then removes the folder
    /// and lets the name go. The identity of the fresh name stays bound, the one window the mint
    /// leaves. Fails when the bind runs in the caller's own future: dropped with it, the bind
    /// never commits and nothing is seen at the commit.
    #[tokio::test]
    async fn a_caller_dropped_while_the_bind_runs_lets_go_only_after_the_commit() {
        let temp = tempfile::tempdir().expect("tempdir");
        let sessions = temp.path().join("sessions");
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let name = "builder-dropped";
        let claim = hylla_settings::claim_living_agent_name(&settings, &sessions, name, name)
            .await
            .expect("the name's claim");
        let run = seeded(&temp, "agent-dropped").await;
        let root = run.root().to_owned();
        let (reached_tx, reached) = tokio::sync::oneshot::channel();
        let (go, go_rx) = tokio::sync::oneshot::channel::<()>();
        let (seen_tx, seen) = tokio::sync::oneshot::channel();
        let (ended, task_end) = tokio::sync::oneshot::channel::<()>();
        let bind = {
            let (db, dir, root) = (settings.clone(), sessions.clone(), root.clone());
            move |_: Wanted, guards: Guards<tokio::sync::oneshot::Sender<()>>| async move {
                reached_tx.send(()).expect("the test waits for the bind");
                go_rx.await.expect("go");
                // The store's own bind, which commits whether or not the caller still waits.
                let bound = db
                    .board_identity_bind_holding(name, "u-dropped", guards, || true)
                    .await;
                let at_commit = (held(&dir, name), root.exists());
                seen_tx.send(at_commit).expect("the test reads it");
                bound
            }
        };
        let caller = mint_tail(claim, run, owning(name), bind, ended);
        let mut caller = Box::pin(caller);
        until_reached(&mut caller, reached).await;
        drop(caller);
        go.send(()).expect("the bind waits for go");
        assert_eq!(
            seen.await.expect("the bind committed"),
            (true, true),
            "at the commit the name is held and the run folder is there"
        );
        assert!(task_end.await.is_err(), "the task ended");
        assert!(!root.exists(), "the run folder is removed");
        assert!(!held(&sessions, name), "the name is let go");
        assert!(
            settings
                .board_identity(name)
                .await
                .expect("identity")
                .is_some(),
            "a commit made stays"
        );
    }

    /// A caller gone before the bind's transaction gets no identity: the mint's own bind asks
    /// whether the caller still waits, and rolls back. Reopened from the file, the fresh name is
    /// unbound, the run folder is gone and the name is free. Fails when the bind does not ask.
    #[tokio::test]
    async fn a_caller_gone_before_the_commit_gets_no_identity() {
        let temp = tempfile::tempdir().expect("tempdir");
        let file = temp.path().join("settings.db");
        let file = file.to_str().expect("utf8").to_owned();
        let settings = SettingsDb::open(&file).await.expect("settings");
        let sessions = temp.path().join("sessions");
        let name = "builder-gone";
        let claim = hylla_settings::claim_living_agent_name(&settings, &sessions, name, name)
            .await
            .expect("the name's claim");
        let run = seeded(&temp, "agent-gone").await;
        let root = run.root().to_owned();
        let (reached_tx, reached) = tokio::sync::oneshot::channel();
        let (go, go_rx) = tokio::sync::oneshot::channel::<()>();
        let (seen_tx, seen) = tokio::sync::oneshot::channel();
        let (ended, task_end) = tokio::sync::oneshot::channel::<()>();
        let bind = {
            let db = settings.clone();
            move |wanted: Wanted, guards: Guards<tokio::sync::oneshot::Sender<()>>| async move {
                reached_tx.send(()).expect("the test waits for the bind");
                go_rx.await.expect("go");
                let bound = store_bind(db, name.to_owned(), Wanted::still)(wanted, guards).await;
                seen_tx
                    .send(matches!(bound, Ok((None, _))))
                    .expect("the test reads it");
                bound
            }
        };
        let caller = mint_tail(claim, run, owning(name), bind, ended);
        let mut caller = Box::pin(caller);
        until_reached(&mut caller, reached).await;
        drop(caller);
        go.send(()).expect("the bind waits for go");
        assert!(seen.await.expect("the bind ran"), "the bind refused");
        assert!(task_end.await.is_err(), "the task ended");
        assert!(!root.exists(), "the run folder is removed");
        assert!(!held(&sessions, name), "the name is let go");
        drop(settings);
        let reopened = SettingsDb::open(file).await.expect("settings again");
        assert!(
            reopened
                .board_identity(name)
                .await
                .expect("identity")
                .is_none(),
            "no identity is stored for the fresh name"
        );
    }

    /// A mint whose caller waits answers the connection through its task, keeps the run folder,
    /// binds the identity and lets the name go. Fails when the task refuses a caller that waits,
    /// or keeps the claim past its end.
    #[tokio::test]
    async fn an_awaited_mint_answers_the_connection_and_lets_the_name_go() {
        let temp = tempfile::tempdir().expect("tempdir");
        let sessions = temp.path().join("sessions");
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let name = "builder-awaited";
        let claim = hylla_settings::claim_living_agent_name(&settings, &sessions, name, name)
            .await
            .expect("the name's claim");
        let run = seeded(&temp, "agent-awaited").await;
        let db = settings.clone();
        let connection = mint_tail(
            claim,
            run,
            owning(name),
            store_bind(db, name.to_owned(), Wanted::still),
            (),
        )
        .await
        .expect("a connection");
        assert_eq!(connection.name, name);
        assert!(connection.run.root().exists(), "the run folder is kept");
        assert!(connection.config_path.exists(), "the entry is written");
        assert!(!held(&sessions, name), "the name is let go");
        assert!(
            settings
                .board_identity(name)
                .await
                .expect("identity")
                .is_some(),
            "the identity is bound"
        );
    }

    /// A mint whose task panics answers `Stopped`, and the unwinding lets the run folder and the
    /// name go. Fails when the panic is swallowed, or a guard outlives the task.
    #[tokio::test]
    async fn a_mint_whose_task_panics_answers_stopped_and_lets_go() {
        let temp = tempfile::tempdir().expect("tempdir");
        let sessions = temp.path().join("sessions");
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let name = "builder-panics";
        let claim = hylla_settings::claim_living_agent_name(&settings, &sessions, name, name)
            .await
            .expect("the name's claim");
        let run = seeded(&temp, "agent-panics").await;
        let root = run.root().to_owned();
        let answer = mint_tail(
            claim,
            run,
            owning(name),
            |_: Wanted, _: Guards<()>| -> BindFuture<(BoardNameClaim, ())> {
                panic!("the bind panics")
            },
            (),
        )
        .await;
        assert!(
            matches!(answer, Err(BoardConnectionError::Stopped(ref err)) if err.is_panic()),
            "the panic is reported as Stopped"
        );
        assert!(!root.exists(), "the run folder is removed");
        assert!(!held(&sessions, name), "the name is let go");
        assert!(
            settings
                .board_identity(name)
                .await
                .expect("identity")
                .is_none(),
            "no identity is stored"
        );
    }

    /// Runs the mint tail on a runtime of its own, pauses the database closure inside the final
    /// check, and shuts that runtime down in the background while it is paused. That is a real
    /// runtime shutdown, not a model of one: the runtime drops the mint's task and its caller,
    /// while the closure goes on running on its blocking thread. The test waits until the mint's
    /// task is dropped, then sees that at the pause the name is still held and the run folder
    /// still there. With `commit` the check
    /// answers true although the caller is gone, so the identity is committed; else it answers
    /// what it observes, the caller gone, and the transaction rolls back. Either way the name is
    /// free and the folder gone only once the closure has ended, and the reopened file holds
    /// the identity only on the commit side. The control: red when the claim or the run folder
    /// is owned by the async task, since the shutdown then lets both go at the pause.
    fn shut_down_at_the_check(commit: bool) {
        let temp = tempfile::tempdir().expect("tempdir");
        let file = temp.path().join("settings.db");
        let file = file.to_str().expect("utf8").to_owned();
        let sessions = temp.path().join("sessions");
        let name = if commit {
            "builder-shut-commit"
        } else {
            "builder-shut-rollback"
        };
        let (reached_tx, reached) = std::sync::mpsc::channel::<()>();
        let (go, go_rx) = std::sync::mpsc::channel::<bool>();
        let (saw_tx, saw) = std::sync::mpsc::channel::<bool>();
        let (ended, task_end) = std::sync::mpsc::channel::<()>();
        let (alive, task_gone) = std::sync::mpsc::channel::<()>();
        let check = move |wanted: &Wanted| {
            reached_tx.send(()).expect("the test waits at the check");
            let answer_true = go_rx.recv().expect("go");
            let still = wanted.still();
            saw_tx.send(still).expect("the test reads it");
            answer_true || still
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let root = runtime.block_on(async {
            let settings = SettingsDb::open(&file).await.expect("settings");
            let claim = hylla_settings::claim_living_agent_name(&settings, &sessions, name, name)
                .await
                .expect("the name's claim");
            let run = seeded(&temp, "agent-shut").await;
            let root = run.root().to_owned();
            let store = store_bind(settings, name.to_owned(), check);
            // The mint's task holds `alive` while it awaits the bind, so `task_gone` tells
            // when the shutdown has dropped that task.
            let bind = move |wanted: Wanted, guards: Guards<std::sync::mpsc::Sender<()>>| {
                let bound = store(wanted, guards);
                async move {
                    let _alive = alive;
                    bound.await
                }
            };
            // The caller: a task of this runtime, lost with it.
            let caller = tokio::spawn(mint_tail(claim, run, owning(name), bind, ended));
            drop(caller);
            tokio::task::spawn_blocking(move || reached.recv())
                .await
                .expect("the waiter")
                .expect("the check is reached");
            root
        });
        runtime.shutdown_background();
        assert!(
            matches!(
                task_gone.recv_timeout(std::time::Duration::from_secs(60)),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
            ),
            "the shutdown drops the mint's task"
        );
        assert!(
            held(&sessions, name),
            "with the runtime gone the name is still held"
        );
        assert!(
            root.exists(),
            "with the runtime gone the run folder is still there"
        );
        go.send(commit).expect("the check waits for go");
        assert!(
            !saw.recv().expect("the check ran"),
            "the check sees the caller gone"
        );
        assert!(
            matches!(
                task_end.recv_timeout(std::time::Duration::from_secs(60)),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
            ),
            "the closure has ended and dropped what it held"
        );
        assert!(!held(&sessions, name), "the name is let go");
        assert!(!root.exists(), "the run folder is removed");
        let identity = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a second runtime")
            .block_on(async {
                SettingsDb::open(&file)
                    .await
                    .expect("settings again")
                    .board_identity(name)
                    .await
                    .expect("identity")
            });
        assert_eq!(
            identity.is_some(),
            commit,
            "the identity is bound only on the commit side"
        );
    }

    mod real_wait {
        use super::*;

        /// A runtime shut down while the check runs, the check then answering true: the identity
        /// is committed, and the name and the folder go only after the commit. See
        /// [`shut_down_at_the_check`] for the control.
        #[test]
        fn a_runtime_shut_down_before_a_true_check_commits_then_lets_go() {
            shut_down_at_the_check(true);
        }

        /// A runtime shut down while the check runs, the check observing it: nothing is bound,
        /// and the name and the folder go only after the rollback. See [`shut_down_at_the_check`]
        /// for the control.
        #[test]
        fn a_runtime_shut_down_at_the_check_rolls_back_then_lets_go() {
            shut_down_at_the_check(false);
        }
    }

    /// The written entry holds the gate's command and arguments and the data root, and nothing
    /// else; the identity is bound and the run folder kept. Fails when an environment value
    /// other than the data root is copied into the file.
    #[tokio::test]
    async fn the_entry_holds_the_gate_and_the_data_root_only() {
        let temp = tempfile::tempdir().expect("tempdir");
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let (base, tools) = board_limit();
        let program = program();
        let run = seeded(&temp, "agent-shape").await;
        let connection = publish(
            &settings,
            run,
            &publishing("builder-shape", &base, &tools, &program),
        )
        .await
        .expect("a connection");
        let written: Value =
            serde_json::from_slice(&std::fs::read(&connection.config_path).expect("the entry"))
                .expect("JSON");
        let top: Vec<&String> = written.as_object().expect("an object").keys().collect();
        assert_eq!(top, ["mcpServers"]);
        let servers: Vec<&String> = written["mcpServers"]
            .as_object()
            .expect("servers")
            .keys()
            .collect();
        assert_eq!(servers, [SERVER]);
        let entry = &written["mcpServers"][SERVER];
        let mut keys: Vec<&str> = entry
            .as_object()
            .expect("an entry")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["args", "command", "env"]);
        let mut env = Map::new();
        env.insert(DATA_DIR_VAR.to_owned(), json!("/data/root"));
        assert_eq!(entry["env"], Value::Object(env), "the data root only");
        assert_eq!(entry["command"], "/fixture/hylla");
        let args: Vec<&str> = entry["args"]
            .as_array()
            .expect("args")
            .iter()
            .map(|a| a.as_str().expect("a string"))
            .collect();
        assert_eq!(args[..2], [GATE_SUBCOMMAND, GATE_ACTION]);
        assert_eq!(
            args[args.len() - 5..],
            [
                "--",
                "/fixture/hylla",
                "serve",
                "--board-channel",
                "builder-shape"
            ]
        );
        assert_eq!(connection.name, "builder-shape");
        assert!(connection.run.root().exists(), "the run folder is kept");
        assert!(
            settings
                .board_identity("builder-shape")
                .await
                .expect("identity")
                .is_some(),
            "the identity is bound"
        );
    }
}
