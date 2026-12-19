//! `heavy serve`: the service real sessions submit to, started by the operator in a terminal.
//!
//! It joins the parts: the config in the main checkout's [`CONFIG_FILE`], the facts reader for
//! that checkout, admission by measurement ([`MeasuredSlots`]), the runner of each run's own
//! command ([`CommandRunner`]), and one secret file per configured operator ([`FileIssuer`]).
//!
//! What it does not prove, which its start line says each time it starts:
//! - A lane is any worktree git lists for this repository; its runs build only into its own
//!   build folder. No config names it and no board row is read: any process of this user that
//!   names a lane's checkout is that lane, and a new lane needs no restart.
//! - A secret file names its operator to any process of this user that reads it. Nothing checks
//!   which process tree presents it.
//! - Under `run_env = "operator"` a run uses the operator's own home, Cargo home and network.
//! - A process of this user can replace the socket, write a bound worktree, or run a build with
//!   no queue at all. The service keeps honest sessions in order and defends against none of that.
//! - An operator job's end is its program's exit and its marker, not a process-group proof, and a
//!   process of this user can make or remove that marker.
//!
//! An operator job ([`super::operator_job`]) does not go through the runner, so `ByProgram` and
//! the measured slots never see it: the service starts it itself, with no slot.
//!
//! Before anything can spawn, the service raises its own soft limit on open files to at least the
//! config's `open_files` ([`raise_open_files`]), and fails to start when it cannot. It never
//! lowers a limit, so a shell with a higher soft limit passes that on. Every run and operator job
//! inherits the service's limit, so a run never gets less than `open_files`: macOS's default soft
//! limit of 256 fails the gate's tests with "Too many open files".
//!
//! The service serves until the operator's stop is complete
//! ([`service::Service::until_stopped_on_stdin`]). `quit` at the console drains: nothing new is
//! admitted or started, each started run goes on to its recorded end, and then the service
//! stops. `quit force` begins the drain before it asks for its confirmation; confirmed, it stops
//! every started run through its own stop path first, and not confirmed, the drain goes on as a
//! plain quit. The end of the input, an input that cannot be read (an error at exit) and SIGHUP,
//! SIGTERM and SIGINT all drain and never force, so a closed terminal stops no started run. A
//! second stop signal, once a drain or a force has begun, stops the service at once and still
//! forces nothing: each started run goes on, keeps its slot and is reported at the next start.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use super::command_runner::{
    Boundary, CommandRunner, RUN_KILL_GRACE, RUN_TOKEN_ENV, SHARED_DAEMONS,
};
use super::config::{CONFIG_FILE, Config, HoldPressure, RunEnv};
use super::facts::GitFactsReader;
use super::file_issuer::FileIssuer;
use super::identity::{Credential, GrantCheck, GrantRef, Issuer, Principal, Refused};
use super::measured_slots::{LIGHT_SLOTS, Limits, MeasuredSlots};
use super::operator_job::{self, Form};
use super::protocol::{self, exit};
use super::service::{self, Completion, Parts, Runner, Slots, StartError, StartRun};
use super::store::RunId;
use super::weight;

use prepared::{Prepared, Raised, prepare};

/// The exit code for a config the service refuses.
pub const CONFIG_REFUSED: i32 = 64;

/// Runs each admitted program with the evidence its slot's release needs, as the program word of
/// its request names it ([`StartRun::boundary`], [`Boundary::of_argv`]): the configured cargo
/// with its process group's ([`Boundary::Group`]); the checkout's own `playwright`, `knip` and
/// `vitest` with the whole run's ([`Boundary::Run`]), since they start children that leave the
/// group (a browser, a web server). The submit check resolved that program inside the checkout,
/// a `node_modules/.bin` link to its target, so the path's own name decides nothing here. Any
/// other pairing is refused before its spawn.
struct ByProgram {
    cargo: PathBuf,
    inner: CommandRunner,
}

impl ByProgram {
    /// Whether this runner starts `program` as a run of `boundary`: the configured cargo as a
    /// group's run, and any other absolute program, which only the submit check's resolve of a
    /// `playwright`, `knip` or `vitest` request gives, as a whole run.
    fn starts(&self, program: &Path, boundary: Boundary) -> bool {
        match boundary {
            Boundary::Group => program == self.cargo,
            Boundary::Run => program.is_absolute() && program != self.cargo,
        }
    }
}

impl Runner for ByProgram {
    fn start(&self, run: StartRun, done: Completion) -> Result<(), StartError> {
        if !self.starts(&run.admitted.program, run.boundary) {
            return Err(StartError::SpawnNotAttempted(format!(
                "spawn not attempted: {} is neither {} nor a checkout's own playwright, knip or \
                 vitest",
                run.admitted.program.display(),
                self.cargo.display()
            )));
        }
        self.inner.start(run, done)
    }

    fn cancel(&self, id: RunId) -> Result<(), String> {
        self.inner.cancel(id)
    }

    fn stop_pid(&self, id: RunId, pid: i32, start_us: u64) -> Result<(), String> {
        self.inner.stop_pid(id, pid, start_us)
    }
}

/// The operator binding of a service whose operator's config is the only assignment: a grant the
/// file issuer made from that config holds for as long as the service runs, since the config is
/// read once.
// MARK(refactor-run-queue-assignment-check-moves-behind-core-daemon-his-2a-2026-11-21): no board
// row is read; the check moves to the board when a read-only read of it exists.
struct ConfigBinding;

impl GrantCheck for ConfigBinding {
    fn holds(&self, _session_id: &str, _grant: &GrantRef) -> Result<(), Refused> {
        Ok(())
    }
}

/// The file issuer, made only once the service holds its state folder, so a second `serve` that
/// fails to start never removes a live service's secret files. Until then every credential is
/// refused.
#[derive(Default)]
struct Deferred(OnceLock<FileIssuer>);

