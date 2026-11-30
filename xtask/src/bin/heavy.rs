//! `heavy`: the heavy queue's thin client. It sends one request over the service's socket and
//! turns the reply into output and an exit code; it decides nothing itself.
//!
//! A lane is known by its own checkout. `submit` and `run` send only `--checkout`, the absolute
//! path of the lane's own worktree, and never read a credential file. `wait`, `cancel`,
//! `result`, `list` and the notice commands send `--checkout` when it is given. `--holder` is an
//! optional label on those commands: the client prints it on stderr and sends nothing of it, since
//! the lane's folder name is its holder.
//!
//! An operator is known by its credential: `submit-job`, `run-job` and `operator`, and the other
//! commands without `--checkout`, send the credential read from the file `HEAVY_CREDENTIAL_FILE`
//! names ([`xtask::heavy_queue::file_issuer::read_credential_file`]). The client refuses a path
//! that is not absolute, a link, anything but a regular file, a file another user owns or one group
//! or other may open, and a file over 256 bytes; it never prints the credential. The file's mode
//! keeps other users out, not this user's own processes: any of them can read it. This keeps
//! honest agents in order; it is no defence against a hostile process of the same user.
//!
//! `serve` starts the service real sessions submit to ([`xtask::heavy_queue::serve`]), from the
//! main checkout, and prints what it does not prove each time it starts.
//!
//! `submit-job` and `run-job` start an operator job the service's config declares whole, by its
//! name, as an operator named in that config ([`xtask::heavy_queue::operator_job`]). They send
//! only the job's name, the requester and a key; the wait, result, list, notices, dedup by key and
//! reconnect are an ordinary run's.
//!
//! Each command a lane sends with `--checkout` prints the lane's open warnings on stderr first,
//! `heavy: warning: ...`: each of its runs past the service's `run_warn_secs`, or whose processes
//! keep its slot past `leftover_warn_secs` after its main program ended, with what still lives and
//! the command that stops it. It reads the service's state and claims no notice; a service older
//! than that request prints nothing.
//!
//! `run` and `wait` print a progress line each time the service sends one (every 30 s): the
//! run's state and the reason the service gives (why a queued run waits, such as the load or the
//! gate's job, or what keeps a running run's slot), the first time and each time either changes.
//! While neither changes, the line says only `heavy: <id> still <state>`.
//!
//! `stop <id> --checkout <abs>` stops the asker's own running run, as an operator's `stop-run`
//! does: the runner sends its group one SIGTERM under its own identity checks and one SIGKILL after
//! its grace, and once its main program ended each process a proven link ties to it gets its own,
//! each checked right before the send. It prints the service's line and exits 0; another lane's
//! run, an operator job and a queued run (`cancel` ends that) are denied (77), and nothing
//! changes. A process the run's token alone found is never signalled by it. A service older than
//! this op answers `heavy: error: not a request: ...`, exit 1.
//!
//! `cancel <id> --checkout <abs>` ends the asker's own run while it is still queued: it took no
//! slot and has no process, so nothing is signalled. It prints the run's end as `wait` does, with
//! the same exit code (70 for the cancelled run). A run that is running or has ended, another
//! session's run and an operator job are denied (77), and nothing changes. A service older than
//! this op answers with its parse refusal, `heavy: error: not a request: ...`, exit 1, and nothing
//! changes there either.
//!
//! `operator <action> <id> --holder <operator> --reason <text>` is an operator's act on any run of
//! any holder, for a holder the service's config names in `[operators]`
//! ([`xtask::heavy_queue::protocol::Op::OperatorAct`]). The actions are the service console's own
//! commands, through its same checks: `clear-job` and `clear-job-attest`, `reconcile` and
//! `reconcile-attest`, `stop-job`, which sends a running operator job its one SIGTERM, and one
//! SIGKILL after its grace if its program is still the service's own unreaped child; and
//! `cancel-run`, which ends a queued run cancelled, and `stop-run`, which asks the runner to end
//! a running one with its one SIGTERM, and with one SIGKILL after its grace if the run is still
//! the service's own unreaped child. Two more reach a run or an operator job that a restart found
//! live, which the plain stops refuse since this service is not its parent: `stop-run-attest` and
//! `stop-job-attest` send its recorded group one SIGTERM on the operator's word, only while the
//! recorded leader's pid still has its recorded start time, once while the service runs, and never
//! a SIGKILL. `stop-pid-attest --pid <pid> --start <start>` asks the runner to send one process
//! of a live playwright, knip or vitest run that the run's token alone found, as the run's warning
//! names it, one SIGTERM once it has read it again, and never a SIGKILL. The reason is required, 1 to 500 bytes with no control character; the service audits
//! it whole and notices the act to the operator. It prints the console's line for the act and exits
//! 0 when the act changed something or found it already done; a refusal prints the line as a denial
//! and exits 77, and nothing changes. Any other requester is denied (77) with one fixed text. A
//! service older than this op, or than an action, answers with its parse refusal, `heavy: error:
//! not a request: ...`, exit 1, and nothing changes there.
//!
//! `serve-fixture --config <toml>` is fixture proof only and needs no credential from outside: in
//! one process it runs a private service with no socket, one in-process lane and the fixture
//! runner's fixed offline job twice, one run after the other, then stops it
//! ([`xtask::heavy_queue::demo`]). Its exit codes are its own: 0 for two passed runs and a
//! confirmed stop, 64 for a config refused, 1 for anything else.
//!
//! `accept --reservation <slot folder> --line <holder line> --install-root <absolute path>` is the
//! operator's live acceptance of `serve-fixture` under orch's reservation
//! ([`xtask::heavy_queue::acceptance::run_accept`]): orch prints the full command, the install
//! root among it; it runs only as the pinned install orch made in that root, takes its pins from
//! that install, only reads the reservation and prints one final line. Its exit codes are its
//! own: 0 for COMPLETED, 1 for UNRESOLVED, 64 for REFUSED.
//!
//! Exit codes: a run's own code for an ok or failed run; 70 for a run that ended without one; 69
//! for no service, or a service gone before the end; 75 for a result of a run not yet finished; 77
//! for a denial; 124 for a wait that timed out; 64 for a usage error; 1 for a service error. A
//! program may return any of these itself, so the last stderr line, `heavy: r<N> <state> exit
//! <code>`, is the authoritative result. The line before it names the asker's own run's output
//! file, `heavy: r<N> output <path>`, under the folder of the `--socket` path as given, which
//! is not resolved; it says when no file is there, and with a `--socket` not named `sock` it says
//! the path is not known. stdout is the same with or without that line.

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    cli::main()
}

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    eprintln!("heavy: macOS only");
    std::process::ExitCode::from(69)
}

