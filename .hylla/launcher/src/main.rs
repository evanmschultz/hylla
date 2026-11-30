//! `hylla-agent`: makes, starts and restarts contributor agents, each in its own home outside
//! every repo. The environment is read here, once, and handed to the library as values.

use std::io::{BufRead, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use camino::Utf8PathBuf;
use clap::{Parser, Subcommand};
use hylla_agent_launch::constitution::{self, has_role_part, role_skills};
use hylla_agent_launch::dispatch::{self, Action, Board, BoardSpec, RECIPIENT, home_of};
use hylla_agent_launch::home::read_mcp_config;
use hylla_agent_launch::session::{
    self, DEFAULT_SPAWN_WAIT_SECS, Terminal, check_not_live, record_pid,
};
use hylla_agent_launch::worktrunk::{self, DEFAULT_WT};
use hylla_agent_launch::{
    DEFAULT_BOARD_SERVER, DEFAULT_BOARD_TIMEOUT_SECS, DEFAULT_BUILD_CLAIM,
    DEFAULT_COMPACTION_ALARM, DEFAULT_COMPACTION_WARN, DEFAULT_PROGRAM, Environment, Launch, Level,
    Mode, NewAgent, Place, TARGET_DIR_VAR, claim_build_dir, compacted, defaults, new_agent,
    override_start, prepare, set_profile, show, start_worktrees, with_card, worktree_add,
    worktree_drop,
};

#[derive(Parser)]
#[command(
    name = "hylla-agent",
    about = "Run each contributor agent in its own home"
)]
struct Cli {
    /// Where agent homes live; must be outside every repo. Default: ~/.hylla/agents.
    #[arg(long, global = true)]
    root: Option<PathBuf>,
    /// The project the agents belong to.
    #[arg(long, global = true, default_value = "hylla")]
    project: String,
    #[command(subcommand)]
    command: Command,
}

/// Everything `new` may be told; only the name and the role are needed.
#[derive(clap::Args, Clone)]
struct NewOpts {
    /// The checkout holding .hylla/constitutions.json. Default: the repo this is run in.
    #[arg(long)]
    source: Option<PathBuf>,
    /// Copied once to the agent's records as declared-settings.json, which you edit from then
    /// on; must turn the sandbox on. Default: the role's file,
    /// `.hylla/launcher/roles/<role>.settings.json` in the source.
    #[arg(long)]
    settings: Option<PathBuf>,
    /// Claude Code's permission mode for the agent. Default: auto.
    #[arg(long)]
    permission_mode: Option<String>,
    /// Declares the board server alone; its env may name HYLLA_DATA_DIR. The agent's mcp.json is
    /// minted from it through the lagom gate on every start. Default: .hylla/launcher/mcp.json in
    /// the source.
    #[arg(long)]
    mcp_config: Option<PathBuf>,
    /// The hylla binary that mints and serves the gated board. Default: the stable CLI,
    /// ~/.cargo/bin/hylla.
    #[arg(long)]
    hylla: Option<PathBuf>,
    /// A skill from the document; repeat for more. Default, with no --skill or --skill-dir: the
    /// skills the document gives the role.
    #[arg(long = "skill")]
    skills: Vec<String>,
    /// A folder holding a SKILL.md, copied whole into the home; repeat for more.
    #[arg(long = "skill-dir")]
    skill_dirs: Vec<PathBuf>,
    /// A plugin folder, copied whole into the agent's own config folder and loaded on every
    /// start; repeat for more. Default: the folders .hylla/launcher/plugins.json lists.
    #[arg(long = "plugin")]
    plugins: Vec<PathBuf>,
    /// The Claude Code profile: `own` (default) is the agent's own config folder, holding only
    /// what the launcher copies in; any other name is one .hylla/launcher/profiles.json declares,
    /// whose skills, plugins and login the agent then sees.
    #[arg(long)]
    profile: Option<String>,
    #[arg(long)]
    model: Option<String>,
    /// An extra claude argument, passed as written; repeat for more.
    #[arg(long = "arg", allow_hyphen_values = true)]
    args: Vec<String>,
    /// The compaction count that says to plan a drain.
    #[arg(long, default_value_t = DEFAULT_COMPACTION_WARN)]
    compaction_warn: u32,
    /// The compaction count that says to drain now; above the warn count.
    #[arg(long, default_value_t = DEFAULT_COMPACTION_ALARM)]
    compaction_alarm: u32,
    #[arg(long)]
    restart_prompt: Option<String>,
    /// The server in the agent's mcp.json that the compaction hook posts to the board through.
    #[arg(long, default_value = DEFAULT_BOARD_SERVER)]
    board_server: String,
    /// How long one board post may take in all, in seconds.
    #[arg(long, default_value_t = DEFAULT_BOARD_TIMEOUT_SECS)]
    board_timeout_secs: u64,
}

