//! A submit request and the one pure check that admits or denies it.
//!
//! [`check`] reads no file and runs nothing: the caller gathers [`Facts`] (the worktree list,
//! the gate mark, the build folder) and this decides from them and the config alone. Every
//! denial carries a plain reason; nothing denied is queued.
//!
//! [`check`] refuses the argv flags and env keys that move the build folder or lift the caps, and
//! checks that the build folder the caller read for the checkout is that worktree's own and
//! exists. It derives the run's effective jobs cap, the number cargo will compile with: the cap the
//! caller proved from the checkout's cargo config chain ([`Facts::config_jobs`]), from 1 to
//! [`JOBS_MAX`], with no override anywhere cargo would take one. Cargo ranks `-j`/`--jobs` over
//! `--config build.jobs`, that over `CARGO_BUILD_JOBS`, and that over its config files; every such
//! override is refused, whatever its value, so no two sources ever need ranking. A boolean or the
//! mere presence of `jobs` proves nothing: only the number counts. The cap is proven for a cargo
//! run in the checkout, and for `playwright test`: it runs in `app` as the checkout's own
//! [`PLAYWRIGHT_BIN`], which the reader resolved to a regular file inside the checkout
//! ([`Facts::playwright`]), never a program the request or the config names. The app's Playwright
//! config starts its cargo builds in the checkout itself, under the chain the reader proved from
//! `app` up, with the run's environment, so the checkout's cap holds for them; the service sets
//! [`PLAYWRIGHT_WORKERS_ENV`] to [`PLAYWRIGHT_WORKERS`] itself, and its other child programs (node,
//! vite, the browsers) run under their own configs, like a ci-job's. A bare `knip` runs in `app`
//! the same way, as the checkout's own [`KNIP_BIN`]: it takes no argument, so a request cannot
//! name a config, a workspace or `--fix`, and it compiles nothing, so the checkout's cap weighs
//! its slot. `vitest <folder> run` runs in `app` or `mobile`, as that folder's own
//! `node_modules/.bin/vitest` ([`VITEST_BINS`]), with test paths, `--project` and `--shard`
//! only, so a request cannot name a config, a pool or a worker count, or start watch mode. The
//! service appends [`VITEST_NO_ONLY`] and sets [`VITEST_WORKERS_ENV`] to [`VITEST_WORKERS`]
//! itself; vitest compiles nothing either. A listed `cargo xtask ci-job
//! <name>` runs under `run_env = "operator"` only, and as the service's own locked
//! `cargo run --package xtask` argv, never through the tracked alias ([`check_ci_job`]); the
//! job's own child programs (vitest, vite, tsc, biome) run too, under their own configs, and the
//! jobs cap is not proven for them. The service runs the check at submit and again at dispatch.
//! It does not contain the code a run executes: whoever can write in the bound worktree chooses
//! that, and can change the chain between the dispatch check and the spawn.
//!
//! The reader names one working directory and one environment ([`JobEnv`]) for the run and checks
//! cargo's config against exactly those. The check admits only that working directory and that
//! environment, and [`Admitted::command`] starts the run with them and nothing else, so what was
//! checked and what runs cannot differ. The config's `run_env` decides what that environment is.
//! Every admitted run gets [`SCRATCH_ROOT_ENV`], set to the build volume its lane's own build
//! folder lies on, so its test apps land on that volume and never in the boot disk's temporary
//! folder. One more key is added for a listed ci-job and for a cargo run on a Tauri crate:
//! [`TARGET_DIR_ENV`].
//! A ci-job gets the lane's own build folder, the folder the build folder check has already proven.
//! A Tauri crate's run (`--manifest-path` naming one of [`TAURI_MANIFESTS`], exactly as tracked)
//! gets that crate's folder beside it, the one a ci-job's Tauri steps use, once the reader found
//! the crate real and that folder a real folder or absent, and no worktree owns it. Neither names
//! a folder the checks did not.
//!
//! Sealed, the default: a run never sees the operator's Cargo home, home or temporary folder. It
//! gets an owned, empty `HOME`, an owned `CARGO_HOME` and an owned `TMPDIR` under the service's
//! `state_dir` ([`RunHome`]) and `CARGO_NET_OFFLINE=true`. A job whose dependencies are not
//! verified offline inputs is never qualified ([`Facts::dependency_inputs`]); no repository job has
//! such inputs yet, so the production reader marks every one unqualified.
//!
//! Operator: a run gets the service's own `HOME`, and when the service has them its `CARGO_HOME`,
//! `RUSTUP_HOME` and `TMPDIR` ([`OPERATOR_ENV`]), and the network, as a cargo the operator
//! starts in a shell has. Nothing is sealed: the run reads and writes the operator's Cargo home
//! and may fetch dependencies. The owned folders are still named and made, but the environment does not
//! point at them. The reader proves the jobs cap against the Cargo home the run really uses
//! ([`JobEnv::cargo_home`]). This keeps honest agents in order; it does not defend against a
//! hostile process of the service's user, which can change the operator's Cargo home or the
//! checkout between the check and the start.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use super::config::{Config, EXCLUDED_CI_JOBS, RunEnv};
use crate::tauri_crates::{TAURI_MANIFESTS, sibling_target_dir};

/// The environment keys the child takes from the service's own environment in every mode. `HOME`
/// and `TMPDIR` are never among them: a sealed run gets an owned, empty home, so no cargo it starts
/// can find the operator's Cargo home, and an owned temporary folder, so it shares no writable
/// folder with the operator or another run.
pub const BASE_ENV: [&str; 3] = ["USER", "LOGNAME", "LANG"];

/// The keys a run under `run_env = "operator"` takes from the service's own environment besides
/// [`BASE_ENV`], each only when the service has it. `RUSTUP_TOOLCHAIN` is never among them: the
/// checkout's toolchain files and the argv rules pick the toolchain.
pub const OPERATOR_ENV: [&str; 4] = ["HOME", "CARGO_HOME", "RUSTUP_HOME", "TMPDIR"];

/// The folder under the config's `state_dir` that holds every run's owned folders.
pub const RUN_HOMES_DIR: &str = "homes";

/// Why a repository job is not qualified: no separately provisioned, verified read-only
/// dependency inputs exist for it, and a job that would need the network never runs.
pub const NO_OFFLINE_INPUTS: &str = "no verified offline dependency inputs";

/// The only keys a request may add to the child's environment.
pub const EXTRA_ENV: [&str; 4] = ["RUST_BACKTRACE", "RUST_LOG", "CARGO_TERM_COLOR", "NO_COLOR"];

/// The environment key the service sets for an admitted ci-job, to the lane's own build folder
/// ([`own_build_folder`]), so the job puts each Tauri crate's build folder beside it; and for a
/// cargo run on a Tauri crate, to that crate's folder beside it ([`sibling_target_dir`]). A
/// request never sets it.
pub const TARGET_DIR_ENV: &str = "CARGO_TARGET_DIR";

/// The environment key the service sets for every admitted run, to the build volume of
/// [`Config::build_volumes`] its lane's own build folder lies on ([`Admitted::build_volume`]):
/// the declared scratch root the test harnesses keep their shared test-app folder under. The
/// value comes from the service's config alone; a request never sets it, and the reader's
/// environment never holds it.
pub const SCRATCH_ROOT_ENV: &str = "CASCADE_SCRATCH_ROOT";

/// The folder of the checkout a `playwright` or `knip` run starts in, and one of the two a
/// `vitest` run may start in ([`run_cwd`]).
pub const APP_DIR: &str = "app";

/// The phone app's folder of the checkout, the other folder a `vitest` run may start in.
pub const MOBILE_DIR: &str = "mobile";

/// Each folder a `vitest` run may start in, named by the word after `vitest`, with the one
/// program it starts there: that folder's own file of the request's checkout, as the reader
/// resolved it inside the checkout ([`Facts::playwright`]).
pub const VITEST_BINS: [(&str, &str); 2] = [
    (APP_DIR, "app/node_modules/.bin/vitest"),
    (MOBILE_DIR, "mobile/node_modules/.bin/vitest"),
];

/// The environment key both vitest configs, `app/vite.config.ts` and `mobile/vitest.config.ts`,
/// read as their worker count. The service sets it for every `vitest` run; a request never sets
/// it, and `--maxWorkers` is refused.
pub const VITEST_WORKERS_ENV: &str = "XTASK_VITEST_WORKERS";

/// The workers a `vitest` run beside the gate uses.
pub const VITEST_WORKERS: u32 = 4;

/// The flag the service appends to every `vitest` run, so a `.only` left in a test fails the
/// run instead of silently skipping the rest.
pub const VITEST_NO_ONLY: &str = "--allowOnly=false";

/// The folder and program of a `vitest` run of `argv`: the [`VITEST_BINS`] entry its second
/// word names exactly; none for any other argv.
pub fn vitest_dir(argv: &[String]) -> Option<&'static (&'static str, &'static str)> {
    match argv {
        [word, folder, ..] if word == "vitest" => {
            VITEST_BINS.iter().find(|(dir, _)| *dir == folder.as_str())
        }
        _ => None,
    }
}

/// The one `playwright` program a run starts: this file of the request's own checkout, as the
/// reader resolved it inside the checkout ([`Facts::playwright`]).
pub const PLAYWRIGHT_BIN: &str = "app/node_modules/.bin/playwright";

/// The one `knip` program a run starts: this file of the request's own checkout, as the reader
/// resolved it inside the checkout ([`Facts::playwright`]).
pub const KNIP_BIN: &str = "app/node_modules/.bin/knip";

/// The checkout file a run of `argv` starts as its program: [`PLAYWRIGHT_BIN`] for
/// `playwright`, [`KNIP_BIN`] for `knip`, the named folder's [`VITEST_BINS`] file for
/// `vitest`, none for anything else. The reader looks up only this
/// file and the check admits only it, so both name it from this one place.
pub fn app_program_bin(argv: &[String]) -> Option<&'static str> {
    match argv.first().map(String::as_str) {
        Some("playwright") => Some(PLAYWRIGHT_BIN),
        Some("knip") => Some(KNIP_BIN),
        Some("vitest") => vitest_dir(argv).map(|(_, bin)| *bin),
        _ => None,
    }
}

/// A checkout's own program as the reader found it: which [`app_program_bin`] file it looked up,
/// and the canonical path of the regular file that name reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppProgram {
    /// The file of the checkout the reader looked up.
    pub bin: &'static str,
    /// The canonical path of what it reached.
    pub path: PathBuf,
}

/// The environment key the app's Playwright config reads as its worker count. The service sets
/// it for every `playwright` run; a request never sets it, and `--workers` is refused.
pub const PLAYWRIGHT_WORKERS_ENV: &str = "PLAYWRIGHT_WORKERS";

/// The workers a `playwright` run beside the gate uses.
pub const PLAYWRIGHT_WORKERS: u32 = 4;

/// The most jobs a run beside the gate may compile with, the cap every builder run keeps.
pub const JOBS_MAX: u32 = 6;

/// The environment key cargo reads as `build.jobs`.
pub const JOBS_ENV: &str = "CARGO_BUILD_JOBS";

const HOLDER_MAX: usize = 64;
/// The folder Cargo makes beside a build folder for the Tauri build.
const CARGO_SIBLING_TAURI: &str = "-tauri";
/// The folder Cargo makes beside a build folder for the mobile build.
const CARGO_SIBLING_MOBILE: &str = "-mobile";
const KEY_MAX: usize = 128;

/// One submit. The client names its checkout; the service sets `holder` to the lane that checkout
/// proves ([`lane_of`]), never to a name the client sends.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub holder: String,
    pub key: String,
    pub checkout: PathBuf,
    /// A program word (`cargo`, `playwright`, `knip`, `vitest`), then its arguments.
    pub argv: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

impl Request {
    /// The request a facts read for `checkout`'s identity alone is made with: it names the lane by
    /// the checkout's folder name and asks for no run, so only [`lane_of`] reads the facts.
    pub fn lane_probe(checkout: &Path) -> Self {
        Self {
            holder: checkout
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_string(),
            key: "lane".into(),
            checkout: checkout.to_path_buf(),
            argv: Vec::new(),
            env: BTreeMap::new(),
        }
    }
}

/// What the caller read for this request, so the check itself touches nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// The main checkout, canonical.
    pub main_checkout: PathBuf,
    /// The request's checkout, canonical; `None` when it names none of the operator's checkouts.
    pub checkout: Option<PathBuf>,
    /// The main checkout and every worktree its git metadata names, canonical, as read for this
    /// check.
    pub worktrees: Vec<PathBuf>,
    /// Whether the checkout holds `.hylla/gate-checkout`.
    pub gate_marked: bool,
    /// The `[build] target-dir` the checkout's proven cargo config chain names. When it names
    /// this worktree's own build folder ([`own_build_folder`]) and a link stands there, it is the
    /// path the link's own text names, never looked up; any other path stands as written and was
    /// never looked up.
    pub build_folder: Option<PathBuf>,
    /// Whether that build folder exists as a folder.
    pub build_folder_is_dir: bool,
    /// Each Tauri crate of [`TAURI_MANIFESTS`] as the reader found it: `Ok` when its manifest is a
    /// real file in real folders of the checkout, none of them a link, and the build folder beside
    /// this worktree's own ([`sibling_target_dir`]) is a real folder or absent; otherwise why not,
    /// in words that name no path outside the checkout. A crate missing here is denied.
    pub tauri_crates: Vec<(&'static str, Result<(), String>)>,
    /// The `[build] jobs` the checkout's cargo config chain sets, with the file it comes from, or
    /// why the reader proved none. [`check`] derives the run's effective cap from it.
    pub config_jobs: Result<JobsCap, String>,
    /// Each input outside the checkout the reader could not read or prove, with why: it names a
    /// path the requester never hears. Any entry denies the request first: doubt never admits a
    /// run.
    pub unreadable: Vec<String>,
    /// Whether an `unreadable` entry comes from a read that decides which lane the checkout is:
    /// the main checkout, git's worktree records, resolving, holding and re-proving the checkout,
    /// and its gate mark. A run input, such as a cargo config or a Cargo home, never sets it.
    pub identity_unreadable: bool,
    /// The service's own environment as the reader read it. A run takes only the [`BASE_ENV`] keys
    /// from it, and under `run_env = "operator"` the [`OPERATOR_ENV`] keys too.
    pub service_env: Vec<(String, String)>,
    /// The run's controlled working directory and environment, as the reader computed them and
    /// checked cargo's config against, or why it could not.
    pub job: Result<JobEnv, String>,
    /// For a `playwright`, `knip` or `vitest` request, the checkout's own program
    /// ([`app_program_bin`]) as the reader found it: a regular file with one name, inside the
    /// checkout, reached through real folders or links that stay inside it, with the folder it
    /// lies in (`app` or `mobile`) a real folder; otherwise why not, in
    /// words that name no path outside the checkout. Any other request reads nothing here.
    pub playwright: Result<AppProgram, String>,
    /// The request's checkout, canonical, when an admin folder of the repository names it, its
    /// folder name is no other registered worktree's, and its path resolves to itself; otherwise
    /// why not, for the operator alone. A path that resolves elsewhere binds nothing: a link there
    /// must never lend the request another lane, so the check refuses it as unbound.
    pub bound: Result<PathBuf, String>,
    /// The operator's diagnostic when the request's own checkout is not registered
    /// because its `.git` is there but its read was refused (a read budget or another refusal of
    /// that one file), so the registration is not proven; `None` otherwise, a missing `.git`
    /// among them. It concerns this holder alone: nothing about another holder's `.git` is kept
    /// here. The requester hears the one reason a missing registration gets, and this goes only
    /// to the denial's [`Denied::detail`].
    pub holder_unproven: Option<String>,
    /// Whether the job may run with the dependencies it will use, or why not. Sealed, a job's
    /// dependencies must come from verified offline inputs, and a reader that qualifies a
    /// repository job must also prove every cargo config above the run's working directory, which
    /// the production reader never reads, since a folder there may be the operator's home. Under
    /// `run_env = "operator"` a run uses the operator's own Cargo home and network, so the
    /// production reader qualifies a repository job.
    pub dependency_inputs: Result<(), String>,
}

/// The folders the service owns for one run: its `CARGO_HOME`, its `HOME` and its `TMPDIR`, under
/// `<state_dir>/homes/<holder>/key-<key>`. A key names one run of its holder, so the path is
/// known before the run has a number, and the submit check, the dispatch recheck and the start
/// all name the same folders. The `key-` prefix keeps a key of `.` or `..` a plain name. Under
/// `run_env = "operator"` the service still makes and removes them, but the run's environment does
/// not name them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunHome {
    pub root: PathBuf,
}

impl RunHome {
    pub fn of(state_dir: &Path, holder: &str, key: &str) -> Self {
        Self {
            root: state_dir
                .join(RUN_HOMES_DIR)
                .join(holder)
                .join(format!("key-{key}")),
        }
    }

    /// The run's `CARGO_HOME`, made empty and private, so cargo reads no config and no cache of
    /// the operator's.
    pub fn cargo_home(&self) -> PathBuf {
        self.root.join("cargo-home")
    }

    /// The run's `HOME`, made empty and read-only.
    pub fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    /// The run's `TMPDIR`, made empty and private.
    pub fn tmp(&self) -> PathBuf {
        self.root.join("tmp")
    }
}

/// The one working directory and the one environment a run is checked with and started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobEnv {
    /// Where the run starts. Cargo reads the config of this folder and of every folder above it.
    pub cwd: PathBuf,
    /// The run's environment before the request's extras: the [`BASE_ENV`] keys the service has
    /// and `PATH` from config. Sealed, also the owned `CARGO_HOME`, `HOME` and `TMPDIR`, and
    /// `CARGO_NET_OFFLINE=true`; under `run_env = "operator"`, the [`OPERATOR_ENV`] keys the
    /// service has instead.
    pub env: BTreeMap<String, String>,
    pub home: RunHome,
}

impl JobEnv {
    /// The run of `request` started in `cwd` by a service whose own environment is
    /// `service_env`. Only the [`BASE_ENV`] keys are taken from it, and under
    /// `run_env = "operator"` the [`OPERATOR_ENV`] keys too; no other value is looked at.
    pub fn new(
        config: &Config,
        request: &Request,
        cwd: PathBuf,
        service_env: &[(String, String)],
    ) -> Self {
        let home = RunHome::of(&config.state_dir, &request.holder, &request.key);
        let taken: &[&str] = match config.run_env {
            RunEnv::Sealed => &[],
            RunEnv::Operator => {
                // MARK(run-service-runs-are-not-sealed-under-run-env-operator-2026-11-21): the operator's own home, Cargo home and network; nothing is sealed.
                &OPERATOR_ENV
            }
        };
        let mut env: BTreeMap<String, String> = service_env
            .iter()
            .filter(|(k, _)| BASE_ENV.contains(&k.as_str()) || taken.contains(&k.as_str()))
            .cloned()
            .collect();
        env.insert("PATH".into(), config.path.clone());
        if config.run_env == RunEnv::Sealed {
            env.insert("CARGO_HOME".into(), home.cargo_home().display().to_string());
            env.insert("HOME".into(), home.home().display().to_string());
            env.insert("TMPDIR".into(), home.tmp().display().to_string());
            env.insert("CARGO_NET_OFFLINE".into(), "true".into());
        }
        Self { cwd, env, home }
    }

    /// The Cargo home cargo uses for this run: `CARGO_HOME` when the environment sets it, else
    /// `.cargo` in `HOME`. Either must be absolute. Cargo would resolve a relative `CARGO_HOME`
    /// from the run's folder, and with neither key set it asks the system for the user's home,
    /// which this does not follow, so both cases are refused.
    pub fn cargo_home(&self) -> Result<PathBuf, String> {
        // MARK(run-service-runs-are-not-sealed-under-run-env-operator-2026-11-21): the operator's own home, Cargo home and network; nothing is sealed.
        if let Some(cargo) = self.env.get("CARGO_HOME") {
            let cargo = PathBuf::from(cargo);
            if !cargo.is_absolute() {
                return Err("the run's CARGO_HOME is not an absolute path".into());
            }
            return Ok(cargo);
        }
        match self.env.get("HOME").map(Path::new) {
            Some(home) if home.is_absolute() => Ok(home.join(".cargo")),
            Some(_) => Err("the run's HOME is not an absolute path".into()),
            None => Err(
                "the run has neither CARGO_HOME nor HOME, so its Cargo home is not known".into(),
            ),
        }
    }
}

/// A jobs cap and the file cargo reads it from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobsCap {
    pub jobs: u32,
    /// Relative to the checkout, so a reason that names it names no folder outside the file.
    pub from: PathBuf,
}

/// Why a jobs cap outside 1 to [`JOBS_MAX`] is refused: the file it comes from, never the value
/// the checkout's config sets there.
fn cap_not_allowed(cap: &JobsCap) -> String {
    format!(
        "the jobs value in {} is not allowed; only a whole number from 1 to {JOBS_MAX} is a cap",
        cap.from.display()
    )
}

/// A request the service may queue: what to start, where, and with what environment. The
/// program never comes from the request: cargo's comes from config, and a `playwright`, `knip` or
/// `vitest` program is the checkout's own file the reader proved ([`Facts::playwright`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Admitted {
    pub program: PathBuf,
    /// The arguments after the program.
    pub args: Vec<String>,
    /// The working directory the reader checked cargo's config from.
    pub cwd: PathBuf,
    /// The child's whole environment: the reader's [`JobEnv::env`], the allowed extras,
    /// [`SCRATCH_ROOT_ENV`], and for a ci-job or a Tauri crate's run [`TARGET_DIR_ENV`].
    pub env: BTreeMap<String, String>,
    /// The run's owned folders, which the service makes at admission and removes with its claim.
    pub home: RunHome,
    /// The jobs cap cargo will use for the run, as the check derived it.
    pub jobs: JobsCap,
    /// Whether the run is cargo on a Tauri crate's manifest, so it may start that crate's test
    /// apps, whose ids a gate round's own test apps share.
    pub tauri: bool,
    /// The build volume of [`Config::build_volumes`] the lane's own build folder lies on, whose
    /// free space alone holds or admits the run.
    pub build_volume: PathBuf,
}

impl Admitted {
    /// The command that starts the run: a cleared environment holding exactly [`Admitted::env`],
    /// in exactly [`Admitted::cwd`]. A runner starts a repository job only through this, so it
    /// runs as it was checked.
    pub fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command
            .args(&self.args)
            .env_clear()
            .envs(&self.env)
            .current_dir(&self.cwd);
        command
    }
}

/// What the requester hears when the reader could not read or prove an input the check needs.
/// The reader's entries name paths outside the requester's checkout, so only the operator's audit
/// log holds them, as the denial's [`Denied::detail`].
pub const UNREADABLE_FACTS: &str = "the service could not read or prove what the check needs; the \
     operator's audit log has the detail";

/// Why a request was denied, in plain words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Denied {
    /// What the requester hears, and the audit log keeps.
    pub reason: String,
    /// What only the operator's audit log keeps: it names paths outside the requester's checkout.
    pub detail: Option<String>,
}

impl Denied {
    /// A denial whose reason the requester may read in full.
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            detail: None,
        }
    }

    /// The denial for the inputs the reader could not read or prove: a fixed reason for the requester, the
    /// reader's entries for the operator, each cut to [`UNREADABLE_ENTRY_MAX`].
    fn unreadable(entries: &[String]) -> Self {
        let entries: Vec<String> = entries
            .iter()
            .map(|entry| cut_to(entry, UNREADABLE_ENTRY_MAX))
            .collect();
        Self {
            reason: UNREADABLE_FACTS.into(),
            detail: Some(entries.join("; ")),
        }
    }
}

/// The most bytes one unreadable entry keeps in a denial's detail: a path and an io error fit
/// many times over, and one long entry cannot crowd out the others.
pub const UNREADABLE_ENTRY_MAX: usize = 1024;
/// What ends a text [`cut_to`] shortened.
pub const CUT_MARK: &str = " [cut]";

/// The most bytes of one value the requester sent (a holder, a key, an argv word, an env key or
/// value) a reason quotes back: enough to tell which value it was, and few enough that a reason
/// quoting it, escaped, stays far inside the protocol's line bound.
pub const ECHO_MAX: usize = 128;
/// The most bytes of the requester's checkout path a reason quotes back: a whole path of any real
/// checkout.
pub const ECHO_PATH_MAX: usize = 1024;