#[cfg(target_os = "macos")]
mod cli {
    use std::collections::BTreeMap;
    use std::ffi::{OsStr, OsString};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::ExitCode;

    use xtask::heavy_queue::acceptance::{self, AcceptArgs, AcceptEnd};
    use xtask::heavy_queue::demo;
    use xtask::heavy_queue::file_issuer;
    use xtask::heavy_queue::identity::Credential;
    use xtask::heavy_queue::outbox::EventId;
    use xtask::heavy_queue::protocol::{
        self, Client, ListView, Op, OperatorAction, PidStart, Reply, Requester, RunRow, exit,
    };
    use xtask::heavy_queue::serve;
    use xtask::heavy_queue::service::SOCKET_FILE;
    use xtask::heavy_queue::store::{self, RunId, State};

    /// The socket in the state folder the queue's config names on this Mac; `--socket` points
    /// elsewhere.
    const DEFAULT_SOCKET: &str = "/Volumes/HyllaBuild/heavy-queue/sock";

    /// Names the file an operator's credential is read from.
    const CREDENTIAL_FILE_ENV: &str = "HEAVY_CREDENTIAL_FILE";

    const USAGE: &str = "usage: heavy [--socket <path>] <command>
  serve [--config <toml>]           (no --socket; started in the main checkout, it reads
                                    .hylla/heavy-queue.toml there, or the named config, and
                                    serves until quit)
  serve-fixture --config <toml>     (no --socket; see serve-fixture --help)
  accept --reservation <slot folder> --line <holder line> --install-root <absolute path>
                                    (no --socket; orch's live acceptance of serve-fixture under
                                    a reservation it holds; orch prints the full command; see
                                    accept --help)
  submit --key <k> --checkout <abs> [--holder <label>] [--env K=V]... -- <program> [args...]
  run    --key <k> --checkout <abs> [--holder <label>] [--env K=V]... [--timeout S] [--json] -- <program> [args...]
  submit-job <job> --holder <requester> --key <k>
  run-job    <job> --holder <requester> --key <k> [--timeout S] [--json]
  wait   <id> [--checkout <abs>] [--timeout S] [--json]
  cancel <id> [--checkout <abs>] [--json]
  stop   <id> --checkout <abs>
  result <id> [--checkout <abs>] [--json]
  list   [--checkout <abs>] [--json]
  notices [--checkout <abs>] [--claim]
  notice-ack <event id> [--checkout <abs>] --item <board entry id>
  notice-uncertain <event id> [--checkout <abs>] --reason <text>
  operator <action> <id> --holder <operator> --reason <text> [--pid <pid> --start <start>]
                                    (an operator's act; action is one of clear-job,
                                    clear-job-attest, cancel-run, reconcile,
                                    reconcile-attest, stop-job, stop-run,
                                    stop-job-attest, stop-run-attest, stop-pid-attest;
                                    only stop-pid-attest takes --pid and --start, as the
                                    run's warning names them)
A lane is known by its own checkout: --checkout is the absolute path of your own lane, and
submit and run never read a credential. --holder on those commands is a label only. An
operator's commands (submit-job, run-job, operator), and the others without --checkout, read
the operator's credential from the owner-only file HEAVY_CREDENTIAL_FILE names.";

    const SERVE_FIXTURE_HELP: &str = "\
usage: heavy serve-fixture --config <toml>

Fixture proof only. Runs one private heavy queue service in this process: no socket, no
listener, no credential file, no board delivery and no repository job. One lane inside this
process, known by its own worktree, runs two jobs through that one service, one
after the other: each submits the fixture runner's fixed offline job (a cargo build of the
dependency-free hq-fixture package) under its own key on a private connection of its own, then
reconnects over a fresh private connection to read that run's result. The second job is
submitted only after the first passed and ended clean, with the fixture's target folder emptied
so it compiles again. Then the service is stopped. Plain heavy serve is another command.

The config takes exactly these keys, each required; any other key is refused by name:
  state_root            an existing folder; a fresh owner-only hq-demo-<random> folder is made
                        in it for the command's state, checkout and fixture
  lock_root             the folder of the slot locks fable-heavy-1.lock and fable-heavy-2.lock,
                        on the build volume
  disk                  the mounted build volume; the empty folder hylla-build-hq-demo-<random>
                        is made on it for the worktree both runs use and removed at the end
  floor_gib             free space on disk below which nothing is admitted
  gate_marker           the gate's marker; nothing is admitted while it exists, until it is
                        older than its time limit
  fixture_rustc         the pinned 1.99.0 toolchain's own bin/rustc
  fixture_rustc_sha256  the reviewed SHA-256 of that rustc
  fixture_cargo_sha256  the reviewed SHA-256 of the cargo beside it
  receipt_dir           an existing folder; each child's start record and reap record go to it,
                        published whole, and stay after the run
  run_correlation       16 lowercase hex digits the caller chose, carried by every record
state_root, lock_root, disk and receipt_dir must be canonical paths of [A-Za-z0-9/_.-] only,
and no folder above state_root may hold a .cargo config: the fixture refuses one.

Admission is the real one: the gate's marker, the mounted volume, the lock root on it and the
floor. Under heavy-run, give lock_root a folder of your own on the volume, so this run takes no
second real slot and never waits on its own.

stdout, in order: serve-fixture: ready; then for each of the two runs serve-fixture: submitted
<id>, serve-fixture: result <id> <state> exit <code>, serve-fixture: starts <n> and the run's
output tail, each line after serve-fixture: | ; and serve-fixture: stopped, only once each
run's child is reaped, every worker joined, each slot recorded free and the fresh folder and
build folder removed. stderr names the fresh folder at the start, and what remains when a stop
is not confirmed.

Exit codes: 0 only for two runs with distinct ids, each ok with exit 0, one start and the
fixture's own Compiling line, every child's start and reap recorded with an exit and an empty
group after it, and a confirmed stop; 64 for a config that cannot be read or is refused; 1 for
anything else. A failure in the first run skips the second. A stop that is not confirmed keeps
the fresh folder and the build folder; a failed run with a clean stop keeps the fresh folder as
its evidence.

Interruption: no signal is handled. Ctrl-C (SIGINT) ends the command at once, with no stop and
no cleanup. Each fixture build runs in its own process group, so it gets no SIGINT; it may run
on, or end when it next writes to its closed output. The fresh folder, the build folder and any
slot lock either run took stay. Ctrl-C is not a graceful stop. Leave the lock and both folders as
they are, and tell orch the demo's run IDs (printed after 'submitted') and the fresh folder's
path (printed on stderr at start). Only orch releases a shared builder lock by hand, after
proving the exact run, its child's identity and its end, and that the lock still holds this
run's exact line; what cannot be proved stays held.";