/// What one start may change without touching the agent's record.
#[derive(clap::Args)]
struct StartOpts {
    #[arg(long, default_value = DEFAULT_PROGRAM)]
    claude: String,
    /// The worktrunk program that lists the worktrees an agent may start in.
    #[arg(long, default_value = DEFAULT_WT)]
    wt: String,
    /// The model for this start only.
    #[arg(long)]
    model: Option<String>,
    /// Switch the agent to this Claude Code profile (`own` or a name in
    /// .hylla/launcher/profiles.json), kept for later starts.
    #[arg(long)]
    profile: Option<String>,
    /// An extra claude argument for this start only; repeat for more.
    #[arg(long = "arg", allow_hyphen_values = true)]
    args: Vec<String>,
    #[command(flatten)]
    build: BuildDir,
}

/// Where a spawned session runs, and how long the spawn waits for it.
#[derive(clap::Args)]
struct SpawnOpts {
    /// A program run with the spawn script's path as its one argument, which must run it
    /// detached. Default: a new macOS Terminal window or tab, opened in the background
    /// (`open -g -a Terminal <script>`).
    #[arg(long)]
    terminal: Option<String>,
    /// How long to wait for the session to record its pid and become claude, in seconds.
    #[arg(long, default_value_t = DEFAULT_SPAWN_WAIT_SECS)]
    spawn_wait_secs: u64,
}

impl SpawnOpts {
    fn terminal(&self) -> Terminal {
        match &self.terminal {
            Some(program) => Terminal::Program(program.clone()),
            None => Terminal::MacTerminal,
        }
    }
}

/// How dispatch reaches the board.
#[derive(clap::Args)]
struct BoardOpts {
    /// The checkout holding .hylla/launcher/mcp.json. Default: the repo this is run in.
    #[arg(long)]
    source: Option<PathBuf>,
    /// Declares the board server and its data root. Default: .hylla/launcher/mcp.json in the
    /// source.
    #[arg(long)]
    mcp_config: Option<PathBuf>,
    /// The hylla binary that mints and serves the gated board. Default: ~/.cargo/bin/hylla.
    #[arg(long)]
    hylla: Option<PathBuf>,
    #[arg(long, default_value = DEFAULT_BOARD_SERVER)]
    board_server: String,
    /// How long each board call may take, in seconds.
    #[arg(long, default_value_t = DEFAULT_BOARD_TIMEOUT_SECS)]
    board_timeout_secs: u64,
}