/// `value`, which the requester sent, as a reason quotes it: cut to [`ECHO_MAX`] bytes, then
/// escaped.
pub fn echo(value: &str) -> String {
    format!("{:?}", cut_to(value, ECHO_MAX))
}

/// The requester's checkout `path` as a reason names it, cut to [`ECHO_PATH_MAX`] bytes.
pub fn echo_path(path: &Path) -> String {
    cut_to(&path.display().to_string(), ECHO_PATH_MAX)
}

/// `text` whole when it holds at most `max` bytes; otherwise its start, cut on a char boundary,
/// and [`CUT_MARK`], together at most `max` bytes.
pub fn cut_to(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max.saturating_sub(CUT_MARK.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{CUT_MARK}", &text[..end])
}

impl fmt::Display for Denied {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "denied: {}", self.reason)
    }
}

impl std::error::Error for Denied {}

fn deny<T>(why: impl Into<String>) -> Result<T, Denied> {
    Err(Denied::new(why))
}

/// A holder name: 1 to 64 of `[A-Za-z0-9._-]`, so it cannot forge fields in a lock line; never
/// `.` or `..`, since it also names a folder in the run store; and never starting with `-`, so
/// no tool that takes it as an argument reads it as a flag.
pub fn valid_holder(name: &str) -> bool {
    safe_word(name, HOLDER_MAX) && name != "." && name != ".." && !name.starts_with('-')
}

/// A request key: 1 to 128 of `[A-Za-z0-9._-]`.
pub fn valid_key(key: &str) -> bool {
    safe_word(key, KEY_MAX)
}

fn safe_word(s: &str, max: usize) -> bool {
    (1..=max).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Admits `request` or says why not. The `(holder, key)` lookup runs before this, in the store.
pub fn check(config: &Config, request: &Request, facts: &Facts) -> Result<Admitted, Denied> {
    if !valid_holder(&request.holder) {
        return deny(format!(
            "holder {} is not 1 to {HOLDER_MAX} of [A-Za-z0-9._-] starting with no '-'",
            echo(&request.holder)
        ));
    }
    if !valid_key(&request.key) {
        return deny(format!(
            "key {} is not 1 to {KEY_MAX} of [A-Za-z0-9._-]",
            echo(&request.key)
        ));
    }
    if !facts.unreadable.is_empty() {
        return Err(Denied::unreadable(&facts.unreadable));
    }
    let checkout = check_checkout(config, request, facts)?;
    let (own, build_volume) = check_build_folder(config, checkout, facts)?;
    let CheckedArgv {
        program,
        args,
        cwd,
        ci_job,
        tauri,
        workers,
    } = check_argv(config, &request.argv, checkout, facts)?;
    // After the argv check, which already refuses every cargo flag that sets jobs, and before the
    // env check, so a jobs key in either environment is named as such. It reads the argv that
    // runs, which for a ci-job is the service's own, not the request's.
    let run_argv: Vec<String> = request.argv[..1].iter().chain(&args).cloned().collect();
    let jobs = effective_jobs(
        &facts.config_jobs,
        &run_argv,
        &request.env,
        &facts.service_env,
    )
    .map_err(Denied::new)?;
    // Under run_env = "operator" this admits the service's own home, Cargo home and network.
    // MARK(run-service-runs-are-not-sealed-under-run-env-operator-2026-11-21): the operator's own home, Cargo home and network; nothing is sealed.
    let job = check_job(config, request, facts, &cwd)?;
    let mut env = child_env(&request.env, job)?;
    // A request never sets this key (child_env refuses it), and the reader's environment never
    // holds it (check_job refuses it). The volume the build folder check proved, from config.
    env.insert(SCRATCH_ROOT_ENV.into(), build_volume.display().to_string());
    // A request never sets this key (child_env refuses it), and the reader's environment never
    // holds it (check_job refuses it).
    if ci_job {
        // The folder the build folder check proved.
        env.insert(TARGET_DIR_ENV.into(), own.display().to_string());
    }
    if let Some(crate_) = tauri {
        let sibling = check_tauri_crate(config, facts, &own, crate_)?;
        env.insert(TARGET_DIR_ENV.into(), sibling.display().to_string());
    }
    // A request never sets this key either (child_env refuses it), nor does the reader.
    if let Some((key, count)) = workers {
        env.insert(key.into(), count.to_string());
    }
    // Last, so a job that passes every other check is named unqualified for this alone.
    if let Err(why) = &facts.dependency_inputs {
        return deny(format!("the job is not qualified to run: {why}"));
    }
    Ok(Admitted {
        program,
        args,
        cwd,
        env,
        home: job.home.clone(),
        jobs,
        tauri: tauri.is_some(),
        build_volume,
    })
}

/// The reader's run environment, started where the argv check says the run starts, and exactly
/// the one [`JobEnv::new`] gives for the config's `run_env`: a reader that put anything else there
/// is refused. Under `run_env = "operator"` each [`OPERATOR_ENV`] path it takes from the service
/// must be absolute, since a relative one would resolve from the requester's checkout, and its
/// Cargo home must be known.
fn check_job<'a>(
    config: &Config,
    request: &Request,
    facts: &'a Facts,
    cwd: &Path,
) -> Result<&'a JobEnv, Denied> {
    let job = match &facts.job {
        Ok(job) => job,
        Err(why) => return deny(format!("no controlled run environment: {why}")),
    };
    if job.cwd != cwd {
        return deny("the run would not start in the folder its cargo config was read from");
    }
    if *job != JobEnv::new(config, request, job.cwd.clone(), &facts.service_env) {
        return deny(match config.run_env {
            RunEnv::Sealed => SEALED_ENV_DIFFERS,
            RunEnv::Operator => OPERATOR_ENV_DIFFERS,
        });
    }
    if config.run_env == RunEnv::Operator {
        // MARK(run-service-runs-are-not-sealed-under-run-env-operator-2026-11-21): the operator's own home, Cargo home and network; nothing is sealed.
        let relative = OPERATOR_ENV.iter().find(|key| {
            job.env
                .get(**key)
                .is_some_and(|v| !Path::new(v).is_absolute())
        });
        if let Some(key) = relative {
            return deny(format!(
                "no controlled run environment: the run's {key} is not an absolute path"
            ));
        }
        if let Err(why) = job.cargo_home() {
            return deny(format!("no controlled run environment: {why}"));
        }
    }
    Ok(job)
}

/// Why a sealed run's environment is refused when it is not the one [`JobEnv::new`] gives.
const SEALED_ENV_DIFFERS: &str = "the run's environment is not the allow-list's keys with its own \
     owned CARGO_HOME, HOME and TMPDIR, and CARGO_NET_OFFLINE";

/// Why an operator run's environment is refused when it is not the one [`JobEnv::new`] gives.
const OPERATOR_ENV_DIFFERS: &str = "the run's environment is not the allow-list's keys with the \
     service's own HOME, CARGO_HOME, RUSTUP_HOME and TMPDIR";

/// The lane `checkout` names, by its folder name: the checkout is a worktree git lists for this
/// repository, whose path resolves to itself, neither main nor the gate's, and whose folder name
/// is a valid holder that main, a build folder sibling, an operator and no other registered
/// worktree has not. No config names a
/// lane. That its run builds into its own build folder is proven by [`check`] at every submit and
/// dispatch, never here: a lane whose cargo config is broken still reaches its own runs. When no
/// lane is proven and the reader could not read who the checkout is, the denial says so, so a lane
/// is never told its own path is wrong because the service could not read git's records.
pub fn lane_of(config: &Config, checkout: &Path, facts: &Facts) -> Result<String, Denied> {
    check_lane(config, checkout, facts)
        .map(|(_, name)| name.to_string())
        .map_err(|denied| {
            if facts.identity_unreadable {
                Denied::unreadable(&facts.unreadable)
            } else {
                denied
            }
        })
}

/// The checkout is a lane's ([`check_lane`]), and that lane is the request's holder, which the
/// service set from the same proof at submit, so a stored request still names its own lane when
/// the dispatch recheck reads it again.
fn check_checkout<'a>(
    config: &Config,
    request: &Request,
    facts: &'a Facts,
) -> Result<&'a Path, Denied> {
    let (checkout, name) = check_lane(config, &request.checkout, facts)?;
    if name != request.holder {
        return Err(Denied {
            reason: format!(
                "checkout {} is not the worktree of holder {}",
                echo_path(&request.checkout),
                echo(&request.holder)
            ),
            detail: Some(format!("its folder name is {}", echo(name))),
        });
    }
    Ok(checkout)
}

/// The checkout a lane's request names, canonical, with its folder name, when it is a registered
/// worktree that resolves to itself, neither main nor the gate's (by its marker or an operator
/// job's folder), with a folder name that is a valid holder, not main's, no build folder
/// sibling's, no operator's or operator session's, and no other registered worktree's.
fn check_lane<'a>(
    config: &Config,
    requested: &Path,
    facts: &'a Facts,
) -> Result<(&'a Path, &'a str), Denied> {
    if !requested.is_absolute() {
        return deny(format!(
            "checkout {} is not an absolute path",
            echo_path(requested)
        ));
    }
    if facts.checkout.as_deref() == Some(facts.main_checkout.as_path()) {
        return deny("the main checkout never runs here");
    }
    // One reason whatever the cause, naming the checkout as the request wrote it: the resolved
    // path may lead where a link points. Which case it was goes to the operator.
    let unbound = |detail: String| Denied {
        reason: format!(
            "checkout {} is not a canonical worktree path of this repository",
            echo_path(requested)
        ),
        detail: Some(detail),
    };
    let bound = match &facts.bound {
        Ok(own) => own,
        Err(why) => return Err(unbound(format!("the checkout {why}"))),
    };
    let Some(checkout) = facts.checkout.as_deref() else {
        return Err(unbound("it is none of the service's checkouts".to_string()));
    };
    if checkout != bound || !checkout.components().eq(requested.components()) {
        return Err(unbound(format!(
            "it resolves to {}, which is not the path it names",
            checkout.display()
        )));
    }
    let Some(name) = checkout.file_name().and_then(|name| name.to_str()) else {
        return Err(unbound("its folder name is not text".to_string()));
    };
    if !valid_holder(name) {
        return deny(format!(
            "checkout {} has the folder name {}, which is not 1 to {HOLDER_MAX} of [A-Za-z0-9._-] \
             starting with no '-'",
            echo_path(requested),
            echo(name)
        ));
    }
    if facts
        .main_checkout
        .file_name()
        .and_then(|main| main.to_str())
        == Some(name)
    {
        // The build folder and the run records are keyed by the folder name, so this lane would
        // share main's.
        return deny(format!(
            "checkout {} has the folder name {}, which is the main checkout's",
            echo_path(requested),
            echo(name)
        ));
    }
    if let Some(sibling) = [CARGO_SIBLING_TAURI, CARGO_SIBLING_MOBILE]
        .into_iter()
        .find(|suffix| name.ends_with(suffix))
    {
        // Cargo makes `hylla-build-<lane>-tauri` and `-mobile` beside each lane's build folder,
        // so this lane's own build folder could be another lane's.
        return deny(format!(
            "checkout {} has the folder name {}, which ends in {sibling}, the name of a build \
             folder sibling",
            echo_path(requested),
            echo(name)
        ));
    }
    // An operator's notices go to its session, so a lane of that name would take them.
    if config.operators.contains_key(name)
        || config
            .operators
            .values()
            .any(|operator| operator.session == name)
    {
        return deny(format!(
            "checkout {} has the folder name {}, which is an operator's",
            echo_path(requested),
            echo(name)
        ));
    }
    // The marker is an untracked file; an operator job's folder is the gate's by the config too.
    if facts.gate_marked
        || config
            .operator_jobs
            .values()
            .any(|job| checkout.starts_with(&job.cwd))
    {
        return deny(format!(
            "checkout {} is the gate's checkout",
            echo_path(requested)
        ));
    }
    if !facts.worktrees.iter().any(|w| w == checkout) {
        // One reason whether the checkout's `.git` is missing or its read was refused: which one
        // it was reaches only the operator's detail.
        return Err(Denied {
            reason: format!(
                "checkout {} is not in the worktree list",
                echo_path(requested)
            ),
            detail: facts
                .holder_unproven
                .as_deref()
                .map(|why| cut_to(why, UNREADABLE_ENTRY_MAX)),
        });
    }
    Ok((checkout, name))
}

/// The checkout builds into its own folder on one of the config's build volumes
/// ([`Config::build_volumes`]), the one the worktree hook claims for it
/// (`hylla-build-<worktree folder name>`), which exists, and its config chain sets a jobs cap
/// from 1 to [`JOBS_MAX`]. Any other folder could be another lane's, main's, the gate's or this
/// service's own state. Gives that folder and the volume it lies on.
fn check_build_folder(
    config: &Config,
    checkout: &Path,
    facts: &Facts,
) -> Result<(PathBuf, PathBuf), Denied> {
    let refuse = |why: String| deny(format!("no capped build folder on the build volume: {why}"));
    let Some(folder) = facts.build_folder.as_deref() else {
        return refuse(match &facts.config_jobs {
            Err(why) => format!("the checkout names no build folder: {why}"),
            Ok(_) => "the checkout names no build folder".into(),
        });
    };
    let volumes = config.build_volumes();
    let owns: Vec<PathBuf> = volumes
        .iter()
        .filter_map(|volume| own_build_folder(volume, checkout))
        .collect();
    if owns.len() != volumes.len() {
        return refuse("the checkout has no folder name".into());
    }
    // Both refusals below name the service's own build volume paths, so only the audit log keeps
    // them. The detail names the config key, never the folder it sets: that is a config value.
    let hidden = |why: &str, detail: String| {
        Err(Denied {
            reason: format!("no capped build folder on the build volume: {why}"),
            detail: Some(detail),
        })
    };
    let Some(at) = owns.iter().position(|own| own == folder) else {
        let named: Vec<String> = owns.iter().map(|own| own.display().to_string()).collect();
        return hidden(
            "the checkout's build folder is not this worktree's own build folder",
            format!(
                "the checkout's `.hylla/cargo-build.toml` [build] target-dir does not resolve to \
                 this worktree's own build folder on any build volume: {}",
                named.join(", ")
            ),
        );
    };
    let (own, volume) = (owns[at].clone(), volumes[at].clone());
    if !facts.build_folder_is_dir {
        return hidden(
            "the checkout's build folder is not an existing folder",
            format!(
                "the checkout's `.hylla/cargo-build.toml` [build] target-dir is not an existing \
                 folder; this worktree's own build folder is {}",
                own.display()
            ),
        );
    }
    match &facts.config_jobs {
        Err(why) => refuse(why.clone()),
        Ok(cap) if !(1..=JOBS_MAX).contains(&cap.jobs) => refuse(cap_not_allowed(cap)),
        Ok(_) => Ok((own, volume)),
    }
}

/// The build folder a run on the Tauri crate `(manifest, suffix)` builds in: the one beside the
/// lane's own folder `own` ([`sibling_target_dir`]), the folder a ci-job's Tauri steps use. The
/// reader found the crate's manifest real and that folder a real folder or absent
/// ([`Facts::tauri_crates`]); the folder is no worktree's own build folder, so the run cannot
/// write into another lane's.
fn check_tauri_crate(
    config: &Config,
    facts: &Facts,
    own: &Path,
    (manifest, suffix): &(&'static str, &'static str),
) -> Result<PathBuf, Denied> {
    let sibling = sibling_target_dir(own.as_os_str().to_owned(), suffix);
    // The reason names the folder by its place, never by its path on the service's volume.
    if facts.worktrees.iter().any(|w| {
        config
            .build_volumes()
            .iter()
            .any(|volume| own_build_folder(volume, w).as_deref() == Some(sibling.as_path()))
    }) {
        return Err(Denied {
            reason: format!(
                "the build folder beside this worktree's own for {manifest} is another \
                 worktree's own build folder"
            ),
            detail: Some(format!(
                "{} is the build folder of a listed worktree",
                sibling.display()
            )),
        });
    }
    match facts.tauri_crates.iter().find(|(m, _)| m == manifest) {
        Some((_, Ok(()))) => Ok(sibling),
        Some((_, Err(why))) => deny(why.clone()),
        None => deny(format!("the Tauri crate {manifest} was not read")),
    }
}

/// The build folder the worktree hook claims for `checkout` on the build volume `disk`:
/// `hylla-build-<checkout folder name>`. `None` for a folder name that is not text, which the
/// check refuses. The reader looks up only this folder, so both name it from this one place.
pub fn own_build_folder(disk: &Path, checkout: &Path) -> Option<PathBuf> {
    let name = checkout.file_name()?.to_str()?;
    Some(disk.join(format!("hylla-build-{name}")))
}

/// The build volume of [`Config::build_volumes`] on which `folder` is `checkout`'s own build
/// folder, compared in memory, if any: the one volume the reader walks and the floor is judged on.
pub fn own_volume<'a>(config: &'a Config, checkout: &Path, folder: &Path) -> Option<&'a Path> {
    config
        .build_volumes()
        .iter()
        .find(|volume| own_build_folder(volume, checkout).as_deref() == Some(folder))
        .map(PathBuf::as_path)
}

/// The jobs cap cargo will use for `argv` run with `request_env` by a service whose own
/// environment is `service_env`, when the checkout's config chain sets `config_jobs`. Any jobs
/// setting in the argv, in either environment, or in more than one of them is refused with every
/// place named: the cap is only ever the config chain's own, so cargo's precedence never decides.
/// `playwright` counts as cargo here: the app's Playwright config starts its cargo builds in the
/// checkout with the run's environment, and its argv rule refuses every flag `argv_jobs` reads.
/// So do a bare `knip` and `vitest`: they compile nothing and their argv rules take no flag
/// `argv_jobs` reads, so the checkout's cap is only their slot's weight. Any other program is
/// refused: whatever cargo it starts reads config the reader did not prove.
pub fn effective_jobs(
    config_jobs: &Result<JobsCap, String>,
    argv: &[String],
    request_env: &BTreeMap<String, String>,
    service_env: &[(String, String)],
) -> Result<JobsCap, String> {
    match argv.first() {
        Some(word) if matches!(word.as_str(), "cargo" | "playwright" | "knip" | "vitest") => {}
        Some(word) => {
            return Err(format!(
                "the jobs cap is proven only for cargo run in the checkout; {} may start \
                 cargo under config the reader does not prove",
                echo(word)
            ));
        }
        None => return Err("argv is empty".to_string()),
    }
    let mut overrides: Vec<String> = argv_jobs(&argv[1..])
        .iter()
        .map(ArgvJobs::describe)
        .collect();
    if let Some(value) = request_env.get(JOBS_ENV) {
        overrides.push(env_jobs("the request's env", value));
    }
    // The service's own environment is the operator's, so the requester hears only that the key
    // is set there, never its value.
    if service_env.iter().any(|(key, _)| key == JOBS_ENV) {
        overrides.push(format!("{JOBS_ENV} is set in the service's env"));
    }
    if !overrides.is_empty() {
        return Err(format!(
            "setting jobs outside the checkout's cargo config is not allowed: {}",
            overrides.join("; ")
        ));
    }
    let cap = config_jobs
        .as_ref()
        .map_err(|why| format!("no jobs cap: {why}"))?;
    if !(1..=JOBS_MAX).contains(&cap.jobs) {
        return Err(cap_not_allowed(cap));
    }
    Ok(cap.clone())
}

fn env_jobs(place: &str, value: &str) -> String {
    match parse_jobs(value) {
        Ok(_) => format!("{JOBS_ENV}={} in {place}", echo(value)),
        Err(why) => format!(
            "{JOBS_ENV}={} in {place} ({})",
            echo(value),
            cut_to(&why, ECHO_MAX)
        ),
    }
}

/// One cargo argument that sets the jobs cargo compiles with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgvJobs {
    /// The argument as written, with its separate value when it has one.
    pub written: String,
    /// The value as a cap, or why it is none.
    pub value: Result<u32, String>,
}

impl ArgvJobs {
    fn describe(&self) -> String {
        match &self.value {
            Ok(_) => format!("`{}` in argv", cut_to(&self.written, ECHO_MAX)),
            Err(why) => format!(
                "`{}` in argv ({})",
                cut_to(&self.written, ECHO_MAX),
                cut_to(why, ECHO_MAX)
            ),
        }
    }
}

/// Every argument of a cargo argv (`args`, after the program word) that sets the jobs cargo
/// compiles with: `-j N`, `-jN`, `--jobs N`, `--jobs=N`, nextest's `--build-jobs`, a cluster of
/// short flags holding `j`, and `--config` with a `build.jobs` key in any TOML spelling. A
/// `--config` value that is no TOML key-value names a config file, which may set jobs, so it
/// counts too. The scan stops at `--`: what follows goes to a test binary, or for clippy to the
/// compiler as lint flags, and never to cargo.
pub fn argv_jobs(args: &[String]) -> Vec<ArgvJobs> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            break;
        }
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if arg.starts_with("--") => (name, Some(value)),
            _ => (arg, None),
        };
        let jobs_flag = matches!(name, "-j" | "--jobs" | "--build-jobs");
        if jobs_flag || name == "--config" {
            let next = args.get(i + 1).map(String::as_str);
            let (value, written, used) = match (inline, next) {
                (Some(value), _) => (Some(value), arg.to_string(), 1),
                (None, Some(next)) => (Some(next), format!("{arg} {next}"), 2),
                (None, None) => (None, arg.to_string(), 1),
            };
            let parsed = match value {
                None => Some(Err("it has no value".to_string())),
                Some(value) if jobs_flag => Some(parse_jobs(value)),
                Some(value) => config_arg_jobs(value),
            };
            if let Some(value) = parsed {
                found.push(ArgvJobs { written, value });
            }
            i += used;
            continue;
        }
        if let Some(rest) = arg.strip_prefix("-j").filter(|rest| !rest.is_empty()) {
            found.push(ArgvJobs {
                written: arg.to_string(),
                value: parse_jobs(rest),
            });
        } else if !arg.starts_with("--") && arg.starts_with('-') && arg[1..].contains('j') {
            found.push(ArgvJobs {
                written: arg.to_string(),
                value: Err("a cluster of short flags may set jobs".to_string()),
            });
        }
        i += 1;
    }
    found
}

/// The jobs a `--config` value sets, if it may set any.
fn config_arg_jobs(value: &str) -> Option<Result<u32, String>> {
    let Ok(table) = value.parse::<toml::Table>() else {
        return Some(Err(
            "it is no TOML key-value, so cargo reads it as a config file, which may set jobs"
                .to_string(),
        ));
    };
    let jobs = table.get("build")?.as_table()?.get("jobs")?;
    Some(toml_jobs(jobs))
}

/// A jobs value written as cargo's `-j` or `CARGO_BUILD_JOBS` takes it, when it is a cap: a whole
/// number from 1 to [`JOBS_MAX`]. `default`, 0 and a negative number all reach past the cap.
pub fn parse_jobs(value: &str) -> Result<u32, String> {
    if value == "default" {
        return Err("\"default\" takes every core".to_string());
    }
    let n: i64 = value
        .parse()
        .map_err(|_| format!("{value:?} is not a whole number"))?;
    jobs_in_range(n)
}

/// A `jobs` value in a TOML config, when it is a cap: an integer from 1 to [`JOBS_MAX`]. Cargo
/// reads a string there only as `default`, so a string is never a cap. The reason names the
/// value's kind, never the value: a config file's words reach no reply, notice or audit line.
pub fn toml_jobs(value: &toml::Value) -> Result<u32, String> {
    match value {
        toml::Value::Integer(n) => jobs_in_range(*n).map_err(|_| {
            let why = if *n < 0 {
                "is negative, which counts back from every core"
            } else if *n == 0 {
                "= 0 is no cap"
            } else {
                "is above the cap"
            };
            format!("jobs {why}; only a whole number from 1 to {JOBS_MAX} is a cap")
        }),
        toml::Value::String(_) => Err(format!(
            "jobs is a string; only a whole number from 1 to {JOBS_MAX} is a cap"
        )),
        other => {
            let kind = match other {
                toml::Value::Float(_) => "float",
                toml::Value::Boolean(_) => "boolean",
                _ => "value of another type",
            };
            Err(format!(
                "jobs is a {kind}; only a whole number from 1 to {JOBS_MAX} is a cap"
            ))
        }
    }
}