    const ACCEPT_HELP: &str = "\
usage: heavy accept --reservation <slot folder> --line <holder line> --install-root <absolute path>

The operator's live acceptance of serve-fixture: it runs heavy serve-fixture once, under the
real admission checks, beside a builder slot orch holds, and checks what it did and left.

Orch prepares everything first and prints the full command; run it as printed. Orch takes one
builder slot by hand: --reservation is that slot's folder, exactly
/Volumes/HyllaBuild/<fable-heavy-1.lock or fable-heavy-2.lock>, and --line is the exact line its
holder file reads. Orch installs this heavy as <install root>/<its SHA-256>/heavy, with pins.toml
beside it, and --install-root names that root: an absolute path that is its own canonical path,
with no . or .. part. The command runs only from that path, and never guesses the root from it.
Every folder from / down to the install, heavy and pins.toml must be owned by root or this user,
writable by no group or other user, carry no ACL entry that lets anyone change it, and lie on a
volume that keeps ownership; heavy and pins.toml must also be regular files with one link.
Right before it starts serve-fixture, it walks the whole chain from / again and checks heavy's
bytes against the digest again; a failure there starts nothing and ends the run UNRESOLVED.
The command takes no other flag, hash or config, and refuses anything else by name.

It only reads the reservation: it never writes, renames or removes it, on any exit. The slot
stays held for orch on every exit, completed or not. Everything the run makes goes in one
evidence folder on the volume, hq-serve-fixture-<16 hex digits of the line's SHA-256>.

stdout's last line is the result, with its exit code:
  heavy accept: COMPLETED; tell orch <evidence folder>     exit 0
      serve-fixture passed every check and its work was removed; the folder keeps only its
      records. Tell orch the folder: orch reads it, releases the slot and removes the folder.
  heavy accept: UNRESOLVED; tell orch <evidence folder>    exit 1
      the run is not shown completed; each reason is on stderr before this line, and the folder
      keeps everything. Touch nothing and tell orch the folder.
  heavy accept: REFUSED: <why>; nothing was made           exit 64
      a check failed before anything was made: this build's panic strategy, an argument, the
      install root, this binary's install or pins, the build volume, the reservation, the gate's
      marker, free space, the pinned toolchain, or an evidence folder of this line already there.
Any other exit code, or no final line of these three, means UNRESOLVED: touch nothing and tell
orch.

The build: this command runs only from a build whose panic strategy is unwind, so a failure
still records its outcome; a build that aborts on panic is refused with exit 64 before anything
is made. The release profile aborts on panic, so for M1 orch installs a dev-profile or
test-profile build of heavy (cargo build -p xtask --bin heavy), never a release build.

Interruption: no signal is handled. Ctrl-C is not a clean stop: it ends this command at once,
with no record of the outcome, while serve-fixture runs on in its own process group. Touch
nothing, not the slot, the evidence folder or the build folder, and tell orch the evidence
folder's path (on stderr at the start).";

    pub fn main() -> ExitCode {
        let raw: Vec<OsString> = std::env::args_os().skip(1).collect();
        let (socket_named, after) = match raw.as_slice() {
            [flag, _, rest @ ..] if flag == "--socket" => (true, rest),
            all => (false, all),
        };
        // accept reads its arguments as given, so one that is not UTF-8 is its own refusal and
        // never a panic.
        if let [command, rest @ ..] = after
            && command == "accept"
        {
            return exit_code(accept(socket_named, rest));
        }
        let args: Vec<String> = std::env::args().skip(1).collect();
        let code = match run(&args) {
            Ok(code) => code,
            Err(Stop::Usage(usage)) => {
                eprintln!("heavy: {usage}\n{USAGE}");
                exit::USAGE
            }
            Err(Stop::NoCredential(why)) => {
                eprintln!("heavy: no credential: {why}");
                exit::ERROR
            }
        };
        exit_code(code)
    }

