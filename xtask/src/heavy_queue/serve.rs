//! `heavy serve`: the service real sessions submit to, started by the operator in a terminal.
//!
//! It joins the parts: the config in the main checkout's [`CONFIG_FILE`], the facts reader for
//! that checkout, admission by measurement ([`MeasuredSlots`]), the runner of each run's own
//! command ([`CommandRunner`]), and one secret file per configured holder ([`FileIssuer`]).
//!
//! What it does not prove, which its start line says each time it starts:
//! - A holder is bound by the operator's config alone. No board row is read, so a session that
//!   lost its assignment keeps its holder until the operator changes the config and restarts.
//! - A secret file names its holder to any process of this user that reads it. Nothing checks
//!   which process tree presents it.
//! - Under `run_env = "operator"` a run uses the operator's own home, Cargo home and network.
//! - A process of this user can replace the socket, write a bound worktree, or run a build with
//!   no queue at all. The service keeps honest sessions in order and defends against none of that.
//! - An operator job's end is its program's exit and its marker, not a process-group proof, and a
//!   process of this user can make or remove that marker.
//!
//! An operator job ([`super::operator_job`]) does not go through the runner, so `CargoOnly` and
//! the measured slots never see it: the service starts it itself, with no slot.
//!
//! The service serves until the operator's console ends: `quit` at a terminal, or the end of a
//! redirected input. A console input that cannot be read ends it too, as an error.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use super::command_runner::{CommandRunner, RUN_KILL_GRACE};
use super::config::{CONFIG_FILE, Config, RunEnv};
use super::facts::GitFactsReader;
use super::file_issuer::FileIssuer;
use super::identity::{Credential, GrantCheck, GrantRef, Issuer, Principal, Refused};
use super::measured_slots::{Limits, MeasuredSlots};
use super::operator_job::Form;
use super::protocol::{self, exit};
use super::service::{self, Completion, Parts, Runner, Slots, StartError, StartRun};
use super::store::RunId;

/// The exit code for a config the service refuses.
pub const CONFIG_REFUSED: i32 = 64;

/// Runs only the configured cargo program. Other allowed programs start children outside their
/// process group (a browser, a web server), which the runner's end-of-work proof does not see,
/// so their slot would be freed while they run.
struct CargoOnly {
    cargo: PathBuf,
    inner: CommandRunner,
}

impl Runner for CargoOnly {
    fn start(&self, run: StartRun, done: Completion) -> Result<(), StartError> {
        if run.admitted.program != self.cargo {
            return Err(StartError::SpawnNotAttempted(format!(
                "only {} runs through this service; {} does not yet",
                self.cargo.display(),
                run.admitted.program.display()
            )));
        }
        self.inner.start(run, done)
    }

    fn cancel(&self, id: RunId) -> Result<(), String> {
        self.inner.cancel(id)
    }
}

/// The holder binding of a service whose operator's config is the only assignment: a grant the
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

/// The lines the service prints when it starts: what it admits by, and what it does not prove.
fn start_lines(config: &Config, issuer: &FileIssuer) -> Vec<String> {
    let mut lines = vec![
        format!(
            "heavy: serving on {}",
            config.state_dir.join(service::SOCKET_FILE).display()
        ),
        format!(
            "heavy: admits up to {} runs, the plain heavy-run locks counted, while the 1-minute \
             load is under {}, memory pressure is not critical, {} has {} GiB free and {} is \
             absent or at least {}s old by its modified time; past that limit it no longer holds \
             and stays in place",
            config.max_runs,
            config.max_load_1m,
            config.disk.display(),
            config.floor_gib,
            config.gate_marker.display(),
            config.gate_marker_limit_secs()
        ),
        run_limit_line(config.max_run_secs),
        "heavy: LIMIT: cargo xtask heavy-run does not count this queue's runs: beside it, two \
         more runs can start than the limit above"
            .into(),
        "heavy: LIMIT: holders are bound by this config alone; no board row is read".into(),
        "heavy: LIMIT: a secret file names its holder to any process of this user; no process \
         tree is checked"
            .into(),
        "heavy: LIMIT: a process of this user can replace the socket or build with no queue; \
         this keeps honest sessions in order"
            .into(),
    ];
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
    for holder in config.holders.keys() {
        if let Some(path) = issuer.credential_path(holder) {
            lines.push(format!(
                "heavy: holder {holder}: HEAVY_CREDENTIAL_FILE={}",
                path.display()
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
                 beside it, each judged by the checks above, and new ones wait only while its \
                 marker {} stands; a job still waiting to start after {}s is cancelled; a hold \
                 kept past its end, or a job still live past its max_secs, holds ordinary \
                 admission for at most {}s more, and the job's next request stays refused until \
                 its record is freed",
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
    lines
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

/// Serves from the main checkout at `main` until the operator's console ends, with the config at
/// `config`, or the checkout's own [`CONFIG_FILE`] when none is named. Returns the exit code: 0
/// after a clean stop, [`CONFIG_REFUSED`] for a config or a limit refused, 1 for anything else,
/// a console or input that failed included.
pub fn serve(main: &Path, config: Option<&Path>) -> i32 {
    let path = config.map_or_else(|| main.join(CONFIG_FILE), Path::to_path_buf);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("heavy: serve: cannot read {}: {e}", path.display());
            return CONFIG_REFUSED;
        }
    };
    let config = match Config::parse(&text) {
        Ok(config) => config,
        Err(e) => {
            eprintln!("heavy: serve: {} {e}", path.display());
            return CONFIG_REFUSED;
        }
    };
    let limits = match Limits::new(config.max_runs, f64::from(config.max_load_1m)) {
        Ok(limits) => limits,
        Err(e) => {
            eprintln!("heavy: serve: {} {e}", path.display());
            return CONFIG_REFUSED;
        }
    };
    let slots = match MeasuredSlots::for_checkout(&config, main, limits) {
        Ok(slots) => slots,
        Err(e) => {
            eprintln!("heavy: serve: {e}");
            return CONFIG_REFUSED;
        }
    };
    let issuer = Arc::new(Deferred::default());
    let started = service::start(Parts {
        config: config.clone(),
        runner: Arc::new(CargoOnly {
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
    });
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
    for line in start_lines(&config, &made)
        .iter()
        .chain(service.leftover_lines())
    {
        eprintln!("{line}");
    }
    if issuer.0.set(made).is_err() {
        eprintln!("heavy: serve: the issuer was set twice");
        return exit::ERROR;
    }
    // Nothing reads stdin after this: the console owns the input until it ends.
    let stopped = service.until_stopped_on_stdin();
    if let Err(e) = &stopped {
        eprintln!("heavy: serve: the console or the input failed: {e}");
    }
    eprintln!(
        "heavy: stopping; a run still going keeps its slot and is reported at the next start"
    );
    drop(service);
    eprintln!("heavy: stopped");
    if stopped.is_err() { exit::ERROR } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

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