// Parsed once per run, so the size of its largest variant costs nothing worth boxing for.
#[allow(clippy::large_enum_variant)]
#[derive(Subcommand)]
enum Command {
    /// Make a new agent home.
    New {
        name: String,
        #[arg(long)]
        role: String,
        #[command(flatten)]
        opts: NewOpts,
    },
    /// Start the agent in a worktree: a fresh session, or its last one with --resume.
    Start {
        name: String,
        /// A worktree `wt list` shows, added to the record before starting; repeat for more. An
        /// agent with none recorded must be given one.
        #[arg(long = "worktree")]
        worktrees: Vec<PathBuf>,
        #[arg(long)]
        resume: bool,
        /// Open the fresh session with `Work card <key>: call hylla_board_next`.
        #[arg(long, conflicts_with = "resume")]
        card: Option<String>,
        #[command(flatten)]
        start: StartOpts,
    },
    /// Start a fresh session as `start` would, but in a terminal of its own, and record its pid.
    /// Refused while the agent has a live session.
    Spawn {
        name: String,
        /// A worktree `wt list` shows, added to the record before starting; repeat for more.
        #[arg(long = "worktree")]
        worktrees: Vec<PathBuf>,
        /// Open the session with `Work card <key>: call hylla_board_next`.
        #[arg(long)]
        card: Option<String>,
        #[command(flatten)]
        start: StartOpts,
        #[command(flatten)]
        spawn: SpawnOpts,
    },
    /// Spawn each agent the board's queue waits on, on its card; comment to orch on each card
    /// whose agent cannot be started, naming what is missing.
    Dispatch {
        /// Print the plan, and spawn and write nothing.
        #[arg(long)]
        dry_run: bool,
        #[command(flatten)]
        board: BoardOpts,
        #[command(flatten)]
        start: StartOpts,
        #[command(flatten)]
        spawn: SpawnOpts,
    },
    /// Start a fresh session with the restart prompt, and reset the compaction count.
    Restart {
        name: String,
        #[command(flatten)]
        start: StartOpts,
    },
    /// Pick an agent (or make one) and a worktree from a menu, change this start, and start it.
    Pick {
        #[command(flatten)]
        start: StartOpts,
    },
    /// Add or drop a recorded worktree.
    Worktree {
        #[command(subcommand)]
        action: WorktreeAction,
    },
    /// The PostCompact hook: count one compaction.
    Compacted { name: String },
    /// Print the record and the argv start would run, without running it.
    Show {
        name: String,
        #[arg(long, conflicts_with = "restart")]
        resume: bool,
        #[arg(long)]
        restart: bool,
        /// Show the fresh argv that `start --card` would run.
        #[arg(long, conflicts_with_all = ["resume", "restart"])]
        card: Option<String>,
        #[arg(long, default_value = DEFAULT_PROGRAM)]
        claude: String,
    },
}

/// The first worktree's own scratch build folder, from `hylla-build claim`.
#[derive(clap::Args)]
struct BuildDir {
    /// The program that claims the build folder.
    #[arg(long, default_value = DEFAULT_BUILD_CLAIM)]
    build_claim: String,
    /// Start with no build folder of its own (cargo then uses whatever the environment says).
    #[arg(long)]
    no_build_dir: bool,
}

impl BuildDir {
    fn apply(&self, launch: &mut hylla_agent_launch::Launch) -> Result<()> {
        if self.no_build_dir {
            return Ok(());
        }
        let rest = claim_build_dir(launch, &self.build_claim)?;
        for wt in rest {
            eprintln!(
                "hylla-agent: {wt} has no build folder of its own; {TARGET_DIR_VAR} names the \
                 first worktree's"
            );
        }
        Ok(())
    }
}

#[derive(Subcommand)]
enum WorktreeAction {
    Add { name: String, path: PathBuf },
    Drop { name: String, path: PathBuf },
}

