//! `lane`: the one route for git writes in this repository's worktrees.

use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime};

use camino::{Utf8Path, Utf8PathBuf};
use clap::{Parser, Subcommand};
use hylla_lane::cmd::{commit, cut, free, land, own, prepare, release, status, sync};
use hylla_lane::{Done, EXIT_PARTIAL, Error, TOOL, log};

const ABOUT: &str = "The one route for git writes in this repository's worktrees.

--as is the caller's claim: your board session name. It is only the key the tool reads the \
declared agent type by; the spelling of the name grants nothing. It keeps honest agents in order; \
it is not a security boundary. The tool cannot see whether a helper (subagent) calls it, and a \
helper never runs lane commit.

Every command but status reads the agent type the board declares for that name with hylla --json \
board agents (the hylla program found on PATH): the session that holds the name now and the agent \
record that holds it. A session whose declared agent type is orch may run every command on any \
worktree. One whose type is builder may only commit, and only in the lane recorded as its own. \
Every other type only reads. When the type cannot be known for certain (the hylla program is \
missing, fails, does not answer within 10 s or prints no agents list; no running session holds \
the name, no agent record holds it, or the list names it twice), the command refuses (77). A \
hylla program that cannot answer is repaired by the developer with the install, \
scripts/stable-install.sh. A list that says a lock could not be read refuses only a name it does \
not hold. A name the session held before, or an older spelling of it, is refused: pass the \
session's current board name. The tool takes no type from a flag or a variable: it removes every \
HYLLA_ variable from the hylla program's environment, and trusts PATH to find hylla as it does \
git, gh and wt.

Every call that parses appends one JSON line to the main checkout's \
.hylla/logs/lane/<UTC date>.jsonl. A line that cannot be written is one warning on stderr and \
never changes the result. The call that makes a day's file removes the day files dated more than \
30 days before it.

lane land runs the main checkout's xtask (cargo run --locked --quiet --package xtask -- \
gate-proof) for \
the proof, then pushes, opens or reuses the pull request and merges it with gh. With --hosted it \
pushes and opens the pull request first, and the proof is the hosted gate's gate check on its \
exact head commit, which xtask reads with gh. When the lane's head adds only clean merges of \
origin/main to the head origin holds, that pushed head is judged and nothing is pushed; if its \
proof refuses or its pull request was closed, it refuses too and pushes nothing, unless \
--push-head asks it to push the lane's head and judge that. When the lane's head holds real \
commits over the pushed head, the branch has an open pull request and the pushed head's hosted \
run passed or has no verdict yet, it refuses and pushes nothing, as it does when the pushed \
head's pull request was closed: --pushed-head lands the pushed head and leaves \
the newer commits unpushed in the lane, --push-head pushes the lane's head and so cancels that \
run; a refused run is worth nothing, so then the lane's head is pushed with no flag. Right before \
the merge, --hosted refuses when origin/main holds commits the head lacks that meet the head's own \
change: under xtask/ or .github/, or in a crate the head's change reaches, as the main checkout's \
xtask says (cargo run --locked --quiet --package xtask -- gate-overlap); merge main into the lane \
with lane sync, then --push-head pushes the lane's head for a new gate run. --tooling refuses the \
same way when main moved under xtask/ or a tool folder the change changes too. It never deletes \
a branch, never forces a push and never passes --admin or --auto; --hosted --batch removes only \
the batch branch it made. --hosted --batch <lane> <lane>... lands several lanes' open pull \
requests on one hosted run of origin/main with each head merged in, through one batch pull \
request merged with a merge commit; the main-moved check is not asked there, since the run \
tests the exact tree main gets. A red batch stays open; --drop with --batch removes its branch and \
closes its pull request. After the merge it syncs every \
other lane as lane sync --all does and, when the merge changed .hylla/constitutions.json, runs the rules \
install (cargo run --locked --quiet --package xtask -- constitution install --root <checkout>, \
answered yes unless its list names a generated file a person changed) from the main checkout for \
the main checkout and each lane it merged into. Last, it frees the landed lane's build output \
(its build folders on /Volumes/HyllaBuild and /Volumes/HyllaGate, never one cargo or any process \
uses), unless --keep-build; lane free does the same by hand for a lane whose branch landed. A \
folder left or a freeing that fails never changes the landing's exit code.