    /// The process's exit code for `code`, clamped to what an exit status holds.
    fn exit_code(code: i32) -> ExitCode {
        ExitCode::from(u8::try_from(code.clamp(0, 255)).unwrap_or(u8::MAX))
    }

    /// `heavy accept` with the arguments after its name: prints its help, or runs it and prints
    /// its one final line; gives the exit code.
    fn accept(socket_named: bool, rest: &[OsString]) -> i32 {
        let end = if socket_named {
            AcceptEnd::Refused("accept uses no socket; it takes no --socket".into())
        } else {
            match acceptance::parse_accept(rest) {
                Ok(AcceptArgs::Help) => {
                    println!("{ACCEPT_HELP}");
                    return 0;
                }
                Ok(AcceptArgs::Run {
                    reservation,
                    line,
                    install_root,
                }) => acceptance::run_accept(reservation, line, &install_root),
                Err(why) => AcceptEnd::Refused(why),
            }
        };
        acceptance::report(
            &end,
            &mut std::io::stdout().lock(),
            &mut std::io::stderr().lock(),
        )
    }

    /// Why a command stopped before it reached the service.
    enum Stop {
        Usage(String),
        /// Why no credential could be read; it never holds the credential.
        NoCredential(String),
    }

    impl From<String> for Stop {
        fn from(usage: String) -> Self {
            Stop::Usage(usage)
        }
    }

    impl From<&str> for Stop {
        fn from(usage: &str) -> Self {
            Stop::Usage(usage.into())
        }
    }

    /// Who asks: the lane `checkout` names when it is given, or else the operator whose credential
    /// the file [`CREDENTIAL_FILE_ENV`] names.
    fn requester(checkout: Option<PathBuf>) -> Result<Requester, Stop> {
        match checkout {
            Some(checkout) => Ok(Requester::Checkout(checkout)),
            None => credential()
                .map(Requester::Credential)
                .map_err(|stop| match stop {
                    Stop::NoCredential(why) => Stop::NoCredential(format!(
                        "{why}; a lane passes --checkout <its own worktree>; only an operator uses \
                     {CREDENTIAL_FILE_ENV}"
                    )),
                    usage => usage,
                }),
        }
    }

    /// Prints the optional `--holder` label a lane's command was given; nothing of it is sent.
    fn print_label(label: Option<&str>) {
        if let Some(label) = label {
            eprintln!("heavy: label {label}");
        }
    }

    /// An operator's credential, from the file [`CREDENTIAL_FILE_ENV`] names.
    fn credential() -> Result<Credential, Stop> {
        // MARK(refactor-run-queue-session-secret-file-best-practice-his-yes-2026-11-21): a stored session secret; review its home with Valv or the core daemon.
        let path = std::env::var_os(CREDENTIAL_FILE_ENV).unwrap_or_default();
        if path.is_empty() {
            let why = format!("{CREDENTIAL_FILE_ENV} names no credential file");
            return Err(Stop::NoCredential(why));
        }
        file_issuer::read_credential_file(Path::new(&path)).map_err(Stop::NoCredential)
    }