/// Makes an agent from `opts`, filling every default from the source repo, and says loudly what
/// the document does not give the role.
fn make(
    place: &Place,
    env: &Environment,
    name: String,
    role: String,
    opts: NewOpts,
    exe: &Path,
) -> Result<Utf8PathBuf> {
    let source = match opts.source {
        Some(source) => source,
        None => defaults::find_source(&std::env::current_dir().context("reading this folder")?)?,
    };
    let doc = constitution::load_valid(&source)?;
    if !has_role_part(&doc, &role) {
        eprintln!(
            "hylla-agent: WARNING: {} has no constitution for the role {role}; {name}'s AGENTS.md \
             holds the shared constitution only",
            constitution::DOCUMENT
        );
    }
    let skills = if opts.skills.is_empty() && opts.skill_dirs.is_empty() {
        let mine = role_skills(&doc, &role);
        if mine.is_empty() {
            eprintln!(
                "hylla-agent: WARNING: no skill in {} names the role {role}; {name} gets no \
                 skill",
                constitution::DOCUMENT
            );
        }
        mine
    } else {
        opts.skills
    };
    let settings = match opts.settings {
        Some(path) => path,
        None => defaults::role_settings(&source, &role)?,
    };
    let mcp_config = opts
        .mcp_config
        .unwrap_or_else(|| defaults::mcp_config(&source));
    let plugin_dirs = if opts.plugins.is_empty() {
        defaults::plugins(&source, dirs::home_dir().as_deref())?
    } else {
        opts.plugins
    };
    let hylla_program = match opts.hylla {
        Some(path) => path,
        None => dirs::home_dir()
            .context("no home folder is known; pass --hylla")?
            .join(".cargo")
            .join("bin")
            .join("hylla"),
    };
    let spec = NewAgent {
        hylla_program,
        board_server: opts.board_server,
        board_timeout_secs: opts.board_timeout_secs,
        name,
        role,
        source,
        settings,
        permission_mode: opts.permission_mode,
        mcp_config,
        skills,
        skill_dirs: opts.skill_dirs,
        plugin_dirs,
        profile: opts.profile,
        model: opts.model,
        args: opts.args,
        compaction_warn: opts.compaction_warn,
        compaction_alarm: opts.compaction_alarm,
        restart_prompt: opts.restart_prompt,
    };
    Ok(new_agent(place, env, spec, exe)?)
}

/// Starts `name` in its worktrees, `add` among them; refuses unless every one is a worktree
/// `wt list` shows. Returns only when the start failed.
#[allow(clippy::too_many_arguments)]
fn start(
    place: &Place,
    env: &Environment,
    name: &str,
    mode: Mode,
    add: &[PathBuf],
    card: Option<&str>,
    opts: &StartOpts,
    exe: &Path,
) -> Result<()> {
    let launch = launch(place, env, name, mode, add, card, opts, exe)?;
    // The exec keeps this process's id, so it is the session's.
    record_pid(place, name, std::process::id())?;
    Err(hylla_agent_launch::launch::exec(&launch).into())
}

/// Everything a start runs before the hand-over: refuses an agent with a live session, checks
/// the worktrees, then prepares the argv with this start's changes and the card's prompt.
#[allow(clippy::too_many_arguments)]
fn launch(
    place: &Place,
    env: &Environment,
    name: &str,
    mode: Mode,
    add: &[PathBuf],
    card: Option<&str>,
    opts: &StartOpts,
    exe: &Path,
) -> Result<Launch> {
    check_not_live(place, name)?;
    start_worktrees(place, name, add, &opts.wt)?;
    if let Some(profile) = &opts.profile {
        set_profile(place, env, name, Some(profile))?;
    }
    if let Some(key) = card {
        // Refused before the mint, so a bad key leaves nothing behind.
        with_card(&mut Vec::new(), key)?;
    }
    let mut launch = prepare(place, env, name, mode, add, &opts.claude, exe)?;
    override_start(&mut launch, opts.model.as_deref(), &opts.args)?;
    if let Some(key) = card {
        with_card(&mut launch.argv, key)?;
    }
    opts.build.apply(&mut launch)?;
    Ok(launch)
}