fn jobs_in_range(n: i64) -> Result<u32, String> {
    if n < 0 {
        return Err(format!("{n} counts back from every core"));
    }
    if n == 0 {
        return Err("0 is no cap".to_string());
    }
    match u32::try_from(n) {
        Ok(jobs) if jobs <= JOBS_MAX => Ok(jobs),
        _ => Err(format!("{n} is above the cap of {JOBS_MAX}")),
    }
}

/// What [`check_argv`] admitted: the program path, the arguments to run, the cwd, whether it
/// is a listed ci-job, the Tauri crate a cargo run names, and the worker count key and value the
/// service sets for a `playwright` or `vitest` run.
struct CheckedArgv {
    program: PathBuf,
    args: Vec<String>,
    cwd: PathBuf,
    ci_job: bool,
    tauri: Option<&'static (&'static str, &'static str)>,
    workers: Option<(&'static str, u32)>,
}

/// The folder a run of `argv` starts in: [`APP_DIR`] of the checkout for `playwright` and
/// `knip`, the named [`VITEST_BINS`] folder for `vitest`, the checkout itself for everything
/// else. The reader computes the run's environment
/// there and the check admits only that folder, so both name it from this one place.
pub fn run_cwd(checkout: &Path, argv: &[String]) -> PathBuf {
    match argv.first().map(String::as_str) {
        Some("playwright" | "knip") => checkout.join(APP_DIR),
        Some("vitest") => match vitest_dir(argv) {
            Some((dir, _)) => checkout.join(dir),
            None => checkout.to_path_buf(),
        },
        _ => checkout.to_path_buf(),
    }
}

/// The program path, the arguments to run and the cwd the allow-list entry for `argv` gives, once
/// every argument passes. The arguments are the request's own, except for a ci-job, whose are
/// the service's ([`check_ci_job`]). `checkout` is the request's canonical checkout.
fn check_argv(
    config: &Config,
    argv: &[String],
    checkout: &Path,
    facts: &Facts,
) -> Result<CheckedArgv, Denied> {
    let Some((word, given)) = argv.split_first() else {
        return deny("argv is empty");
    };
    let args: Vec<&str> = given.iter().map(String::as_str).collect();
    match word.as_str() {
        "cargo" => {
            let (run, ci_job, tauri) = match args.split_first() {
                Some((&"xtask", rest)) => (check_ci_job(config, rest)?, true, None),
                _ => (given.to_vec(), false, check_cargo(&args)?),
            };
            Ok(CheckedArgv {
                program: config.cargo.clone(),
                args: run,
                cwd: run_cwd(checkout, argv),
                ci_job,
                tauri,
                workers: None,
            })
        }
        "playwright" => {
            check_playwright(&args)?;
            Ok(CheckedArgv {
                program: app_program(facts, checkout, "playwright", PLAYWRIGHT_BIN)?,
                args: given.to_vec(),
                cwd: run_cwd(checkout, argv),
                ci_job: false,
                tauri: None,
                workers: Some((PLAYWRIGHT_WORKERS_ENV, PLAYWRIGHT_WORKERS)),
            })
        }
        "knip" => {
            if let Some(arg) = args.first() {
                return deny(format!("knip takes no arguments, got {}", echo(arg)));
            }
            Ok(CheckedArgv {
                program: app_program(facts, checkout, "knip", KNIP_BIN)?,
                args: Vec::new(),
                cwd: run_cwd(checkout, argv),
                ci_job: false,
                tauri: None,
                workers: None,
            })
        }
        "vitest" => {
            let Some((_, bin)) = vitest_dir(argv) else {
                return deny(format!(
                    "vitest folder {} is not allowed; name app or mobile first, as `vitest app \
                     run`",
                    args.first()
                        .map_or_else(|| "none".to_string(), |arg| echo(arg))
                ));
            };
            check_vitest(&args[1..])?;
            let mut run = given[1..].to_vec();
            run.push(VITEST_NO_ONLY.into());
            Ok(CheckedArgv {
                program: app_program(facts, checkout, "vitest", bin)?,
                args: run,
                cwd: run_cwd(checkout, argv),
                ci_job: false,
                tauri: None,
                workers: Some((VITEST_WORKERS_ENV, VITEST_WORKERS)),
            })
        }
        other => deny(format!(
            "program {} is not allowed; only cargo, playwright, knip and vitest",
            echo(other)
        )),
    }
}

/// Which cargo subcommand runs, for the flags only some of them take.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sub {
    Plain,
    Doc,
    Clippy,
    Test,
    Nextest,
}

/// The libtest flags `cargo test` may hand to its test binaries. `--list` prints each binary's
/// tests and runs none, after the build; `--nocapture` and `--show-output` change only what a
/// test prints; `--exact` narrows which names match. None changes how many tests run at once,
/// which tests count as ignored, or where a binary writes. Uncaptured output counts toward the
/// run's output bound like any other output.
const TEST_BINARY_FLAGS: [&str; 4] = ["--list", "--nocapture", "--show-output", "--exact"];

/// Cargo adds explicit targets together. A name or nextest filter alone still selects
/// integration binaries, including `it` (startup tests as well as `real_app_*`).
#[derive(Default)]
struct TestTargets {
    build_only: bool,
    explicit: bool,
    launches_app: bool,
}

impl TestTargets {
    fn record(&mut self, flag: &str, value: Option<&str>) {
        match flag {
            "--no-run" => self.build_only = true,
            "--lib" | "--bin" | "--bins" | "--doc" => self.explicit = true,
            "--test" if value == Some("fs_protected_cmd") => self.explicit = true,
            // Include globs and new integration binaries until known safe.
            "--tests" | "--all-targets" | "--test" => self.launches_app = true,
            _ => {}
        }
    }

    fn check_desktop(&self) -> Result<(), Denied> {
        if !self.build_only && (!self.explicit || self.launches_app) {
            return deny(crate::tauri_crates::NIGHTLY_ONLY);
        }
        Ok(())
    }
}

/// The words of an allowed cargo argv after the program, and the [`TAURI_MANIFESTS`] entry it
/// names with `--manifest-path`, if any.
fn check_cargo(args: &[&str]) -> Result<Option<&'static (&'static str, &'static str)>, Denied> {
    if let Some(first) = args.first().filter(|a| a.starts_with('+')) {
        return deny(format!(
            "cargo toolchain override {} is not allowed",
            echo(first)
        ));
    }
    if args.first() == Some(&"fmt") {
        return check_fmt(&args[1..]);
    }
    let (sub, rest) = match args {
        ["build" | "check", rest @ ..] => (Sub::Plain, rest),
        ["doc", rest @ ..] => (Sub::Doc, rest),
        ["clippy", rest @ ..] => (Sub::Clippy, rest),
        ["test", rest @ ..] => (Sub::Test, rest),
        ["nextest", "run", rest @ ..] => (Sub::Nextest, rest),
        [] => return deny("cargo needs a subcommand"),
        [first, ..] => {
            return deny(format!(
                "cargo {} is not allowed; only build, check, test, nextest run, clippy, doc, fmt \
                 --check and xtask ci-job",
                echo(first)
            ));
        }
    };
    let testing = matches!(sub, Sub::Test | Sub::Nextest);
    let mut locked = false;
    let mut tauri = None;
    // Whether the command names what to run: a test name or a filter expression.
    let mut filtered = false;
    // `--run-ignored` with `only` or `all`.
    let mut wide_ignored = false;
    let mut targets = TestTargets::default();
    let mut rest = rest.iter();
    while let Some(&arg) = rest.next() {
        if arg == "--" {
            if sub == Sub::Clippy {
                check_clippy_lints(rest.as_slice())?;
                break;
            }
            if !testing {
                return deny("cargo `--` is allowed only for test, nextest run and clippy");
            }
            // Only `cargo test` hands these words to the test binaries: nextest reads the words
            // after `--` itself.
            let libtest = sub == Sub::Test;
            targets.build_only |= libtest && rest.as_slice().contains(&"--list");
            filtered |= rest.clone().next().is_some();
            if let Some(flag) = rest
                .by_ref()
                .find(|a| a.starts_with('-') && !(libtest && TEST_BINARY_FLAGS.contains(a)))
            {
                let follow = if libtest {
                    "only test names, `--list`, `--nocapture`, `--show-output` and `--exact` \
                     follow `--`"
                } else {
                    "only test names follow `--` for nextest run"
                };
                return deny(format!(
                    "test-binary flag {} is not allowed; {follow}",
                    echo(flag)
                ));
            }
            break;
        }
        if arg.starts_with('+') {
            return deny(format!(
                "cargo toolchain override {} is not allowed",
                echo(arg)
            ));
        }
        if !arg.starts_with('-') {
            if testing {
                filtered = true;
                continue;
            }
            return deny(format!("cargo argument {} is not allowed here", echo(arg)));
        }
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if arg.starts_with("--") => (name, Some(value)),
            _ => (arg, None),
        };
        let takes_value = match name {
            "--locked" | "--frozen" => {
                locked = true;
                false
            }
            "--offline" => false,
            "--workspace"
            | "--lib"
            | "--bins"
            | "--tests"
            | "--all-targets"
            | "--all-features"
            | "--no-default-features"
            | "--release" => false,
            "--no-fail-fast" | "--no-run" if testing => false,
            // It picks the doctests. Rustdoc compiles each one in libtest's test threads,
            // outside the jobs cap, as a plain `cargo test` already does.
            "--doc" if sub == Sub::Test => false,
            // It skips the docs of dependencies: less work, nothing written outside the build
            // folder, and no change to the job count.
            "--no-deps" if sub == Sub::Doc => false,
            "-p" | "--package" | "--bin" | "--test" | "--features" => true,
            // It only widens which tests run past the profile's default filter.
            "--ignore-default-filter" if sub == Sub::Nextest => false,
            "-E" | "--filterset" | "--filter-expr" if sub == Sub::Nextest => {
                filtered = true;
                true
            }
            // Only which test output nextest prints, each with its own value set
            // ([`nextest_choices`]). `--no-capture` runs the tests one at a time, so a whole-suite
            // run holds its slot longer; it lifts no cap. `cargo nextest run --help` describes it
            // only as "Run tests serially and do not capture output" and says nothing of the
            // per-test timeout.
            "--no-capture" if sub == Sub::Nextest => false,
            "--success-output" | "--failure-output" | "--run-ignored" if sub == Sub::Nextest => {
                true
            }
            // Only a tracked Tauri crate, named as the checkout tracks it; the run then builds in
            // that crate's own folder beside the lane's ([`check`]).
            "--manifest-path" if sub != Sub::Doc => true,
            _ => return deny(format!("cargo flag {} is not allowed", echo(name))),
        };
        let value = match (takes_value, inline) {
            (false, Some(_)) => return deny(format!("cargo flag {} takes no value", echo(name))),
            (false, None) => None,
            (true, Some(value)) => Some(value),
            (true, None) => rest.next().copied(),
        };
        targets.record(name, value);
        if !takes_value {
            continue;
        }
        if !is_value(value) {
            return deny(format!("cargo flag {} needs a value", echo(name)));
        }
        if let Some(choices) = nextest_choices(name).filter(|_| sub == Sub::Nextest) {
            let value = value.unwrap_or_default();
            if !choices.contains(&value) {
                return deny(format!(
                    "cargo flag {} takes only {}, not {}",
                    echo(name),
                    choices.join(", "),
                    echo(value)
                ));
            }
            if name == "--run-ignored" && value != "default" {
                wide_ignored = true;
            }
        }
        if name == "--manifest-path" {
            take_manifest(&mut tauri, value.unwrap_or_default())?;
        }
    }
    // --locked keeps Cargo.lock as it is in every mode. A sealed run also has
    // CARGO_NET_OFFLINE=true, so there --locked runs as --frozen.
    if !locked {
        return deny("cargo needs --locked or --frozen");
    }
    if wide_ignored {
        if !filtered {
            return deny(
                "cargo flag \"--run-ignored\" with only or all needs a test filter: it is for \
                 running one declared-skip test alone",
            );
        }
        if tauri.is_some() {
            return deny(
                "cargo flag \"--run-ignored\" with only or all is not allowed for a Tauri crate: \
                 its ignored app tests run only in the nightly on GitHub.",
            );
        }
    }
    if testing
        && tauri.is_some_and(|(manifest, _)| *manifest == crate::tauri_crates::DESKTOP_MANIFEST)
    {
        targets.check_desktop()?;
    }
    Ok(tauri)
}

/// The values `cargo nextest run` takes for an output or ignored-test flag (nextest 0.9.152, from
/// `cargo nextest run --help`); none for any other flag.
// WHY: these value sets are nextest 0.9.152's. Look again when the installed nextest moves.
fn nextest_choices(flag: &str) -> Option<&'static [&'static str]> {
    match flag {
        "--success-output" | "--failure-output" => {
            Some(&["immediate", "immediate-final", "final", "never"])
        }
        "--run-ignored" => Some(&["default", "only", "all"]),
        _ => None,
    }
}

/// Records the [`TAURI_MANIFESTS`] entry `value` names in `tauri`: one `--manifest-path` per
/// cargo argv, for every subcommand that takes it.
fn take_manifest(
    tauri: &mut Option<&'static (&'static str, &'static str)>,
    value: &str,
) -> Result<(), Denied> {
    if tauri.is_some() {
        return deny("cargo --manifest-path is allowed at most once");
    }
    *tauri = Some(tauri_manifest(value)?);
    Ok(())
}

/// The [`TAURI_MANIFESTS`] entry whose manifest is `value`, byte for byte. Any other spelling is
/// refused, even one naming the same file: only these exact words have the build folder and the
/// checks [`check`] gives them.
fn tauri_manifest(value: &str) -> Result<&'static (&'static str, &'static str), Denied> {
    TAURI_MANIFESTS
        .iter()
        .find(|(manifest, _)| *manifest == value)
        .ok_or_else(|| {
            let mut only: Vec<&str> = TAURI_MANIFESTS.iter().map(|(m, _)| *m).collect();
            only.sort_unstable();
            Denied::new(format!(
                "cargo --manifest-path {} is not allowed; only {}",
                echo(value),
                only.join(" and ")
            ))
        })
}

/// What follows `--` in `cargo clippy`: only separate `-D`, `-W` or `-A` flags, each with one
/// lint name. Clippy hands these words to rustc, where any other flag could change the build or
/// where it writes: `-C`, `--cfg`, `-Z`, `-L`, `--extern`, `--emit`, `-o` or an `@file`.
fn check_clippy_lints(args: &[&str]) -> Result<(), Denied> {
    let mut words = args.iter();
    while let Some(&flag) = words.next() {
        if !matches!(flag, "-D" | "-W" | "-A") {
            return deny(format!(
                "clippy argument {} after `--` is not allowed; only -D, -W or -A, each with a \
                 lint name",
                echo(flag)
            ));
        }
        if !matches!(words.next(), Some(lint) if is_lint_name(lint)) {
            return deny(format!(
                "clippy flag {flag} after `--` needs a lowercase lint name as the next word"
            ));
        }
    }
    Ok(())
}

/// A lint name as rustc takes it, such as `warnings`, `unused_imports` or `clippy::all`. `help`
/// is no lint: rustc reads `-W help` as a request to print its lint list.
fn is_lint_name(name: &str) -> bool {
    name != "help"
        && !name.starts_with('-')
        && name.len() <= ECHO_MAX
        && name
            .split("::")
            .all(|part| !part.is_empty() && part.bytes().all(is_lint_byte))
}

fn is_lint_byte(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-')
}

/// `cargo fmt` in check mode only: `--all`, `-p` or `--package` with a name, `--manifest-path`
/// under the same rule as the other cargo subcommands (one tracked Tauri crate, exactly as
/// tracked, at most once), and `--check` exactly once, as cargo-fmt's own flag or as the one
/// word after `--`. It compiles nothing and takes no `--locked`, so it needs neither the lock
/// flag nor a jobs flag; its jobs cap is still the checkout's proven one. Any other rustfmt option
/// could write files or read another config. Returns the Tauri crate it names, if any.
fn check_fmt(args: &[&str]) -> Result<Option<&'static (&'static str, &'static str)>, Denied> {
    let mut checks = 0;
    let mut tauri = None;
    let mut rest = args.iter();
    while let Some(&arg) = rest.next() {
        if arg == "--" {
            if rest.as_slice() != ["--check"] {
                return deny(FMT_AFTER_SEPARATOR);
            }
            checks += 1;
            break;
        }
        if !arg.starts_with('-') {
            return deny(format!("cargo fmt argument {} is not allowed", echo(arg)));
        }
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if arg.starts_with("--") => (name, Some(value)),
            _ => (arg, None),
        };
        match name {
            "--check" | "--all" => {
                if inline.is_some() {
                    return deny(format!("cargo fmt flag {} takes no value", echo(name)));
                }
                if name == "--check" {
                    checks += 1;
                }
            }
            "-p" | "--package" | "--manifest-path" => {
                let value = inline.or_else(|| rest.next().copied());
                if !is_value(value) {
                    return deny(format!("cargo fmt flag {} needs a value", echo(name)));
                }
                if name == "--manifest-path" {
                    take_manifest(&mut tauri, value.unwrap_or_default())?;
                }
            }
            _ => return deny(format!("cargo fmt flag {} is not allowed", echo(name))),
        }
    }
    if checks != 1 {
        return deny(FMT_CHECK_ONCE);
    }
    Ok(tauri)
}

/// Why words after `cargo fmt --` are refused: they go to rustfmt, where only `--check` keeps it
/// from writing files.
const FMT_AFTER_SEPARATOR: &str = "cargo fmt takes only `--check` after `--`";

/// Why a `cargo fmt` with no `--check`, or with two, is refused: without it rustfmt rewrites the
/// checkout's files.
const FMT_CHECK_ONCE: &str = "cargo fmt runs only in check mode, with `--check` exactly once";

/// `cargo xtask ci-job <name>`, nothing more, for a name on the config's `ci_jobs` and outside
/// [`EXCLUDED_CI_JOBS`], under `run_env = "operator"` only. The request's words choose only the
/// name: the service runs its own argv, `cargo run --locked --quiet --package xtask -- ci-job
/// <name>`, so the tracked `xtask` alias, which has no `--locked`, never runs. That locks the
/// outer cargo only; the cargo calls and the other programs the job starts (vitest, vite, tsc,
/// biome) are the lane's own `xtask` code, trusted as a `build.rs` is, and nothing here proves
/// they keep `Cargo.lock` or the jobs cap. A listed name is trusted to be a real job: one that is
/// not fails inside xtask at once. Every name gets the sealed
/// denial under `run_env = "sealed"`, and every unlisted or excluded name one text under
/// operator, so a denial tells nothing of which names are on the list; whether the name is on
/// it goes to the audit detail.
fn check_ci_job(config: &Config, args: &[&str]) -> Result<Vec<String>, Denied> {
    let ["ci-job", name] = args else {
        return deny("cargo xtask runs only `ci-job <name>`, with nothing else");
    };
    let listed = !EXCLUDED_CI_JOBS.contains(name) && config.ci_jobs.iter().any(|j| j == name);
    let refuse = |reason: &str| {
        Err(Denied {
            reason: reason.into(),
            detail: Some(format!("on the config's ci_jobs list: {listed}")),
        })
    };
    if config.run_env == RunEnv::Sealed {
        return refuse(CI_JOB_SEALED);
    }
    if !listed {
        return refuse(CI_JOB_REFUSED);
    }
    Ok([
        "run",
        "--locked",
        "--quiet",
        "--package",
        "xtask",
        "--",
        "ci-job",
        name,
    ]
    .map(String::from)
    .to_vec())
}

/// The one denial of a `cargo xtask ci-job <name>` whose name the service does not run.
pub const CI_JOB_REFUSED: &str =
    "cargo xtask ci-job is not admitted for that name: only the jobs the service lists run";

/// The denial of every `cargo xtask ci-job <name>` under `run_env = "sealed"`: a ci-job runs
/// with the operator's [`OPERATOR_ENV`] keys, which a sealed run never has.
pub const CI_JOB_SEALED: &str = "cargo xtask ci-job runs only under run_env = \"operator\": a \
     ci-job needs the operator's HOME, CARGO_HOME and RUSTUP_HOME";

/// The program a `word` run starts: the checkout's own `bin` as the reader resolved it
/// ([`Facts::playwright`]), once the reader looked up that very file and the path lies inside
/// `checkout`. Another file or a path outside is refused, though the reader never gives one: the
/// run must start no program but the lane's own of that name.
fn app_program(
    facts: &Facts,
    checkout: &Path,
    word: &str,
    bin: &'static str,
) -> Result<PathBuf, Denied> {
    match &facts.playwright {
        Ok(found) if found.bin != bin => deny(format!(
            "{word} cannot start: the reader looked up {}, not {bin}",
            found.bin
        )),
        Ok(found) if found.path.starts_with(checkout) => Ok(found.path.clone()),
        Ok(_) => deny(format!(
            "{bin} resolves outside the checkout, the only folder its program may lie in"
        )),
        Err(why) => deny(format!("{word} cannot start: {why}")),
    }
}

/// `playwright test`, then test paths, `--grep` and `--project` only. Every other flag is
/// refused, so a request cannot name another config (`-c`, `--config`), set the workers
/// (`-j`, `--workers`) or reach another subcommand such as `show-report`.
fn check_playwright(args: &[&str]) -> Result<(), Denied> {
    let Some((&"test", rest)) = args.split_first() else {
        return deny("playwright runs only `test`");
    };
    let mut rest = rest.iter();
    while let Some(&arg) = rest.next() {
        if !arg.starts_with('-') {
            continue;
        }
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if arg.starts_with("--") => (name, Some(value)),
            _ => (arg, None),
        };
        if !matches!(name, "--grep" | "--project") {
            return deny(format!("playwright flag {} is not allowed", echo(name)));
        }
        if !is_value(inline.or_else(|| rest.next().copied())) {
            return deny(format!("playwright flag {} needs a value", echo(name)));
        }
    }
    Ok(())
}

/// `run`, then test paths, `--project` and `--shard` only, each flag with its value: the words
/// after a `vitest` run's folder. Every other flag is refused, so a request cannot name another
/// config (`-c`, `--config`), set the workers or the pool (`--maxWorkers`, `--pool`), allow
/// `.only` or start watch mode (`--watch`, or any word but `run`, nothing included).
fn check_vitest(args: &[&str]) -> Result<(), Denied> {
    let Some((&"run", rest)) = args.split_first() else {
        return deny("vitest runs only `run`, never watch mode");
    };
    let mut rest = rest.iter();
    while let Some(&arg) = rest.next() {
        if !arg.starts_with('-') {
            continue;
        }
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if arg.starts_with("--") => (name, Some(value)),
            _ => (arg, None),
        };
        if !matches!(name, "--project" | "--shard") {
            return deny(format!("vitest flag {} is not allowed", echo(name)));
        }
        let value = inline.or_else(|| rest.next().copied());
        if !is_value(value) {
            return deny(format!("vitest flag {} needs a value", echo(name)));
        }
        if name == "--shard" && !value.is_some_and(is_shard) {
            return deny("vitest --shard takes <index>/<count>, from 1 to the count");
        }
    }
    Ok(())
}

/// A shard as vitest takes it: `<index>/<count>`, two whole numbers with the index from 1 to
/// the count.
fn is_shard(value: &str) -> bool {
    let whole = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match value.split_once('/') {
        Some((index, count)) if whole(index) && whole(count) => {
            match (index.parse::<u32>(), count.parse::<u32>()) {
                (Ok(index), Ok(count)) => (1..=count).contains(&index),
                _ => false,
            }
        }
        _ => false,
    }
}

/// A flag's value, inline or separate, is present, non-empty and not itself a flag.
fn is_value(value: Option<&str>) -> bool {
    value.is_some_and(|v| !v.is_empty() && !v.starts_with('-'))
}