    /// Runs one command; `Err` stops it before the service.
    fn run(args: &[String]) -> Result<i32, Stop> {
        let (socket, args, socket_named) = match args {
            [flag, path, rest @ ..] if flag == "--socket" => (PathBuf::from(path), rest, true),
            _ => (PathBuf::from(DEFAULT_SOCKET), args, false),
        };
        let Some((command, rest)) = args.split_first() else {
            return Err("no command".into());
        };
        match command.as_str() {
            "serve" => {
                if socket_named {
                    return Err(
                        "serve takes no --socket; its socket lies in its state folder".into(),
                    );
                }
                let config = match rest {
                    [] => None,
                    [flag, config] if flag == "--config" => Some(Path::new(config)),
                    _ => return Err("serve takes --config <toml>, or nothing".into()),
                };
                if config.is_some_and(|config| !config.is_absolute()) {
                    return Err("serve --config takes an absolute path".into());
                }
                let main = std::env::current_dir()
                    .map_err(|e| Stop::Usage(format!("cannot read the current folder: {e}")))?;
                Ok(serve::serve(&main, config))
            }
            "serve-fixture" => {
                if socket_named {
                    return Err("serve-fixture uses no socket; it takes no --socket".into());
                }
                match rest {
                    [help] if help == "--help" => {
                        println!("{SERVE_FIXTURE_HELP}");
                        Ok(0)
                    }
                    [flag, config] if flag == "--config" => {
                        Ok(demo::serve_fixture(std::path::Path::new(config)))
                    }
                    _ => Err("serve-fixture takes --config <toml>, or --help".into()),
                }
            }
            "submit" => {
                let submit = parse_submit(rest)?;
                if submit.timeout.is_some() || submit.json {
                    return Err("submit takes no --timeout or --json".into());
                }
                print_label(submit.label.as_deref());
                Ok(with_lane_client(
                    &socket,
                    &submit.from,
                    |client| match client.call(&submit.op) {
                        Ok(reply) => print_submitted(&reply),
                        Err(e) => client_error(&e),
                    },
                ))
            }
            "run" => {
                let submit = parse_submit(rest)?;
                print_label(submit.label.as_deref());
                let from = submit.from.clone();
                Ok(with_lane_client(&socket, &from, |client| {
                    let reply = match client.call(&submit.op) {
                        Ok(reply) => reply,
                        Err(e) => return client_error(&e),
                    };
                    let Reply::Submitted { id, .. } = reply else {
                        return print_submitted(&reply);
                    };
                    print_submitted(&reply);
                    wait_for(client, &socket, &from, id, submit.timeout, submit.json)
                }))
            }
            "submit-job" | "run-job" => {
                let Some((job, flags)) = rest.split_first() else {
                    return Err(format!("{command} needs a job name").into());
                };
                if job.starts_with('-') {
                    return Err(format!("{command} takes the job name first").into());
                }
                let waits = command == "run-job";
                let allowed: &[&str] = if waits {
                    &["--holder", "--key", "--timeout", "--json"]
                } else {
                    &["--holder", "--key"]
                };
                let flags = Flags::parse(flags, allowed)?;
                let holder = flags.holder.ok_or("--holder is required")?;
                let key = flags.key.ok_or("--key is required")?;
                let credential = credential()?;
                let op = Op::SubmitJob {
                    credential: credential.clone(),
                    holder,
                    job: job.clone(),
                    key,
                };
                Ok(with_client(&socket, |client| {
                    let reply = match client.call(&op) {
                        Ok(reply) => reply,
                        Err(e) => return client_error(&e),
                    };
                    let (true, Reply::Submitted { id, .. }) = (waits, &reply) else {
                        return print_submitted(&reply);
                    };
                    print_submitted(&reply);
                    let from = Requester::Credential(credential);
                    wait_for(client, &socket, &from, *id, flags.timeout, flags.json)
                }))
            }
            "wait" => {
                let (id, flags) = id_and_flags(rest)?;
                let flags =
                    Flags::parse(flags, &["--checkout", "--holder", "--timeout", "--json"])?;
                print_label(flags.holder.as_deref());
                let from = requester(flags.checkout)?;
                Ok(with_lane_client(&socket, &from, |client| {
                    wait_for(client, &socket, &from, id, flags.timeout, flags.json)
                }))
            }
            "cancel" => {
                let (id, flags) = id_and_flags(rest)?;
                let flags = Flags::parse(flags, &["--checkout", "--holder", "--json"])?;
                print_label(flags.holder.as_deref());
                let from = requester(flags.checkout)?;
                let op = Op::Cancel {
                    from: from.clone(),
                    id,
                };
                Ok(with_lane_client(&socket, &from, |client| {
                    match client.call(&op) {
                        Ok(reply @ Reply::End { .. }) => print_end(&reply, &socket, flags.json),
                        Ok(other) => print_other(&other),
                        Err(e) => client_error(&e),
                    }
                }))
            }
            "stop" => {
                let (id, flags) = id_and_flags(rest)?;
                let flags = Flags::parse(flags, &["--checkout", "--holder"])?;
                print_label(flags.holder.as_deref());
                let checkout = flags
                    .checkout
                    .ok_or("stop needs --checkout, the absolute path of your own lane")?;
                let from = Requester::Checkout(checkout);
                let op = Op::Stop {
                    from: from.clone(),
                    id,
                };
                Ok(with_lane_client(&socket, &from, |client| {
                    match client.call(&op) {
                        Ok(Reply::Acted { text, .. }) => {
                            println!("{text}");
                            0
                        }
                        Ok(other) => print_other(&other),
                        Err(e) => client_error(&e),
                    }
                }))
            }
            "result" => {
                let (id, flags) = id_and_flags(rest)?;
                let flags = Flags::parse(flags, &["--checkout", "--holder", "--json"])?;
                print_label(flags.holder.as_deref());
                let from = requester(flags.checkout)?;
                Ok(with_lane_client(
                    &socket,
                    &from.clone(),
                    |client| match client.call(&Op::RunResult { from, id }) {
                        Ok(reply) => print_result(&reply, &socket, flags.json),
                        Err(e) => client_error(&e),
                    },
                ))
            }
            "list" => {
                let flags = Flags::parse(rest, &["--checkout", "--holder", "--json"])?;
                print_label(flags.holder.as_deref());
                let from = requester(flags.checkout)?;
                Ok(with_lane_client(
                    &socket,
                    &from.clone(),
                    |client| match client.call(&Op::List { from }) {
                        Ok(Reply::List { view }) => {
                            if flags.json {
                                print_json(&view);
                            } else {
                                print_list(&view);
                            }
                            0
                        }
                        Ok(other) => print_other(&other),
                        Err(e) => client_error(&e),
                    },
                ))
            }
            "notices" => {
                let flags = Flags::parse(rest, &["--checkout", "--holder", "--claim"])?;
                print_label(flags.holder.as_deref());
                let from = requester(flags.checkout)?;
                let lane = from.clone();
                // A claim marks each pending notice maybe sent; a plain look marks nothing.
                let op = if flags.claim {
                    Op::NoticesClaim { from }
                } else {
                    Op::Notices { from }
                };
                Ok(with_lane_client(&socket, &lane, |client| {
                    match client.call(&op) {
                        Ok(Reply::Notices { records }) => {
                            for record in &records {
                                print_json(record);
                            }
                            0
                        }
                        Ok(other) => print_other(&other),
                        Err(e) => client_error(&e),
                    }
                }))
            }
            "notice-ack" | "notice-uncertain" => {
                let Some((event, flags)) = rest.split_first() else {
                    return Err(format!("{command} needs an event id").into());
                };
                let event = EventId(event.clone());
                let (lane, op) = if command == "notice-ack" {
                    let flags = Flags::parse(flags, &["--checkout", "--holder", "--item"])?;
                    print_label(flags.holder.as_deref());
                    let item = flags.item.ok_or("notice-ack needs --item")?;
                    let from = requester(flags.checkout)?;
                    let op = Op::NoticeAck {
                        from: from.clone(),
                        event,
                        item,
                    };
                    (from, op)
                } else {
                    let flags = Flags::parse(flags, &["--checkout", "--holder", "--reason"])?;
                    print_label(flags.holder.as_deref());
                    let reason = flags.reason.ok_or("notice-uncertain needs --reason")?;
                    let from = requester(flags.checkout)?;
                    let op = Op::NoticeUncertain {
                        from: from.clone(),
                        event,
                        reason,
                    };
                    (from, op)
                };
                Ok(with_lane_client(&socket, &lane, |client| {
                    match client.call(&op) {
                        Ok(Reply::NoticeSettled { event, delivery }) => {
                            print_json(
                                &serde_json::json!({ "event": event, "delivery": delivery }),
                            );
                            0
                        }
                        Ok(other) => print_other(&other),
                        Err(e) => client_error(&e),
                    }
                }))
            }
            "operator" => {
                let Some((word, rest)) = rest.split_first() else {
                    return Err("operator needs an action".into());
                };
                let action = OperatorAction::from_word(word).ok_or_else(|| {
                    let words: Vec<&str> = OperatorAction::ALL.iter().map(|a| a.word()).collect();
                    format!(
                        "operator: {word:?} is no action; one of {}",
                        words.join(", ")
                    )
                })?;
                let (id, flags) = id_and_flags(rest)?;
                let flags = Flags::parse(flags, &["--holder", "--reason", "--pid", "--start"])?;
                let holder = flags.holder.ok_or("operator needs --holder")?;
                let reason = flags.reason.ok_or("operator needs --reason")?;
                let pid = match (action, flags.pid, flags.start) {
                    (OperatorAction::StopPidAttest, Some(pid), Some(start_us)) => {
                        Some(PidStart { pid, start_us })
                    }
                    (OperatorAction::StopPidAttest, _, _) => {
                        return Err("stop-pid-attest needs --pid <pid> --start <start>".into());
                    }
                    (_, None, None) => None,
                    _ => return Err(format!("{word} takes no --pid or --start").into()),
                };
                let op = Op::OperatorAct {
                    credential: credential()?,
                    holder,
                    action,
                    id,
                    reason,
                    pid,
                };
                Ok(with_client(&socket, |client| match client.call(&op) {
                    Ok(Reply::Acted { text, .. }) => {
                        println!("{text}");
                        0
                    }
                    Ok(other) => print_other(&other),
                    Err(e) => client_error(&e),
                }))
            }
            other => Err(format!("unknown command {other:?}").into()),
        }
    }