impl Issuer for Deferred {
    fn verify(&self, credential: &Credential) -> Result<Principal, Refused> {
        match self.0.get() {
            Some(issuer) => issuer.verify(credential),
            None => Err(Refused("the service is still starting".into())),
        }
    }
}

/// This process's limit on open files, as `getrlimit` gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct NoFile {
    pub(super) soft: u64,
    pub(super) hard: u64,
}

/// The calls that read and set this process's limit on open files, and read the kernel's
/// per-process maximum. A test gives its own, so a refused raise needs no low limit.
#[derive(Debug, Clone, Copy)]
pub(super) struct OpenFilesOps {
    pub(super) get: fn() -> io::Result<NoFile>,
    pub(super) set: fn(NoFile) -> io::Result<()>,
    pub(super) kernel_max: fn() -> io::Result<u64>,
}

impl OpenFilesOps {
    /// The real process and kernel.
    pub(super) const SYSTEM: Self = Self {
        get: get_open_files,
        set: set_open_files,
        kernel_max: kernel_max_open_files,
    };
}

fn get_open_files() -> io::Result<NoFile> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` has room for one `struct rlimit`, which getrlimit fills.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(NoFile {
        soft: limit.rlim_cur,
        hard: limit.rlim_max,
    })
}

fn set_open_files(limit: NoFile) -> io::Result<()> {
    let limit = libc::rlimit {
        rlim_cur: limit.soft,
        rlim_max: limit.hard,
    };
    // SAFETY: `limit` is a filled `struct rlimit` that setrlimit only reads.
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The kernel's per-process maximum of open files, `kern.maxfilesperproc`. macOS refuses a soft
/// limit above it even when the hard limit reads as unlimited.
fn kernel_max_open_files() -> io::Result<u64> {
    let mut value: libc::c_int = 0;
    let mut len = std::mem::size_of::<libc::c_int>();
    // SAFETY: the name is NUL-terminated, `value` has room for the one int this name holds and
    // `len` says so, and no new value is given.
    let rc = unsafe {
        libc::sysctlbyname(
            c"kern.maxfilesperproc".as_ptr(),
            (&raw mut value).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == -1 {
        return Err(io::Error::last_os_error());
    }
    if len != std::mem::size_of::<libc::c_int>() {
        return Err(io::Error::other(format!(
            "kern.maxfilesperproc gave {len} bytes, not one int"
        )));
    }
    u64::try_from(value)
        .map_err(|_| io::Error::other(format!("kern.maxfilesperproc reads {value}")))
}

/// What [`raise_open_files`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OpenFiles {
    /// The soft limit was below the declared value and is now that value.
    Raised { from: u64, to: u64 },
    /// The soft limit was already at least the declared value, and was left. The kernel's
    /// maximum is not read here: setrlimit refuses a soft limit above `kern.maxfilesperproc`, so
    /// a normal process cannot have set this one above it, and the service changes nothing, so it
    /// neither causes nor could mend a maximum that root lowered later.
    Found { soft: u64, declared: u64 },
}

impl OpenFiles {
    /// The start line that names the least limit runs get, the limit they really get, and whether
    /// the service raised it.
    fn line(self) -> String {
        match self {
            OpenFiles::Raised { from, to } => format!(
                "heavy: open_files {to}: every run and operator job starts with a soft limit of at \
                 least {to} open files, here {to}; the service raised its own from {from}"
            ),
            OpenFiles::Found { soft, declared } => format!(
                "heavy: open_files {declared}: every run and operator job starts with a soft limit \
                 of at least {declared} open files, here {}; the service found its own already at \
                 least {declared} and left it, since it never lowers a limit",
                shown(soft)
            ),
        }
    }
}

/// How a limit reads in a refusal: macOS gives an unlimited hard limit as `RLIM_INFINITY`.
fn shown(limit: u64) -> String {
    if limit == libc::RLIM_INFINITY {
        "unlimited".into()
    } else {
        limit.to_string()
    }
}

/// Raises this process's soft limit on open files to `declared` when it is lower, and never
/// lowers a limit. A value the hard limit or the kernel's maximum does not reach is an error that
/// names the value, the limit found and what to change: the service never starts with less.
pub(super) fn raise_open_files(declared: u64, ops: OpenFilesOps) -> Result<OpenFiles, String> {
    let found = (ops.get)().map_err(|e| {
        format!(
            "cannot read this process's limit on open files (getrlimit: {e}), so the declared \
             `open_files` {declared} cannot be checked"
        )
    })?;
    if found.soft >= declared {
        return Ok(OpenFiles::Found {
            soft: found.soft,
            declared,
        });
    }
    if found.hard < declared {
        return Err(format!(
            "the declared `open_files` {declared} is above this process's hard limit on open \
             files, {}, which the service cannot raise; raise the hard limit of the shell that \
             starts it (ulimit -Hn) or lower `open_files`",
            shown(found.hard)
        ));
    }
    let max = (ops.kernel_max)().map_err(|e| {
        format!(
            "cannot read the kernel's maximum of open files per process (kern.maxfilesperproc: \
             {e}), so the declared `open_files` {declared} cannot be checked"
        )
    })?;
    if max < declared {
        return Err(format!(
            "the declared `open_files` {declared} is above the kernel's maximum of open files \
             per process, kern.maxfilesperproc {max}; raise it (sudo sysctl \
             kern.maxfilesperproc={declared}) or lower `open_files`"
        ));
    }
    (ops.set)(NoFile {
        soft: declared,
        hard: found.hard,
    })
    .map_err(|e| {
        let errno = e
            .raw_os_error()
            .map_or_else(|| "unknown".to_string(), |n| n.to_string());
        format!(
            "cannot raise the soft limit on open files from {} to the declared `open_files` \
             {declared} (hard limit {}, kern.maxfilesperproc {max}): setrlimit failed with errno \
             {errno} ({e}); lower `open_files` or raise the limit that refused it",
            found.soft,
            shown(found.hard)
        )
    })?;
    Ok(OpenFiles::Raised {
        from: found.soft,
        to: declared,
    })
}

/// A config or a limit the service refuses. Nothing has started, and `serve` exits with
/// [`CONFIG_REFUSED`].
#[derive(Debug)]
struct ConfigRefusal(String);

impl ConfigRefusal {
    /// Prints the refusal and gives the exit code `serve` returns for it.
    fn exit(&self) -> i32 {
        eprintln!("heavy: serve: {}", self.0);
        CONFIG_REFUSED
    }
}

/// The checked start and its proof. [`Raised`] has a private field, so only [`prepare`], in this
/// module, can build one.
mod prepared {
    use std::path::Path;

    use super::{Config, ConfigRefusal, Limits, OpenFiles, OpenFilesOps, raise_open_files};

    /// Proof that [`prepare`] ran: this process's open-files limit was raised to the config's
    /// `open_files`. [`super::start_service`] takes it, so `serve` cannot reach
    /// [`super::start_service`] before [`prepare`] ran.
    pub(super) struct Raised(());

    /// What the service starts from: the checked config, its admission limits, and the open-files
    /// limit already raised, with the proof of it.
    pub(super) struct Prepared {
        pub(super) config: Config,
        pub(super) limits: Limits,
        pub(super) open_files: OpenFiles,
        pub(super) raised: Raised,
    }

    /// Checks the config text read from `path` and raises the open-files limit through `ops`. It
    /// starts nothing: `serve` calls it before anything can spawn, so every run, job and leftover
    /// act the service spawns inherits the limit.
    pub(super) fn prepare(
        path: &Path,
        text: &str,
        ops: OpenFilesOps,
    ) -> Result<Prepared, ConfigRefusal> {
        let refused = |e: String| ConfigRefusal(format!("{} {e}", path.display()));
        let config = Config::parse(text).map_err(refused)?;
        let limits = Limits::new(config.max_runs, f64::from(config.max_load_1m))
            .and_then(|limits| limits.with_memory(config.hold_pressure, config.max_swap_pct))
            .map_err(refused)?;
        let open_files = raise_open_files(config.open_files, ops).map_err(ConfigRefusal)?;
        Ok(Prepared {
            config,
            limits,
            open_files,
            raised: Raised(()),
        })
    }
}

/// The start line that names each program's boundary, and what neither covers.
fn boundary_line() -> String {
    format!(
        "heavy: LIMIT: a cargo run's slot is freed on its process group ({group}); a playwright, \
         knip or vitest run's only once its whole run reads empty ({run}): its group, every \
         process it started, followed from parent to child, and every process of this user that \
         carries its {RUN_TOKEN_ENV}; a process none of these reach (an app started through \
         launchd, or an orphan that rebuilt its environment) is not seen, and {daemons} serve \
         every run, so they neither hold a slot nor are stopped",
        group = Boundary::Group.word(),
        run = Boundary::Run.word(),
        daemons = SHARED_DAEMONS.join(", "),
    )
}

/// Starts the service from `parts`. It takes `_raised`, which only [`prepare`] builds, so
/// `serve`, which starts the service only through this function, raises the open-files limit
/// first, and every run, job and leftover act the service spawns inherits it. `service::start`
/// itself takes no proof, so keep `serve` off it. A test cannot start the real service, so the
/// type is what keeps the order, not a test.
fn start_service(parts: Parts, _raised: &Raised) -> anyhow::Result<service::Service> {
    service::start(parts)
}

/// The lines the service prints when it starts: what it admits by, and what it does not prove.
fn start_lines(config: &Config, issuer: &FileIssuer, open_files: OpenFiles) -> Vec<String> {
    let warns = warn_line(
        config.run_warn_secs,
        config.leftover_warn_secs,
        config.leftover_stop_secs,
        config.operator_warn_secs,
    );
    let mut lines = vec![
        format!(
            "heavy: serving on {}",
            config.state_dir.join(service::SOCKET_FILE).display()
        ),
        format!(
            "heavy: admits up to {} builder runs, the plain heavy-run locks counted, while the 1-minute \
             load is under {}, {} and the build volume of the \
             run's own build folder ({}) each have {} GiB free, the same floor on each volume, \
             and {} is absent or at least {}s old by its modified time; past that limit it no \
             longer holds and stays in place",
            config.max_runs,
            config.max_load_1m,
            config.disk.display(),
            config
                .build_volumes()
                .iter()
                .map(|volume| volume.display().to_string())
                .collect::<Vec<_>>()
                .join(", "),
            config.floor_gib,
            config.gate_marker.display(),
            config.gate_marker_limit_secs()
        ),
        format!(
            "heavy: cargo fmt checks alone use {LIGHT_SLOTS} separate slots outside the builder \
             limits and disk floor; one running and up to {} waiting per holder across both pools",
            service::MAX_WAITING,
        ),
        format!(
            "heavy: max_weight {}: while a builder of this service is live, a new build waits until the \
             live runs' weight and its own fit within it; a run weighs {} to {} by what it builds, \
             and a lock this service did not take weighs {}; with no run of this service live, the \
             weight cap holds nothing",
            config.max_weight,
            weight::ONE_CRATE,
            weight::HEAVY,
            weight::FOREIGN,
        ),
        memory_line(config.hold_pressure, config.max_swap_pct),
        run_limit_line(config.max_run_secs),
        warns,
        format!(
            "heavy: waiting_limit_secs {secs}: a slot whose run a restart left, or whose group \
             still lists members, waits at most {secs}s before it counts as lost for admission",
            secs = config.waiting_limit_secs
        ),
        open_files.line(),
        boundary_line(),
        "heavy: LIMIT: cargo xtask heavy-run does not count this queue's runs: beside it, two \
         more runs can start than the limit above"
            .into(),
        "heavy: LIMIT: a lane is any worktree git lists for this repository; no board row is \
         read, and whoever names its checkout is that lane"
            .into(),
        "heavy: LIMIT: a secret file names its operator to any process of this user; no process \
         tree is checked"
            .into(),
        "heavy: LIMIT: a process of this user can replace the socket or build with no queue; \
         this keeps honest sessions in order"
            .into(),
    ];
    if let Some(line) = beside_job_limit(config) {
        // Beside the admission line, whose run limit it narrows.
        lines.insert(2, line);
    }
    match config.run_env {
        RunEnv::Sealed => {
            lines.push("heavy: runs are sealed: no repository job qualifies yet".into());
        }
        RunEnv::Operator => {
            lines.push(
                "heavy: LIMIT: runs are NOT sealed (run_env = \"operator\"): each uses the \
                 operator's home, Cargo home and network"
                    .into(),
            );
            lines.push(format!(
                "heavy: LIMIT: only the path {} is fixed, not the code behind it: this user \
                 can write that file, and rustup picks the toolchain from settings this \
                 service does not read",
                config.cargo.display()
            ));
        }
    }
    for operator in config.operators.keys() {
        if let Some(path) = issuer.credential_path(operator) {
            lines.push(format!(
                "heavy: operator {operator}: HEAVY_CREDENTIAL_FILE={}",
                path.display()
            ));
        }
    }
    for (name, job) in &config.operator_jobs {
        let requesters = job.requesters.join(", ");
        lines.push(match job.form() {
            Form::Strict => format!(
                "heavy: operator job {name} (strict): requesters {requesters}; takes no slot and \
                 is not counted in the run limit, waits to start until no ordinary run is live \
                 and its floor, if it declares one, holds, and holds every session's admission \
                 from its request until its hold lifts (its end, its marker gone and its output \
                 closed); a job still waiting to start after {}s is cancelled and its hold lifts, \
                 and while live ordinary runs drain that wait does not count; a job that has \
                 waited {}s in all on live runs to end is cancelled and its hold lifts, and those \
                 runs go on; a hold kept past its end, or a job still live past its max_secs, \
                 holds ordinary admission for at most {}s more, and the job's next request stays \
                 refused until its record is freed",
                job.max_wait_secs, job.max_drain_secs, job.held_limit_secs
            ),
            Form::Beside(marker) => format!(
                "heavy: operator job {name} (beside): requesters {requesters}; takes no slot and \
                 is not counted in the run limit, waits to start only for its marker to go and its \
                 floor, if it declares one, to hold, never for ordinary runs; ordinary runs go on \
                 beside it, at most {} at once while it is live (max_runs_beside_job), each judged \
                 by the checks above, and new ones wait only while its marker {} stands; a job \
                 still waiting to start after {}s is cancelled; a hold kept past its end, or a job \
                 still live past its max_secs, holds ordinary admission for at most {}s more, and \
                 the job's next request stays refused until its record is freed",
                config.max_runs_beside_job(),
                marker.display(),
                job.max_wait_secs,
                job.held_limit_secs
            ),
        });
    }
    if !config.operator_jobs.is_empty() {
        lines.push(
            "heavy: LIMIT: an operator job ends by its exit code and its marker, not a \
             process-group proof; a process of this user can make or remove a marker"
                .into(),
        );
    }
    if !config.operators.is_empty() {
        lines.push(
            "heavy: LIMIT: an operator can clear, cancel, reconcile and stop over the socket \
             (heavy operator); the service cannot tell the operator from another process of this \
             user that reads the operator's secret file; every use is in the audit, and every act \
             that changed something is also in a notice to that operator"
                .into(),
        );
    }
    // The console's attested stop exists with no operators too.
    lines.push(format!(
        "heavy: LIMIT: an attested stop (stop-run-attest, stop-job-attest) sends a run or job a \
         restart left one SIGTERM while its leader's pid has its recorded start time; {}",
        crate::heavy_queue::service::ATTESTED_STOP_LIMIT
    ));
    lines
}

/// The start line of the run limit beside a live beside operator job, when `config` declares a
/// job beside; none when no job can set that limit.
fn beside_job_limit(config: &Config) -> Option<String> {
    config
        .operator_jobs
        .values()
        .any(|job| matches!(job.form(), Form::Beside(_)))
        .then(|| beside_job_limit_line(config.max_runs_beside_job(), config.max_runs))
}

/// The start line of the run limit beside a live beside operator job: `beside` of `max_runs`.
fn beside_job_limit_line(beside: u32, max_runs: u32) -> String {
    format!(
        "heavy: max_runs_beside_job {beside}: while an operator job declared beside is live (from \
         its start until its processes are gone and its output is closed, or until its hold's \
         time limit passes), at most {beside} of the {max_runs} runs are \
         admitted, the plain heavy-run locks counted; a run already live is never stopped, and \
         new ones wait with the reason \"{}\"",
        operator_job::beside_job_hold(beside)
    )
}

/// The start line that says which memory pressure holds under `hold_pressure`, and whether
/// `max_swap_pct` is read at all: under `"warn"` warn itself holds, so swap never does.
fn memory_line(hold_pressure: HoldPressure, max_swap_pct: u32) -> String {
    let warn = match hold_pressure {
        HoldPressure::Warn => {
            "a new run waits at memory pressure warn or over while a run of this service is \
             live; max_swap_pct is not read"
                .to_string()
        }
        HoldPressure::Critical => format!(
            "a new run waits at memory pressure warn while a run of this service is live and swap \
             is {max_swap_pct}% full or more (100 is off)"
        ),
    };
    format!(
        "heavy: hold_pressure {}: a new run waits at memory pressure critical always; {warn}; a \
         lock this service did not take by itself never makes a new run wait at warn",
        hold_pressure.word()
    )
}

/// The start line that names the run limit, or says it is off, and when a run gets its SIGKILL.
fn run_limit_line(max_run_secs: Option<u64>) -> String {
    let grace = RUN_KILL_GRACE.as_secs();
    match max_run_secs {
        Some(secs) => format!(
            "heavy: max_run_secs {secs}: an ordinary run still going after {secs}s gets one \
             SIGTERM to its own group, and one SIGKILL {grace}s later if it is still this \
             service's unreaped child; an operator's stop-run does the same at once"
        ),
        None => format!(
            "heavy: max_run_secs off: an ordinary run has no time limit; an operator's stop-run \
             sends its own group one SIGTERM, and one SIGKILL {grace}s later if it is still this \
             service's unreaped child"
        ),
    }
}

/// The start line that names the four warning keys with their values, the stop the service
/// makes itself at `leftover_stop_secs` or says it is off, and how a lane stops its own run.
fn warn_line(
    run_warn: u64,
    leftover_warn: u64,
    leftover_stop: Option<u64>,
    operator_warn: u64,
) -> String {
    let stop = match leftover_stop {
        Some(secs) => format!(
            "leftover_stop_secs {secs}: the service stops such a run's tracked processes itself \
             {secs}s after its main program ended (leftover_stop_secs = 0 turns this off)"
        ),
        None => "leftover_stop_secs off: the service stops no run itself for its leftovers".into(),
    };
    format!(
        "heavy: run_warn_secs {run_warn}, leftover_warn_secs {leftover_warn}, operator_warn_secs \
         {operator_warn}: a lane's run still going after {run_warn}s, a playwright, knip or vitest \
         run whose processes keep its slot {leftover_warn}s after its main program ended, and an \
         operator job still going after {operator_warn}s, are each warned once on this console, \
         in the audit and as a notice to the run's owner and every operator; a lane also sees \
         its own before each command; a warning stops nothing; {stop}; no limit here stops an \
         operator job; a lane stops its own running run with heavy stop <id> --checkout <lane>, \
         and a process the run's token alone found only an operator's stop-pid-attest stops"
    )
}

/// Serves from the main checkout at `main` until the operator's stop is complete, with the config
/// at `config`, or the checkout's own [`CONFIG_FILE`] when none is named. Returns the exit code: 0
/// after a clean stop, [`CONFIG_REFUSED`] for a config or a limit refused, an `open_files` this
/// process cannot reach included, 1 for anything else, a console or input that failed included.
pub fn serve(main: &Path, config: Option<&Path>) -> i32 {
    let path = config.map_or_else(|| main.join(CONFIG_FILE), Path::to_path_buf);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => return ConfigRefusal(format!("cannot read {}: {e}", path.display())).exit(),
    };
    let Prepared {
        config,
        limits,
        open_files,
        raised,
    } = match prepare(&path, &text, OpenFilesOps::SYSTEM) {
        Ok(prepared) => prepared,
        Err(refusal) => return refusal.exit(),
    };
    let slots = match MeasuredSlots::for_checkout(&config, main, limits) {
        Ok(slots) => slots,
        Err(e) => {
            eprintln!("heavy: serve: {e}");
            return CONFIG_REFUSED;
        }
    };
    let issuer = Arc::new(Deferred::default());
    let started = start_service(
        Parts {
            config: config.clone(),
            runner: Arc::new(ByProgram {
                cargo: config.cargo.clone(),
                inner: CommandRunner::new()
                    .with_run_limit(config.max_run_secs.map(Duration::from_secs)),
            }),
            slots: Arc::new(slots) as Arc<dyn Slots>,
            facts: Arc::new(GitFactsReader::new(main)),
            issuer: Arc::clone(&issuer) as Arc<dyn Issuer>,
            grant_check: Arc::new(ConfigBinding),
            peer_uid: None,
            status_every: protocol::STATUS_EVERY,
        },
        &raised,
    );
    let service = match started {
        Ok(service) => service,
        Err(e) => {
            eprintln!("heavy: serve: the service did not start: {e:#}");
            return exit::ERROR;
        }
    };
    // The service holds its state folder from here on, so the grants folder is this one's.
    let made = match FileIssuer::create(&config) {
        Ok(made) => made,
        Err(e) => {
            eprintln!("heavy: serve: the secret files could not be made: {e:#}");
            return exit::ERROR;
        }
    };
    for line in start_lines(&config, &made, open_files)
        .iter()
        .chain(service.leftover_lines())
    {
        eprintln!("{line}");
    }
    if issuer.0.set(made).is_err() {
        eprintln!("heavy: serve: the issuer was set twice");
        return exit::ERROR;
    }
    if let Err(e) = drain_on_signals() {
        eprintln!("heavy: serve: the stop signals could not be set to drain: {e}");
        return exit::ERROR;
    }
    // Nothing reads stdin after this: the console owns the input until it ends.
    let (input, left) = service.until_stopped_on_stdin(&QUIT_SIGNAL);
    if let Err(e) = &input {
        say(format_args!(
            "heavy: serve: the console or the input failed: {e}"
        ));
    }
    if left.is_empty() {
        say("heavy: stopping; every run this service started has ended");
    } else {
        let left: Vec<String> = left.iter().map(RunId::to_string).collect();
        say(format_args!(
            "heavy: stopping; {} still going: each keeps its slot and is reported at the next \
             start",
            left.join(", ")
        ));
    }
    drop(service);
    say("heavy: stopped");
    if input.is_err() { exit::ERROR } else { 0 }
}

/// Writes `line` to standard error and drops a write that fails: the terminal may be gone by
/// the time the service stops, and `eprintln!` panics there.
fn say(line: impl std::fmt::Display) {
    let _ = writeln!(io::stderr(), "{line}");
}

/// The number of the last stop signal received, 0 when none: the serving thread takes it on its
/// next tick and begins a drain, or ends the wait when a drain or a force has begun.
static QUIT_SIGNAL: AtomicI32 = AtomicI32::new(0);

/// The handler of each stop signal. It only stores the number, which is safe in a handler.
extern "C" fn note_signal(signal: libc::c_int) {
    QUIT_SIGNAL.store(signal, Ordering::SeqCst);
}

/// Has SIGHUP, SIGTERM and SIGINT begin a drain instead of ending the process, so a closed
/// terminal or a stray Ctrl-C leaves no started run with no service to own it. A second one
/// during the drain stops the service and leaves each started run to the next start. Calls cut by one
/// are restarted. No signal is blocked: a mask survives exec, where a handler does not, so every
/// run and job still gets the default action and its stop's SIGTERM. A signal the service was
/// started to ignore stays ignored, as under `nohup`.
fn drain_on_signals() -> io::Result<()> {
    for signal in [libc::SIGHUP, libc::SIGTERM, libc::SIGINT] {
        // SAFETY: a zeroed sigaction is a valid value to fill in.
        let mut old: libc::sigaction = unsafe { std::mem::zeroed() };
        // SAFETY: no new action is given, and the old one is written to a valid value.
        if unsafe { libc::sigaction(signal, std::ptr::null(), &mut old) } != 0 {
            return Err(io::Error::last_os_error());
        }
        if old.sa_sigaction == libc::SIG_IGN {
            continue;
        }
        // SAFETY: a zeroed sigaction is a valid value to fill in.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = note_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        // SAFETY: the mask is this action's own, valid for the call.
        unsafe { libc::sigemptyset(&mut action.sa_mask) };
        // SAFETY: the action is valid for the call, the old one is not asked for, and the
        // handler only stores to an atomic.
        if unsafe { libc::sigaction(signal, &action, std::ptr::null_mut()) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heavy_queue::request::{KNIP_BIN, PLAYWRIGHT_BIN, VITEST_BINS};

    #[test]
    fn cargo_runs_on_its_group_the_front_end_programs_on_the_whole_run_by_their_word() {
        let runner = ByProgram {
            cargo: PathBuf::from("/opt/cargo/bin/cargo"),
            inner: CommandRunner::new(),
        };
        let lane = Path::new("/lanes/wt-a");
        let word = |w: &str| Boundary::of_argv(&[w.to_string()]);
        assert_eq!(word("cargo"), Boundary::Group);
        assert!(runner.starts(&runner.cargo, word("cargo")));
        for (w, bin) in [
            ("playwright", PLAYWRIGHT_BIN),
            ("knip", KNIP_BIN),
            ("vitest", VITEST_BINS[0].1),
            ("vitest", VITEST_BINS[1].1),
        ] {
            assert_eq!(word(w), Boundary::Run, "{w}");
            assert!(runner.starts(&lane.join(bin), word(w)), "{bin}");
            assert!(!runner.starts(Path::new(bin), word(w)), "a relative {bin}");
        }
        // A .bin entry that is a link resolves to its target, whose name is not the bin's own.
        let target = lane.join("app/node_modules/@playwright/test/cli.js");
        assert!(runner.starts(&target, word("playwright")));
        assert!(
            !runner.starts(&runner.cargo, Boundary::Run),
            "cargo is never a whole run"
        );
        for other in ["/bin/sh", "/usr/bin/cargo"] {
            assert!(!runner.starts(Path::new(other), Boundary::Group), "{other}");
        }
        let line = boundary_line();
        assert!(line.contains(RUN_TOKEN_ENV), "{line}");
        assert!(line.contains("sccache"), "{line}");
    }

    #[test]
    fn the_start_line_names_the_warning_times_the_leftover_stop_or_off_and_the_lanes_stop() {
        let off = warn_line(3600, 300, None, 5000);
        assert!(
            off.contains("run_warn_secs 3600, leftover_warn_secs 300, operator_warn_secs 5000"),
            "{off}"
        );
        assert!(off.contains("leftover_stop_secs off"), "{off}");
        assert!(off.contains("heavy stop <id> --checkout <lane>"), "{off}");
        assert!(off.contains("no limit here stops an operator job"), "{off}");
        let on = warn_line(60, 30, Some(600), 4200);
        assert!(
            on.contains("leftover_stop_secs 600: the service stops"),
            "{on}"
        );
        assert!(on.contains("leftover_stop_secs = 0 turns this off"), "{on}");
        let config = Config::parse(crate::heavy_queue::config::tests::GOOD).unwrap();
        let defaults = warn_line(
            config.run_warn_secs,
            config.leftover_warn_secs,
            config.leftover_stop_secs,
            config.operator_warn_secs,
        );
        assert!(
            defaults
                .contains("run_warn_secs 2100, leftover_warn_secs 300, operator_warn_secs 4200")
                && defaults.contains("leftover_stop_secs 300: the service stops"),
            "a config with no warning key: {defaults}"
        );
    }

    #[test]
    fn the_start_line_names_the_run_limit_beside_a_job_and_its_value() {
        let config = Config::parse(crate::heavy_queue::config::tests::GOOD).unwrap();
        let line = beside_job_limit_line(config.max_runs_beside_job(), config.max_runs);
        assert!(
            line.starts_with("heavy: max_runs_beside_job 2: "),
            "an old config gets the default: {line}"
        );
        assert!(line.contains("at most 2 of the 4 runs"), "{line}");
        assert!(
            line.contains("a run already live is never stopped"),
            "{line}"
        );
        assert!(
            line.contains("an operator job runs: at most 2 ordinary runs go on beside it"),
            "{line}"
        );
        assert!(
            line.contains(
                "until its processes are gone and its output is closed, or until its hold's time \
                 limit passes"
            ),
            "{line}"
        );
        let one = beside_job_limit_line(1, 6);
        assert!(one.starts_with("heavy: max_runs_beside_job 1: "), "{one}");
        assert!(
            one.contains("at most 1 ordinary run goes on beside it"),
            "{one}"
        );
    }

    #[test]
    fn the_run_limit_beside_a_job_is_printed_only_when_a_job_is_declared_beside() {
        let mut config = Config::parse(crate::heavy_queue::config::tests::GOOD).unwrap();
        assert_eq!(beside_job_limit(&config), None, "no operator job");
        let job = |beside: bool| crate::heavy_queue::operator_job::OperatorJob {
            cwd: PathBuf::from("/Volumes/FixtureDisk/main"),
            argv: vec!["true".into()],
            env: std::collections::BTreeMap::new(),
            marker: Some(PathBuf::from("/Volumes/FixtureDisk/gate-e2e-running")),
            marker_wait_secs: 1,
            max_secs: Some(600),
            max_wait_secs: operator_job::DEFAULT_MAX_WAIT_SECS,
            max_drain_secs: operator_job::DEFAULT_MAX_DRAIN_SECS,
            held_limit_secs: operator_job::DEFAULT_HELD_LIMIT_SECS,
            floor_volume: None,
            floor_gib: None,
            requesters: vec!["orch".into()],
            beside,
        };
        config.operator_jobs.insert("strict".into(), job(false));
        assert_eq!(beside_job_limit(&config), None, "a strict job only");
        config.operator_jobs.insert("gate".into(), job(true));
        let line = beside_job_limit(&config).expect("a beside job");
        assert!(line.starts_with("heavy: max_runs_beside_job 2: "), "{line}");
    }

    #[test]
    fn the_memory_start_line_names_only_the_holds_its_setting_can_reach() {
        let warn = memory_line(HoldPressure::Warn, 90);
        assert!(
            warn.contains("at memory pressure warn or over while a run of this service is live"),
            "{warn}"
        );
        assert!(warn.contains("max_swap_pct is not read"), "{warn}");
        assert!(!warn.contains("90"), "{warn}");
        let critical = memory_line(HoldPressure::Critical, 75);
        assert!(critical.contains("swap is 75% full or more"), "{critical}");
        assert!(
            critical.contains("waits at memory pressure critical always"),
            "{critical}"
        );
        assert!(
            critical.contains("did not take by itself never makes a new run wait"),
            "{critical}"
        );
    }

    #[test]
    fn the_start_line_names_the_run_limit_or_off_and_the_one_sigkill() {
        let off = run_limit_line(None);
        assert!(off.contains("max_run_secs off"), "{off}");
        assert!(off.contains("one SIGKILL 30s later"), "{off}");
        let set = run_limit_line(Some(3600));
        assert!(set.contains("max_run_secs 3600"), "{set}");
        assert!(set.contains("after 3600s"), "{set}");
        assert!(set.contains("one SIGKILL 30s later"), "{set}");
    }

    thread_local! {
        /// The limit the stand-in setrlimit was given on this test's thread.
        static SET: std::cell::Cell<Option<NoFile>> = const { std::cell::Cell::new(None) };
    }

    fn limit(soft: u64, hard: u64) -> io::Result<NoFile> {
        Ok(NoFile { soft, hard })
    }

    fn low_soft() -> io::Result<NoFile> {
        limit(256, libc::RLIM_INFINITY)
    }

    fn equal_soft() -> io::Result<NoFile> {
        limit(65_536, libc::RLIM_INFINITY)
    }

    fn higher_soft() -> io::Result<NoFile> {
        limit(100_000, 200_000)
    }

    fn low_hard() -> io::Result<NoFile> {
        limit(256, 10_240)
    }

    fn unreadable() -> io::Result<NoFile> {
        Err(io::Error::from_raw_os_error(libc::EPERM))
    }

    fn recorded(limit: NoFile) -> io::Result<()> {
        SET.with(|set| set.set(Some(limit)));
        Ok(())
    }

    fn never_set(limit: NoFile) -> io::Result<()> {
        panic!("setrlimit was called with {limit:?}")
    }

    fn refused(_: NoFile) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(libc::EINVAL))
    }

    fn roomy_kernel() -> io::Result<u64> {
        Ok(245_760)
    }

    fn small_kernel() -> io::Result<u64> {
        Ok(10_240)
    }

    fn never_read_kernel() -> io::Result<u64> {
        panic!("the kernel maximum was read")
    }

    fn never_get() -> io::Result<NoFile> {
        panic!("getrlimit was called")
    }

    fn ops(
        get: fn() -> io::Result<NoFile>,
        set: fn(NoFile) -> io::Result<()>,
        kernel_max: fn() -> io::Result<u64>,
    ) -> OpenFilesOps {
        OpenFilesOps {
            get,
            set,
            kernel_max,
        }
    }

    #[test]
    fn a_lower_soft_limit_is_raised_to_the_declared_value_and_the_hard_limit_kept() {
        SET.with(|set| set.set(None));
        let got = raise_open_files(65_536, ops(low_soft, recorded, roomy_kernel)).unwrap();
        assert_eq!(
            got,
            OpenFiles::Raised {
                from: 256,
                to: 65_536
            }
        );
        assert_eq!(
            SET.with(std::cell::Cell::get),
            Some(NoFile {
                soft: 65_536,
                hard: libc::RLIM_INFINITY
            })
        );
    }

    #[test]
    fn an_equal_or_higher_soft_limit_is_left() {
        let got = raise_open_files(65_536, ops(equal_soft, never_set, never_read_kernel)).unwrap();
        assert_eq!(
            got,
            OpenFiles::Found {
                soft: 65_536,
                declared: 65_536
            }
        );
        let got = raise_open_files(65_536, ops(higher_soft, never_set, never_read_kernel)).unwrap();
        assert_eq!(
            got,
            OpenFiles::Found {
                soft: 100_000,
                declared: 65_536
            }
        );
    }

    #[test]
    fn a_hard_limit_under_the_declared_value_fails_naming_both() {
        let err =
            raise_open_files(65_536, ops(low_hard, never_set, never_read_kernel)).unwrap_err();
        assert!(
            err.contains("`open_files` 65536")
                && err.contains("hard limit on open files, 10240")
                && err.contains("ulimit -Hn"),
            "{err}"
        );
    }

    #[test]
    fn a_kernel_maximum_under_the_declared_value_fails_naming_both() {
        let err = raise_open_files(65_536, ops(low_soft, never_set, small_kernel)).unwrap_err();
        assert!(
            err.contains("`open_files` 65536")
                && err.contains("kern.maxfilesperproc 10240")
                && err.contains("lower `open_files`"),
            "{err}"
        );
    }

    #[test]
    fn a_refused_setrlimit_fails_naming_its_errno() {
        let err = raise_open_files(65_536, ops(low_soft, refused, roomy_kernel)).unwrap_err();
        assert!(
            err.contains(&format!("setrlimit failed with errno {}", libc::EINVAL))
                && err.contains("from 256 to the declared `open_files` 65536")
                && err.contains("hard limit unlimited"),
            "{err}"
        );
    }

    #[test]
    fn an_unreadable_limit_fails_loud() {
        let err =
            raise_open_files(65_536, ops(unreadable, never_set, never_read_kernel)).unwrap_err();
        assert!(
            err.contains("getrlimit") && err.contains("`open_files` 65536 cannot be checked"),
            "{err}"
        );
    }

    #[test]
    fn the_open_files_start_line_names_the_limit_and_whether_it_was_raised() {
        let raised = OpenFiles::Raised {
            from: 256,
            to: 65_536,
        }
        .line();
        assert!(raised.starts_with("heavy: open_files 65536:"), "{raised}");
        assert!(
            raised.contains("soft limit of at least 65536 open files, here 65536"),
            "{raised}"
        );
        assert!(raised.contains("raised its own from 256"), "{raised}");
        let found = OpenFiles::Found {
            soft: 100_000,
            declared: 65_536,
        }
        .line();
        assert!(found.starts_with("heavy: open_files 65536:"), "{found}");
        assert!(
            found.contains("soft limit of at least 65536 open files, here 100000"),
            "{found}"
        );
        assert!(
            found.contains("already at least 65536 and left it, since it never lowers a limit"),
            "{found}"
        );
    }

    const CONFIG_PATH: &str = "/repo/.hylla/heavy-queue.toml";

    #[test]
    fn prepare_raises_the_limit_the_checked_config_declares() {
        SET.with(|set| set.set(None));
        let text = format!(
            "open_files = 2048\n{}",
            crate::heavy_queue::config::tests::GOOD
        );
        let Ok(prepared) = prepare(
            Path::new(CONFIG_PATH),
            &text,
            ops(low_soft, recorded, roomy_kernel),
        ) else {
            panic!("a config the limits reach was refused");
        };
        assert_eq!(prepared.config.open_files, 2048);
        assert_eq!(
            prepared.open_files,
            OpenFiles::Raised {
                from: 256,
                to: 2048
            }
        );
        assert_eq!(
            SET.with(std::cell::Cell::get),
            Some(NoFile {
                soft: 2048,
                hard: libc::RLIM_INFINITY
            })
        );
    }

    #[test]
    fn a_refused_raise_is_a_config_refusal_with_nothing_started() {
        let Err(refusal) = prepare(
            Path::new(CONFIG_PATH),
            crate::heavy_queue::config::tests::GOOD,
            ops(low_soft, refused, roomy_kernel),
        ) else {
            panic!("a refused setrlimit was taken");
        };
        assert!(
            refusal.0.contains("setrlimit failed")
                && refusal.0.contains("the declared `open_files` 65536"),
            "{refusal:?}"
        );
        assert_eq!(refusal.exit(), CONFIG_REFUSED);
    }

    #[test]
    fn a_config_refused_by_its_check_never_reaches_the_raise() {
        let text = format!(
            "open_files = 1\n{}",
            crate::heavy_queue::config::tests::GOOD
        );
        let Err(refusal) = prepare(
            Path::new(CONFIG_PATH),
            &text,
            ops(never_get, never_set, never_read_kernel),
        ) else {
            panic!("an out-of-bounds open_files was taken");
        };
        assert!(
            refusal.0.starts_with(CONFIG_PATH) && refusal.0.contains("has `open_files` 1,"),
            "{refusal:?}"
        );
        assert_eq!(refusal.exit(), CONFIG_REFUSED);
    }

    #[test]
    fn a_credential_is_refused_until_the_issuer_is_made() {
        let deferred = Deferred::default();
        let refused = deferred.verify(&Credential::new("anything")).unwrap_err();
        assert!(refused.to_string().contains("still starting"), "{refused}");
    }

    #[test]
    fn the_config_binding_holds_every_grant_it_is_asked_about() {
        let grant = GrantRef {
            assignment_id: "card.ada".into(),
            assignee: "ada-session".into(),
            generation: 0,
            job: "declared".into(),
            card: "card".into(),
        };
        assert_eq!(ConfigBinding.holds("ada-session", &grant), Ok(()));
    }
}