Exit codes: 0 done; 1 failure; 2 usage; 3 sync skipped, aborted or kept a conflict in a lane, or \
land's sync or rules install after its merge left work, which it prints, or a pull request of \
a --batch that GitHub does not show merged after the batch merge, or free left a build \
folder; 75 land --hosted found \
no hosted gate verdict yet (no run, its gate check queued or running, or its run in flight \
again) or --wait ran out, and \
merged nothing; 77 refused by a rule, land --hosted's refused pushed head and a lane ahead of a \
pushed head whose run may still land (no job of it failed or timed out yet) included, with \
nothing pushed, and a head main moved past where the two changes meet, with nothing merged, and with \
--batch one lane alone, a lane not ready, a conflict, a red batch (left open), a batch pull \
request closed while its branch is left, and a batch branch that does not hold the batch.";

#[derive(Parser)]
#[command(name = TOOL, version = version(), about = ABOUT)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Show each worktree: its path, branch, owner, and whether it is clean. Reads git only.
    Status,
    /// Commit in your own lane: one lowercase conventional subject, no body, no trailer.
    ///
    /// With paths, stages only those paths. With none, stages changes to tracked files and
    /// refuses when untracked files exist. Never on main or in the main checkout. A lane in the
    /// middle of a merge refuses; a session whose declared agent type is orch finishes the merge
    /// with --conclude-merge.
    Commit {
        /// Your board session name (a claim, not a proof).
        #[arg(long = "as", value_name = "NAME")]
        name: String,
        /// The subject, like "fix(board): the move keeps its rank".
        #[arg(
            short = 'm',
            long = "message",
            value_name = "SUBJECT",
            required_unless_present = "conclude_merge"
        )]
        subject: Option<String>,
        /// Declared agent type orch only: finish the merge in progress here with git's own merge message, once every
        /// conflict is resolved and staged. Takes no -m and no paths.
        #[arg(long, conflicts_with_all = ["subject", "paths"])]
        conclude_merge: bool,
        /// Paths to stage, relative to where you run lane or absolute inside the lane.
        #[arg(value_name = "PATH")]
        paths: Vec<String>,
    },
    /// Declared agent type orch only: start a new branch from origin/main for a builder and record the owner.
    ///
    /// With --slot, the branch starts in that standing worktree, which must be clean. Without
    /// it, worktrunk makes a new lane and copies the main checkout's ignored files into it.
    /// A second run finishes a cut that stopped part-way.
    Cut {
        /// Your board session name (a claim, not a proof).
        #[arg(long = "as", value_name = "NAME")]
        name: String,
        /// The builder's board session name, recorded as the lane's owner.
        #[arg(long = "for", value_name = "BUILDER")]
        builder: String,
        /// The new branch's name.
        branch: String,
        /// The absolute path of a standing worktree to reuse.
        #[arg(long)]
        slot: Option<Utf8PathBuf>,
    },
    /// Declared agent type orch only: record who owns an existing lane.
    Own {
        /// Your board session name (a claim, not a proof).
        #[arg(long = "as", value_name = "NAME")]
        name: String,
        /// The owner's board session name.
        #[arg(long = "for", value_name = "BUILDER")]
        builder: String,
        /// The lane's absolute path.
        path: Utf8PathBuf,
    },
    /// Declared agent type orch only: fetch origin once, then merge origin/main into lanes.
    ///
    /// A lane with uncommitted, untracked or ignored files is merged when none sits at a path
    /// main brings; else it is skipped, with those paths named. A busy or detached lane is
    /// skipped and named, and so is the gate's checkout while its round runs. A lane that needs
    /// main while a cargo build holds cargo's lock in one of its build folders (the folder its
    /// .hylla/cargo-build.toml names, or target, with the -tauri and -mobile siblings, and the
    /// folder its .hylla/cargo-tauri.toml names) is skipped and named: sync it again when the run
    /// ends. A conflict is
    /// aborted and named, unless --keep-conflict names the lane. A lane with uncommitted changes
    /// to tracked files is test-merged first (git merge-tree) and left untouched on a conflict or
    /// with staged changes. The main checkout only fast-forwards.
    Sync {
        /// Your board session name (a claim, not a proof).
        #[arg(long = "as", value_name = "NAME")]
        name: String,
        /// The absolute path of one lane; the default is the lane you run lane in.
        #[arg(long, conflicts_with = "all")]
        lane: Option<Utf8PathBuf>,
        /// Every lane.
        #[arg(long)]
        all: bool,
        /// The absolute path of one lane to merge into; on a conflict the merge stays in
        /// progress and the conflicting files are named. Finish it with lane commit
        /// --conclude-merge. A lane with a live cargo build is skipped as without this flag.
        #[arg(long, value_name = "LANE", conflicts_with_all = ["lane", "all"])]
        keep_conflict: Option<Utf8PathBuf>,
    },
    /// Declared agent type orch only: remove a clean lane through worktrunk. Never the main or the gate checkout.
    Release {
        /// Your board session name (a claim, not a proof).
        #[arg(long = "as", value_name = "NAME")]
        name: String,
        /// The lane's absolute path.
        path: Utf8PathBuf,
    },
    /// Declared agent type orch only: land this lane's HEAD on main through a pull request, once it carries its proof.
    ///
    /// The main checkout's xtask judges the proof: a changed-job receipt for the exact commit, or
    /// with --docs-only, only docs or rules paths changed; with --install-script, only the install
    /// script and its test file; with --tooling, only tooling or docs paths; with --hosted, the hosted
    /// gate's gate check passed on the pull request's exact head commit. The lane must be clean. A second run
    /// after a lost reply repeats no write and does the work after the merge again. After it, the main checkout fast-forwards and
    /// every other lane is synced as lane sync --all does, a lane with a live cargo build skipped
    /// and named; when the merge changed
    /// .hylla/constitutions.json, the rules install runs in the main checkout and in each lane the
    /// sync merged into. What is left undone is printed, one line per lane, and exits 3.
    Land {
        /// Your board session name (a claim, not a proof).
        #[arg(long = "as", value_name = "NAME")]
        name: String,
        /// Land a docs or rules change with no gate round.
        #[arg(long, conflicts_with_all = ["install_script", "tooling", "hosted"])]
        docs_only: bool,
        /// Land a change to the install script alone with no gate round, once its own tests ran
        /// and a verifier read it; refused while a gate round runs.
        #[arg(long, conflicts_with_all = ["tooling", "hosted"])]
        install_script: bool,
        /// Land a tooling change with no gate round, once lint and the tool's own tests pass on
        /// the exact commit. Tooling is xtask/, .claude/hooks/, .hylla/lane/, .hylla/build-clean/,
        /// .hylla/launcher/, .hylla/explain-kit/, the tools workspace's .hylla/Cargo.toml and
        /// .hylla/Cargo.lock, and scripts/ other than the install script.
        /// Refuses (77) right before the merge when origin/main moved since the commit under
        /// xtask/ or under a tool folder the change changes too; the tools workspace's manifest
        /// or lock counts as both .hylla/lane/ and .hylla/build-clean/.
        #[arg(long, conflicts_with = "hosted")]
        tooling: bool,
        /// Land on the hosted gate: push, open the pull request, then land only when the hosted
        /// gate's gate check (its fan-in job) completed with success on the exact head commit. No
        /// local receipt is asked. A failed check prints its failed jobs and run and refuses (77);
        /// no verdict yet exits 75 and merges nothing. When the lane's head adds only clean
        /// merges of origin/main to the branch origin holds, nothing is pushed and origin's tip is
        /// judged and merged; if its proof refuses or its pull request was closed, nothing is
        /// pushed and the landing refuses (77), so that tip's hosted run stands. When the lane's
        /// head holds real commits over origin's tip and the tip's open pull request has a run
        /// that passed or has no verdict yet, nothing is pushed and the landing refuses (77); a
        /// tip whose run was refused, or whose run in flight already has a job that concluded
        /// failure or timed_out, is replaced by a push of the lane's head. Right before the merge,
        /// a head that lacks commits of origin/main which meet its own change (under xtask/ or
        /// .github/, or in a crate its change reaches, as xtask gate-overlap says) refuses (77):
        /// merge main into the lane with lane sync, then --push-head pushes the lane's head; a
        /// green tip under clean merges of such a main is replaced by the lane's head only with
        /// --push-head.
        #[arg(long)]
        hosted: bool,
        /// With --hosted: push the lane's head and judge it in place of origin's tip when the tip
        /// was refused, its pull request was closed, main moved since it where the two changes
        /// meet, or the lane holds real commits over it. The push starts a new hosted run, which
        /// cancels the tip's run. A tip that passes, is behind only clean merges of main and meets
        /// no newer main still lands with nothing pushed.
        #[arg(
            long,
            requires = "hosted",
            conflicts_with_all = ["docs_only", "install_script", "tooling", "pushed_head"]
        )]
        push_head: bool,
        /// With --hosted: judge and land origin's tip of the branch as it is and push nothing,
        /// also when the lane holds newer commits; they stay in the lane, unlanded and unpushed.
        /// Refuses (77) when origin has no branch the lane's head is at or ahead of, and as
        /// diverged when origin's branch holds commits the lane lacks.
        #[arg(
            long,
            requires = "hosted",
            conflicts_with_all = ["docs_only", "install_script", "tooling"]
        )]
        pushed_head: bool,
        /// With --hosted: wait for a verdict that is not there yet, one look every 30 s. Every
        /// wait of one run shares the one budget of --wait-minutes, counted from its first wait.
        // clap drops a requirement that conflicts with a flag given, so the conflicts are named.
        #[arg(
            long,
            requires = "hosted",
            conflicts_with_all = ["docs_only", "install_script", "tooling"]
        )]
        wait: bool,
        /// With --wait: the longest wait, in minutes.
        #[arg(
            long,
            requires = "wait",
            conflicts_with_all = ["docs_only", "install_script", "tooling"],
            value_name = "MINUTES",
            default_value_t = land::DEFAULT_WAIT_MINUTES,
            value_parser = clap::value_parser!(u64).range(1..=1440)
        )]
        wait_minutes: u64,
        /// Leave the landed lane's build folders as they are; by default they are freed after
        /// the merge.
        #[arg(long)]
        keep_build: bool,
        /// With --hosted: land the open pull requests of these lanes (two or more absolute
        /// paths, in this order) on one hosted run. It merges each lane's pushed head into
        /// origin/main without a worktree, pushes the result to a new branch batch-<9 hex digits
        /// of a hash of main and the heads>, and opens one pull request for it; a conflict refuses (77) and pushes
        /// nothing. Green, with main and every head as they were, it merges that pull request
        /// with a merge commit and checks that GitHub shows each lane's pull request merged (3
        /// when one does not); red or with no hosted proof, it refuses (77) and leaves the batch
        /// pull request and its branch open, so a job that failed before our code ran can run
        /// again on GitHub and the same command lands it, or --drop drops it; no verdict yet
        /// exits 75. A batch built on a head that moved since, or on a main that moved since
        /// where it meets the batch's change (the main-moved rule of a single landing), is
        /// closed and built again; a main that moved where it meets nothing merges it as it
        /// is, and the run names which proof the merge had. The branch is named after main and
        /// the pull requests and heads, so the same command run again, by any git identity,
        /// finds the same batch, also on an older main. It runs from any checkout.
        #[arg(
            long,
            value_name = "LANE",
            num_args = 1..,
            requires = "hosted",
            conflicts_with_all = ["docs_only", "install_script", "tooling", "push_head", "pushed_head"]
        )]
        batch: Vec<Utf8PathBuf>,
        /// With --batch: drop every batch of these lanes, on origin/main as it is now or on an
        /// older main, and on their current heads or on older ones. For each it removes the batch branch first (GitHub closes a pull request
        /// whose branch is deleted), then closes the batch pull request if it still reads open;
        /// each step is skipped when done, and it says so when there is no such batch. It merges
        /// and lands nothing, and exits 0.
        #[arg(long, requires = "batch", conflicts_with = "wait")]
        drop: bool,
    },
    /// Declared agent type orch only: give an existing worktree that worktrunk did not make (the stable app's
    /// checkout) the build settings a new lane gets.
    ///
    /// Runs the pre-start hook hylla-build of .config/wt.toml for that worktree, as wt switch
    /// --create runs it for a new lane: it claims and marks the build folder and writes
    /// .hylla/cargo-build.toml. Then it writes .hylla/cargo-tauri.toml, naming the folder's -tauri
    /// sibling. A worktree whose build file already names its folder on a build volume keeps it.
    /// It refuses the main and the gate checkout, a path git does not list, unapproved hooks, and a
    /// worktree whose .config/wt.toml differs from the main checkout's. It deletes nothing.
    Prepare {
        /// Your board session name (a claim, not a proof).
        #[arg(long = "as", value_name = "NAME")]
        name: String,
        /// The worktree's absolute path.
        path: Utf8PathBuf,
    },
    /// Declared agent type orch only: free the build output of a lane whose branch landed, as lane land does after
    /// its merge.
    ///
    /// The lane's head must be in origin/main, or add only clean merges of it. Only the lane's
    /// own build folders directly in /Volumes/HyllaBuild or /Volumes/HyllaGate are touched; a
    /// folder a cargo build holds or where any process has a file open is left, and named.
    Free {
        /// Your board session name (a claim, not a proof).
        #[arg(long = "as", value_name = "NAME")]
        name: String,
        /// The lane's absolute path.
        path: Utf8PathBuf,
    },
}