/// Starts a fresh session of `name` in its own terminal and returns the pid it recorded.
#[allow(clippy::too_many_arguments)]
fn spawn(
    place: &Place,
    env: &Environment,
    name: &str,
    add: &[PathBuf],
    card: Option<&str>,
    opts: &StartOpts,
    spawn: &SpawnOpts,
    exe: &Path,
) -> Result<u32> {
    let launch = launch(place, env, name, Mode::Start, add, card, opts, exe)?;
    Ok(session::spawn(
        place,
        name,
        &launch,
        &spawn.terminal(),
        Duration::from_secs(spawn.spawn_wait_secs),
    )?)
}

/// The hylla program `--hylla` names, else the stable CLI.
fn hylla_program(given: Option<&PathBuf>) -> Result<PathBuf> {
    match given {
        Some(path) => Ok(path.clone()),
        None => Ok(dirs::home_dir()
            .context("no home folder is known; pass --hylla")?
            .join(".cargo")
            .join("bin")
            .join("hylla")),
    }
}

/// Reads the board's queue once and acts on every duty it owes a session: a spawn, a skip with
/// its reason, or a comment to orch naming what is missing. Fails at the end when any spawn or
/// comment failed.
fn dispatch(
    place: &Place,
    env: &Environment,
    dry_run: bool,
    board: &BoardOpts,
    start: &StartOpts,
    spawn_opts: &SpawnOpts,
    exe: &Path,
) -> Result<()> {
    let mcp_config = match &board.mcp_config {
        Some(path) => path.clone(),
        None => {
            let source = match &board.source {
                Some(source) => source.clone(),
                None => {
                    defaults::find_source(&std::env::current_dir().context("reading this folder")?)?
                }
            };
            defaults::mcp_config(&source)
        }
    };
    let data_dir = read_mcp_config(&mcp_config, &board.board_server)?;
    let hylla = Utf8PathBuf::from_path_buf(hylla_program(board.hylla.as_ref())?)
        .map_err(|p| anyhow::anyhow!("{} is not UTF-8", p.display()))?;
    let root = place.project_dir()?;
    std::fs::create_dir_all(&root).with_context(|| format!("making {root}"))?;
    let mut session = Board::open(&BoardSpec {
        hylla: &hylla,
        data_dir: data_dir.as_deref(),
        server_name: &board.board_server,
        cwd: root.as_std_path(),
        timeout_secs: board.board_timeout_secs,
    })?;
    let (holes, queue) = session.read()?;
    let owed = dispatch::owed(&holes, &queue)?;
    let steps = dispatch::plan(&owed, root.as_std_path(), |who| home_of(place, who));
    if steps.is_empty() {
        println!("nothing owed: no duty reads gone or not_started");
    }
    // Each returns how many of its writes failed.
    let post = |session: &mut Board, card: &str, body: &str| -> usize {
        if dry_run {
            println!("would comment on {card} to {RECIPIENT}: {body}");
            return 0;
        }
        match session.comment(card, body) {
            Ok(()) => {
                println!("commented on {card} to {RECIPIENT}: {body}");
                0
            }
            Err(e) => {
                eprintln!("hylla-agent: the comment on {card} FAILED: {e}; it said: {body}");
                1
            }
        }
    };
    let mut failed = 0usize;
    for step in &steps {
        let card = step.owed.card.as_str();
        let who = step.owed.assignee.as_deref().unwrap_or("no assignee");
        match &step.action {
            Action::Skip { why } => println!("skip {card} ({who}): {why}"),
            Action::Comment { body } => failed += post(&mut session, card, body),
            Action::Spawn { agent } if dry_run => println!("would spawn {agent} on {card}"),
            Action::Spawn { agent } => {
                match spawn(place, env, agent, &[], Some(card), start, spawn_opts, exe) {
                    Ok(pid) => println!("spawned {agent} on {card} (pid {pid})"),
                    Err(e) => {
                        eprintln!("hylla-agent: spawning {agent} on {card} FAILED: {e:#}");
                        failed += 1 + post(
                            &mut session,
                            card,
                            &format!(
                                "hylla-agent dispatch tried to start {agent} on this card and \
                                 failed: {e:#}. Nothing was retried."
                            ),
                        );
                    }
                }
            }
        }
    }
    session.close()?;
    if failed > 0 {
        bail!("{failed} dispatch step(s) failed; each is named above");
    }
    Ok(())
}