    struct SubmitArgs {
        op: Op,
        /// The lane the submit names, for the wait after it.
        from: Requester,
        /// The optional `--holder` label; it is never sent.
        label: Option<String>,
        timeout: Option<u64>,
        json: bool,
    }

    fn parse_submit(args: &[String]) -> Result<SubmitArgs, Stop> {
        let Some(split) = args.iter().position(|a| a == "--") else {
            return Err("the program goes after `--`".into());
        };
        let argv = args[split + 1..].to_vec();
        if argv.is_empty() {
            return Err("no program after `--`".into());
        }
        let flags = Flags::parse(
            &args[..split],
            &[
                "--holder",
                "--key",
                "--checkout",
                "--env",
                "--timeout",
                "--json",
            ],
        )?;
        let key = flags.key.ok_or("--key is required")?;
        let checkout = flags.checkout.ok_or("--checkout is required")?;
        // A lane's checkout is its whole identity: no credential file is read here.
        Ok(SubmitArgs {
            from: Requester::Checkout(checkout.clone()),
            op: Op::Submit {
                key,
                checkout,
                argv,
                env: flags.env,
            },
            label: flags.holder,
            timeout: flags.timeout,
            json: flags.json,
        })
    }

    #[derive(Default)]
    struct Flags {
        holder: Option<String>,
        key: Option<String>,
        checkout: Option<PathBuf>,
        env: BTreeMap<String, String>,
        timeout: Option<u64>,
        json: bool,
        claim: bool,
        item: Option<String>,
        reason: Option<String>,
        pid: Option<i32>,
        start: Option<u64>,
    }

    impl Flags {
        /// Reads the flags in `allowed`; any other argument is a usage error.
        fn parse(args: &[String], allowed: &[&str]) -> Result<Self, String> {
            let mut flags = Flags::default();
            let mut args = args.iter();
            while let Some(arg) = args.next() {
                if !allowed.contains(&arg.as_str()) {
                    return Err(format!("unexpected argument {arg:?}"));
                }
                if arg == "--json" {
                    flags.json = true;
                    continue;
                }
                if arg == "--claim" {
                    flags.claim = true;
                    continue;
                }
                let value = args
                    .next()
                    .cloned()
                    .ok_or_else(|| format!("{arg} needs a value"))?;
                match arg.as_str() {
                    "--holder" => flags.holder = Some(value),
                    "--key" => flags.key = Some(value),
                    "--checkout" => flags.checkout = Some(PathBuf::from(value)),
                    "--env" => {
                        let (k, v) = value
                            .split_once('=')
                            .ok_or_else(|| format!("--env {value:?} is not K=V"))?;
                        flags.env.insert(k.to_string(), v.to_string());
                    }
                    "--timeout" => {
                        flags.timeout =
                            Some(value.parse().map_err(|_| {
                                format!("--timeout {value:?} is not whole seconds")
                            })?);
                    }
                    "--item" => flags.item = Some(value),
                    "--pid" => {
                        flags.pid = Some(
                            value
                                .parse()
                                .map_err(|_| format!("--pid {value:?} is not a pid"))?,
                        );
                    }
                    "--start" => {
                        flags.start = Some(value.parse().map_err(|_| {
                            format!("--start {value:?} is not a start in microseconds")
                        })?);
                    }
                    "--reason" => flags.reason = Some(value),
                    _ => return Err(format!("unexpected argument {arg:?}")),
                }
            }
            Ok(flags)
        }
    }