/// The package version, and the commit the binary was built from when the build named one.
fn version() -> &'static str {
    match option_env!("LANE_BUILD_COMMIT") {
        Some(commit) => {
            let text = format!("{} (commit {commit})", env!("CARGO_PKG_VERSION"));
            Box::leak(text.into_boxed_str())
        }
        None => concat!(env!("CARGO_PKG_VERSION"), " (commit unknown)"),
    }
}

impl Command {
    /// What the call is and what it acts on, for the log.
    fn call(&self) -> log::Call {
        let (name, command, target) = match self {
            Self::Status => (None, "status", None),
            Self::Commit {
                name,
                conclude_merge,
                ..
            } => (
                Some(name),
                "commit",
                conclude_merge.then(|| "conclude-merge".to_owned()),
            ),
            Self::Cut {
                name,
                builder,
                branch,
                slot,
            } => {
                let mut target = format!("{branch} for {builder}");
                if let Some(slot) = slot {
                    target.push_str(&format!(" in {slot}"));
                }
                (Some(name), "cut", Some(target))
            }
            Self::Own {
                name,
                builder,
                path,
            } => (Some(name), "own", Some(format!("{path} for {builder}"))),
            Self::Sync {
                name,
                lane,
                all,
                keep_conflict,
            } => {
                let target = match (keep_conflict, lane, all) {
                    (Some(p), _, _) => Some(format!("{p} keep-conflict")),
                    (None, Some(p), _) => Some(p.to_string()),
                    (None, None, true) => Some("all".to_owned()),
                    (None, None, false) => None,
                };
                (Some(name), "sync", target)
            }
            Self::Release { name, path } => (Some(name), "release", Some(path.to_string())),
            Self::Free { name, path } => (Some(name), "free", Some(path.to_string())),
            Self::Prepare { name, path } => (Some(name), "prepare", Some(path.to_string())),
            Self::Land {
                name,
                docs_only,
                install_script,
                tooling,
                hosted,
                wait,
                push_head,
                pushed_head,
                batch,
                drop,
                ..
            } => (
                Some(name),
                "land",
                land_mode(*docs_only, *install_script, *tooling, *hosted)
                    .flag()
                    .map(|f| {
                        let mut words = vec![f.trim_start_matches('-')];
                        if !batch.is_empty() {
                            words.push("batch");
                        }
                        if *drop {
                            words.push("drop");
                        }
                        if *wait {
                            words.push("wait");
                        }
                        words.extend(batch.iter().map(|p| p.as_str()));
                        if *push_head {
                            words.push("push-head");
                        }
                        if *pushed_head {
                            words.push("pushed-head");
                        }
                        words.join(" ")
                    }),
            ),
        };
        log::Call {
            name: name.cloned(),
            command,
            target,
        }
    }
}