/// One line typed in answer to `prompt`, trimmed. The end of input refuses: a menu with nobody
/// answering must not start anything.
fn ask(prompt: &str) -> Result<String> {
    print!("{prompt}");
    std::io::stdout().flush().context("writing the menu")?;
    let mut line = String::new();
    if std::io::stdin()
        .lock()
        .read_line(&mut line)
        .context("reading your answer")?
        == 0
    {
        bail!("no answer was typed; nothing was started");
    }
    Ok(line.trim().to_owned())
}

/// A number from 1 to `count` typed in answer to `prompt`, as an index, or `other` when that word
/// is typed instead.
fn choose(prompt: &str, count: usize, other: Option<&str>) -> Result<Option<usize>> {
    loop {
        let answer = ask(prompt)?;
        if other.is_some_and(|o| o == answer) {
            return Ok(None);
        }
        match answer.parse::<usize>() {
            Ok(n) if (1..=count).contains(&n) => return Ok(Some(n - 1)),
            _ => println!("Type a number from 1 to {count}."),
        }
    }
}

/// The agents a project has: every folder under it but the records.
fn agents(place: &Place) -> Result<Vec<String>> {
    let dir = place.root.join(&place.project);
    let mut names = Vec::new();
    match std::fs::read_dir(&dir) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.with_context(|| format!("reading {}", dir.display()))?;
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.starts_with('.') && entry.file_type()?.is_dir() {
                    names.push(name);
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("reading {}", dir.display())),
    }
    names.sort();
    Ok(names)
}