/// The child's cleared environment: the reader's run environment and the request's extras, when
/// every one is allowed.
fn child_env(
    extras: &BTreeMap<String, String>,
    job: &JobEnv,
) -> Result<BTreeMap<String, String>, Denied> {
    if let Some(key) = extras.keys().find(|k| !EXTRA_ENV.contains(&k.as_str())) {
        return deny(format!(
            "env key {} is not allowed; only {}",
            echo(key),
            EXTRA_ENV.join(", ")
        ));
    }
    let mut env = job.env.clone();
    env.extend(extras.iter().map(|(k, v)| (k.clone(), v.clone())));
    Ok(env)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heavy_queue::config::tests::GOOD;

    const MAIN: &str = "/repo/main";
    const ADA: &str = "/repo/lanes/wt-ada";
    const BO: &str = "/repo/lanes/wt-bo";
    const GATE: &str = "/repo/lanes/wt-batch3";

    fn config() -> Config {
        Config::parse(GOOD).unwrap()
    }

    fn facts() -> Facts {
        Facts {
            main_checkout: MAIN.into(),
            checkout: Some(ADA.into()),
            worktrees: [MAIN, ADA, BO, GATE].map(PathBuf::from).to_vec(),
            gate_marked: false,
            build_folder: Some("/Volumes/HyllaBuild/hylla-build-wt-ada".into()),
            build_folder_is_dir: true,
            tauri_crates: TAURI_MANIFESTS.iter().map(|(m, _)| (*m, Ok(()))).collect(),
            config_jobs: Ok(cap(6)),
            unreadable: Vec::new(),
            identity_unreadable: false,
            service_env: [
                ("HOME", "/Users/u"),
                ("USER", "u"),
                ("LOGNAME", "u"),
                ("TMPDIR", "/tmp/u"),
                ("LANG", "C"),
                ("SECRET", "s"),
            ]
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .to_vec(),
            job: Ok(job()),
            playwright: found(PLAYWRIGHT_BIN, PathBuf::from(ADA).join(PLAYWRIGHT_BIN)),
            bound: Ok(ADA.into()),
            holder_unproven: None,
            dependency_inputs: Ok(()),
        }
    }

    /// `base` as a reader gives it for a `playwright` run of `request` in `ADA` under `config`:
    /// the run's environment is computed in `app`, where the run starts.
    fn playwright_facts(config: &Config, base: Facts, request: &Request) -> Facts {
        let cwd = PathBuf::from(ADA).join(APP_DIR);
        let job = JobEnv::new(config, request, cwd, &base.service_env);
        Facts {
            job: Ok(job),
            ..base
        }
    }

    /// What a reader gives when it looked up `bin` and reached `path`.
    fn found(bin: &'static str, path: PathBuf) -> Result<AppProgram, String> {
        Ok(AppProgram { bin, path })
    }

    /// `base` as a reader gives it for a bare `knip` run in `ADA` under `config`: the run's
    /// environment is computed in `app`, and the program is the lane's own [`KNIP_BIN`].
    fn knip_facts(config: &Config, base: Facts) -> Facts {
        Facts {
            playwright: found(KNIP_BIN, PathBuf::from(ADA).join(KNIP_BIN)),
            ..playwright_facts(config, base, &request(&["knip"]))
        }
    }

    /// `playwright test` with one test path, a grep and a project: every argument its rule takes.
    const PLAYWRIGHT_OK: [&str; 6] = [
        "playwright",
        "test",
        "e2e/board.spec.ts",
        "--grep",
        "drag",
        "--project=chromium",
    ];

    /// The run environment a reader computes for [`request`]'s run in `ADA`.
    fn job() -> JobEnv {
        let service_env = [
            ("HOME", "/Users/u"),
            ("USER", "u"),
            ("LOGNAME", "u"),
            ("TMPDIR", "/tmp/u"),
            ("LANG", "C"),
            ("SECRET", "s"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()));
        JobEnv::new(&config(), &request(CARGO_OK), ADA.into(), &service_env)
    }

    fn cap(jobs: u32) -> JobsCap {
        JobsCap {
            jobs,
            from: PathBuf::from(".hylla/cargo-build.toml"),
        }
    }

    /// The reason a cap outside 1 to 6 gets: the file, never the value.
    fn not_allowed(why: &str, jobs: u32) {
        assert!(
            why.contains("the jobs value in .hylla/cargo-build.toml is not allowed"),
            "{jobs}: {why}"
        );
        // The fixed text names only the allowed bounds, 1 and 6.
        if ![1, 6].contains(&jobs) {
            assert!(!why.contains(&jobs.to_string()), "{jobs}: {why}");
        }
    }

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| a.to_string()).collect()
    }

    /// The request of the lane `wt-ada`, whose holder the service sets to that folder name.
    fn request(argv: &[&str]) -> Request {
        Request {
            holder: "wt-ada".into(),
            key: "build-1".into(),
            checkout: ADA.into(),
            argv: argv.iter().map(|a| a.to_string()).collect(),
            env: BTreeMap::new(),
        }
    }

    const CARGO_OK: &[&str] = &["cargo", "test", "--locked", "-p", "hylla-work"];

    fn denied(config: &Config, request: &Request, facts: &Facts) -> String {
        match check(config, request, facts) {
            Ok(admitted) => panic!("admitted {admitted:?}"),
            Err(denied) => denied.reason,
        }
    }

    fn denied_argv(argv: &[&str]) -> String {
        denied(&config(), &request(argv), &facts())
    }

    #[test]
    fn cargo_test_is_admitted_with_the_config_program_and_the_checkout_cwd() {
        let admitted = check(&config(), &request(CARGO_OK), &facts()).unwrap();
        assert_eq!(admitted.program, PathBuf::from("/opt/cargo/bin/cargo"));
        assert_eq!(admitted.args, ["test", "--locked", "-p", "hylla-work"]);
        assert_eq!(admitted.cwd, PathBuf::from(ADA));
    }

    #[test]
    fn cargo_nextest_run_with_a_filter_and_test_names_is_admitted() {
        let argv = [
            "cargo",
            "nextest",
            "run",
            "--locked",
            "--workspace",
            "-E",
            "test(foo)",
            "--no-fail-fast",
            "--",
            "some_test",
        ];
        assert!(check(&config(), &request(&argv), &facts()).is_ok());
    }

    #[test]
    fn cargo_nextest_run_that_ignores_the_default_filter_is_admitted() {
        let argv = [
            "cargo",
            "nextest",
            "run",
            "--locked",
            "-p",
            "xtask",
            "--ignore-default-filter",
            "-E",
            "test(foo)",
        ];
        let admitted = match check(&config(), &request(&argv), &facts()) {
            Ok(admitted) => admitted,
            Err(denied) => panic!("{denied:?}"),
        };
        assert_eq!(admitted.args, strings(&argv[1..]));
    }

    #[test]
    fn the_default_filter_flag_is_nextest_only_takes_no_value_and_admits_no_neighbour() {
        let why = denied_argv(&["cargo", "test", "--locked", "--ignore-default-filter"]);
        assert!(
            why.contains(r#"flag "--ignore-default-filter" is not allowed"#),
            "{why}"
        );
        let why = denied_argv(&[
            "cargo",
            "nextest",
            "run",
            "--locked",
            "--ignore-default-filter=x",
        ]);
        assert!(why.contains("takes no value"), "{why}");
        let why = denied_argv(&["cargo", "test", "--locked", "--run-ignored", "all"]);
        assert!(
            why.contains(r#"flag "--run-ignored" is not allowed"#),
            "{why}"
        );
    }

    #[test]
    fn nextest_output_and_ignored_flags_are_admitted_in_both_forms() {
        let separate = [
            "cargo",
            "nextest",
            "run",
            "--locked",
            "--success-output",
            "immediate-final",
            "--failure-output",
            "never",
            "--run-ignored",
            "only",
            "--no-capture",
            "one_test",
        ];
        let inline = [
            "cargo",
            "nextest",
            "run",
            "--locked",
            "--success-output=final",
            "--failure-output=immediate",
            "--run-ignored=all",
            "one_test",
        ];
        for argv in [&separate[..], &inline[..]] {
            let admitted = match check(&config(), &request(argv), &facts()) {
                Ok(admitted) => admitted,
                Err(denied) => panic!("{denied:?}"),
            };
            assert_eq!(admitted.args, strings(&argv[1..]));
        }
    }

    #[test]
    fn run_ignored_only_or_all_needs_a_filter_and_no_tauri_crate() {
        let ok = check(
            &config(),
            &request(&[
                "cargo",
                "nextest",
                "run",
                "--locked",
                "-p",
                "hylla-work",
                "--run-ignored",
                "only",
                "one_test",
            ]),
            &facts(),
        );
        assert!(ok.is_ok(), "{ok:?}");
        let ok = check(
            &config(),
            &request(&[
                "cargo",
                "nextest",
                "run",
                "--locked",
                "--run-ignored=all",
                "-E",
                "test(one)",
            ]),
            &facts(),
        );
        assert!(ok.is_ok(), "{ok:?}");
        let ok = check(
            &config(),
            &request(&[
                "cargo",
                "nextest",
                "run",
                "--locked",
                "--workspace",
                "--run-ignored",
                "default",
            ]),
            &facts(),
        );
        assert!(ok.is_ok(), "{ok:?}");
        let why = denied_argv(&[
            "cargo",
            "nextest",
            "run",
            "--locked",
            "--workspace",
            "--run-ignored",
            "all",
        ]);
        assert!(why.contains("needs a test filter"), "{why}");
        let manifest = TAURI_MANIFESTS[0].0;
        let why = denied_argv(&[
            "cargo",
            "nextest",
            "run",
            "--locked",
            "--run-ignored",
            "only",
            "--manifest-path",
            manifest,
            "one_test",
        ]);
        assert!(why.contains("not allowed for a Tauri crate"), "{why}");
    }

    #[test]
    fn run_ignored_after_the_double_dash_is_refused_for_nextest() {
        let why = denied_argv(&[
            "cargo",
            "nextest",
            "run",
            "--locked",
            "--",
            "--run-ignored",
            "all",
        ]);
        assert!(why.contains("test-binary flag"), "{why}");
    }

    #[test]
    fn a_wrong_nextest_output_or_ignored_value_is_refused_naming_the_allowed_values() {
        let cases = [
            (
                "--success-output",
                "loud",
                "immediate, immediate-final, final, never",
            ),
            (
                "--failure-output",
                "always",
                "immediate, immediate-final, final, never",
            ),
            ("--run-ignored", "ignored-only", "default, only, all"),
        ];
        for (flag, wrong, allowed) in cases {
            for argv in [
                vec!["cargo", "nextest", "run", "--locked", flag, wrong],
                vec![
                    "cargo",
                    "nextest",
                    "run",
                    "--locked",
                    &format!("{flag}={wrong}"),
                ],
            ] {
                let why = denied_argv(&argv);
                assert!(why.contains(&format!("takes only {allowed}")), "{why}");
            }
        }
    }

    #[test]
    fn the_nextest_output_flags_are_denied_outside_nextest_and_no_capture_takes_no_value() {
        for flag in [
            "--success-output",
            "--failure-output",
            "--run-ignored",
            "--no-capture",
        ] {
            let why = denied_argv(&["cargo", "test", "--locked", flag]);
            assert!(why.contains("is not allowed"), "{flag}: {why}");
        }
        let why = denied_argv(&["cargo", "nextest", "run", "--locked", "--no-capture=1"]);
        assert!(why.contains("takes no value"), "{why}");
        let why = denied_argv(&["cargo", "nextest", "run", "--locked", "--run-ignored"]);
        assert!(why.contains("needs a value"), "{why}");
    }

    #[test]
    fn cargo_build_with_inline_flag_values_is_admitted() {
        let argv = [
            "cargo",
            "build",
            "--locked",
            "--package=xtask",
            "--features=a,b",
            "--release",
        ];
        assert!(check(&config(), &request(&argv), &facts()).is_ok());
    }

    /// The argv the service itself writes for a listed ci-job: the outer cargo runs locked.
    fn ci_job_args(job: &str) -> Vec<String> {
        strings(&[
            "run",
            "--locked",
            "--quiet",
            "--package",
            "xtask",
            "--",
            "ci-job",
            job,
        ])
    }

    #[test]
    fn a_listed_ci_job_under_operator_runs_the_services_own_locked_argv() {
        let request = request(&["cargo", "xtask", "ci-job", "lint"]);
        let admitted = match check(&operator_config(), &request, &operator_facts()) {
            Ok(admitted) => admitted,
            Err(denied) => panic!("{denied:?}"),
        };
        assert_eq!(admitted.program, operator_config().cargo);
        assert_eq!(admitted.args, ci_job_args("lint"));
        assert_eq!(admitted.cwd, PathBuf::from(ADA));
        // What runs is what was admitted.
        let command = admitted.command();
        let ran: Vec<String> = command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(ran, admitted.args);
    }

    #[test]
    fn only_a_run_on_a_tauri_manifest_is_marked_a_tauri_run() {
        let plain = request(&["cargo", "check", "--locked", "-p", "xtask"]);
        match check(&config(), &plain, &facts()) {
            Ok(admitted) => assert!(!admitted.tauri),
            Err(denied) => panic!("{denied:?}"),
        }
        assert!(!admitted_ci_job(&operator_facts()).tauri);
    }

    /// A listed ci-job's run, admitted under operator.
    fn admitted_ci_job(facts: &Facts) -> Admitted {
        let request = request(&["cargo", "xtask", "ci-job", "lint"]);
        match check(&operator_config(), &request, facts) {
            Ok(admitted) => admitted,
            Err(denied) => panic!("{denied:?}"),
        }
    }

    #[test]
    fn an_admitted_ci_job_builds_in_the_lanes_own_build_folder() {
        let facts = operator_facts();
        let mut env = admitted_ci_job(&facts).env;
        assert_eq!(
            env.remove(TARGET_DIR_ENV).map(PathBuf::from),
            facts.build_folder.clone()
        );
        assert_eq!(
            env.remove(SCRATCH_ROOT_ENV).as_deref(),
            Some("/Volumes/HyllaBuild")
        );
        // Nothing else is added to the environment the reader checked.
        assert_eq!(env, facts.job.unwrap().env);
    }

    #[test]
    fn a_plain_cargo_run_gets_no_cargo_target_dir() {
        let sealed = check(&config(), &request(CARGO_OK), &facts()).unwrap();
        let operator = check(&operator_config(), &request(CARGO_OK), &operator_facts()).unwrap();
        for admitted in [sealed, operator] {
            assert!(
                !admitted.env.contains_key(TARGET_DIR_ENV),
                "{:?}",
                admitted.env
            );
        }
    }

    /// The service alone names a ci-job's build folder: the request may not, even with the
    /// value the service would set.
    #[test]
    fn a_ci_job_request_cannot_set_its_build_or_scratch_keys() {
        let own = own_build_folder(&operator_config().disk, Path::new(ADA)).unwrap();
        for key in [
            TARGET_DIR_ENV,
            "CASCADE_SCRATCH_ROOT",
            "XTASK_VITEST_WORKERS",
        ] {
            let mut req = request(&["cargo", "xtask", "ci-job", "lint"]);
            req.env.insert(key.into(), own.display().to_string());
            let why = denied(&operator_config(), &req, &operator_facts());
            assert!(why.contains("is not allowed; only"), "{key}: {why}");
        }
    }

    /// The reader's environment for a ci-job is still exactly [`JobEnv::new`]'s: the build
    /// folder key, or any other, put there is refused at submit and at the dispatch recheck.
    #[test]
    fn a_ci_jobs_reader_env_with_an_extra_key_is_refused() {
        let own = own_build_folder(&operator_config().disk, Path::new(ADA)).unwrap();
        for (key, value) in [
            (TARGET_DIR_ENV, own.display().to_string()),
            ("CASCADE_SCRATCH_ROOT", "/Volumes/HyllaBuild".to_string()),
            ("SECRET", "s".to_string()),
        ] {
            let mut facts = operator_facts();
            if let Ok(job) = facts.job.as_mut() {
                job.env.insert(key.into(), value);
            }
            let req = request(&["cargo", "xtask", "ci-job", "lint"]);
            assert_eq!(
                denied(&operator_config(), &req, &facts),
                OPERATOR_ENV_DIFFERS,
                "{key}"
            );
        }
    }

    /// The config's list is the only way in: a name that is not on it never reaches the
    /// service's own argv, however odd.
    #[test]
    fn an_odd_ci_job_name_under_operator_is_refused_as_unlisted() {
        for job in ["--help", "lint;x", "", "lint x"] {
            let denied = ci_job_denial(&operator_config(), &operator_facts(), job);
            assert_eq!(denied.reason, CI_JOB_REFUSED, "{job:?}");
            assert_eq!(
                denied.detail.as_deref(),
                Some("on the config's ci_jobs list: false"),
                "{job:?}"
            );
        }
    }

    #[test]
    fn a_ci_job_under_sealed_is_refused_with_the_sealed_reason_listed_or_not() {
        for (job, listed) in [("lint", true), ("changed", false), ("frontend-unit", false)] {
            let denied = ci_job_denial(&config(), &facts(), job);
            assert_eq!(denied.reason, CI_JOB_SEALED, "{job}");
            assert_eq!(
                denied.detail,
                Some(format!("on the config's ci_jobs list: {listed}")),
                "{job}"
            );
        }
    }

    /// The config's list decides nothing the requester hears beyond admission; only the audit
    /// detail says whether the name is on it.
    fn ci_job_denial(config: &Config, facts: &Facts, job: &str) -> Denied {
        check(config, &request(&["cargo", "xtask", "ci-job", job]), facts).unwrap_err()
    }

    #[test]
    fn playwright_test_is_admitted_as_the_lanes_own_program_in_app_with_the_services_workers() {
        for config in [config(), operator_config()] {
            let base = match config.run_env {
                RunEnv::Sealed => facts(),
                RunEnv::Operator => operator_facts(),
            };
            let req = request(&PLAYWRIGHT_OK);
            let facts = playwright_facts(&config, base, &req);
            let admitted = check(&config, &req, &facts).unwrap();
            // The lane's own program, never one the config's node_bin names.
            assert_eq!(admitted.program, PathBuf::from(ADA).join(PLAYWRIGHT_BIN));
            assert_ne!(admitted.program, config.node_bin.join("playwright"));
            assert_eq!(admitted.args, strings(&PLAYWRIGHT_OK[1..]));
            assert_eq!(admitted.cwd, PathBuf::from(ADA).join(APP_DIR));
            assert_eq!(admitted.jobs, cap(6));
            assert!(!admitted.tauri);
            let mut env = admitted.env;
            assert_eq!(env.remove(PLAYWRIGHT_WORKERS_ENV).as_deref(), Some("4"));
            assert_eq!(
                env.remove(SCRATCH_ROOT_ENV).as_deref(),
                Some("/Volumes/HyllaBuild")
            );
            // Nothing else is added to the environment the reader checked.
            assert_eq!(env, facts.job.unwrap().env, "{:?}", config.run_env);
        }
    }

    /// The program is the one the reader proved inside the request's own checkout: a reader that
    /// found none, or a path in any other folder, starts nothing.
    #[test]
    fn a_playwright_program_the_reader_did_not_prove_inside_the_checkout_is_refused() {
        let req = request(&PLAYWRIGHT_OK);
        let missing = format!("{PLAYWRIGHT_BIN} in the checkout is missing");
        let mut facts = playwright_facts(&config(), facts(), &req);
        facts.playwright = Err(missing.clone());
        let why = denied(&config(), &req, &facts);
        assert_eq!(why, format!("playwright cannot start: {missing}"));
        // A reader that looked up knip's program for a playwright request starts nothing.
        facts.playwright = found(KNIP_BIN, PathBuf::from(ADA).join(KNIP_BIN));
        let why = denied(&config(), &req, &facts);
        assert!(
            why.contains("looked up app/node_modules/.bin/knip"),
            "{why}"
        );
        for outside in [
            "/opt/node/bin/playwright".to_string(),
            format!("{BO}/{PLAYWRIGHT_BIN}"),
            format!("{ADA}-x/{PLAYWRIGHT_BIN}"),
            format!("{MAIN}/{PLAYWRIGHT_BIN}"),
        ] {
            facts.playwright = found(PLAYWRIGHT_BIN, outside.clone().into());
            let why = denied(&config(), &req, &facts);
            assert!(
                why.contains("resolves outside the checkout"),
                "{outside}: {why}"
            );
        }
    }

    /// The run starts in `app` only: a reader whose environment was computed in the checkout
    /// itself proved nothing for it.
    #[test]
    fn a_playwright_run_read_for_another_folder_than_app_is_refused() {
        let why = denied(&config(), &request(&PLAYWRIGHT_OK), &facts());
        assert!(
            why.contains("the folder its cargo config was read from"),
            "{why}"
        );
    }

    /// Only the service sets the worker count: a request may not, at any value, a reader that put
    /// it in the run's environment is refused, and the service's own value never reaches the run.
    #[test]
    fn the_playwright_worker_count_is_the_services_alone() {
        for value in ["12", "4"] {
            let mut req = request(&PLAYWRIGHT_OK);
            req.env.insert(PLAYWRIGHT_WORKERS_ENV.into(), value.into());
            let read = playwright_facts(&config(), facts(), &req);
            let why = denied(&config(), &req, &read);
            assert!(
                why.starts_with("env key \"PLAYWRIGHT_WORKERS\" is not allowed"),
                "{value}: {why}"
            );
        }

        let req = request(&PLAYWRIGHT_OK);
        let mut read = playwright_facts(&config(), facts(), &req);
        let job = read.job.as_mut().unwrap();
        job.env.insert(PLAYWRIGHT_WORKERS_ENV.into(), "12".into());
        assert_eq!(denied(&config(), &req, &read), SEALED_ENV_DIFFERS);

        let mut base = facts_with_service_key(PLAYWRIGHT_WORKERS_ENV, "12");
        base = playwright_facts(&config(), base, &req);
        let admitted = check(&config(), &req, &base).unwrap();
        assert_eq!(admitted.env[PLAYWRIGHT_WORKERS_ENV], "4");

        // No other run gets the key.
        let admitted = check(&config(), &request(CARGO_OK), &facts()).unwrap();
        assert!(!admitted.env.contains_key(PLAYWRIGHT_WORKERS_ENV));
    }

    /// `base` as a reader gives it for a `vitest` run of `request` in `ADA`'s `dir` under
    /// `config`: the run's environment is computed in that folder, and the program is that
    /// folder's own [`VITEST_BINS`] file.
    fn vitest_facts(config: &Config, base: Facts, request: &Request, dir: &str) -> Facts {
        let (_, bin) = *VITEST_BINS.iter().find(|(d, _)| *d == dir).unwrap();
        let cwd = PathBuf::from(ADA).join(dir);
        let job = JobEnv::new(config, request, cwd, &base.service_env);
        Facts {
            job: Ok(job),
            playwright: found(bin, PathBuf::from(ADA).join(bin)),
            ..base
        }
    }

    /// `vitest <dir> run` with one test path, a project and a shard: every argument its rule
    /// takes.
    fn vitest_ok(dir: &str) -> Vec<&str> {
        vec![
            "vitest",
            dir,
            "run",
            "src/board.test.ts",
            "--project",
            "unit",
            "--shard",
            "2/3",
        ]
    }

    /// The denial of `vitest app` with `args` after it, read for `app`.
    fn vitest_denied(args: &[&str]) -> String {
        let argv: Vec<&str> = ["vitest", APP_DIR].iter().chain(args).copied().collect();
        let req = request(&argv);
        denied(
            &config(),
            &req,
            &vitest_facts(&config(), facts(), &req, APP_DIR),
        )
    }

    #[test]
    fn vitest_run_is_admitted_in_its_folder_as_its_own_program_with_the_services_workers() {
        for config in [config(), operator_config()] {
            for (dir, bin) in VITEST_BINS {
                let base = match config.run_env {
                    RunEnv::Sealed => facts(),
                    RunEnv::Operator => operator_facts(),
                };
                let argv = vitest_ok(dir);
                let req = request(&argv);
                let facts = vitest_facts(&config, base, &req, dir);
                let admitted = check(&config, &req, &facts).unwrap();
                // The folder's own program, never one the config's node_bin names.
                assert_eq!(admitted.program, PathBuf::from(ADA).join(bin));
                assert!(!admitted.program.starts_with(&config.node_bin));
                // The folder word is the service's; vitest gets the rest and the no-only flag.
                let mut args = strings(&argv[2..]);
                args.push(VITEST_NO_ONLY.into());
                assert_eq!(admitted.args, args, "{dir}");
                assert_eq!(admitted.cwd, PathBuf::from(ADA).join(dir));
                assert_eq!(admitted.jobs, cap(6));
                assert!(!admitted.tauri);
                let mut env = admitted.env;
                assert_eq!(env.remove(VITEST_WORKERS_ENV).as_deref(), Some("4"));
                assert_eq!(
                    env.remove(SCRATCH_ROOT_ENV).as_deref(),
                    Some("/Volumes/HyllaBuild")
                );
                // Nothing else is added to the environment the reader checked.
                assert_eq!(env, facts.job.unwrap().env, "{dir} {:?}", config.run_env);
            }
        }
        // A plain `run` and the inline flag forms are admitted too.
        for args in [
            &["run"][..],
            &["run", "--project=unit", "--shard=1/1", "a.test.ts"],
        ] {
            let argv: Vec<&str> = ["vitest", MOBILE_DIR].iter().chain(args).copied().collect();
            let req = request(&argv);
            let facts = vitest_facts(&config(), facts(), &req, MOBILE_DIR);
            let admitted = check(&config(), &req, &facts).unwrap();
            assert_eq!(
                admitted.args.last().map(String::as_str),
                Some(VITEST_NO_ONLY)
            );
            assert_eq!(admitted.args.len(), args.len() + 1, "{args:?}");
        }
    }

    #[test]
    fn vitest_worker_config_pool_only_and_watch_flags_are_refused() {
        for flag in [
            &["--maxWorkers", "2"][..],
            &["--maxWorkers=2"],
            &["--minWorkers", "1"],
            &["--watch"],
            &["-w"],
            &["--config", "x.ts"],
            &["--config=x.ts"],
            &["-c", "x.ts"],
            &["--pool", "threads"],
            &["--pool=forks"],
            &["--poolOptions.threads.maxThreads=12"],
            &["--fileParallelism"],
            &["--allowOnly"],
            &["--allowOnly=true"],
            &["--root", "/"],
            &["--dir", "."],
            &["--update"],
            &["-u"],
            &["--reporter=json"],
            &["--"],
        ] {
            let args: Vec<&str> = ["run"].iter().chain(flag).copied().collect();
            let why = vitest_denied(&args);
            assert!(why.starts_with("vitest flag "), "{flag:?}: {why}");
            assert!(why.contains("is not allowed"), "{flag:?}: {why}");
        }
        for tail in [
            &["--project"][..],
            &["--project", ""],
            &["--project", "--watch"],
            &["--project="],
            &["--shard"],
            &["--shard", "-1/2"],
        ] {
            let args: Vec<&str> = ["run"].iter().chain(tail).copied().collect();
            let why = vitest_denied(&args);
            assert!(why.ends_with("needs a value"), "{tail:?}: {why}");
        }
        for shard in [
            "0/2",
            "3/2",
            "1/0",
            "a/b",
            "1",
            "1/2/3",
            "+1/2",
            "1 /2",
            "99999999999/1",
        ] {
            let why = vitest_denied(&["run", "--shard", shard]);
            assert!(why.starts_with("vitest --shard takes"), "{shard}: {why}");
            let inline = format!("--shard={shard}");
            let why = vitest_denied(&["run", &inline]);
            assert!(why.starts_with("vitest --shard takes"), "{inline}: {why}");
        }
        // Anything but `run` first, nothing included, is watch mode or another command.
        for args in [
            &[][..],
            &["watch"],
            &["dev"],
            &["bench"],
            &["related", "src/a.ts"],
            &["list"],
            &["--watch"],
            &["src/a.test.ts"],
        ] {
            let why = vitest_denied(args);
            assert!(why.contains("runs only `run`"), "{args:?}: {why}");
        }
    }

    /// The folder comes first and is exactly `app` or `mobile`: a bare `vitest` (watch mode in
    /// the checkout), `vitest run` or any other spelling of a folder is refused.
    #[test]
    fn a_vitest_run_without_its_exact_folder_is_refused() {
        let bare = denied_argv(&["vitest"]);
        assert!(
            bare.starts_with("vitest folder none is not allowed"),
            "{bare}"
        );
        for folder in [
            "run", "src", "app/", "./app", "../app", "App", "mobile/", "", "/repo",
        ] {
            let why = denied_argv(&["vitest", folder, "run"]);
            assert!(why.starts_with("vitest folder "), "{folder:?}: {why}");
            assert!(why.contains("is not allowed"), "{folder:?}: {why}");
            assert_eq!(app_program_bin(&strings(&["vitest", folder, "run"])), None);
            assert_eq!(
                run_cwd(Path::new(ADA), &strings(&["vitest", folder, "run"])),
                PathBuf::from(ADA)
            );
        }
    }

    /// The program is the one the reader proved inside the request's own checkout, for the
    /// folder the request names: a reader that found none, looked up another file, or reached a
    /// path in any other folder, starts nothing.
    #[test]
    fn a_vitest_program_the_reader_did_not_prove_inside_the_checkout_is_refused() {
        let [(_, app_bin), (_, mobile_bin)] = VITEST_BINS;
        let argv = vitest_ok(APP_DIR);
        let req = request(&argv);
        let mut facts = vitest_facts(&config(), facts(), &req, APP_DIR);
        let missing = format!("{app_bin} in the checkout is missing");
        facts.playwright = Err(missing.clone());
        assert_eq!(
            denied(&config(), &req, &facts),
            format!("vitest cannot start: {missing}")
        );
        // A reader that looked up mobile's vitest or playwright for an app run starts nothing.
        for other in [mobile_bin, PLAYWRIGHT_BIN, KNIP_BIN] {
            facts.playwright = found(other, PathBuf::from(ADA).join(other));
            let why = denied(&config(), &req, &facts);
            assert!(
                why.contains(&format!("looked up {other}")),
                "{other}: {why}"
            );
        }
        for outside in [
            "/opt/node/bin/vitest".to_string(),
            format!("{BO}/{app_bin}"),
            format!("{ADA}-x/{app_bin}"),
            format!("{MAIN}/{app_bin}"),
        ] {
            facts.playwright = found(app_bin, outside.clone().into());
            let why = denied(&config(), &req, &facts);
            assert!(
                why.contains("resolves outside the checkout"),
                "{outside}: {why}"
            );
        }
        // And a mobile run whose reader looked up app's vitest starts nothing.
        let argv = vitest_ok(MOBILE_DIR);
        let req = request(&argv);
        let mut facts = vitest_facts(&config(), self::facts(), &req, MOBILE_DIR);
        facts.playwright = found(app_bin, PathBuf::from(ADA).join(app_bin));
        let why = denied(&config(), &req, &facts);
        assert!(why.contains(&format!("looked up {app_bin}")), "{why}");
    }

    /// The run starts in the folder it names only: a reader whose environment was computed in the
    /// checkout itself or in the other folder proved nothing for it.
    #[test]
    fn a_vitest_run_read_for_another_folder_than_its_own_is_refused() {
        let [(_, app_bin), (_, mobile_bin)] = VITEST_BINS;
        let argv = vitest_ok(MOBILE_DIR);
        let req = request(&argv);
        let read_in_app = Facts {
            playwright: found(mobile_bin, PathBuf::from(ADA).join(mobile_bin)),
            ..vitest_facts(&config(), facts(), &req, APP_DIR)
        };
        let why = denied(&config(), &req, &read_in_app);
        assert!(
            why.contains("the folder its cargo config was read from"),
            "{why}"
        );
        let argv = vitest_ok(APP_DIR);
        let req = request(&argv);
        let read_in_checkout = Facts {
            playwright: found(app_bin, PathBuf::from(ADA).join(app_bin)),
            ..facts()
        };
        let why = denied(&config(), &req, &read_in_checkout);
        assert!(
            why.contains("the folder its cargo config was read from"),
            "{why}"
        );
    }

    /// Only the service sets the worker count: a request may not, at any value, a reader that put
    /// it in the run's environment is refused, and the service's own value never reaches the run.
    #[test]
    fn the_vitest_worker_count_is_the_services_alone() {
        let argv = vitest_ok(APP_DIR);
        for value in ["12", "4", "100%"] {
            let mut req = request(&argv);
            req.env.insert(VITEST_WORKERS_ENV.into(), value.into());
            let read = vitest_facts(&config(), facts(), &req, APP_DIR);
            let why = denied(&config(), &req, &read);
            assert!(
                why.starts_with("env key \"XTASK_VITEST_WORKERS\" is not allowed"),
                "{value}: {why}"
            );
        }

        let req = request(&argv);
        let mut read = vitest_facts(&config(), facts(), &req, APP_DIR);
        let job = read.job.as_mut().unwrap();
        job.env.insert(VITEST_WORKERS_ENV.into(), "12".into());
        assert_eq!(denied(&config(), &req, &read), SEALED_ENV_DIFFERS);

        for config in [config(), operator_config()] {
            let mut base = match config.run_env {
                RunEnv::Sealed => facts(),
                RunEnv::Operator => operator_facts(),
            };
            base.service_env
                .push((VITEST_WORKERS_ENV.into(), "100%".into()));
            let read = vitest_facts(&config, base, &req, APP_DIR);
            let admitted = check(&config, &req, &read).unwrap();
            assert_eq!(
                admitted.env[VITEST_WORKERS_ENV], "4",
                "{:?}",
                config.run_env
            );
            assert!(!admitted.env.contains_key(PLAYWRIGHT_WORKERS_ENV));
        }

        // No other run gets the key.
        let admitted = check(&config(), &request(CARGO_OK), &facts()).unwrap();
        assert!(!admitted.env.contains_key(VITEST_WORKERS_ENV));
        let req = request(&PLAYWRIGHT_OK);
        let admitted = check(&config(), &req, &playwright_facts(&config(), facts(), &req)).unwrap();
        assert!(!admitted.env.contains_key(VITEST_WORKERS_ENV));
    }

    /// [`facts`] with `key` set to `value` in the service's own environment.
    fn facts_with_service_key(key: &str, value: &str) -> Facts {
        let mut facts = facts();
        facts.service_env.push((key.into(), value.into()));
        facts
    }

    #[test]
    fn bare_knip_is_admitted_as_the_lanes_own_program_in_app() {
        for config in [config(), operator_config()] {
            let base = match config.run_env {
                RunEnv::Sealed => facts(),
                RunEnv::Operator => operator_facts(),
            };
            let req = request(&["knip"]);
            let admitted = check(&config, &req, &knip_facts(&config, base)).unwrap();
            assert_eq!(admitted.program, PathBuf::from(ADA).join(KNIP_BIN));
            // The lane's own program, never one the config's node_bin names.
            assert!(!admitted.program.starts_with(&config.node_bin));
            assert!(admitted.args.is_empty(), "{:?}", admitted.args);
            assert_eq!(admitted.cwd, PathBuf::from(ADA).join(APP_DIR));
            assert_eq!(admitted.jobs, cap(6));
            assert!(!admitted.tauri);
            assert!(!admitted.env.contains_key(PLAYWRIGHT_WORKERS_ENV));
            assert!(!admitted.env.contains_key(TARGET_DIR_ENV));
        }
    }

    #[test]
    fn a_knip_program_the_reader_did_not_prove_inside_the_checkout_is_refused() {
        let req = request(&["knip"]);
        let mut facts = knip_facts(&config(), facts());
        let missing = format!("{KNIP_BIN} in the checkout is missing");
        facts.playwright = Err(missing.clone());
        assert_eq!(
            denied(&config(), &req, &facts),
            format!("knip cannot start: {missing}")
        );
        // A reader that looked up playwright's program for a knip request starts nothing.
        facts.playwright = found(PLAYWRIGHT_BIN, PathBuf::from(ADA).join(PLAYWRIGHT_BIN));
        let why = denied(&config(), &req, &facts);
        assert!(
            why.contains("looked up app/node_modules/.bin/playwright"),
            "{why}"
        );
        for outside in [
            "/opt/node/bin/knip".to_string(),
            format!("{BO}/{KNIP_BIN}"),
            format!("{ADA}-x/{KNIP_BIN}"),
            format!("{MAIN}/{KNIP_BIN}"),
        ] {
            facts.playwright = found(KNIP_BIN, outside.clone().into());
            let why = denied(&config(), &req, &facts);
            assert!(
                why.contains("resolves outside the checkout"),
                "{outside}: {why}"
            );
        }
    }

    /// The run starts in `app` only: a reader whose environment was computed in the checkout
    /// itself proved nothing for it.
    #[test]
    fn a_knip_run_read_for_another_folder_than_app_is_refused() {
        let facts = Facts {
            playwright: found(KNIP_BIN, PathBuf::from(ADA).join(KNIP_BIN)),
            ..facts()
        };
        let why = denied(&config(), &request(&["knip"]), &facts);
        assert!(
            why.contains("the folder its cargo config was read from"),
            "{why}"
        );
    }

    /// knip still keeps the checkout's cap and every jobs rule, though it compiles nothing.
    #[test]
    fn a_knip_run_keeps_the_checkouts_cap_and_refuses_a_jobs_override() {
        let req = request(&["knip"]);
        let mut read = knip_facts(&config(), facts());
        read.config_jobs = Ok(cap(7));
        not_allowed(&denied(&config(), &req, &read), 7);
        read.config_jobs = Err("x is missing".into());
        let why = denied(&config(), &req, &read);
        // The build folder check, which needs the cap too, names the missing cap first.
        assert!(
            why.contains("no capped build folder") && why.contains("x is missing"),
            "{why}"
        );
        let read = knip_facts(&config(), facts_with_service_key(JOBS_ENV, "6"));
        let why = denied(&config(), &req, &read);
        assert!(why.contains("setting jobs outside"), "{why}");
        let mut with_env = request(&["knip"]);
        with_env.env.insert(JOBS_ENV.into(), "6".into());
        let read = knip_facts(&config(), facts());
        let why = denied(&config(), &with_env, &read);
        assert!(why.contains("is not allowed"), "{why}");
    }

    #[test]
    fn the_child_env_is_cleared_to_base_keys_config_path_owned_homes_and_allowed_extras() {
        let mut req = request(CARGO_OK);
        req.env.insert("RUST_BACKTRACE".into(), "1".into());
        let admitted = check(&config(), &req, &facts()).unwrap();
        let env = &admitted.env;
        let keys: Vec<&str> = env.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "CARGO_HOME",
                "CARGO_NET_OFFLINE",
                "CASCADE_SCRATCH_ROOT",
                "HOME",
                "LANG",
                "LOGNAME",
                "PATH",
                "RUST_BACKTRACE",
                "TMPDIR",
                "USER"
            ]
        );
        let home = RunHome::of(&config().state_dir, "wt-ada", "build-1");
        assert_eq!(admitted.home, home);
        assert_eq!(env["HOME"], home.home().display().to_string());
        assert_eq!(env["CARGO_HOME"], home.cargo_home().display().to_string());
        assert_eq!(env["TMPDIR"], home.tmp().display().to_string());
        assert!(
            !env.values().any(|v| v == "/tmp/u"),
            "the service's TMPDIR never reaches the run: {env:?}"
        );
        assert_eq!(env["CARGO_NET_OFFLINE"], "true");
        assert_eq!(env[SCRATCH_ROOT_ENV], "/Volumes/HyllaBuild");
        assert_eq!(env["PATH"], config().path);
        assert!(
            !env.values().any(|v| v.contains("/Users/u")),
            "the service's HOME never reaches the run: {env:?}"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_request_never_names_the_run_token_and_the_service_never_passes_it_on() {
        use crate::heavy_queue::command_runner::RUN_TOKEN_ENV;
        let mut req = request(CARGO_OK);
        req.env.insert(RUN_TOKEN_ENV.into(), "copied".into());
        let denied = check(&config(), &req, &facts()).unwrap_err();
        assert!(denied.reason.contains("is not allowed"), "{denied:?}");
        for keys in [&EXTRA_ENV[..], &BASE_ENV[..], &OPERATOR_ENV[..]] {
            assert!(!keys.contains(&RUN_TOKEN_ENV), "{keys:?}");
        }
    }

    #[test]
    fn a_run_home_is_under_the_state_dir_and_a_dot_key_stays_a_plain_name() {
        let state = Path::new("/state");
        for key in [".", "..", "k1"] {
            let home = RunHome::of(state, "ada", key);
            let named = state.join("homes/ada").join(format!("key-{key}"));
            assert_eq!(home.root, named);
            assert!(home.cargo_home().starts_with(&home.root));
            assert!(home.home().starts_with(&home.root));
            assert!(home.tmp().starts_with(&home.root));
        }
    }

    #[test]
    fn a_job_with_no_verified_offline_inputs_is_not_qualified() {
        let mut facts = facts();
        facts.dependency_inputs = Err(NO_OFFLINE_INPUTS.into());
        let why = denied(&config(), &request(CARGO_OK), &facts);
        assert_eq!(
            why,
            format!("the job is not qualified to run: {NO_OFFLINE_INPUTS}")
        );
    }

    #[test]
    fn a_run_env_other_than_the_one_the_reader_must_compute_is_denied() {
        let mut facts = facts();
        facts.job = Err("the checkout does not resolve".into());
        let why = denied(&config(), &request(CARGO_OK), &facts);
        assert!(why.contains("no controlled run environment"), "{why}");

        let mut facts = self::facts();
        facts.job.as_mut().unwrap().cwd = PathBuf::from(ADA).join("app");
        let why = denied(&config(), &request(CARGO_OK), &facts);
        assert!(
            why.contains("the folder its cargo config was read from"),
            "{why}"
        );

        for (key, value) in [
            ("HOME", "/Users/u"),
            ("CARGO_HOME", "/Users/u/.cargo"),
            ("CARGO_NET_OFFLINE", "false"),
            ("TMPDIR", "/tmp/u"),
            ("SECRET", "s"),
        ] {
            let mut facts = self::facts();
            facts
                .job
                .as_mut()
                .unwrap()
                .env
                .insert(key.into(), value.into());
            let why = denied(&config(), &request(CARGO_OK), &facts);
            assert!(why.contains("owned CARGO_HOME"), "{key}: {why}");
        }

        let mut facts = self::facts();
        facts.job.as_mut().unwrap().home =
            RunHome::of(Path::new("/elsewhere"), "wt-ada", "build-1");
        let why = denied(&config(), &request(CARGO_OK), &facts);
        assert!(why.contains("owned CARGO_HOME"), "{why}");
    }

    #[test]
    fn frozen_or_locked_with_offline_is_admitted_and_neither_lock_is_denied() {
        for argv in [
            &["cargo", "build", "--frozen"][..],
            &["cargo", "build", "--locked", "--offline"],
            &["cargo", "test", "--offline", "--frozen", "-p", "xtask"],
        ] {
            let checked = check(&config(), &request(argv), &facts());
            assert!(checked.is_ok(), "{argv:?}: {checked:?}");
        }
        let why = denied_argv(&["cargo", "build", "--offline"]);
        assert!(why.contains("--locked or --frozen"), "{why}");
        let why = denied_argv(&["cargo", "build", "--frozen=1"]);
        assert!(why.contains("takes no value"), "{why}");
    }

    /// The command a runner starts holds exactly the checked env, with nothing of the test
    /// process's own, and starts in exactly the checked folder.
    #[cfg(unix)]
    #[test]
    fn the_command_runs_with_exactly_the_checked_env_and_cwd() {
        let tmp = tempfile::tempdir().unwrap();
        let cwd = tmp.path().canonicalize().unwrap();
        let mut admitted = check(&config(), &request(CARGO_OK), &facts()).unwrap();
        admitted.cwd = cwd.clone();
        admitted.program = "/usr/bin/env".into();
        admitted.args = Vec::new();
        let out = admitted.command().output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let seen: BTreeMap<String, String> = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(|line| {
                let (k, v) = line.split_once('=').unwrap();
                (k.to_string(), v.to_string())
            })
            .collect();
        assert_eq!(seen, admitted.env);
        admitted.program = "/bin/pwd".into();
        admitted.args = vec!["-P".into()];
        let out = admitted.command().output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let pwd = String::from_utf8(out.stdout).unwrap();
        assert_eq!(pwd.trim_end(), cwd.to_str().unwrap());
        assert_eq!(admitted.command().get_current_dir(), Some(cwd.as_path()));
    }

    #[test]
    fn a_holder_with_a_space_is_denied() {
        let mut req = request(CARGO_OK);
        req.holder = "a da".into();
        let why = denied(&config(), &req, &facts());
        assert!(why.contains("is not 1 to 64"), "{why}");
    }

    #[test]
    fn a_holder_too_long_or_a_dot_name_is_denied() {
        for holder in ["a".repeat(65), ".".into(), "..".into(), String::new()] {
            let mut req = request(CARGO_OK);
            req.holder = holder.clone();
            let why = denied(&config(), &req, &facts());
            assert!(why.contains("is not 1 to 64"), "{holder:?}: {why}");
        }
    }

    #[test]
    fn a_holder_starting_with_a_dash_is_denied() {
        for holder in ["-ada", "--locked", "-"] {
            let mut req = request(CARGO_OK);
            req.holder = holder.into();
            let why = denied(&config(), &req, &facts());
            assert!(why.contains("starting with no '-'"), "{holder:?}: {why}");
        }
    }

    #[test]
    fn a_key_outside_its_charset_or_length_is_denied() {
        for key in ["a".repeat(129), String::new(), "a/b".into(), "a b".into()] {
            let mut req = request(CARGO_OK);
            req.key = key.clone();
            assert!(denied(&config(), &req, &facts()).contains("key"), "{key:?}");
        }
    }

    #[test]
    fn a_lane_is_admitted_by_its_own_registered_folder() {
        assert_eq!(
            lane_of(&config(), Path::new(ADA), &facts()).as_deref(),
            Ok("wt-ada")
        );
        assert!(check(&config(), &request(CARGO_OK), &facts()).is_ok());
    }

    #[test]
    fn a_stored_request_whose_holder_is_not_its_folder_name_is_denied() {
        let mut req = request(CARGO_OK);
        req.holder = "wt-bo".into();
        let denied = check(&config(), &req, &facts()).unwrap_err();
        assert!(
            denied.reason.contains("is not the worktree of holder"),
            "{denied:?}"
        );
        assert_eq!(
            denied.detail.as_deref(),
            Some(format!("its folder name is {}", echo("wt-ada")).as_str())
        );
    }

    #[test]
    fn a_lane_named_like_an_operator_is_denied() {
        let text = format!(
            "run_env = \"operator\"\n{GOOD}\n[operators.wt-ada]\nsession = \"s\"\ncard = \"c\"\n"
        );
        let config = Config::parse(&text).unwrap();
        let denied = lane_of(&config, Path::new(ADA), &facts()).unwrap_err();
        assert!(
            denied.reason.contains("which is an operator's"),
            "{denied:?}"
        );
    }

    #[test]
    fn a_lane_named_like_an_operators_session_is_denied() {
        let text = format!(
            "run_env = \"operator\"\n{GOOD}\n[operators.orch]\nsession = \"wt-ada\"\ncard = \"c\"\n"
        );
        let config = Config::parse(&text).unwrap();
        let denied = lane_of(&config, Path::new(ADA), &facts()).unwrap_err();
        assert!(
            denied.reason.contains("which is an operator's"),
            "{denied:?}"
        );
    }

    /// Admits `path` as a registered lane that resolves to itself.
    fn lane_facts(path: &str) -> Facts {
        let mut facts = facts();
        facts.checkout = Some(path.into());
        facts.bound = Ok(path.into());
        facts.worktrees.push(path.into());
        facts
    }

    #[test]
    fn a_lane_named_like_the_main_checkout_is_denied() {
        let path = "/repo/lanes/main";
        let denied = lane_of(&config(), Path::new(path), &lane_facts(path)).unwrap_err();
        assert!(
            denied.reason.contains("which is the main checkout's"),
            "{denied:?}"
        );
    }

    #[test]
    fn a_lane_named_like_a_build_folder_sibling_is_denied() {
        for path in ["/repo/lanes/wt-ada-tauri", "/repo/lanes/wt-ada-mobile"] {
            let denied = lane_of(&config(), Path::new(path), &lane_facts(path)).unwrap_err();
            assert!(
                denied.reason.contains("the name of a build folder sibling"),
                "{path}: {denied:?}"
            );
        }
    }

    #[test]
    fn an_operator_jobs_folder_is_the_gates_without_its_marker() {
        let text = format!(
            "run_env = \"operator\"\n{GOOD}\n[operators.orch]\nsession = \"s\"\ncard = \"c\"\n\n\
             [operator_jobs.gate]\ncwd = \"{GATE}\"\nargv = [\"/bin/gate\"]\nrequesters = [\"orch\"]\n\
             max_secs = 60\n"
        );
        let config = Config::parse(&text).unwrap();
        let facts = lane_facts(GATE);
        assert!(!facts.gate_marked);
        let denied = lane_of(&config, Path::new(GATE), &facts).unwrap_err();
        assert!(
            denied.reason.contains("is the gate's checkout"),
            "{denied:?}"
        );
        let mut inside = lane_facts(GATE);
        let below = format!("{GATE}/sub");
        inside.checkout = Some(below.clone().into());
        inside.bound = Ok(below.clone().into());
        inside.worktrees.push(below.clone().into());
        let denied = lane_of(&config, Path::new(&below), &inside).unwrap_err();
        assert!(
            denied.reason.contains("is the gate's checkout"),
            "{denied:?}"
        );
        assert_eq!(
            lane_of(&config, Path::new(ADA), &self::facts()).as_deref(),
            Ok("wt-ada")
        );
    }

    #[test]
    fn a_lane_whose_folder_name_is_no_holder_name_is_denied() {
        let path = "/repo/lanes/a da";
        let mut facts = facts();
        facts.checkout = Some(path.into());
        facts.bound = Ok(path.into());
        facts.worktrees.push(path.into());
        let denied = lane_of(&config(), Path::new(path), &facts).unwrap_err();
        assert!(denied.reason.contains("is not 1 to 64"), "{denied:?}");
    }

    #[test]
    fn the_main_checkout_is_denied() {
        let mut req = request(CARGO_OK);
        req.checkout = MAIN.into();
        let mut facts = facts();
        facts.checkout = Some(MAIN.into());
        assert!(denied(&config(), &req, &facts).contains("main checkout"));
    }

    #[test]
    fn a_main_checkout_registered_as_a_lane_is_denied() {
        let mut req = request(CARGO_OK);
        req.checkout = MAIN.into();
        let mut facts = facts();
        facts.checkout = Some(MAIN.into());
        facts.bound = Ok(MAIN.into());
        assert!(denied(&config(), &req, &facts).contains("main checkout"));
    }

    #[test]
    fn a_gate_marked_checkout_is_denied() {
        let mut facts = facts();
        facts.gate_marked = true;
        assert!(denied(&config(), &request(CARGO_OK), &facts).contains("gate"));
    }

    #[test]
    fn another_lanes_checkout_is_that_lane_and_denied_to_this_holder() {
        let mut req = request(CARGO_OK);
        req.checkout = BO.into();
        let mut facts = facts();
        facts.checkout = Some(BO.into());
        facts.bound = Ok(BO.into());
        facts.build_folder = Some("/Volumes/HyllaBuild/hylla-build-wt-bo".into());
        assert_eq!(
            lane_of(&config(), Path::new(BO), &facts).as_deref(),
            Ok("wt-bo")
        );
        let why = denied(&config(), &req, &facts);
        assert!(why.contains("is not the worktree of holder"), "{why}");
    }

    #[test]
    fn an_unknown_path_and_one_that_resolves_elsewhere_get_one_reason_and_distinct_details() {
        let mut unknown = facts();
        unknown.checkout = None;
        unknown.bound = Err("is named by no worktree admin folder of this repository".into());
        let mut linked = facts();
        linked.checkout = None;
        linked.bound = Err(format!("resolves elsewhere, to {BO}"));
        let none = check(&config(), &request(CARGO_OK), &unknown).unwrap_err();
        let other = check(&config(), &request(CARGO_OK), &linked).unwrap_err();
        assert_eq!(other.reason, none.reason);
        assert_eq!(
            none.reason,
            format!("checkout {ADA} is not a canonical worktree path of this repository")
        );
        let none = none.detail.expect("the operator hears which case it was");
        let other = other.detail.expect("the operator hears which case it was");
        assert!(none.contains("named by no worktree admin folder"), "{none}");
        assert!(other.contains("resolves elsewhere"), "{other}");
        // A checkout that is not the path it names is refused the same way.
        let mut elsewhere = facts();
        elsewhere.checkout = Some(BO.into());
        elsewhere.bound = Ok(BO.into());
        let denied = check(&config(), &request(CARGO_OK), &elsewhere).unwrap_err();
        assert_eq!(
            denied.reason,
            format!("checkout {ADA} is not a canonical worktree path of this repository")
        );
    }

    #[test]
    fn a_checkout_missing_from_the_worktree_list_is_denied() {
        let mut facts = facts();
        facts.worktrees.retain(|w| w != Path::new(ADA));
        assert!(denied(&config(), &request(CARGO_OK), &facts).contains("worktree list"));
    }

    #[test]
    fn an_unproven_own_registration_gets_the_missing_registration_reason_and_its_detail_alone() {
        let mut missing = facts();
        missing.worktrees.retain(|w| w != Path::new(ADA));
        let mut unproven = missing.clone();
        let why = format!("{ADA}/.git is longer than 1048576 bytes");
        unproven.holder_unproven = Some(why.clone());
        let missing = check(&config(), &request(CARGO_OK), &missing).unwrap_err();
        let unproven = check(&config(), &request(CARGO_OK), &unproven).unwrap_err();
        assert_eq!(unproven.reason, missing.reason);
        assert_eq!(
            missing.reason,
            format!("checkout {ADA} is not in the worktree list")
        );
        assert_eq!(missing.detail, None);
        assert_eq!(unproven.detail, Some(why));
        let mut long = facts();
        long.worktrees.retain(|w| w != Path::new(ADA));
        long.holder_unproven = Some("x".repeat(UNREADABLE_ENTRY_MAX * 2));
        let detail = check(&config(), &request(CARGO_OK), &long)
            .unwrap_err()
            .detail
            .unwrap();
        assert_eq!(detail.len(), UNREADABLE_ENTRY_MAX);
        assert!(detail.ends_with(CUT_MARK), "{detail}");
    }

    #[test]
    fn a_relative_checkout_or_one_no_root_names_is_denied() {
        let mut req = request(CARGO_OK);
        req.checkout = "lanes/wt-ada".into();
        assert!(denied(&config(), &req, &facts()).contains("absolute"));
        let mut facts = facts();
        facts.checkout = None;
        let reason = denied(&config(), &request(CARGO_OK), &facts);
        assert!(
            reason.contains("is not a canonical worktree path of this repository"),
            "{reason}"
        );
    }

    #[test]
    fn a_checkout_with_no_jobs_cap_is_denied() {
        let mut facts = facts();
        facts.config_jobs = Err("cargo-build.toml has no [build] jobs".into());
        let why = denied(&config(), &request(CARGO_OK), &facts);
        assert!(why.contains("no capped build folder"), "{why}");
        assert!(why.contains("has no [build] jobs"), "{why}");
        facts.build_folder = None;
        let why = denied(&config(), &request(CARGO_OK), &facts);
        assert!(
            why.contains("names no build folder: cargo-build.toml"),
            "{why}"
        );
    }

    #[test]
    fn a_config_cap_outside_one_to_six_is_denied() {
        for jobs in [0, 7, 64] {
            let mut facts = facts();
            facts.config_jobs = Ok(cap(jobs));
            let why = denied(&config(), &request(CARGO_OK), &facts);
            not_allowed(&why, jobs);
        }
    }

    #[test]
    fn the_admitted_run_carries_the_config_chains_numeric_cap() {
        for jobs in [1, 4, 6] {
            let mut facts = facts();
            facts.config_jobs = Ok(cap(jobs));
            let admitted = check(&config(), &request(CARGO_OK), &facts).unwrap();
            assert_eq!(admitted.jobs, cap(jobs));
        }
    }

    #[test]
    fn anything_the_reader_could_not_read_denies() {
        let mut facts = facts();
        facts.unreadable = vec!["the main checkout /repo/main cannot be resolved".into()];
        let denied = check(&config(), &request(CARGO_OK), &facts).unwrap_err();
        assert_eq!(denied.reason, UNREADABLE_FACTS);
        assert!(!denied.reason.contains("/repo/main"), "{denied:?}");
        let detail = denied
            .detail
            .expect("the operator keeps the reader's entries");
        assert_eq!(detail, "the main checkout /repo/main cannot be resolved");
    }

    #[test]
    fn a_lane_the_reader_could_not_identify_hears_that_and_not_that_its_path_is_wrong() {
        let mut facts = facts();
        facts.bound = Err("is named by no worktree admin folder of this repository".into());
        facts.unreadable = vec!["git's worktree records cannot be read".into()];
        facts.identity_unreadable = true;
        let denied = lane_of(&config(), Path::new(ADA), &facts).unwrap_err();
        assert_eq!(denied.reason, UNREADABLE_FACTS);
        assert_eq!(
            denied.detail.as_deref(),
            Some("git's worktree records cannot be read")
        );
    }

    #[test]
    fn only_a_run_input_the_reader_could_not_read_leaves_the_lane_its_own() {
        let mut facts = facts();
        facts.unreadable = vec!["the Cargo home's config cannot be read".into()];
        assert_eq!(
            lane_of(&config(), Path::new(ADA), &facts).as_deref(),
            Ok("wt-ada")
        );
        // An unbound path with only a run input unread hears why it is no lane.
        facts.bound = Err("is named by no worktree admin folder of this repository".into());
        let denied = lane_of(&config(), Path::new(ADA), &facts).unwrap_err();
        assert!(
            denied.reason.contains("is not a canonical worktree path"),
            "{denied:?}"
        );
    }

    #[test]
    fn a_jobs_value_is_a_cap_only_from_one_to_six() {
        for (value, jobs) in [("1", 1), ("6", 6), ("+3", 3)] {
            assert_eq!(parse_jobs(value), Ok(jobs), "{value}");
        }
        for (value, why) in [
            ("0", "no cap"),
            ("7", "above the cap"),
            ("-1", "counts back"),
            ("default", "every core"),
            ("six", "not a whole number"),
            ("", "not a whole number"),
            (" 6", "not a whole number"),
            ("99999999999999999999", "not a whole number"),
        ] {
            let err = parse_jobs(value).unwrap_err();
            assert!(err.contains(why), "{value:?}: {err}");
        }
    }

    #[test]
    fn a_toml_jobs_value_is_a_cap_only_as_an_integer_from_one_to_six() {
        let jobs = |text: &str| {
            let table: toml::Table = text.parse().unwrap();
            toml_jobs(table.get("jobs").unwrap())
        };
        assert_eq!(jobs("jobs = 6"), Ok(6));
        assert_eq!(jobs("jobs = 1"), Ok(1));
        for (text, why) in [
            ("jobs = 0", "no cap"),
            ("jobs = 7", "above the cap"),
            ("jobs = -2", "counts back"),
            ("jobs = \"6\"", "is a string"),
            ("jobs = \"default\"", "is a string"),
            ("jobs = 6.0", "is a float"),
            ("jobs = true", "is a boolean"),
        ] {
            let err = jobs(text).unwrap_err();
            assert!(err.contains(why), "{text}: {err}");
        }
    }

    #[test]
    fn every_argv_form_that_sets_jobs_is_found_with_its_value() {
        for (args, written, value) in [
            (&["-j", "4"][..], "-j 4", Ok(4)),
            (&["-j4"], "-j4", Ok(4)),
            (&["--jobs", "4"], "--jobs 4", Ok(4)),
            (&["--jobs=4"], "--jobs=4", Ok(4)),
            (&["--build-jobs", "2"], "--build-jobs 2", Ok(2)),
            (
                &["--config", "build.jobs=4"],
                "--config build.jobs=4",
                Ok(4),
            ),
            (&["--config=build.jobs=4"], "--config=build.jobs=4", Ok(4)),
            (
                &["--config", "build.jobs = 4"],
                "--config build.jobs = 4",
                Ok(4),
            ),
            (
                &["--config", "build = { jobs = 3 }"],
                "--config build = { jobs = 3 }",
                Ok(3),
            ),
            (&["-j", "12"], "-j 12", Err("above the cap")),
            (&["-j", "0"], "-j 0", Err("no cap")),
            (&["-j", "-1"], "-j -1", Err("counts back")),
            (&["--jobs", "default"], "--jobs default", Err("every core")),
            (&["--jobs=x"], "--jobs=x", Err("not a whole number")),
            (&["-j"], "-j", Err("no value")),
            (
                &["--config", "build.jobs=\"6\""],
                "--config build.jobs=\"6\"",
                Err("is a string"),
            ),
            (
                &["--config", "jobs.toml"],
                "--config jobs.toml",
                Err("config file"),
            ),
            (&["-vj6"], "-vj6", Err("cluster")),
        ] {
            let mut args = strings(args);
            args.insert(0, "build".into());
            let found = argv_jobs(&args);
            assert_eq!(found.len(), 1, "{args:?}: {found:?}");
            assert_eq!(found[0].written, written, "{args:?}");
            match (&found[0].value, value) {
                (Ok(got), Ok(want)) => assert_eq!(*got, want, "{args:?}"),
                (Err(got), Err(want)) => assert!(got.contains(want), "{args:?}: {got}"),
                (got, want) => panic!("{args:?}: {got:?}, not {want:?}"),
            }
        }
    }

    #[test]
    fn argv_that_sets_no_jobs_finds_none() {
        for args in [
            &["test", "--locked", "-p", "hylla-work"][..],
            &["build", "--config", "net.offline=true"],
            &["test", "--locked", "--", "-j", "12"],
            &["nextest", "run", "-E", "test(jobs)"],
        ] {
            let found = argv_jobs(&strings(args));
            assert!(found.is_empty(), "{args:?}: {found:?}");
        }
    }

    #[test]
    fn the_effective_cap_is_the_config_chains_when_nothing_overrides_it() {
        let env = BTreeMap::new();
        let argv = strings(CARGO_OK);
        assert_eq!(effective_jobs(&Ok(cap(6)), &argv, &env, &[]), Ok(cap(6)));
        let why = effective_jobs(&Err("x is missing".into()), &argv, &env, &[]).unwrap_err();
        assert!(why.contains("no jobs cap: x is missing"), "{why}");
        let why = effective_jobs(&Ok(cap(7)), &argv, &env, &[]).unwrap_err();
        not_allowed(&why, 7);
        // Playwright's cargo builds run in the checkout, under its cap and its rules.
        let playwright = strings(&["playwright", "test"]);
        assert_eq!(
            effective_jobs(&Ok(cap(6)), &playwright, &env, &[]),
            Ok(cap(6))
        );
        let why = effective_jobs(&Ok(cap(7)), &playwright, &env, &[]).unwrap_err();
        not_allowed(&why, 7);
        let service = [(JOBS_ENV.to_string(), "6".to_string())];
        let why = effective_jobs(&Ok(cap(6)), &playwright, &env, &service).unwrap_err();
        assert!(why.contains("setting jobs outside"), "{why}");
        // knip compiles nothing, and still weighs the checkout's cap and keeps its rules.
        let knip = strings(&["knip"]);
        assert_eq!(effective_jobs(&Ok(cap(6)), &knip, &env, &[]), Ok(cap(6)));
        not_allowed(
            &effective_jobs(&Ok(cap(7)), &knip, &env, &[]).unwrap_err(),
            7,
        );
        let why = effective_jobs(&Ok(cap(6)), &knip, &env, &service).unwrap_err();
        assert!(why.contains("setting jobs outside"), "{why}");
        // So does vitest, with the flag the service appends.
        let vitest = strings(&["vitest", "run", "a.test.ts", VITEST_NO_ONLY]);
        assert_eq!(effective_jobs(&Ok(cap(6)), &vitest, &env, &[]), Ok(cap(6)));
        not_allowed(
            &effective_jobs(&Ok(cap(7)), &vitest, &env, &[]).unwrap_err(),
            7,
        );
        let why = effective_jobs(&Ok(cap(6)), &vitest, &env, &service).unwrap_err();
        assert!(why.contains("setting jobs outside"), "{why}");
        let mut with_jobs = BTreeMap::new();
        with_jobs.insert(JOBS_ENV.to_string(), "6".to_string());
        let why = effective_jobs(&Ok(cap(6)), &vitest, &with_jobs, &[]).unwrap_err();
        assert!(why.contains("setting jobs outside"), "{why}");
        // Any other program may start cargo where the reader proved nothing.
        let why = effective_jobs(&Ok(cap(6)), &strings(&["node"]), &env, &[]).unwrap_err();
        assert!(why.contains("proven only for cargo"), "{why}");
    }

    #[test]
    fn any_override_is_refused_whatever_its_value() {
        let none = BTreeMap::new();
        for args in [
            &["cargo", "test", "--locked", "-j", "1"][..],
            &["cargo", "test", "--locked", "-j6"],
            &["cargo", "test", "--locked", "--jobs", "6"],
            &["cargo", "test", "--locked", "--jobs=2"],
            &["cargo", "test", "--locked", "--config", "build.jobs=1"],
            &["cargo", "test", "--locked", "--config=build.jobs = 1"],
        ] {
            let why = effective_jobs(&Ok(cap(6)), &strings(args), &none, &[]).unwrap_err();
            assert!(why.contains("not allowed"), "{args:?}: {why}");
            assert!(why.contains("in argv"), "{args:?}: {why}");
        }
        let argv = strings(CARGO_OK);
        for value in ["1", "6", "12", "0", "default", "-1"] {
            let env = BTreeMap::from([(JOBS_ENV.to_string(), value.to_string())]);
            let why = effective_jobs(&Ok(cap(6)), &argv, &env, &[]).unwrap_err();
            assert!(why.contains("in the request's env"), "{value}: {why}");
            let service = [(JOBS_ENV.to_string(), value.to_string())];
            let why = effective_jobs(&Ok(cap(6)), &argv, &none, &service).unwrap_err();
            assert!(why.contains("in the service's env"), "{value}: {why}");
            assert!(!why.contains(&format!("{value:?}")), "{value}: {why}");
        }
    }

    #[test]
    fn two_overrides_are_refused_with_both_named() {
        let env = BTreeMap::from([(JOBS_ENV.to_string(), "8".to_string())]);
        let service = [(JOBS_ENV.to_string(), "4".to_string())];
        let argv = strings(&["cargo", "build", "--locked", "-j", "2"]);
        let why = effective_jobs(&Ok(cap(6)), &argv, &env, &service).unwrap_err();
        for part in [
            "`-j 2` in argv",
            "in the request's env",
            "in the service's env",
            "above",
        ] {
            assert!(why.contains(part), "{part}: {why}");
        }
    }

    #[test]
    fn a_check_with_a_jobs_override_is_denied() {
        // The allow-list refuses every jobs flag before the cap is derived.
        let why = denied_argv(&["cargo", "test", "--locked", "-j", "4"]);
        assert_eq!(why, r#"cargo flag "-j" is not allowed"#);
        let mut req = request(CARGO_OK);
        req.env.insert(JOBS_ENV.into(), "4".into());
        let why = denied(&config(), &req, &facts());
        assert!(why.contains("setting jobs"), "{why}");
        let mut facts = facts();
        facts.service_env.push((JOBS_ENV.into(), "12".into()));
        let why = denied(&config(), &request(CARGO_OK), &facts);
        assert!(why.contains("in the service's env"), "{why}");
    }

    #[test]
    fn a_build_folder_off_the_disk_is_denied() {
        for folder in [
            "/Users/u/repo/target",
            "/Volumes/HyllaBuild",
            "/Volumes/HyllaBuildX/f",
            "/Volumes/HyllaBuild/../x",
        ] {
            let mut facts = facts();
            facts.build_folder = Some(folder.into());
            let why = denied(&config(), &request(CARGO_OK), &facts);
            assert!(why.contains("no capped build folder"), "{folder}: {why}");
        }
    }

    #[test]
    fn a_build_folder_that_is_not_the_worktrees_own_is_denied() {
        for folder in [
            "/Volumes/HyllaBuild/heavy-queue",
            "/Volumes/HyllaBuild/heavy-queue/runs",
            "/Volumes/HyllaBuild/hylla-build-wt-bo",
            "/Volumes/HyllaBuild/hylla-build-main",
            "/Volumes/HyllaBuild/hylla-build-wt-ada/debug",
        ] {
            let mut facts = facts();
            facts.build_folder = Some(folder.into());
            let denied = check(&config(), &request(CARGO_OK), &facts).unwrap_err();
            assert!(
                denied
                    .reason
                    .contains("not this worktree's own build folder"),
                "{folder}: {denied:?}"
            );
            // The build volume lies outside the checkout: only the operator's detail names it.
            assert!(!denied.reason.contains("/Volumes"), "{folder}: {denied:?}");
            // The operator's detail names the key and the own folder, never the value set.
            let detail = denied.detail.expect("the operator keeps the key");
            assert!(detail.contains("[build] target-dir"), "{folder}: {detail}");
            assert!(!detail.contains(folder), "{folder}: {detail}");
        }
    }

    #[test]
    fn a_missing_build_folder_is_denied() {
        let mut facts = facts();
        facts.build_folder_is_dir = false;
        let missing = check(&config(), &request(CARGO_OK), &facts).unwrap_err();
        assert!(
            missing.reason.contains("no capped build folder"),
            "{missing:?}"
        );
        assert!(!missing.reason.contains("/Volumes"), "{missing:?}");
        assert!(
            missing
                .detail
                .is_some_and(|d| d.contains("not an existing folder"))
        );
        facts.build_folder = None;
        assert!(denied(&config(), &request(CARGO_OK), &facts).contains("no capped build folder"));
    }

    #[test]
    fn sh_and_unlisted_programs_are_denied() {
        for argv in [
            &["sh", "-c", "cargo test"][..],
            &["/opt/cargo/bin/cargo", "test", "--locked"],
            &["vitest", "run"],
            &["node", "x.js"],
        ] {
            assert!(denied_argv(argv).contains("not allowed"), "{argv:?}");
        }
        assert!(denied_argv(&[]).contains("empty"));
    }

    #[test]
    fn cargo_run_install_and_a_bare_nextest_are_denied() {
        for sub in ["run", "install", "nextest"] {
            assert!(
                denied_argv(&["cargo", sub, "--locked"]).contains("not allowed"),
                "{sub}"
            );
        }
    }

    #[test]
    fn cargo_without_locked_is_denied() {
        assert!(denied_argv(&["cargo", "build", "-p", "xtask"]).contains("--locked"));
    }

    #[test]
    fn all_features_and_clippy_lint_pairs_are_admitted() {
        for argv in [
            &["cargo", "build", "--locked", "--all-features"][..],
            &["cargo", "test", "--locked", "--all-features", "-p", "xtask"],
            &[
                "cargo",
                "clippy",
                "--locked",
                "--all-targets",
                "--all-features",
                "--workspace",
                "--",
                "-D",
                "warnings",
                "-W",
                "clippy::pedantic",
                "-A",
                "unused-imports",
            ],
            &["cargo", "clippy", "--locked", "--"],
        ] {
            let checked = check(&config(), &request(argv), &facts());
            assert!(checked.is_ok(), "{argv:?}: {checked:?}");
        }
    }

    #[test]
    fn the_gates_clippy_and_fmt_forms_are_admitted() {
        for argv in [
            &[
                "cargo",
                "clippy",
                "--locked",
                "--all-targets",
                "--all-features",
                "--workspace",
            ][..],
            &[
                "cargo",
                "clippy",
                "--locked",
                "--all-targets",
                "--all-features",
                "--workspace",
                "--",
                "-D",
                "warnings",
            ],
            &["cargo", "fmt", "--all", "--", "--check"],
            &["cargo", "fmt", "--all", "--check"],
        ] {
            let checked = check(&config(), &request(argv), &facts());
            assert!(checked.is_ok(), "{argv:?}: {checked:?}");
        }
    }

    #[test]
    fn clippy_takes_only_separate_lint_pairs_after_the_separator() {
        for tail in [
            &["-C", "opt-level=3"][..],
            &["--cfg", "x"],
            &["-Z", "unstable-options"],
            &["-L", "/tmp"],
            &["--extern", "a=/tmp/a.rlib"],
            &["@/tmp/args"],
            &["--emit", "asm"],
            &["-o", "/tmp/x"],
            &["-Dwarnings"],
            &["-D=warnings"],
            &["-F", "warnings"],
            &["--cap-lints", "allow"],
            &["warnings"],
            &["-D", "warnings", "-C", "x"],
        ] {
            let mut argv = vec!["cargo", "clippy", "--locked", "--"];
            argv.extend_from_slice(tail);
            let why = denied_argv(&argv);
            assert!(why.contains("after `--` is not allowed"), "{tail:?}: {why}");
        }
        for tail in [
            &["-W", "help"][..],
            &["-D"],
            &["-D", "-W"],
            &["-A", "Warnings"],
            &["-D", "clippy::"],
            &["-D", "a b"],
        ] {
            let mut argv = vec!["cargo", "clippy", "--locked", "--"];
            argv.extend_from_slice(tail);
            let why = denied_argv(&argv);
            assert!(
                why.contains("needs a lowercase lint name"),
                "{tail:?}: {why}"
            );
        }
    }

    #[test]
    fn clippy_fix_is_denied() {
        for flag in ["--fix", "--allow-dirty", "--allow-staged"] {
            let why = denied_argv(&["cargo", "clippy", "--locked", flag]);
            assert!(why.contains("is not allowed"), "{flag}: {why}");
        }
    }

    #[test]
    fn fmt_in_check_mode_is_admitted_with_no_lock_flag_and_the_proven_cap() {
        for argv in [
            &["cargo", "fmt", "--all", "--", "--check"][..],
            &["cargo", "fmt", "--check"],
            &["cargo", "fmt", "--all", "--check"],
            &[
                "cargo",
                "fmt",
                "-p",
                "xtask",
                "--package=hylla-work",
                "--check",
            ],
        ] {
            let admitted = match check(&config(), &request(argv), &facts()) {
                Ok(admitted) => admitted,
                Err(denied) => panic!("{argv:?}: {denied:?}"),
            };
            assert_eq!(admitted.args, strings(&argv[1..]));
            assert_eq!(admitted.jobs, cap(6));
            assert!(argv_jobs(&strings(&argv[1..])).is_empty(), "{argv:?}");
        }
    }

    #[test]
    fn fmt_outside_check_mode_is_denied() {
        for argv in [
            &["cargo", "fmt"][..],
            &["cargo", "fmt", "--all"],
            &["cargo", "fmt", "--check", "--", "--check"],
            &["cargo", "fmt", "--", "--check", "--check"],
            &["cargo", "fmt", "--"],
            &["cargo", "fmt", "--", "--check", "--emit", "files"],
            &["cargo", "fmt", "--", "--config-path", "/tmp/rustfmt.toml"],
            &["cargo", "fmt", "--check", "--locked"],
            &["cargo", "fmt", "--check", "-j", "2"],
            &["cargo", "fmt", "--check", "--config", "build.jobs=12"],
            &["cargo", "fmt", "--check", "src/main.rs"],
            &["cargo", "fmt", "--check=1"],
            &["cargo", "fmt", "--check", "-p"],
            &["cargo", "fmt", "--check", "-p", "--all"],
            &["cargo", "fmt", "+nightly", "--check"],
        ] {
            let why = denied_argv(argv);
            assert!(why.contains("cargo fmt"), "{argv:?}: {why}");
        }
    }

    #[test]
    fn cargo_cap_and_place_flags_are_denied() {
        for flag in [
            &["--config", "build.jobs=12"][..],
            &["--config=build.jobs=12"],
            &["--profile", "gate"],
            &["--profile=ci"],
            &["-P", "gate"],
            &["--cargo-profile", "release"],
            &["--test-threads", "12"],
            &["--test-threads=12"],
            &["--manifest-path", "x"],
            &["--manifest-path=x"],
            &["--target-dir", "/tmp/t"],
            &["--target-dir=/tmp/t"],
            &["-j", "12"],
            &["-j12"],
            &["--jobs", "12"],
            &["-Zbuild-std"],
            &["-Z", "unstable-options"],
        ] {
            let mut argv = vec!["cargo", "nextest", "run", "--locked"];
            argv.extend_from_slice(flag);
            let why = denied_argv(&argv);
            assert!(why.contains("not allowed"), "{flag:?}: {why}");
        }
    }

    #[test]
    fn a_toolchain_override_is_denied() {
        assert!(denied_argv(&["cargo", "+nightly", "build", "--locked"]).contains("toolchain"));
        assert!(denied_argv(&["cargo", "build", "+nightly", "--locked"]).contains("toolchain"));
    }

    #[test]
    fn test_binary_flags_after_the_separator_are_denied() {
        let why = denied_argv(&["cargo", "test", "--locked", "--", "--test-threads=12"]);
        assert!(why.contains("test-binary flag"), "{why}");
        for tail in [
            &["--test-threads", "12"][..],
            &["--list=1"],
            &["--nocapture=1"],
            &["--show-output=1"],
            &["--exact=1"],
            &["--exact", "--", "--ignored"],
            &["--ignored"],
            &["--include-ignored"],
            &["--logfile", "f"],
            &["--format", "json"],
            &["-Z", "x"],
            &["-l"],
            &["--exact", "--ignored"],
        ] {
            let mut argv = vec!["cargo", "test", "--locked", "-p", "xtask", "--"];
            argv.extend_from_slice(tail);
            let why = denied_argv(&argv);
            assert!(why.contains("test-binary flag"), "{tail:?}: {why}");
        }
        // nextest reads the words after `--` itself, so none of them reaches a test binary.
        for flag in ["--list", "--nocapture", "--show-output", "--exact"] {
            let why = denied_argv(&["cargo", "nextest", "run", "--locked", "--", "name", flag]);
            assert!(
                why.contains("test-binary flag") && why.contains("only test names follow"),
                "{flag}: {why}"
            );
        }
    }

    #[test]
    fn output_and_exact_flags_after_the_separator_are_admitted_for_cargo_test() {
        for tail in [
            &["name", "--exact", "--nocapture"][..],
            &["--show-output"],
            &["--list", "--nocapture"],
        ] {
            let mut argv = vec!["cargo", "test", "--locked", "-p", "x", "--"];
            argv.extend_from_slice(tail);
            let admitted = match check(&config(), &request(&argv), &facts()) {
                Ok(admitted) => admitted,
                Err(denied) => panic!("{tail:?}: {denied:?}"),
            };
            assert_eq!(admitted.args, strings(&argv[1..]));
        }
    }

    /// The lines the module's verification list sends to the run service, word for word.
    #[test]
    fn the_verification_lines_of_steps_one_and_five_are_admitted() {
        for line in [
            "cargo test --locked -p xtask --lib heavy_queue",
            "cargo test --locked -p xtask --test heavy_queue_service",
            "cargo clippy --locked -p xtask --test heavy_queue_fixture -- -D warnings",
            "cargo clippy --locked -p xtask --test heavy_queue_restart -- -D warnings",
            "cargo test --locked -p xtask --test heavy_queue_restart -- --nocapture",
        ] {
            let argv: Vec<&str> = line.split(' ').collect();
            let admitted = match check(&config(), &request(&argv), &facts()) {
                Ok(admitted) => admitted,
                Err(denied) => panic!("{line}: {denied:?}"),
            };
            assert_eq!(admitted.args, strings(&argv[1..]));
        }
    }

    #[test]
    fn the_list_flag_after_the_separator_is_admitted_for_cargo_test() {
        for argv in [
            &["cargo", "test", "--locked", "-p", "xtask", "--", "--list"][..],
            &[
                "cargo",
                "test",
                "--locked",
                "-p",
                "xtask",
                "--",
                "heavy_queue",
                "--list",
            ],
        ] {
            let admitted = match check(&config(), &request(argv), &facts()) {
                Ok(admitted) => admitted,
                Err(denied) => panic!("{argv:?}: {denied:?}"),
            };
            assert_eq!(admitted.args, strings(&argv[1..]));
            assert!(argv_jobs(&strings(&argv[1..])).is_empty(), "{argv:?}");
        }
    }

    #[test]
    fn a_flag_value_that_is_itself_a_flag_is_denied() {
        let why = denied_argv(&["cargo", "build", "-p", "--config", "--locked"]);
        assert!(why.contains("needs a value"), "{why}");
        for flag in ["--package=-x", "--features=-y", "--package="] {
            let why = denied_argv(&["cargo", "build", "--locked", flag]);
            assert!(why.contains("needs a value"), "{flag}: {why}");
        }
    }

    #[test]
    fn the_separator_is_denied_outside_test_and_nextest() {
        let why = denied_argv(&["cargo", "build", "--locked", "--", "x"]);
        assert!(why.contains("allowed only for test"), "{why}");
    }

    #[test]
    fn a_positional_argument_is_denied_outside_test_and_nextest() {
        let why = denied_argv(&["cargo", "build", "--locked", "foo"]);
        assert!(why.contains("not allowed here"), "{why}");
    }

    #[test]
    fn no_run_is_admitted_for_test_and_nextest_and_denied_elsewhere() {
        for argv in [
            &[
                "cargo",
                "nextest",
                "run",
                "--locked",
                "--all-features",
                "--workspace",
                "--no-run",
            ][..],
            &["cargo", "test", "--locked", "-p", "xtask", "--no-run"],
        ] {
            assert!(
                check(&config(), &request(argv), &facts()).is_ok(),
                "{argv:?}"
            );
        }
        let why = denied_argv(&["cargo", "build", "--locked", "--no-run"]);
        assert!(why.contains(r#"flag "--no-run" is not allowed"#), "{why}");
    }

    #[test]
    fn doc_is_admitted_for_cargo_test_only_and_still_needs_the_lock_flag() {
        let argv = ["cargo", "test", "--locked", "--doc", "-p", "x"];
        let admitted = check(&config(), &request(&argv), &facts()).unwrap();
        assert_eq!(admitted.args, ["test", "--locked", "--doc", "-p", "x"]);
        for argv in [
            &["cargo", "build", "--locked", "--doc"][..],
            &["cargo", "check", "--locked", "--doc"],
            &["cargo", "clippy", "--locked", "--doc"],
            &["cargo", "doc", "--locked", "--doc"],
            &["cargo", "nextest", "run", "--locked", "--doc"],
        ] {
            let why = denied_argv(argv);
            assert!(
                why.contains(r#"flag "--doc" is not allowed"#),
                "{argv:?}: {why}"
            );
        }
        let why = denied_argv(&["cargo", "test", "--doc", "-p", "x"]);
        assert!(why.contains("needs --locked"), "{why}");
        let why = denied_argv(&["cargo", "test", "--locked", "--doc=1"]);
        assert!(why.contains("takes no value"), "{why}");
        let why = denied_argv(&["cargo", "test", "--locked", "--doc", "--docs"]);
        assert!(why.contains(r#"flag "--docs" is not allowed"#), "{why}");
    }

    #[test]
    fn no_deps_is_admitted_for_cargo_doc() {
        for argv in [
            &["cargo", "doc", "--locked", "--no-deps"][..],
            &["cargo", "doc", "--locked", "--no-deps", "-p", "x"],
            &["cargo", "doc", "--locked", "--workspace", "--no-deps"],
        ] {
            let admitted = match check(&config(), &request(argv), &facts()) {
                Ok(admitted) => admitted,
                Err(denied) => panic!("{argv:?}: {denied:?}"),
            };
            assert_eq!(admitted.args, strings(&argv[1..]), "{argv:?}");
        }
    }

    #[test]
    fn no_deps_is_denied_outside_cargo_doc_and_takes_no_value() {
        for argv in [
            &["cargo", "build", "--locked", "--no-deps"][..],
            &["cargo", "check", "--locked", "--no-deps"],
            &["cargo", "clippy", "--locked", "--no-deps"],
            &["cargo", "test", "--locked", "--no-deps"],
            &["cargo", "nextest", "run", "--locked", "--no-deps"],
        ] {
            let why = denied_argv(argv);
            assert!(
                why.contains(r#"flag "--no-deps" is not allowed"#),
                "{argv:?}: {why}"
            );
        }
        for flag in ["--no-deps=1", "--no-deps=true"] {
            let why = denied_argv(&["cargo", "doc", "--locked", flag]);
            assert!(why.contains("takes no value"), "{flag}: {why}");
        }
    }

    #[test]
    fn cargo_doc_with_no_deps_still_needs_the_lock_flag_and_takes_no_separator() {
        let why = denied_argv(&["cargo", "doc", "--no-deps"]);
        assert!(why.contains("needs --locked"), "{why}");
        let why = denied_argv(&["cargo", "doc", "--locked", "--no-deps", "--", "x"]);
        assert!(why.contains("allowed only for test"), "{why}");
        let why = denied_argv(&["cargo", "doc", "--locked", "--no-deps", "x"]);
        assert!(why.contains("not allowed here"), "{why}");
    }

    #[test]
    fn no_fail_fast_is_denied_outside_test_and_nextest() {
        let why = denied_argv(&["cargo", "build", "--locked", "--no-fail-fast"]);
        assert!(
            why.contains(r#"flag "--no-fail-fast" is not allowed"#),
            "{why}"
        );
    }

    #[test]
    fn a_no_value_flag_with_an_inline_value_is_denied() {
        let why = denied_argv(&["cargo", "build", "--locked", "--release=x"]);
        assert!(why.contains("takes no value"), "{why}");
    }

    #[test]
    fn filter_expressions_are_denied_outside_nextest() {
        for flag in ["-E", "--filterset", "--filter-expr"] {
            let why = denied_argv(&["cargo", "test", "--locked", flag, "all()"]);
            assert!(why.contains("not allowed"), "{flag}: {why}");
        }
    }

    #[test]
    fn an_unlisted_or_excluded_ci_job_under_operator_gets_the_one_unlisted_text() {
        for job in EXCLUDED_CI_JOBS
            .into_iter()
            .chain(["deps-security", "frontend-unit"])
        {
            let denied = ci_job_denial(&operator_config(), &operator_facts(), job);
            assert_eq!(denied.reason, CI_JOB_REFUSED, "{job}");
            assert_eq!(
                denied.detail.as_deref(),
                Some("on the config's ci_jobs list: false"),
                "{job}"
            );
        }
    }

    /// Config validation refuses a config that lists an excluded name, so this state is built by
    /// hand: the check refuses it again on its own.
    #[test]
    fn an_excluded_ci_job_is_denied_even_when_listed() {
        let mut config = operator_config();
        config.ci_jobs.push("changed".into());
        let denied = ci_job_denial(&config, &operator_facts(), "changed");
        assert_eq!(denied.reason, CI_JOB_REFUSED);
        assert_eq!(
            denied.detail.as_deref(),
            Some("on the config's ci_jobs list: false")
        );
    }

    #[test]
    fn other_xtask_commands_and_extra_ci_job_args_are_denied() {
        for config in [config(), operator_config()] {
            for argv in [
                &["cargo", "xtask", "heavy-run", "--status"][..],
                &["cargo", "xtask", "ci-job", "lint", "--x"][..],
                &["cargo", "xtask"][..],
            ] {
                let why = denied(&config, &request(argv), &operator_facts());
                assert!(why.contains("only `ci-job <name>`"), "{argv:?}: {why}");
            }
        }
    }

    #[test]
    fn a_listed_ci_job_from_the_gate_checkout_or_another_build_folder_is_denied() {
        let mut gate = operator_facts();
        gate.gate_marked = true;
        let why = denied(
            &operator_config(),
            &request(&["cargo", "xtask", "ci-job", "lint"]),
            &gate,
        );
        assert!(why.contains("gate"), "{why}");
        let mut elsewhere = operator_facts();
        elsewhere.build_folder = Some("/Volumes/HyllaBuild/hylla-build-wt-bo".into());
        let why = denied(
            &operator_config(),
            &request(&["cargo", "xtask", "ci-job", "lint"]),
            &elsewhere,
        );
        assert!(
            why.contains("not this worktree's own build folder"),
            "{why}"
        );
    }

    #[test]
    fn an_unknown_program_word_is_denied() {
        let why = denied(
            &operator_config(),
            &request(&["make", "all"]),
            &operator_facts(),
        );
        assert!(
            why.contains("only cargo, playwright, knip and vitest"),
            "{why}"
        );
    }

    #[test]
    fn playwright_config_and_worker_flags_are_denied() {
        // Read where a plain `playwright test` is admitted, so each refusal is the flag's own.
        let plain = request(&["playwright", "test"]);
        let facts = playwright_facts(&config(), facts(), &plain);
        assert!(check(&config(), &plain, &facts).is_ok());
        for flag in [
            &["-c", "x.ts"][..],
            &["--config", "x.ts"],
            &["--config=x.ts"],
            &["--workers", "12"],
            &["--workers=12"],
            &["-j", "12"],
            &["-j12"],
        ] {
            let mut argv = vec!["playwright", "test"];
            argv.extend_from_slice(flag);
            let why = denied(&config(), &request(&argv), &facts);
            assert!(why.contains("not allowed"), "{flag:?}: {why}");
        }
        for argv in [
            &["playwright", "show-report"][..],
            &["playwright"],
            &["playwright", "install"],
        ] {
            let why = denied(&config(), &request(argv), &facts);
            assert!(why.contains("only `test`"), "{argv:?}: {why}");
        }
    }

    #[test]
    fn a_playwright_flag_without_a_value_is_denied() {
        for argv in [
            &["playwright", "test", "--grep"][..],
            &["playwright", "test", "--project", "--workers"],
            &["playwright", "test", "--grep="],
            &["playwright", "test", "--project=-x"],
        ] {
            let why = denied_argv(argv);
            assert!(why.contains("needs a value"), "{argv:?}: {why}");
        }
    }

    #[test]
    fn knip_with_any_argument_is_denied() {
        // Read where a bare `knip` is admitted, so each refusal is the argument's own.
        let facts = knip_facts(&config(), facts());
        assert!(check(&config(), &request(&["knip"]), &facts).is_ok());
        for args in [
            &["--fix"][..],
            &["--fix-type", "exports"],
            &["--allow-remove-files"],
            &["-c", "x.json"],
            &["--config", "x.json"],
            &["--config=x.json"],
            &["--workspace", "app"],
            &["--directory", "/repo/lanes/wt-bo/app"],
            &["--tsConfig", "x.json"],
            &["--production"],
            &["src"],
            &["--"],
            &[""],
        ] {
            let mut argv = vec!["knip"];
            argv.extend_from_slice(args);
            let why = denied(&config(), &request(&argv), &facts);
            assert!(why.contains("knip takes no arguments"), "{args:?}: {why}");
        }
    }

    /// The scratch root comes from the service's config alone: a value in the service's own
    /// environment never reaches the run, and one in the request or the reader's environment is
    /// refused, the volume's own path among them.
    #[test]
    fn a_runs_scratch_root_is_the_services_build_volume_and_no_sender_value_wins() {
        for (config, reader_service_env) in [
            (config(), facts().service_env),
            (operator_config(), operator_service_env()),
        ] {
            let mut service_env = reader_service_env;
            service_env.push((SCRATCH_ROOT_ENV.into(), "/tmp/sender".into()));
            let job = JobEnv::new(&config, &request(CARGO_OK), ADA.into(), &service_env);
            assert!(!job.env.contains_key(SCRATCH_ROOT_ENV), "{:?}", job.env);
            let facts = Facts {
                service_env,
                job: Ok(job),
                ..facts()
            };
            let admitted = check(&config, &request(CARGO_OK), &facts).unwrap();
            assert_eq!(admitted.env[SCRATCH_ROOT_ENV], "/Volumes/HyllaBuild");

            for value in ["/tmp/sender", "/Volumes/HyllaBuild"] {
                let mut req = request(CARGO_OK);
                req.env.insert(SCRATCH_ROOT_ENV.into(), value.into());
                let why = denied(&config, &req, &facts);
                assert!(why.contains("is not allowed; only"), "{value}: {why}");

                let mut read = facts.clone();
                if let Ok(job) = read.job.as_mut() {
                    job.env.insert(SCRATCH_ROOT_ENV.into(), value.into());
                }
                let why = denied(&config, &request(CARGO_OK), &read);
                assert!(
                    why.starts_with("the run's environment is not"),
                    "{value}: {why}"
                );
            }
        }
    }

    #[test]
    fn disallowed_env_keys_are_denied() {
        for key in [
            "CI",
            "CARGO_TARGET_DIR",
            "INSTA_UPDATE",
            "NEXTEST_PROFILE",
            "XTASK_VITEST_WORKERS",
            "CASCADE_SCRATCH_ROOT",
            "PATH",
            "HOME",
            "CARGO_HOME",
            "CARGO_NET_OFFLINE",
            "TMPDIR",
        ] {
            let mut req = request(CARGO_OK);
            req.env.insert(key.into(), "1".into());
            assert!(
                denied(&config(), &req, &facts()).contains("env key"),
                "{key}"
            );
        }
    }

    #[test]
    fn a_request_with_an_unknown_field_does_not_parse() {
        let json =
            r#"{"holder":"ada","key":"k","checkout":"/x","argv":["knip"],"env":{},"cwd":"/"}"#;
        let err = serde_json::from_str::<Request>(json)
            .unwrap_err()
            .to_string();
        assert!(err.contains("unknown field `cwd`"), "{err}");
    }

    /// The config with `run_env = "operator"`.
    fn operator_config() -> Config {
        let mut config = config();
        config.run_env = RunEnv::Operator;
        config
    }

    /// A made-up service environment for an operator run: never the test process's own.
    fn operator_service_env() -> Vec<(String, String)> {
        [
            ("HOME", "/Users/u"),
            ("CARGO_HOME", "/Users/u/.cargo"),
            ("RUSTUP_HOME", "/Users/u/.rustup"),
            ("RUSTUP_TOOLCHAIN", "nightly"),
            ("CARGO_NET_OFFLINE", "true"),
            ("TMPDIR", "/tmp/u"),
            ("USER", "u"),
            ("LOGNAME", "u"),
            ("LANG", "C"),
            ("SECRET", "s"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .to_vec()
    }

    /// [`facts`] as a reader gives them for an operator run of [`request`] in `ADA`.
    fn operator_facts() -> Facts {
        let service_env = operator_service_env();
        let job = JobEnv::new(
            &operator_config(),
            &request(CARGO_OK),
            ADA.into(),
            &service_env,
        );
        Facts {
            service_env,
            job: Ok(job),
            ..facts()
        }
    }

    #[test]
    fn the_default_run_env_is_sealed() {
        assert_eq!(config().run_env, RunEnv::Sealed);
    }

    #[test]
    fn an_operator_run_gets_the_services_home_and_cargo_home_and_no_offline_flag() {
        let admitted = check(&operator_config(), &request(CARGO_OK), &operator_facts()).unwrap();
        let env = &admitted.env;
        let keys: Vec<&str> = env.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "CARGO_HOME",
                "CASCADE_SCRATCH_ROOT",
                "HOME",
                "LANG",
                "LOGNAME",
                "PATH",
                "RUSTUP_HOME",
                "TMPDIR",
                "USER"
            ]
        );
        assert_eq!(env["HOME"], "/Users/u");
        assert_eq!(env["CARGO_HOME"], "/Users/u/.cargo");
        assert_eq!(env["RUSTUP_HOME"], "/Users/u/.rustup");
        assert_eq!(env["TMPDIR"], "/tmp/u");
        assert_eq!(env["PATH"], config().path);
        let home = RunHome::of(&config().state_dir, "wt-ada", "build-1");
        assert_eq!(admitted.home, home, "the owned folders are still named");
        let owned = home.root.display().to_string();
        assert!(
            !env.values().any(|v| v.starts_with(&owned)),
            "no owned folder reaches the env: {env:?}"
        );
    }

    #[test]
    fn an_operator_run_with_no_cargo_home_set_uses_cargo_in_home() {
        let mut service_env = operator_service_env();
        service_env.retain(|(k, _)| k != "CARGO_HOME");
        let job = JobEnv::new(
            &operator_config(),
            &request(CARGO_OK),
            ADA.into(),
            &service_env,
        );
        assert!(!job.env.contains_key("CARGO_HOME"), "{job:?}");
        assert_eq!(job.cargo_home(), Ok(PathBuf::from("/Users/u/.cargo")));
        let facts = Facts {
            service_env,
            job: Ok(job),
            ..facts()
        };
        let checked = check(&operator_config(), &request(CARGO_OK), &facts);
        assert!(checked.is_ok(), "{checked:?}");
    }

    #[test]
    fn an_operator_run_whose_cargo_home_is_not_known_is_denied() {
        for (removed, value) in [
            (&["CARGO_HOME", "HOME"][..], None),
            (&["CARGO_HOME"][..], Some(("HOME", "relative/home"))),
            (&[][..], Some(("CARGO_HOME", "relative/cargo"))),
            (&[][..], Some(("CARGO_HOME", ""))),
        ] {
            let mut service_env = operator_service_env();
            service_env.retain(|(k, _)| !removed.contains(&k.as_str()));
            if let Some((key, value)) = value {
                service_env.retain(|(k, _)| k != key);
                service_env.push((key.into(), value.into()));
            }
            let job = JobEnv::new(
                &operator_config(),
                &request(CARGO_OK),
                ADA.into(),
                &service_env,
            );
            let facts = Facts {
                service_env,
                job: Ok(job),
                ..facts()
            };
            let why = denied(&operator_config(), &request(CARGO_OK), &facts);
            assert!(
                why.contains("no controlled run environment"),
                "{removed:?}: {why}"
            );
        }
    }

    #[test]
    fn an_operator_run_with_a_relative_or_empty_home_folder_is_denied() {
        for (key, value) in [
            ("HOME", "relative/home"),
            ("RUSTUP_HOME", "relative/rustup"),
            ("RUSTUP_HOME", ""),
            ("TMPDIR", "relative/tmp"),
            ("TMPDIR", ""),
        ] {
            let mut service_env = operator_service_env();
            service_env.retain(|(k, _)| k != key);
            service_env.push((key.into(), value.into()));
            let job = JobEnv::new(
                &operator_config(),
                &request(CARGO_OK),
                ADA.into(),
                &service_env,
            );
            let facts = Facts {
                service_env,
                job: Ok(job),
                ..facts()
            };
            let why = denied(&operator_config(), &request(CARGO_OK), &facts);
            let expected =
                format!("no controlled run environment: the run's {key} is not an absolute path");
            assert_eq!(why, expected, "{key} = {value:?}");
        }
    }

    #[test]
    fn an_operator_request_cannot_add_home_cargo_home_or_an_unlisted_key() {
        for key in [
            "HOME",
            "CARGO_HOME",
            "RUSTUP_HOME",
            "RUSTUP_TOOLCHAIN",
            "TMPDIR",
            "CARGO_NET_OFFLINE",
            "PATH",
            "SECRET",
        ] {
            let mut req = request(CARGO_OK);
            req.env.insert(key.into(), "/elsewhere".into());
            let why = denied(&operator_config(), &req, &operator_facts());
            assert!(why.contains("is not allowed; only"), "{key}: {why}");
        }
    }

    #[test]
    fn a_sealed_job_under_operator_and_an_operator_job_under_sealed_are_denied() {
        let why = denied(&operator_config(), &request(CARGO_OK), &facts());
        assert_eq!(why, OPERATOR_ENV_DIFFERS);
        let why = denied(&config(), &request(CARGO_OK), &operator_facts());
        assert_eq!(why, SEALED_ENV_DIFFERS);
        for (key, value) in [
            ("CARGO_NET_OFFLINE", "true"),
            ("RUSTUP_TOOLCHAIN", "nightly"),
            ("HOME", "/Users/other"),
            ("SECRET", "s"),
        ] {
            let mut facts = operator_facts();
            facts
                .job
                .as_mut()
                .unwrap()
                .env
                .insert(key.into(), value.into());
            let why = denied(&operator_config(), &request(CARGO_OK), &facts);
            assert_eq!(why, OPERATOR_ENV_DIFFERS, "{key}");
        }
    }

    #[test]
    fn an_operator_run_keeps_every_argv_rule_and_admits_playwright_test_and_bare_knip() {
        let config = operator_config();
        let facts = operator_facts();
        let plain = request(&["playwright", "test"]);
        let checked = check(
            &config,
            &plain,
            &playwright_facts(&config, operator_facts(), &plain),
        );
        assert!(checked.is_ok(), "{checked:?}");
        let knip = knip_facts(&config, operator_facts());
        let checked = check(&config, &request(&["knip"]), &knip);
        assert!(checked.is_ok(), "{checked:?}");
        let why = denied(&config, &request(&["knip", "--fix"]), &knip);
        assert!(why.contains("no arguments"), "{why}");
        for (argv, why) in [
            (&["cargo", "build"][..], "--locked or --frozen"),
            (&["cargo", "+nightly", "check"][..], "toolchain override"),
            (&["cargo", "build", "-j", "4"][..], "is not allowed"),
            (
                &["cargo", "xtask", "ci-job", "frontend-unit"][..],
                "not admitted",
            ),
            (&["playwright", "test", "--workers=8"][..], "is not allowed"),
            (&["playwright", "show-report"][..], "only `test`"),
        ] {
            let reason = denied(&config, &request(argv), &facts);
            assert!(reason.contains(why), "{argv:?}: {reason}");
        }
    }

    #[test]
    fn the_dispatch_recheck_admits_an_operator_run_as_its_submit_did() {
        let config = operator_config();
        let submit = check(&config, &request(CARGO_OK), &operator_facts()).unwrap();
        let dispatch = check(&config, &request(CARGO_OK), &operator_facts()).unwrap();
        assert_eq!(submit, dispatch);
        // A service whose Cargo home moved between the two checks admits another run, so the
        // whole-Admitted comparison at dispatch sees the change.
        let mut service_env = operator_service_env();
        service_env.retain(|(k, _)| k != "CARGO_HOME");
        service_env.push(("CARGO_HOME".into(), "/Users/u/other-cargo".into()));
        let job = JobEnv::new(&config, &request(CARGO_OK), ADA.into(), &service_env);
        let moved = Facts {
            service_env,
            job: Ok(job),
            ..facts()
        };
        let dispatch = check(&config, &request(CARGO_OK), &moved).unwrap();
        assert_ne!(submit, dispatch);
        assert_eq!(dispatch.env["CARGO_HOME"], "/Users/u/other-cargo");
    }

    /// The cargo subcommands a Tauri crate's run may use, as their argv words.
    const TAURI_SUBS: [&[&str]; 5] = [
        &["build"],
        &["check"],
        &["clippy"],
        &["test", "--lib"],
        &["nextest", "run", "--lib"],
    ];

    #[test]
    fn desktop_app_launch_targets_are_nightly_only() {
        for sub in [&["test"][..], &["nextest", "run"]] {
            for extra in [
                &[][..],
                &["--test", "background_launch"],
                &["--test=background_exit"],
                &["--test", "it", "real_app_ipc"],
                &["--test", "app_serve"],
                &["--lib", "--tests"],
                &["--all-targets", "--lib"],
                &["--test=fs_protected_cmd", "--test=it"],
                &["--test=it", "--lib"],
                &["--test=background_*"],
                &["--", "startup_migration"],
            ] {
                let mut argv = tauri_argv(sub, "app/src-tauri/Cargo.toml", true);
                argv.extend(extra.iter().map(|word| word.to_string()));
                let why = denied(&config(), &tauri_request(&argv), &facts());
                assert!(why.contains("nightly on GitHub"), "{argv:?}: {why}");
            }
            for extra in [&["--lib"][..], &["--test=fs_protected_cmd"], &["--no-run"]] {
                let mut argv = tauri_argv(sub, "app/src-tauri/Cargo.toml", false);
                argv.extend(extra.iter().map(|word| word.to_string()));
                check(&config(), &tauri_request(&argv), &facts()).unwrap();
            }
            let mobile = tauri_argv(sub, "mobile/src-tauri/Cargo.toml", false);
            check(&config(), &tauri_request(&mobile), &facts()).unwrap();
        }
    }

    #[test]
    fn listing_desktop_tests_runs_none() {
        let req = request(&[
            "cargo",
            "test",
            "--locked",
            "--manifest-path=app/src-tauri/Cargo.toml",
            "--",
            "--list",
        ]);
        check(&config(), &req, &facts()).unwrap();
    }

    #[test]
    fn a_filter_does_not_limit_which_desktop_test_binaries_can_run() {
        let why = denied_argv(&[
            "cargo",
            "nextest",
            "run",
            "--locked",
            "--manifest-path",
            "app/src-tauri/Cargo.toml",
            "-E",
            "test(startup_migration)",
        ]);
        assert!(why.contains("nightly on GitHub"), "{why}");
    }

    /// `cargo <sub> --locked` on `manifest`, in one of the two spellings of the flag.
    fn tauri_argv(sub: &[&str], manifest: &str, inline: bool) -> Vec<String> {
        let mut argv = vec!["cargo".to_owned()];
        argv.extend(sub.iter().map(|w| (*w).to_owned()));
        argv.push("--locked".to_owned());
        if inline {
            argv.push(format!("--manifest-path={manifest}"));
        } else {
            argv.extend(["--manifest-path".to_owned(), manifest.to_owned()]);
        }
        argv
    }

    fn tauri_request(argv: &[String]) -> Request {
        let words: Vec<&str> = argv.iter().map(String::as_str).collect();
        request(&words)
    }

    #[test]
    fn a_tauri_manifest_run_is_admitted_in_its_sibling_folder() {
        for (manifest, suffix) in TAURI_MANIFESTS {
            for sub in TAURI_SUBS {
                for inline in [false, true] {
                    let argv = tauri_argv(sub, manifest, inline);
                    let admitted = match check(&config(), &tauri_request(&argv), &facts()) {
                        Ok(admitted) => admitted,
                        Err(denied) => panic!("{argv:?}: {denied:?}"),
                    };
                    assert_eq!(admitted.args, argv[1..], "{argv:?}");
                    assert_eq!(admitted.cwd, PathBuf::from(ADA), "{argv:?}");
                    assert_eq!(admitted.jobs, cap(6), "{argv:?}");
                    assert!(admitted.tauri, "{argv:?}");
                    let mut env = admitted.env;
                    assert_eq!(
                        env.remove(TARGET_DIR_ENV),
                        Some(format!("/Volumes/HyllaBuild/hylla-build-wt-ada{suffix}")),
                        "{argv:?}"
                    );
                    assert_eq!(
                        env.remove(SCRATCH_ROOT_ENV).as_deref(),
                        Some("/Volumes/HyllaBuild"),
                        "{argv:?}"
                    );
                    // Nothing else is added to the environment the reader checked.
                    assert_eq!(env, job().env, "{argv:?}");
                }
            }
        }
    }

    /// The harness's two build volumes, the first the config's `disk`.
    fn two_volumes() -> Config {
        let mut two = config();
        two.build_volumes = Some(
            ["/Volumes/HyllaBuild", "/Volumes/HyllaGate"]
                .map(PathBuf::from)
                .to_vec(),
        );
        two
    }

    #[test]
    fn a_lane_builds_on_any_build_volume_and_one_on_none_is_refused_naming_each() {
        let own = "the checkout's build folder is not this worktree's own build folder";
        for (config, folder, volume) in [
            (config(), "/Volumes/HyllaBuild", Some("/Volumes/HyllaBuild")),
            (config(), "/Volumes/HyllaGate", None),
            (
                two_volumes(),
                "/Volumes/HyllaBuild",
                Some("/Volumes/HyllaBuild"),
            ),
            (
                two_volumes(),
                "/Volumes/HyllaGate",
                Some("/Volumes/HyllaGate"),
            ),
            (two_volumes(), "/Volumes/Other", None),
        ] {
            let facts = Facts {
                build_folder: Some(PathBuf::from(folder).join("hylla-build-wt-ada")),
                ..facts()
            };
            match (check(&config, &request(CARGO_OK), &facts), volume) {
                (Ok(admitted), Some(volume)) => {
                    assert_eq!(admitted.build_volume, PathBuf::from(volume), "{folder}");
                    // The run's scratch root is the volume its own build folder lies on.
                    assert_eq!(
                        admitted.env.get(SCRATCH_ROOT_ENV).map(String::as_str),
                        Some(volume),
                        "{folder}"
                    );
                }
                (Err(denied), None) => {
                    // The requester hears fixed words; only the operator's detail names paths.
                    assert_eq!(
                        denied.reason,
                        format!("no capped build folder on the build volume: {own}"),
                        "{folder}"
                    );
                    let detail = denied.detail.unwrap();
                    for volume in config.build_volumes() {
                        let named = volume.join("hylla-build-wt-ada");
                        assert!(
                            detail.contains(&named.display().to_string()),
                            "{folder}: {detail}"
                        );
                    }
                }
                (got, want) => panic!("{folder}: {got:?}, wanted the volume {want:?}"),
            }
        }
    }

    #[test]
    fn a_tauri_run_of_a_lane_on_the_second_volume_builds_beside_its_own_folder_there() {
        let (manifest, suffix) = TAURI_MANIFESTS[0];
        let argv = tauri_argv(&["build"], manifest, false);
        let facts = Facts {
            build_folder: Some("/Volumes/HyllaGate/hylla-build-wt-ada".into()),
            ..facts()
        };
        let admitted = check(&two_volumes(), &tauri_request(&argv), &facts).unwrap();
        assert_eq!(
            admitted.env.get(TARGET_DIR_ENV),
            Some(&format!("/Volumes/HyllaGate/hylla-build-wt-ada{suffix}"))
        );
        assert_eq!(admitted.build_volume, PathBuf::from("/Volumes/HyllaGate"));
        // A sibling that is another worktree's own folder on any volume is refused.
        let facts = Facts {
            worktrees: [MAIN, ADA, BO, GATE]
                .into_iter()
                .map(PathBuf::from)
                .chain([PathBuf::from(format!("/repo/lanes/wt-ada{suffix}"))])
                .collect(),
            ..facts
        };
        let why = denied(&two_volumes(), &tauri_request(&argv), &facts);
        assert!(
            why.contains("is another worktree's own build folder"),
            "{why}"
        );
    }

    #[test]
    fn a_manifest_path_other_than_the_two_is_denied() {
        let only = "only app/src-tauri/Cargo.toml and mobile/src-tauri/Cargo.toml";
        for value in [
            "x",
            "/repo/lanes/wt-ada/app/src-tauri/Cargo.toml",
            "./app/src-tauri/Cargo.toml",
            "app/./src-tauri/Cargo.toml",
            "app/src-tauri/../src-tauri/Cargo.toml",
            "../wt-bo/app/src-tauri/Cargo.toml",
            "Cargo.toml",
            "app/src-tauri",
            "app/src-tauri/Cargo.toml/",
            "App/src-tauri/Cargo.toml",
            "app/src-tauri/cargo.toml",
            "xtask/Cargo.toml",
        ] {
            for inline in [false, true] {
                let why = denied(
                    &config(),
                    &tauri_request(&tauri_argv(&["build"], value, inline)),
                    &facts(),
                );
                assert!(why.contains("is not allowed"), "{value}: {why}");
                assert!(why.contains(only), "{value}: {why}");
            }
        }
        let app = "app/src-tauri/Cargo.toml";
        let mobile = "mobile/src-tauri/Cargo.toml";
        for (argv, want) in [
            (
                &["cargo", "build", "--locked", "--manifest-path"][..],
                "needs a value",
            ),
            (
                &["cargo", "build", "--locked", "--manifest-path="],
                "needs a value",
            ),
            (
                &["cargo", "build", "--manifest-path", "--locked"],
                "needs a value",
            ),
            (
                &[
                    "cargo",
                    "build",
                    "--locked",
                    "--manifest-path",
                    app,
                    "--manifest-path",
                    app,
                ],
                "at most once",
            ),
            (
                &[
                    "cargo",
                    "build",
                    "--locked",
                    "--manifest-path",
                    app,
                    "--manifest-path",
                    mobile,
                ],
                "at most once",
            ),
            (
                &["cargo", "test", "--locked", "--", "--manifest-path", app],
                "test-binary flag",
            ),
            (
                &[
                    "cargo",
                    "nextest",
                    "run",
                    "--locked",
                    "--",
                    "--manifest-path",
                    app,
                ],
                "test-binary flag",
            ),
            (
                &["cargo", "clippy", "--locked", "--", "--manifest-path", app],
                "after `--` is not allowed",
            ),
            (
                &["cargo", "--manifest-path", app, "build", "--locked"],
                "is not allowed",
            ),
            (
                &["cargo", "doc", "--locked", "--manifest-path", app],
                r#"cargo flag "--manifest-path" is not allowed"#,
            ),
        ] {
            let why = denied_argv(argv);
            assert!(why.contains(want), "{argv:?}: {why}");
        }
    }

    #[test]
    fn fmt_takes_a_manifest_path_under_the_cargo_rule_and_keeps_its_other_refusals() {
        for &(manifest, suffix) in TAURI_MANIFESTS {
            let inline = format!("--manifest-path={manifest}");
            for argv in [
                &["cargo", "fmt", "--manifest-path", manifest, "--", "--check"][..],
                &["cargo", "fmt", "--manifest-path", manifest, "--check"],
                &["cargo", "fmt", "--all", inline.as_str(), "--", "--check"],
                &["cargo", "fmt", "--check", inline.as_str()],
            ] {
                let admitted = match check(&config(), &request(argv), &facts()) {
                    Ok(admitted) => admitted,
                    Err(denied) => panic!("{argv:?}: {denied:?}"),
                };
                assert_eq!(admitted.args, strings(&argv[1..]), "{argv:?}");
                assert_eq!(admitted.jobs, cap(6), "{argv:?}");
                // The same Tauri crate run as clippy's or nextest's on that manifest.
                assert!(admitted.tauri, "{argv:?}");
                assert_eq!(
                    admitted.env.get(TARGET_DIR_ENV),
                    Some(&format!("/Volumes/HyllaBuild/hylla-build-wt-ada{suffix}")),
                    "{argv:?}"
                );
            }
        }
        let only = "only app/src-tauri/Cargo.toml and mobile/src-tauri/Cargo.toml";
        for value in [
            "x/Cargo.toml",
            "Cargo.toml",
            "/repo/lanes/wt-ada/app/src-tauri/Cargo.toml",
            "../wt-bo/app/src-tauri/Cargo.toml",
            "app/src-tauri/../src-tauri/Cargo.toml",
            "/tmp/Cargo.toml",
        ] {
            for argv in [
                vec!["cargo", "fmt", "--manifest-path", value, "--", "--check"],
                vec!["cargo", "fmt", "--check", "--manifest-path", value],
            ] {
                let why = denied_argv(&argv);
                assert!(why.contains(only), "{argv:?}: {why}");
            }
        }
        let app = "app/src-tauri/Cargo.toml";
        let mobile = "mobile/src-tauri/Cargo.toml";
        for (argv, want) in [
            (
                &["cargo", "fmt", "--check", "--manifest-path"][..],
                "needs a value",
            ),
            (
                &["cargo", "fmt", "--check", "--manifest-path="],
                "needs a value",
            ),
            (
                &["cargo", "fmt", "--manifest-path", "--check"],
                "needs a value",
            ),
            (
                &[
                    "cargo",
                    "fmt",
                    "--check",
                    "--manifest-path",
                    app,
                    "--manifest-path",
                    mobile,
                ],
                "at most once",
            ),
            (&["cargo", "fmt", "--manifest-path", app], FMT_CHECK_ONCE),
            (
                &[
                    "cargo",
                    "fmt",
                    "--manifest-path",
                    app,
                    "--",
                    "--check",
                    "--emit",
                    "files",
                ],
                FMT_AFTER_SEPARATOR,
            ),
            (
                &[
                    "cargo",
                    "fmt",
                    "--manifest-path",
                    app,
                    "--check",
                    "--locked",
                ],
                r#"cargo fmt flag "--locked" is not allowed"#,
            ),
            (
                &[
                    "cargo",
                    "fmt",
                    "--manifest-path",
                    app,
                    "--check",
                    "--config",
                    "build.jobs=2",
                ],
                r#"cargo fmt flag "--config" is not allowed"#,
            ),
            (
                &[
                    "cargo",
                    "fmt",
                    "--manifest-path",
                    app,
                    "--check",
                    "src/main.rs",
                ],
                "cargo fmt argument",
            ),
            (
                &[
                    "cargo",
                    "+nightly",
                    "fmt",
                    "--manifest-path",
                    app,
                    "--check",
                ],
                "toolchain",
            ),
        ] {
            let why = denied_argv(argv);
            assert!(why.contains(want), "{argv:?}: {why}");
        }
        // The crate check holds for fmt too: a crate the reader found unfit is refused.
        let mut unfit = facts();
        for (m, state) in &mut unfit.tauri_crates {
            if *m == app {
                *state = Err("app/src-tauri in the checkout is a link".into());
            }
        }
        let why = denied(
            &config(),
            &request(&["cargo", "fmt", "--manifest-path", app, "--", "--check"]),
            &unfit,
        );
        assert!(
            why.contains("app/src-tauri in the checkout is a link"),
            "{why}"
        );
    }

    #[test]
    fn a_tauri_run_keeps_every_other_cargo_rule() {
        let app = "app/src-tauri/Cargo.toml";
        for (argv, want) in [
            (
                &["cargo", "build", "--manifest-path", app][..],
                "needs --locked or --frozen",
            ),
            (
                &[
                    "cargo",
                    "build",
                    "--locked",
                    "--manifest-path",
                    app,
                    "--target-dir",
                    "/tmp/t",
                ],
                r#"cargo flag "--target-dir" is not allowed"#,
            ),
            (
                &[
                    "cargo",
                    "build",
                    "--locked",
                    "--manifest-path",
                    app,
                    "-j",
                    "2",
                ],
                r#"cargo flag "-j" is not allowed"#,
            ),
            (
                &[
                    "cargo",
                    "build",
                    "--locked",
                    "--manifest-path",
                    app,
                    "--config",
                    "build.jobs=2",
                ],
                r#"cargo flag "--config" is not allowed"#,
            ),
            (
                &[
                    "cargo",
                    "+nightly",
                    "build",
                    "--locked",
                    "--manifest-path",
                    app,
                ],
                "toolchain",
            ),
        ] {
            let why = denied_argv(argv);
            assert!(why.contains(want), "{argv:?}: {why}");
        }
        // The request may not name the build folder either, even the one the service would set.
        let mut req = request(&["cargo", "build", "--locked", "--manifest-path", app]);
        req.env.insert(
            TARGET_DIR_ENV.into(),
            "/Volumes/HyllaBuild/hylla-build-wt-ada-tauri".into(),
        );
        let why = denied(&config(), &req, &facts());
        assert!(why.contains("is not allowed; only"), "{why}");
    }

    #[test]
    fn a_tauri_run_whose_sibling_is_another_lanes_own_folder_is_denied() {
        // A lane named `wt-ada-tauri` owns `hylla-build-wt-ada-tauri`, ada's app sibling.
        let mut facts = facts();
        facts.worktrees.push("/repo/lanes/wt-ada-tauri".into());
        let app = request(&[
            "cargo",
            "build",
            "--locked",
            "--manifest-path",
            "app/src-tauri/Cargo.toml",
        ]);
        let denied = check(&config(), &app, &facts).unwrap_err();
        assert!(
            denied
                .reason
                .contains("is another worktree's own build folder"),
            "{denied:?}"
        );
        // The volume's path reaches only the operator.
        assert!(!denied.reason.contains("/Volumes"), "{denied:?}");
        assert!(
            denied
                .detail
                .as_deref()
                .is_some_and(|d| d.contains("hylla-build-wt-ada-tauri")),
            "{denied:?}"
        );
        // The other crate's sibling is no lane's, so its run goes on.
        let mobile = request(&[
            "cargo",
            "build",
            "--locked",
            "--manifest-path",
            "mobile/src-tauri/Cargo.toml",
        ]);
        assert!(check(&config(), &mobile, &facts).is_ok());
    }

    #[test]
    fn a_tauri_crate_the_reader_found_unfit_or_did_not_read_is_denied() {
        let app = "app/src-tauri/Cargo.toml";
        let tauri = request(&["cargo", "check", "--locked", "--manifest-path", app]);
        let mut unfit = facts();
        for (m, state) in &mut unfit.tauri_crates {
            if *m == app {
                *state = Err("app/src-tauri in the checkout is a link".into());
            }
        }
        let why = denied(&config(), &tauri, &unfit);
        assert!(
            why.contains("app/src-tauri in the checkout is a link"),
            "{why}"
        );
        let mut unread = facts();
        unread.tauri_crates.retain(|(m, _)| *m != app);
        let why = denied(&config(), &tauri, &unread);
        assert!(why.contains("was not read"), "{why}");
        // A plain run never needs them.
        assert!(check(&config(), &request(CARGO_OK), &unread).is_ok());
    }
}