/// The proof `lane land` asks for; clap lets at most one of the flags through.
fn land_mode(docs_only: bool, install_script: bool, tooling: bool, hosted: bool) -> land::Mode {
    if hosted {
        land::Mode::Hosted
    } else if docs_only {
        land::Mode::DocsOnly
    } else if install_script {
        land::Mode::InstallScript
    } else if tooling {
        land::Mode::Tooling
    } else {
        land::Mode::Gate
    }
}

fn current_dir() -> Result<Utf8PathBuf, Error> {
    let cwd = std::env::current_dir().map_err(|source| Error::Io {
        what: "read the current folder".into(),
        source,
    })?;
    Utf8PathBuf::from_path_buf(cwd)
        .map_err(|p| Error::Failed(format!("the current folder {} is not UTF-8", p.display())))
}

/// What a command made or found, for the log: the commit `commit` made or `land`'s merge
/// commit, and `land`'s pull request.
#[derive(Default)]
struct Made {
    commit: Option<String>,
    pr: Option<u64>,
}

/// Runs `command` in `cwd`.
fn run(command: Command, cwd: &Utf8Path) -> (Result<Done, Error>, Made) {
    let done = match command {
        Command::Status => status::run(cwd),
        Command::Commit {
            name,
            subject,
            conclude_merge,
            paths,
        } => {
            let made = match (conclude_merge, subject) {
                (true, _) => commit::conclude(cwd, &name),
                (false, Some(subject)) => commit::run(
                    cwd,
                    &commit::Args {
                        name: &name,
                        subject: &subject,
                        paths: &paths,
                    },
                ),
                (false, None) => Err(Error::Failed("pass the subject with -m".into())),
            };
            return match made {
                Ok((done, id)) => (
                    Ok(done),
                    Made {
                        commit: Some(id),
                        pr: None,
                    },
                ),
                Err(e) => (Err(e), Made::default()),
            };
        }
        Command::Cut {
            name,
            builder,
            branch,
            slot,
        } => cut::run(
            cwd,
            &cut::Args {
                name: &name,
                builder: &builder,
                branch: &branch,
                slot: slot.as_deref(),
            },
        ),
        Command::Own {
            name,
            builder,
            path,
        } => own::run(cwd, &name, &builder, &path),
        Command::Sync {
            name,
            lane,
            all,
            keep_conflict,
        } => {
            let target = match (&keep_conflict, &lane, all) {
                (Some(p), _, _) | (None, Some(p), _) => sync::Target::Lane(p),
                (None, None, true) => sync::Target::All,
                (None, None, false) => sync::Target::Here,
            };
            sync::run(cwd, &name, &target, keep_conflict.is_some())
        }
        Command::Release { name, path } => release::run(cwd, &name, &path),
        Command::Free { name, path } => free::run(cwd, &name, &path),
        Command::Prepare { name, path } => prepare::run(cwd, &name, &path),
        Command::Land {
            name,
            docs_only,
            install_script,
            tooling,
            hosted,
            wait,
            wait_minutes,
            push_head,
            pushed_head,
            keep_build,
            batch,
            drop,
        } => {
            let mode = land_mode(docs_only, install_script, tooling, hosted);
            let wait = wait.then(|| Duration::from_secs(wait_minutes * 60));
            if !batch.is_empty() {
                return match land::run_batch(cwd, &name, &batch, wait, keep_build, drop) {
                    Ok((done, landed)) => (
                        Ok(done),
                        Made {
                            commit: landed.merge,
                            pr: landed.pr,
                        },
                    ),
                    Err(e) => (Err(e), Made::default()),
                };
            }
            let pick = match (push_head, pushed_head) {
                (true, _) => land::Pick::PushHead,
                (false, true) => land::Pick::PushedHead,
                (false, false) => land::Pick::Plain,
            };
            return match land::run(cwd, &name, mode, wait, pick, keep_build) {
                Ok((done, landed)) => (
                    Ok(done),
                    Made {
                        commit: landed.merge,
                        pr: landed.pr,
                    },
                ),
                Err(e) => (Err(e), Made::default()),
            };
        }
    };
    (done, Made::default())
}