/// The menu: an agent (or a new one), one of the worktrees `wt list` shows, this start's
/// changes, then the start.
fn pick(place: &Place, env: &Environment, opts: &StartOpts, exe: &Path) -> Result<()> {
    let names = agents(place)?;
    println!("Agents in {}:", place.root.join(&place.project).display());
    for (i, name) in names.iter().enumerate() {
        let role = show(place, name, Mode::Start, &opts.claude)
            .map(|(r, _)| r.role)
            .unwrap_or_else(|e| format!("unreadable: {e}"));
        println!("  {}) {name} ({role})", i + 1);
    }
    println!("  n) a new agent");
    let name = match choose("Agent: ", names.len(), Some("n"))? {
        Some(i) => names[i].clone(),
        None => {
            let source =
                defaults::find_source(&std::env::current_dir().context("reading this folder")?)?;
            let doc = constitution::load_valid(&source)?;
            println!("Roles: {}", doc.roles.join(", "));
            let role = ask("Role: ")?;
            let name = ask("Name (lowercase letters, digits and -): ")?;
            let opts = NewOpts {
                source: Some(source),
                settings: None,
                permission_mode: None,
                mcp_config: None,
                hylla: None,
                skills: Vec::new(),
                skill_dirs: Vec::new(),
                plugins: Vec::new(),
                profile: None,
                model: None,
                args: Vec::new(),
                compaction_warn: DEFAULT_COMPACTION_WARN,
                compaction_alarm: DEFAULT_COMPACTION_ALARM,
                restart_prompt: None,
                board_server: DEFAULT_BOARD_SERVER.to_owned(),
                board_timeout_secs: DEFAULT_BOARD_TIMEOUT_SECS,
            };
            let home = make(place, env, name.clone(), role, opts, exe)?;
            println!("Made {home}");
            name
        }
    };
    let (record, _) = show(place, &name, Mode::Start, &opts.claude)?;
    let listed = worktrunk::list(&opts.wt, record.source.as_std_path())?;
    if listed.is_empty() {
        bail!(
            "`{} list` shows no worktree for {}; make one with wt first",
            opts.wt,
            record.source
        );
    }
    println!("Worktrees (`{} list`):", opts.wt);
    for (i, wt) in listed.iter().enumerate() {
        let mark = if record.worktrees.contains(&wt.path) {
            ", recorded"
        } else {
            ""
        };
        let branch = wt.branch.as_deref().unwrap_or("no branch");
        println!("  {}) {} ({branch}{mark})", i + 1, wt.path);
    }
    let worktree = listed[choose("Worktree: ", listed.len(), None)?.expect("no other word")]
        .path
        .clone();
    let profiles = defaults::profiles(record.source.as_std_path(), env.user_home.as_deref())?;
    let current = record.profile.as_deref().unwrap_or(defaults::OWN_PROFILE);
    println!("Profiles (Claude Code config folders):");
    println!(
        "  1) {} (its own folder: only its skills and the plugins the launcher copies in; \
         needs its own login){}",
        defaults::OWN_PROFILE,
        if current == defaults::OWN_PROFILE {
            ", current"
        } else {
            ""
        }
    );
    let names: Vec<&String> = profiles.keys().collect();
    for (i, (profile, path)) in profiles.iter().enumerate() {
        println!(
            "  {}) {profile} ({}: the agent sees this profile's skills, plugins and login){}",
            i + 2,
            path.display(),
            if current == profile { ", current" } else { "" }
        );
    }
    let picked = loop {
        let answer = ask(&format!("Profile [{current}]: "))?;
        if answer.is_empty() {
            break current.to_owned();
        }
        match answer.parse::<usize>() {
            Ok(1) => break defaults::OWN_PROFILE.to_owned(),
            Ok(n) if (2..names.len() + 2).contains(&n) => break names[n - 2].clone(),
            _ => println!(
                "Type a number from 1 to {}, or nothing to keep it.",
                names.len() + 1
            ),
        }
    };
    let shown_model = record.model.as_deref().unwrap_or("Claude Code's default");
    let model = ask(&format!("Model for this start [{shown_model}]: "))?;
    let extra = ask("Extra claude arguments for this start (blank for none): ")?;
    let resume = ask("Resume its last session? [y/N]: ")?;
    let mode = if resume.eq_ignore_ascii_case("y") {
        Mode::Resume
    } else {
        Mode::Start
    };
    let this = StartOpts {
        claude: opts.claude.clone(),
        wt: opts.wt.clone(),
        model: (!model.is_empty()).then_some(model).or(opts.model.clone()),
        profile: Some(picked.clone()),
        args: opts
            .args
            .iter()
            .cloned()
            .chain(extra.split_whitespace().map(str::to_owned))
            .collect(),
        build: BuildDir {
            build_claim: opts.build.build_claim.clone(),
            no_build_dir: opts.build.no_build_dir,
        },
    };
    println!(
        "Starting {name} ({}, profile {picked}) in {worktree}{}{}",
        record.role,
        this.model
            .as_deref()
            .map(|m| format!(", model {m}"))
            .unwrap_or_default(),
        if this.args.is_empty() {
            String::new()
        } else {
            format!(", with {}", this.args.join(" "))
        }
    );
    let go = ask("Start? [Y/n]: ")?;
    if go.eq_ignore_ascii_case("n") {
        println!("Nothing was started.");
        return Ok(());
    }
    start(
        place,
        env,
        &name,
        mode,
        &[worktree.into_std_path_buf()],
        None,
        &this,
        exe,
    )
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let root = match cli.root {
        Some(root) => root,
        None => dirs::home_dir()
            .context("no home folder is known; pass --root")?
            .join(".hylla")
            .join("agents"),
    };
    let place = Place {
        root,
        project: cli.project,
    };
    // Any value counts as set, empty included: which values Claude Code reads as "on" is its own
    // rule, and a refusal must not guess it. This is a project tool, not Hylla, so it reads its
    // environment here rather than through hylla-config.
    let env = || Environment {
        user_home: dirs::home_dir(),
        added_dir_instructions: std::env::var_os(
            hylla_agent_launch::isolation::ADDED_DIR_INSTRUCTIONS_VAR,
        )
        .is_some(),
        claude_tmp_root: std::env::var_os("CLAUDE_CODE_TMPDIR").map(PathBuf::from),
        claude_config_dir: std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from),
    };
    let exe = || std::env::current_exe().context("finding this binary for the compaction hook");
    match cli.command {
        Command::New { name, role, opts } => {
            let home = make(&place, &env(), name, role, opts, &exe()?)?;
            println!("hylla-agent: made {home}");
        }
        Command::Start {
            name,
            worktrees,
            resume,
            card,
            start: opts,
        } => {
            let mode = if resume { Mode::Resume } else { Mode::Start };
            return start(
                &place,
                &env(),
                &name,
                mode,
                &worktrees,
                card.as_deref(),
                &opts,
                &exe()?,
            );
        }
        Command::Spawn {
            name,
            worktrees,
            card,
            start: opts,
            spawn: spawn_opts,
        } => {
            let pid = spawn(
                &place,
                &env(),
                &name,
                &worktrees,
                card.as_deref(),
                &opts,
                &spawn_opts,
                &exe()?,
            )?;
            println!("hylla-agent: spawned {name} (pid {pid})");
        }
        Command::Dispatch {
            dry_run,
            board,
            start: opts,
            spawn: spawn_opts,
        } => {
            return dispatch(&place, &env(), dry_run, &board, &opts, &spawn_opts, &exe()?);
        }
        Command::Restart { name, start: opts } => {
            return start(
                &place,
                &env(),
                &name,
                Mode::Restart,
                &[],
                None,
                &opts,
                &exe()?,
            );
        }
        Command::Pick { start: opts } => return pick(&place, &env(), &opts, &exe()?),
        Command::Worktree { action } => match action {
            WorktreeAction::Add { name, path } => worktree_add(&place, &name, &path)?,
            WorktreeAction::Drop { name, path } => worktree_drop(&place, &name, &path)?,
        },
        Command::Compacted { name } => {
            let done = compacted(&place, &name, std::io::stdin().lock())?;
            match done.level {
                Level::None => {}
                Level::Warn => eprintln!(
                    "hylla-agent: {name} has compacted {} times (warn at {}); plan a drain",
                    done.compactions, done.warn
                ),
                Level::Alarm => eprintln!(
                    "hylla-agent: {name} has compacted {} times (alarm at {}); drain it now, \
                     then hylla-agent restart {name}",
                    done.compactions, done.alarm
                ),
            }
            // A failed post never fails the hook: the agent must not stop over the board.
            match &done.post {
                None => {}
                Some(post) if post.posted => eprintln!(
                    "hylla-agent: {name}: posted to the board ({}) for the developer",
                    post.tool
                ),
                Some(post) => eprintln!(
                    "hylla-agent: {name}: board post failed ({}): {}; the developer was NOT \
                     told, the notice is only in its records' notice.json",
                    post.tool,
                    post.error.as_deref().unwrap_or("no reason given")
                ),
            }
            if let Some(why) = done.post.as_ref().and_then(|p| p.cleanup_error.as_deref()) {
                eprintln!("hylla-agent: {name}: the post's run dir was not removed: {why}");
            }
        }
        Command::Show {
            name,
            resume,
            restart,
            card,
            claude,
        } => {
            let mode = match (resume, restart) {
                (true, _) => Mode::Resume,
                (_, true) => Mode::Restart,
                _ => Mode::Start,
            };
            let (record, mut argv) = show(&place, &name, mode, &claude)?;
            if let Some(key) = &card {
                with_card(&mut argv, key)?;
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({"record": record, "argv": argv}))?
            );
        }
    }
    Ok(())
}