    fn id_and_flags(args: &[String]) -> Result<(RunId, &[String]), String> {
        let Some((id, flags)) = args.split_first() else {
            return Err("a run id is required".into());
        };
        let number = id.strip_prefix('r').unwrap_or(id);
        let id = number
            .parse()
            .map(RunId)
            .map_err(|_| format!("{id:?} is not a run id"))?;
        Ok((id, flags))
    }

    fn with_client(socket: &std::path::Path, act: impl FnOnce(&mut Client) -> i32) -> i32 {
        match Client::connect(socket) {
            Ok(mut client) => act(&mut client),
            Err(e) => client_error(&e),
        }
    }

    /// [`with_client`] that, for a lane, first prints the lane's open warnings on stderr: each of
    /// its runs that runs long, or whose processes keep its slot after its main program ended, as
    /// the service's state has it, with no notice claimed. A service older than that op answers
    /// with its parse refusal, and nothing is printed.
    fn with_lane_client(
        socket: &std::path::Path,
        from: &Requester,
        act: impl FnOnce(&mut Client) -> i32,
    ) -> i32 {
        with_client(socket, |client| {
            if matches!(from, Requester::Checkout(_))
                && let Ok(Reply::Warnings { lines }) =
                    client.call(&Op::Warnings { from: from.clone() })
            {
                for line in lines {
                    eprintln!("heavy: warning: {line}");
                }
            }
            act(client)
        })
    }

    fn client_error(e: &protocol::ClientError) -> i32 {
        eprintln!("heavy: {e}");
        e.exit_code()
    }

    fn print_submitted(reply: &Reply) -> i32 {
        match reply {
            Reply::Submitted { id, state, dedup } => {
                let again = if *dedup { " (same key, same run)" } else { "" };
                println!("{id} {state}{again}");
                0
            }
            other => print_other(other),
        }
    }