fn main() -> ExitCode {
    #[cfg(target_os = "macos")]
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new("check-cleanup-request-scope"))
    {
        let args: Vec<_> = std::env::args_os()
            .skip(2)
            .map(std::path::PathBuf::from)
            .collect();
        if let [main, lane, base, operation, targets @ ..] = args.as_slice()
            && let Some(operation) = operation.to_str()
            && !targets.is_empty()
        {
            return match hylla_lane::free::verify_worker(main, lane, base, operation, targets) {
                Ok(lock) => {
                    println!("{}", lock.display());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{TOOL}: {e}");
                    ExitCode::FAILURE
                }
            };
        }
        return ExitCode::FAILURE;
    }
    // A usage error exits inside parse, so it writes no log line.
    let cli = Cli::parse();
    let at = SystemTime::now();
    let started = Instant::now();
    let call = cli.command.call();
    let (result, made, cwd) = match current_dir() {
        Ok(cwd) => {
            let (result, made) = run(cli.command, &cwd);
            (result, made, Some(cwd))
        }
        Err(e) => (Err(e), Made::default(), None),
    };
    let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let mut entry = log::Entry::new(call, at, cwd.as_deref(), &result, made.commit, ms);
    entry.pr = made.pr;
    log::record(cwd.as_deref(), &entry);
    match result {
        Ok(Done::All) => ExitCode::SUCCESS,
        Ok(Done::Partial) => ExitCode::from(EXIT_PARTIAL),
        Err(e) => {
            eprintln!("{TOOL}: {e}");
            ExitCode::from(e.exit_code())
        }
    }
}