    /// The line that names run `id`'s output file, found under the folder of `socket` as given,
    /// with no link resolved. The path is known only when `socket` is named as a state folder's
    /// own socket file.
    fn output_line(socket: &Path, id: RunId) -> String {
        let dir = socket
            .parent()
            .filter(|_| socket.file_name() == Some(OsStr::new(SOCKET_FILE)));
        let Some(dir) = dir else {
            return format!(
                "heavy: {id} output not known: --socket {} is not a state folder's {SOCKET_FILE}",
                socket.display()
            );
        };
        let path = store::output_path_in(dir, id);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_file() => {
                format!("heavy: {id} output {}", path.display())
            }
            _ => format!("heavy: {id} no output file at {}", path.display()),
        }
    }

    fn wait_for(
        client: &mut Client,
        socket: &Path,
        from: &Requester,
        id: RunId,
        timeout: Option<u64>,
        json: bool,
    ) -> i32 {
        let mut last = None;
        let reply = client.wait(from, id, timeout, |progress| {
            if let Reply::Waiting { id, state, hold } = progress {
                eprintln!("{}", progress_line(&mut last, *id, *state, hold.as_deref()));
            }
        });
        match reply {
            Ok(reply @ Reply::End { .. }) => print_end(&reply, socket, json),
            Ok(Reply::Timeout { id, state }) => {
                eprintln!("heavy: {id} still {state} at the timeout");
                exit::TIMEOUT
            }
            Ok(other) => print_other(&other),
            Err(e) => client_error(&e),
        }
    }

    /// The line a wait prints for one progress line: the state and the reason the service gives,
    /// the first time and each time either changes; otherwise only that the run is still in that
    /// state, so a long wait shows it lives without the same reason each time.
    fn progress_line(
        last: &mut Option<(State, Option<String>)>,
        id: RunId,
        state: State,
        hold: Option<&str>,
    ) -> String {
        let seen = (state, hold.map(str::to_string));
        let line = if last.as_ref() == Some(&seen) {
            format!("heavy: {id} still {state}")
        } else {
            match hold {
                Some(hold) => format!("heavy: {id} {state}: {hold}"),
                None => format!("heavy: {id} {state}"),
            }
        };
        *last = Some(seen);
        line
    }

    /// Prints a run's end reply: its reason and held text, its output line and its end line, and
    /// gives the exit code the end carries.
    fn print_end(reply: &Reply, socket: &Path, json: bool) -> i32 {
        if json {
            print_json(reply);
        }
        let Reply::End {
            id,
            state,
            reason,
            held,
            ..
        } = reply
        else {
            return exit::ERROR;
        };
        if let Some(reason) = reason {
            eprintln!("heavy: {id} {reason}");
        }
        if let Some(held) = held {
            eprintln!("heavy: {id} {held}");
        }
        let code = protocol::exit_code(reply);
        eprintln!("{}", output_line(socket, *id));
        eprintln!("{}", protocol::end_line(*id, *state, code));
        code
    }

    fn print_result(reply: &Reply, socket: &Path, json: bool) -> i32 {
        match reply {
            Reply::RunResult { run } => {
                if json {
                    print_json(run);
                }
                if let Some(reason) = &run.reason {
                    eprintln!("heavy: {} {reason}", run.id);
                }
                if let Some(held) = &run.held {
                    eprintln!("heavy: {} {held}", run.id);
                }
                let code = protocol::exit_code(reply);
                eprintln!("{}", output_line(socket, run.id));
                eprintln!("{}", protocol::end_line(run.id, run.state, code));
                code
            }
            Reply::NotFinished { id, state } => {
                eprintln!("heavy: {id} still {state}");
                exit::NOT_FINISHED
            }
            other => print_other(other),
        }
    }

    fn print_other(reply: &Reply) -> i32 {
        match reply {
            Reply::Denied { reason } => eprintln!("heavy: denied: {reason}"),
            Reply::Error { message } => eprintln!("heavy: error: {message}"),
            Reply::Refused { reason } => eprintln!("heavy: refused: {reason}"),
            other => {
                eprintln!("heavy: unexpected reply {other:?}");
                return exit::ERROR;
            }
        }
        protocol::exit_code(reply)
    }

    fn print_json<T: serde::Serialize>(value: &T) {
        match serde_json::to_string(value) {
            Ok(line) => println!("{line}"),
            Err(e) => eprintln!("heavy: cannot encode a reply: {e}"),
        }
    }

    fn print_list(view: &ListView) {
        println!("{} waiting clients", view.waiters);
        match &view.scheduler {
            Some(down) => println!("scheduler: {down}"),
            None => println!("scheduler: running"),
        }
        for line in hold_lines(view.hold.as_deref()) {
            println!("{line}");
        }
        for (title, rows) in [
            ("running", &view.running),
            ("queued", &view.queued),
            ("lost", &view.lost),
            ("held", &view.held),
            ("finished", &view.finished),
        ] {
            println!("{title}: {}", rows.len());
            for row in rows {
                println!("  {}", row_line(row));
            }
        }
        let others = &view.others;
        println!(
            "other sessions' runs: {} running, {} queued, {} lost, {} held, {} finished",
            others.running, others.queued, others.lost, others.held, others.finished
        );
        if view.broken_notices > 0 {
            println!(
                "broken notices files: {} (the service's audit log names each)",
                view.broken_notices
            );
        }
    }

    /// The list's hold lines. A gate marker past its limit alone holds nothing, so it prints as a
    /// note.
    fn hold_lines(hold: Option<&str>) -> Vec<String> {
        match hold {
            Some(note) if note == xtask::heavy_queue::lock_slots::GATE_PAST_LIMIT => {
                vec!["held: no".to_string(), format!("note: {note}")]
            }
            Some(hold) => vec![format!("held: {hold}")],
            None => vec!["held: no".to_string()],
        }
    }

    fn row_line(row: &RunRow) -> String {
        let mut line = format!(
            "{} {} key {} {} age {}s",
            row.id, row.holder, row.key, row.state, row.age_secs
        );
        if let Some(code) = row.code {
            line.push_str(&format!(" exit {code}"));
        }
        if let Some(reason) = &row.reason {
            line.push_str(&format!(" ({reason})"));
        }
        if let Some(held) = &row.held {
            line.push_str(&format!(" ({held})"));
        }
        line
    }

    #[cfg(test)]
    mod tests {
        use std::path::PathBuf;

        use xtask::heavy_queue::lock_slots::{GATE_ON, GATE_PAST_LIMIT};
        use xtask::heavy_queue::protocol::{Op, Requester};

        use xtask::heavy_queue::operator_job::TAURI_WAITS_FOR_GATE as TAURI;
        use xtask::heavy_queue::store::{RunId, State};

        use super::{hold_lines, parse_submit, progress_line, requester};

        fn args(words: &[&str]) -> Vec<String> {
            words.iter().map(|w| w.to_string()).collect()
        }

        #[test]
        fn without_a_credential_file_run_sends_its_checkout() {
            let submit = parse_submit(&args(&[
                "--holder",
                "orch",
                "--key",
                "k1",
                "--checkout",
                "/lanes/wt-ada",
                "--",
                "cargo",
                "check",
            ]))
            .unwrap_or_else(|_| panic!("a lane's run parses with no credential file"));
            assert_eq!(
                submit.from,
                Requester::Checkout(PathBuf::from("/lanes/wt-ada"))
            );
            assert_eq!(submit.label.as_deref(), Some("orch"));
            let Op::Submit { key, checkout, .. } = &submit.op else {
                panic!("not a submit");
            };
            assert_eq!(
                (key.as_str(), checkout.as_path()),
                ("k1", "/lanes/wt-ada".as_ref())
            );
            let line = serde_json::to_string(&submit.op).unwrap();
            for word in ["credential", "holder", "orch"] {
                assert!(!line.contains(word), "{line}");
            }
            let named = requester(Some(PathBuf::from("/lanes/wt-ada")));
            assert!(
                matches!(named, Ok(Requester::Checkout(_))),
                "a named checkout never reads the credential file"
            );
        }

        #[test]
        fn a_wait_prints_the_reason_the_service_gives_once_per_change() {
            const LOAD: &str = "the 1-minute load is at or over the service's limit";
            let id = RunId(7);
            let mut last = None;
            let mut line = |state, hold| progress_line(&mut last, id, state, hold);
            assert_eq!(
                line(State::Queued, Some(LOAD)),
                format!("heavy: r7 queued: {LOAD}")
            );
            assert_eq!(line(State::Queued, Some(LOAD)), "heavy: r7 still queued");
            assert_eq!(
                line(State::Queued, Some(TAURI)),
                format!("heavy: r7 queued: {TAURI}")
            );
            assert_eq!(line(State::Queued, Some(TAURI)), "heavy: r7 still queued");
            assert_eq!(line(State::Running, None), "heavy: r7 running");
            assert_eq!(line(State::Running, None), "heavy: r7 still running");
        }

        #[test]
        fn a_gate_marker_past_its_limit_alone_prints_as_a_note_and_not_as_held() {
            let note = format!("note: {GATE_PAST_LIMIT}");
            assert_eq!(
                hold_lines(Some(GATE_PAST_LIMIT)),
                ["held: no", note.as_str()]
            );
            assert_eq!(hold_lines(Some(GATE_ON)), [format!("held: {GATE_ON}")]);
            let joined = format!("no free slot; {GATE_PAST_LIMIT}");
            assert_eq!(hold_lines(Some(&joined)), [format!("held: {joined}")]);
            assert_eq!(hold_lines(None), ["held: no"]);
        }
    }
}
