//! Linux CI jobs run locally in act (nektos/act), for changes a macOS run cannot vouch for.
//!
//! A macOS host runs the Linux jobs' checks natively, which covers portable code but not a
//! workflow edit, a composite action, or a `target_os = "linux"` arm. Those need the job itself,
//! in a Linux container. When act or Docker is absent the run STOPS: skipping would report a
//! macOS pass for a change only Linux can judge.
//!
//! **Three outcomes, not two.** A job that could not be PROVISIONED did not fail — it did not
//! run, and reporting it red blocks every push while proving nothing, which is a skipped
//! measurement reported as a verdict with the sign flipped. So a container fault is a NAMED SKIP
//! that does not block, a check of ours that reported is a FAILURE that does, and anything else
//! is a FAILURE too: see [`Scan::verdict`], whose undecidable arm denies. Hosted CI runs these jobs
//! for real, so a skip costs EARLINESS, never coverage.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result, bail};

use crate::ci_job::{Host, JOBS, Job};

/// What hosted runners are, and therefore the only architecture a local run can claim parity with.
pub const HOSTED_ARCH: &str = "linux/amd64";

/// The container architecture for a LOCAL act run: the host's own.
///
/// Forcing [`HOSTED_ARCH`] on Apple silicon buys no parity, because the job never reaches a
/// check. Measured: under QEMU the runtime cannot start `node`, so every JavaScript action —
/// `actions/setup-node`, `pnpm/action-setup`, `actions/cache` — dies with
/// `OCI runtime exec failed … exec: "node": executable file not found`, and the tier judges
/// nothing while still blocking the push. Native, the identical workflow provisions and runs.
/// What is given up is stated where the run reports, not hidden here: see [`arch_note`].
/// Forces the container architecture, for a host that wants hosted parity and can pay for it.
pub const ARCH_ENV: &str = "HYLLA_ACT_ARCH";

pub fn container_arch() -> String {
    arch_from(std::env::var(ARCH_ENV).ok().as_deref())
}

pub fn arch_from(declared: Option<&str>) -> String {
    match declared.map(str::trim) {
        Some(a) if !a.is_empty() => a.to_owned(),
        _ => native_arch().to_owned(),
    }
}

pub fn native_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "linux/amd64",
        "aarch64" => "linux/arm64",
        _ => HOSTED_ARCH,
    }
}

/// What a run on `arch` does and does not verify, for the human reading the push output.
pub fn arch_note(arch: &str) -> String {
    if arch == HOSTED_ARCH {
        format!("container architecture {arch}, the same as the hosted runners.")
    } else {
        format!(
            "container architecture {arch}; hosted runners are {HOSTED_ARCH}. VERIFIED: the \
             workflow wiring, the actions, the Linux-only code paths, and every check's own \
             result on Linux. NOT VERIFIED: anything x86_64-specific — instruction-set code \
             paths, and an action or toolchain that ships a different binary per architecture. \
             Hosted CI judges those. AND IT CUTS BOTH WAYS: a crate that does not COMPILE on \
             {arch} turns this tier red for a defect hosted CI never reproduces. The log names \
             the crate — read it, and treat the red as OURS only when the crate is ours. \
             Override with {ARCH_ENV}=<arch>."
        )
    }
}
/// act's default `ubuntu-latest` image is a bare Node image without sudo or the runner toolset
/// the workflows' setup steps assume; naming this one also skips act's interactive first-run
/// image prompt, which would hang a hook.
///
/// The `runner-` build, not `act-`: `act-latest` runs every step as ROOT, and root ignores file
/// modes, so each test that injects a fault by making a path read-only goes red for a reason
/// hosted CI never produces. `runner-latest` is the same toolset as user `runner` (uid 1001,
/// passwordless sudo, `HOME=/home/runner`) — what a hosted runner is.
///
/// WHY a digest: `runner-latest` is a floating tag, so the toolset — and the user it runs as —
/// could change under us at pull time with nobody deciding it. This is the multi-arch index digest
/// of `runner-latest`, built 2026-08-15, past the 72h window and the newest the registry serves.
/// Re-evaluate when the hosted `ubuntu-latest` image moves a major Ubuntu release.
pub const RUNNER_IMAGE: &str = "catthehacker/ubuntu@sha256:\
     27043bae70b35fd8a5af1ca3a7e3e45e33595a9b7701cd7cc9232027d9fca773";
pub const UBUNTU_IMAGE: &str = "ubuntu-latest=catthehacker/ubuntu@sha256:\
     27043bae70b35fd8a5af1ca3a7e3e45e33595a9b7701cd7cc9232027d9fca773";

/// Asks the image who its steps run as, the same way act starts them: no `--user`, so the image's
/// configured user.
pub fn uid_probe_args(arch: &str) -> Vec<String> {
    [
        "run",
        "--rm",
        "--platform",
        arch,
        "--entrypoint",
        "id",
        RUNNER_IMAGE,
        "-u",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// A root container ignores file modes, so every permission-fault test goes red for a reason
/// hosted CI never produces; a false red must not reach the verdict looking like a real one.
pub fn judge_uid(stdout: &str) -> Result<u32> {
    let uid: u32 = stdout
        .trim()
        .parse()
        .with_context(|| format!("act: `id -u` in {RUNNER_IMAGE} printed {stdout:?}"))?;
    if uid == 0 {
        bail!(
            "act: {RUNNER_IMAGE} runs its steps as uid 0; root ignores file modes, so the \
             permission-fault tests would go red for a reason hosted CI never has"
        );
    }
    Ok(uid)
}

fn container_uid(arch: &str) -> Result<u32> {
    let out = Command::new("docker")
        .args(uid_probe_args(arch))
        .output()
        .context("act: run docker to read the container's uid")?;
    if !out.status.success() {
        bail!(
            "act: `docker {}` exited {}: {}",
            uid_probe_args(arch).join(" "),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    judge_uid(&String::from_utf8_lossy(&out.stdout))
}

/// The volume act mounts at `/opt/hostedtoolcache` in EVERY job container, shared across runs and
/// across every act user on the host. Its name is compiled into act, so it cannot be swapped for
/// one of our own: docker refuses a second mount at the same path.
pub const TOOLCACHE_VOLUME: &str = "act-toolcache";
/// `runner`'s ids in [`RUNNER_IMAGE`], which is who owns the tool cache on a hosted runner.
pub const RUNNER_IDS: &str = "1001:1001";

/// Hands the shared tool cache to `runner`.
///
/// Any act run as root on this host — the `act-` image, from any checkout — leaves the
/// cached toolchains root-owned, and `runner` then cannot `npm install -g` into them: the job dies
/// with `EACCES` in setup, before any check, for a reason a hosted runner never has. Idempotent,
/// and root keeps full access, so no other user of the volume loses anything.
pub fn toolcache_owner_args(arch: &str) -> Vec<String> {
    [
        "run",
        "--rm",
        "--platform",
        arch,
        "--user",
        "0",
        "-v",
        &format!("{TOOLCACHE_VOLUME}:/t"),
        "--entrypoint",
        "chown",
        RUNNER_IMAGE,
        "-R",
        RUNNER_IDS,
        "/t",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// Never fails the run: a job that still meets a root-owned cache fails loudly on its own, and
/// this line says why before it does.
fn hand_toolcache_to_runner(arch: &str) {
    match Command::new("docker")
        .args(toolcache_owner_args(arch))
        .status()
    {
        Ok(s) if s.success() => {}
        Ok(s) => println!(
            "\x1b[31mact: could not hand {TOOLCACHE_VOLUME} to {RUNNER_IDS} (docker exited {s}); \
             a setup step writing the tool cache will fail with EACCES\x1b[0m"
        ),
        Err(e) => println!(
            "\x1b[31mact: could not run docker to hand {TOOLCACHE_VOLUME} to {RUNNER_IDS} ({e})\x1b[0m"
        ),
    }
}

/// Declares how many jobs cargo runs inside the act container.
pub const BUILD_JOBS_ENV: &str = "HYLLA_ACT_BUILD_JOBS";
/// Memory budgeted per cargo job when nothing is declared.
///
/// Cargo defaults to one job per core the container sees, which is every host core, while the
/// Docker VM holds a fraction of host memory. Measured: a 12-job build of the foundation test
/// binaries in a 7.7 GiB VM — each statically linking libsql, pdfium and the grammars — had `ld`
/// killed by signal 9, a red that says nothing about the code. A hosted runner never meets it:
/// it has as many cores as its memory can link for.
pub const BYTES_PER_BUILD_JOB: u64 = 2 << 30;

/// The `CARGO_BUILD_JOBS` for the container: the declared value, else one per
/// [`BYTES_PER_BUILD_JOB`] of the Docker VM's memory, else none — cargo's own default.
pub fn build_jobs(declared: Option<&str>, docker_memory: Option<u64>) -> Result<Option<u64>> {
    match declared.map(str::trim) {
        Some(d) if !d.is_empty() => match d.parse::<u64>() {
            Ok(n) if n > 0 => Ok(Some(n)),
            _ => bail!("{BUILD_JOBS_ENV}={d:?} is not a positive integer"),
        },
        _ => Ok(docker_memory.map(|m| (m / BYTES_PER_BUILD_JOB).max(1))),
    }
}

fn docker_memory() -> Option<u64> {
    let out = Command::new("docker")
        .args(["info", "--format", "{{.MemTotal}}"])
        .output()
        .ok()?;
    out.status.success().then_some(())?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// Pins the pnpm store where a hosted runner has it: pnpm's Linux default under `runner`'s home.
///
/// act mounts the workspace as its own volume, and pnpm's default store falls back per package
/// root when the home store is on another device: `pnpm store path` at the repo root answers
/// `<root>/node_modules/.pnpm-store` while `pnpm install` in `app/` writes `<root>/.pnpm-store`.
/// `actions/setup-node`'s cache step then saves a path that does not exist and fails the job
/// after every check passed. Declared, both answer the same path.
pub const PNPM_STORE_ENV: &str = "pnpm_config_store_dir=/home/runner/.local/share/pnpm/store";

/// Always passed to the job container.
///
/// act's job container runs `tail -f /dev/null` as PID 1, which never calls `wait`, so every
/// orphan becomes a zombie that `kill(pid, 0)` still finds — a test proving descendants were
/// reaped then sees a leak. Hosted runners have a real init; `--init` gives the container one.
pub const CONTAINER_INIT: &str = "--init";
pub const INSTALL_HINT: &str = "either `brew install act` (standalone; other hosts: \
     https://nektos.github.io/act/installation/) or `gh extension install nektos/gh-act` \
     (GitHub CLI extension), plus a running Docker daemon";

/// Which act binary runs the jobs. Both take the same arguments; the extension only prefixes
/// them with `act`, so a host with either is equally able to judge a Linux change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Runner {
    Standalone,
    GhExtension,
}

impl Runner {
    /// Program plus the argv prefix that precedes act's own arguments.
    pub fn program(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Runner::Standalone => ("act", &[]),
            Runner::GhExtension => ("gh", &["act"]),
        }
    }

    pub fn command(self, args: &[String]) -> Command {
        let (prog, prefix) = self.program();
        let mut c = Command::new(prog);
        c.args(prefix).args(args);
        c
    }

    pub fn label(self) -> &'static str {
        match self {
            Runner::Standalone => "act",
            Runner::GhExtension => "gh act",
        }
    }
}

/// Standalone first: it is what the docs and hosted-runner parity notes name, and it needs no
/// GitHub CLI to be present.
pub fn select_runner(standalone: bool, gh_extension: bool) -> Option<Runner> {
    if standalone {
        Some(Runner::Standalone)
    } else if gh_extension {
        Some(Runner::GhExtension)
    } else {
        None
    }
}

/// The per-push jobs that run on a Linux hosted runner, whichever workflow declares them.
pub fn linux_jobs() -> Vec<&'static Job> {
    JOBS.iter()
        .filter(|j| j.per_push && j.host == Host::Any)
        .collect()
}

/// Why `files` need the Linux jobs in act; empty when they do not. `read` returns a changed
/// file's content, `None` for a deleted or unreadable one (its path still counts).
pub fn reasons(files: &[String], read: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let mut out = Vec::new();
    for f in files {
        if f.starts_with(".github/") {
            out.push(format!(
                "{f}: a workflow or action — only a runner executes it"
            ));
        } else if f.split('/').any(|c| c == "linux") {
            out.push(format!("{f}: under a `linux` directory"));
        } else if read(f).is_some_and(|c| c.contains("target_os = \"linux\"")) {
            out.push(format!("{f}: carries a `target_os = \"linux\"` arm"));
        }
    }
    out
}

/// What is missing for an act run, as one message naming each gap. Pure so the refusal is
/// testable on a host that has both.
pub fn preflight_verdict(runner: Option<Runner>, docker_daemon: bool) -> Result<Runner> {
    let mut missing = Vec::new();
    if runner.is_none() {
        missing.push("neither `act` on PATH nor the `gh act` extension answers `--version`");
    }
    if !docker_daemon {
        missing.push("no Docker daemon answers `docker info`");
    }
    match runner {
        Some(r) if missing.is_empty() => Ok(r),
        _ => bail!(
            "STOP: these changes need the Linux CI jobs run in act, and {}. Nothing was skipped \
             silently; nothing passed. Install: {INSTALL_HINT}. Or push with --no-verify and let \
             hosted CI judge it.",
            missing.join(" and ")
        ),
    }
}

pub(crate) fn answers(prog: &str, args: &[&str]) -> bool {
    Command::new(prog)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn preflight() -> Result<Runner> {
    let standalone = answers("act", &["--version"]);
    let gh_extension = !standalone && answers("gh", &["act", "--version"]);
    preflight_verdict(
        select_runner(standalone, gh_extension),
        answers("docker", &["info"]),
    )
}

/// The job carries its own workflow path: a name looked up against one hardcoded file silently
/// runs nothing when the job lives elsewhere.
pub fn act_args(
    job: &Job,
    arch: &str,
    container_options: Option<&str>,
    build_jobs: Option<u64>,
) -> Vec<String> {
    let mut a: Vec<String> = [
        "push",
        "-j",
        job.name,
        "-W",
        job.workflow,
        "--container-architecture",
        arch,
        "-P",
        UBUNTU_IMAGE,
        // act discards a container only on a workflow that COMPLETED, and a tier whose job is
        // reporting red never does. Without this each job leaks a container and both volumes,
        // forever, on a host many agents share.
        "--rm",
    ]
    .map(str::to_owned)
    .to_vec();
    a.push("--container-options".to_owned());
    a.push(match container_options {
        Some(o) => format!("{CONTAINER_INIT} {o}"),
        None => CONTAINER_INIT.to_owned(),
    });
    a.push("--env".to_owned());
    a.push(PNPM_STORE_ENV.to_owned());
    if let Some(n) = build_jobs {
        a.push("--env".to_owned());
        a.push(format!("CARGO_BUILD_JOBS={n}"));
    }
    a
}

/// Where the real common dir is mounted inside the container.
///
/// A path of its own, NOT the host path: the bare repository is an ANCESTOR of every worktree it
/// owns, so mounting it where it lives would put the container's copied checkout inside a live
/// host directory — act's checkout would then write into the developer's real tree.
const COMMON_MOUNT: &str = "/act-git-common";

/// `gitdir: ` — how a worktree's `.git` FILE names the repository it belongs to.
const GITDIR_PREFIX: &str = "gitdir:";

/// The gitdir a `.git` FILE points at, or `None` when `.git` is an ordinary directory.
///
/// A directory needs nothing from us: act copies it with the rest of the tree, so the container
/// gets a whole repository. A FILE names a path OUTSIDE the copied directory, which is the case
/// this module has to bridge.
pub fn linked_gitdir(root: &Path) -> Result<Option<PathBuf>> {
    let dot = root.join(".git");
    if dot.is_dir() {
        return Ok(None);
    }
    let text =
        std::fs::read_to_string(&dot).with_context(|| format!("reading {}", dot.display()))?;
    let named = text
        .trim()
        .strip_prefix(GITDIR_PREFIX)
        .with_context(|| format!("{} is not a worktree pointer", dot.display()))?
        .trim();
    let p = PathBuf::from(named);
    let abs = if p.is_absolute() { p } else { root.join(p) };
    Ok(Some(abs.canonicalize().with_context(|| {
        format!(
            "{} names a gitdir that does not exist: {named}",
            dot.display()
        )
    })?))
}

/// The repository `gitdir` shares its objects and refs with. A gitdir with no `commondir` is
/// already self-contained and is its own common dir.
pub fn common_dir(gitdir: &Path) -> Result<PathBuf> {
    let f = gitdir.join("commondir");
    if !f.is_file() {
        return Ok(gitdir.to_path_buf());
    }
    let text = std::fs::read_to_string(&f).with_context(|| format!("reading {}", f.display()))?;
    let named = text.trim();
    let p = PathBuf::from(named);
    let abs = if p.is_absolute() { p } else { gitdir.join(p) };
    abs.canonicalize().with_context(|| {
        format!(
            "{} names a common dir that does not exist: {named}",
            f.display()
        )
    })
}

/// act splits `--container-options` on whitespace, so a path carrying any would silently become
/// two arguments and mount something nobody asked for.
fn mountable(p: &Path) -> Result<&str> {
    let s = p.to_str().with_context(|| {
        format!(
            "{} is not UTF-8, so it cannot be a docker mount",
            p.display()
        )
    })?;
    if s.split_whitespace().count() != 1 {
        bail!("{s} contains whitespace; act would split it into separate docker arguments");
    }
    Ok(s)
}

/// Hands the container the repository the copied tree belongs to.
///
/// act emulates `actions/checkout` as `docker cp` of the working directory, which copies a linked
/// worktree's `.git` FILE verbatim — and the gitdir it names is not in the container. Our own
/// checks then die on `fatal: not a git repository`, which is a provisioning fault wearing a
/// check's clothes: it reaches [`CHECK_VERDICT`], so it reads as the code being red. Measured on
/// this repo, `git ls-files` returned nothing and `case collisions` failed.
///
/// Every checkout here is linked — the bare root owns them all, and `pre-push` mints its clean
/// checkout with `git worktree add` — so this is the ordinary case, not an exotic one. The bridge
/// is a throwaway COPY of the gitdir (measured: 370 KiB) whose `commondir` names [`COMMON_MOUNT`],
/// mounted where the copied `.git` file already points; the real common dir is mounted there
/// READ-ONLY, so a container cannot write the developer's git state.
pub struct GitBridge {
    scratch: PathBuf,
    options: String,
}

impl GitBridge {
    /// `None` when the root is an ordinary repository, which needs no bridge.
    pub fn create(root: &Path, parent: &Path) -> Result<Option<Self>> {
        let Some(gitdir) = linked_gitdir(root)? else {
            return Ok(None);
        };
        let common = common_dir(&gitdir)?;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let scratch = parent.join(format!("act-gitdir-{}-{nanos}", std::process::id()));
        if scratch.exists() {
            std::fs::remove_dir_all(&scratch).ok();
        }
        copy_tree(&gitdir, &scratch)
            .with_context(|| format!("copying {} to {}", gitdir.display(), scratch.display()))?;
        // The copy is the container's gitdir, so its commondir must name a container path.
        std::fs::write(scratch.join("commondir"), format!("{COMMON_MOUNT}\n"))
            .context("rewriting the bridged gitdir's commondir")?;
        let options = format!(
            "-v {}:{} -v {}:{COMMON_MOUNT}:ro",
            mountable(&scratch)?,
            mountable(&gitdir)?,
            mountable(&common)?,
        );
        Ok(Some(GitBridge { scratch, options }))
    }

    pub fn options(&self) -> &str {
        &self.options
    }
}

impl Drop for GitBridge {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.scratch)
            && self.scratch.exists()
        {
            eprintln!(
                "\x1b[31mact: could not remove {}: {e}\x1b[0m",
                self.scratch.display()
            );
        }
    }
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if e.file_type()?.is_dir() {
            copy_tree(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

/// Every hosted job's checks are one `cargo xtask ci-job <job>` step, and `ci_job::run_jobs`
/// prints this the moment it has a verdict. Its presence in act's output is proof the job REACHED
/// our checks, so a failure after it is ours and must block whatever else the log says.
const CHECK_VERDICT: &str = "CI_JOB_RESULT:";

/// `ci_job::run_jobs` prints this before a job's first check, so everything after it in the log is
/// OUR output. A provisioning marker can only be genuine BEFORE it: the container runtime has
/// stopped being the author by then, and a marker in our own output is a string a check printed,
/// not a fault. Without this bound the markers are substring-matched against a log that contains
/// arbitrary check output — a test name, a fixture, an error message we quote — which is the
/// fake-oracle shape: the haystack includes text the oracle is supposed to be judging.
const CHECKS_BEGAN: &str = "■ ci-job ";

/// Lines only the container runtime or the image can emit, never a check of ours.
///
/// Each is a fault in PROVIDING a container, not a judgement made inside one. `OCI runtime exec
/// failed` is the discriminating one and it cannot come from a `run:` step: act executes a
/// `run:` through a shell, so a command the step cannot find fails INSIDE a started process,
/// while this line means the process never started — a JavaScript action's `node`, or the shell.
const PROVISIONING_FAULTS: &[&str] = &[
    "OCI runtime exec failed",
    "Cannot connect to the Docker daemon",
    "error during connect",
    "no matching manifest for",
    "manifest unknown",
    "pull access denied",
    "toomanyrequests",
];

/// The line a skipped tier announces itself with, and the one a wrapping run scrapes so the
/// LAST verdict a human reads still names what nobody judged. A marker, not prose to reword.
pub const NOT_COVERED: &str = "act: NOT RUN, so NOT COVERED here: ";

/// Feeds a whole log to a [`Scan`], for a caller that already has one in hand.
#[cfg(test)]
fn scan_of(output: &str) -> Scan {
    let mut s = Scan::default();
    for l in output.lines() {
        s.line(l);
    }
    s
}

/// The job names an act run reported as unprovisionable, read back out of its output.
#[cfg(test)]
fn not_covered(output: &str) -> Vec<String> {
    scan_of(output).into_not_covered()
}

/// What a verdict needs from a run's output, accumulated a line at a time.
///
/// Streaming rather than buffered because the log is unbounded: a `test` job carries a whole
/// workspace nextest run, and `lint` a whole `--all-targets --all-features` clippy. Nothing is
/// retained but the few facts below, so the memory cost does not grow with the run.
#[derive(Debug, Default)]
pub struct Scan {
    saw_verdict: bool,
    checks_began: bool,
    fault: Option<&'static str>,
    not_covered: Vec<String>,
}

impl Scan {
    pub fn line(&mut self, line: &str) {
        if line.contains(CHECK_VERDICT) {
            self.saw_verdict = true;
        }
        // Order matters: a marker on the very line that opens our checks is still act's.
        if self.fault.is_none() && !self.checks_began {
            self.fault = PROVISIONING_FAULTS
                .iter()
                .copied()
                .find(|m| line.contains(m));
        }
        if line.contains(CHECKS_BEGAN) {
            self.checks_began = true;
        }
        if let Some((_, rest)) = line.split_once(NOT_COVERED)
            && let Some((names, _)) = rest.split_once('.')
        {
            self.not_covered.extend(
                names
                    .split(", ")
                    .map(|n| n.trim().to_owned())
                    .filter(|n| !n.is_empty()),
            );
        }
    }

    pub fn into_not_covered(self) -> Vec<String> {
        self.not_covered
    }

    /// Fail-closed by construction: a non-zero exit is a FAILURE unless the output positively
    /// shows the container could not be provisioned, and it is a failure again the moment our
    /// checks reported — so a real red can never present as a skip.
    pub fn verdict(&self, succeeded: bool) -> JobVerdict {
        if succeeded {
            return JobVerdict::Pass;
        }
        if self.saw_verdict {
            return JobVerdict::Fail(format!(
                "the job reached our checks ({CHECK_VERDICT} is in the log) and they reported red"
            ));
        }
        match self.fault {
            Some(m) => JobVerdict::Skipped(format!(
                "the container could not be provisioned ({m}); no check of ours ran"
            )),
            None => JobVerdict::Fail(
                "the job died before our checks reported a verdict, for a reason this runner does \
                 not recognise as a provisioning fault"
                    .to_owned(),
            ),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum JobVerdict {
    Pass,
    Fail(String),
    /// Unprovisionable: named in the summary, and does NOT block. Hosted CI still runs the job
    /// for real, so what a skip costs is EARLINESS, never coverage.
    Skipped(String),
}

/// One job's verdict from its exit status and its combined output. The streaming path builds the
/// [`Scan`] as the run speaks; this is the same judgement over a log already held whole.
#[cfg(test)]
fn classify(succeeded: bool, output: &str) -> JobVerdict {
    scan_of(output).verdict(succeeded)
}

/// Reads BYTES, not text. A log carries whatever a compiler, a test fixture or a dependency put
/// on the wire, and decoding per line would abandon the stream on the first stray byte —
/// truncating the scan, stopping the live echo, and SIGPIPEing the child, so the runner would
/// kill the run it exists to observe and then report a reason it invented itself.
fn pump(stream: impl Read, sink: &Mutex<Scan>, err: bool) {
    let mut reader = BufReader::new(stream);
    let mut raw = Vec::new();
    loop {
        raw.clear();
        match reader.read_until(b'\n', &mut raw) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&raw);
        if err {
            eprint!("{line}");
        } else {
            print!("{line}");
        }
        // A poisoned lock means the sibling pump panicked; recovering the guard keeps the
        // evidence. Dropping it would hand `verdict` an empty scan, and an empty scan is a
        // verdict about a run nobody observed.
        sink.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .line(line.trim_end());
    }
}

/// Runs `cmd`, echoing both streams live and scanning them for what a verdict needs.
///
/// The scan is what act's exit status cannot say: act reports a container fault and a red check
/// the same way, non-zero, so only the log tells the two apart.
pub(crate) fn run_scanning(mut cmd: Command) -> Result<(ExitStatus, Scan)> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    let (out, err) = (
        child.stdout.take().expect("stdout piped"),
        child.stderr.take().expect("stderr piped"),
    );
    let sink = Mutex::new(Scan::default());
    std::thread::scope(|s| {
        s.spawn(|| pump(err, &sink, true));
        pump(out, &sink, false);
    });
    let status = child.wait()?;
    Ok((
        status,
        sink.into_inner().unwrap_or_else(PoisonError::into_inner),
    ))
}

/// The one implementation of the act-container ownership rule; a second one here would drift.
pub const SWEEP_TOOL: &str = ".claude/tools/devices.py";

/// Run BOTH of `devices.py sweep`'s arms: act's containers and volumes, AND every agent simulator
/// whose owning pid is gone. Naming only the containers would hide a real deletion from the reader.
///
/// act's `--reuse` defaults to false but is documented as removing containers only on a
/// SUCCESSFULLY COMPLETED workflow, so a red job — the case a pre-push hook exists to produce —
/// keeps its container and both of its volumes forever.
///
/// Never fails the run: a leak is a disk cost, a false red is a blocked push.
fn sweep_agent_resources(root: &Path) {
    println!("\n\x1b[1m■ act teardown: containers, volumes, orphaned simulators\x1b[0m");
    match Command::new("python3")
        .args(["-B", SWEEP_TOOL, "sweep"])
        .current_dir(root)
        .status()
    {
        Ok(s) if s.success() => {}
        Ok(s) => println!("act teardown: {SWEEP_TOOL} exited {s}; resources may remain"),
        Err(e) => println!("act teardown: cannot run {SWEEP_TOOL} ({e}); resources may remain"),
    }
}

/// Runs each job in act, continuing past a failure so one run reports every red.
pub fn run_jobs(root: &Path, runner: Runner, jobs: &[&Job]) -> Result<()> {
    let arch = container_arch();
    println!("\nact: {}", arch_note(&arch));
    let bridge = GitBridge::create(root, &crate::prepush::scratch_parent(root))?;
    if bridge.is_some() {
        println!(
            "act: {} is a linked worktree; bridging its repository into the container so our \
             checks judge the code and not a checkout artefact.",
            root.display()
        );
    }
    match container_uid(&arch) {
        Ok(uid) => println!("act: job steps run as uid {uid}"),
        Err(e) => {
            println!("\x1b[31m{e:#}\x1b[0m\nACT_RESULT: FAIL (container user)");
            return Err(e);
        }
    }
    hand_toolcache_to_runner(&arch);
    let build_jobs = build_jobs(
        std::env::var(BUILD_JOBS_ENV).ok().as_deref(),
        docker_memory(),
    )?;
    match build_jobs {
        Some(n) => {
            println!("act: CARGO_BUILD_JOBS={n} in the container ({BUILD_JOBS_ENV} overrides)")
        }
        None => println!(
            "act: Docker's memory is unreadable, so cargo runs one job per core; a linker killed \
             by signal 9 is memory, not code — set {BUILD_JOBS_ENV}"
        ),
    }
    let mut results: Vec<(&str, JobVerdict)> = Vec::new();
    for j in jobs {
        let args = act_args(
            j,
            &arch,
            bridge.as_ref().map(GitBridge::options),
            build_jobs,
        );
        println!("\n\x1b[1m■ {} {}\x1b[0m", runner.label(), args.join(" "));
        let mut c = runner.command(&args);
        c.current_dir(root);
        let v = match run_scanning(c) {
            Ok((status, scan)) => scan.verdict(status.success()),
            Err(e) => JobVerdict::Fail(format!("could not run {}: {e}", runner.label())),
        };
        results.push((j.name, v));
    }
    sweep_agent_resources(root);

    println!("\nact summary ({arch}):");
    let (mut failed, mut skipped) = (Vec::new(), Vec::new());
    for (name, v) in &results {
        match v {
            JobVerdict::Pass => println!("  PASS     {name} (Linux, act)"),
            JobVerdict::Fail(why) => {
                failed.push(*name);
                println!("  FAIL     {name} (Linux, act) — {why}");
            }
            JobVerdict::Skipped(why) => {
                skipped.push(*name);
                println!("  SKIPPED  {name} (Linux, act) — {why}");
            }
        }
    }
    if !skipped.is_empty() {
        println!(
            "\n\x1b[33m{NOT_COVERED}{}. A job that could not be provisioned did not fail and did \
             not pass. Hosted CI runs these on real runners; what is lost locally is earliness, \
             not coverage.\x1b[0m",
            skipped.join(", ")
        );
    }
    println!("act: {}", arch_note(&arch));
    if failed.is_empty() {
        if skipped.is_empty() {
            println!("ACT_RESULT: PASS");
        } else {
            println!(
                "ACT_RESULT: PASS ({} SKIPPED — named above; not a pass for those)",
                skipped.len()
            );
        }
        Ok(())
    } else {
        println!("ACT_RESULT: FAIL ({} failed)", failed.len());
        bail!("act: {} failed", failed.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(f: &[&str]) -> Vec<String> {
        f.iter().map(|s| s.to_string()).collect()
    }

    use crate::ci_job::CI_WORKFLOW;

    fn j(name: &str) -> &'static Job {
        crate::ci_job::job(name).expect("declared job")
    }

    /// A moved or renamed sweep tool would turn teardown into a printed warning nobody reads.
    #[test]
    fn the_act_teardown_tool_exists_at_the_path_run_jobs_calls() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("workspace root")
            .join(SWEEP_TOOL);
        assert!(p.is_file(), "{} is missing", p.display());
    }

    #[test]
    fn every_per_push_linux_job_is_run_in_act() {
        let names: Vec<_> = linux_jobs().iter().map(|j| j.name).collect();
        assert_eq!(
            names,
            [
                "lint",
                "frontend-static",
                "frontend-unit",
                "deps-security",
                "test"
            ]
        );
        assert!(crate::ci_job::job("tauri-suites").is_some_and(|j| j.host == Host::MacOs));
    }

    #[test]
    fn workflow_and_action_changes_need_act() {
        let r = reasons(
            &files(&[
                ".github/workflows/ci.yml",
                ".github/actions/language-servers/action.yml",
            ]),
            |_| None,
        );
        assert_eq!(r.len(), 2, "{r:?}");
    }

    #[test]
    fn a_linux_directory_needs_act() {
        let r = reasons(&files(&["crates/x/src/linux/mod.rs", "linux/a"]), |_| None);
        assert_eq!(r.len(), 2, "{r:?}");
        assert!(reasons(&files(&["crates/linuxish/a.rs"]), |_| None).is_empty());
    }

    #[test]
    fn a_linux_cfg_arm_needs_act_and_other_content_does_not() {
        let src = |f: &str| {
            Some(match f {
                "a.rs" => "#[cfg(target_os = \"linux\")]\nfn f() {}".to_owned(),
                _ => "#[cfg(unix)]\nfn g() {}".to_owned(),
            })
        };
        assert_eq!(reasons(&files(&["a.rs"]), src).len(), 1);
        assert!(reasons(&files(&["b.rs"]), src).is_empty());
    }

    #[test]
    fn portable_changes_do_not_need_act() {
        assert!(
            reasons(
                &files(&["docs/HANDOFF.md", "crates/hylla-model/src/lib.rs"]),
                |_| Some("fn x() {}".to_owned())
            )
            .is_empty()
        );
    }

    #[test]
    fn a_missing_act_or_docker_stops_and_names_each_gap() {
        let some = Some(Runner::Standalone);
        assert_eq!(preflight_verdict(some, true).unwrap(), Runner::Standalone);
        let no_act = "neither `act` on PATH nor the `gh act` extension";
        for (runner, docker, want) in [
            (None, true, vec![no_act]),
            (some, false, vec!["no Docker daemon"]),
            (None, false, vec![no_act, "no Docker daemon"]),
        ] {
            let e = format!("{:#}", preflight_verdict(runner, docker).unwrap_err());
            assert!(e.starts_with("STOP"), "{e}");
            assert!(e.contains("brew install act"), "{e}");
            assert!(e.contains("gh extension install nektos/gh-act"), "{e}");
            for w in want {
                assert!(e.contains(w), "{e}");
            }
        }
    }

    #[test]
    fn a_standalone_act_wins_over_the_gh_extension() {
        assert_eq!(select_runner(true, true), Some(Runner::Standalone));
        assert_eq!(select_runner(true, false), Some(Runner::Standalone));
    }

    #[test]
    fn only_the_gh_extension_selects_gh_act() {
        let r = select_runner(false, true);
        assert_eq!(r, Some(Runner::GhExtension));
        assert_eq!(preflight_verdict(r, true).unwrap(), Runner::GhExtension);
    }

    #[test]
    fn neither_act_nor_the_extension_stops_naming_both_installs() {
        let r = select_runner(false, false);
        assert_eq!(r, None);
        let e = format!("{:#}", preflight_verdict(r, true).unwrap_err());
        assert!(e.starts_with("STOP"), "{e}");
        assert!(e.contains("brew install act"), "{e}");
        assert!(e.contains("gh extension install nektos/gh-act"), "{e}");
    }

    #[test]
    fn both_runners_pass_act_the_identical_arguments() {
        let args = act_args(j("lint"), "linux/amd64", None, Some(3));
        let argv = |r: Runner| {
            let c = r.command(&args);
            let a: Vec<String> = c
                .get_args()
                .map(|s| s.to_string_lossy().into_owned())
                .collect();
            (c.get_program().to_string_lossy().into_owned(), a)
        };
        let (p, a) = argv(Runner::Standalone);
        assert_eq!((p.as_str(), &a), ("act", &args));
        let (p, a) = argv(Runner::GhExtension);
        assert_eq!(p, "gh");
        assert_eq!(a[0], "act");
        assert_eq!(&a[1..], &args[..]);
    }

    #[test]
    fn act_runs_the_named_job_as_a_host_architecture_ubuntu_container() {
        let a = act_args(j("lint"), "linux/arm64", None, None);
        let at = |flag: &str| a[a.iter().position(|x| x == flag).unwrap() + 1].clone();
        assert_eq!(at("-j"), "lint");
        assert_eq!(at("-W"), CI_WORKFLOW);
        assert_eq!(at("--container-architecture"), "linux/arm64");
        assert!(at("-P").starts_with("ubuntu-latest="));
        assert_eq!(at("--container-options"), CONTAINER_INIT);
    }

    #[test]
    fn each_linux_job_is_run_from_the_workflow_that_declares_it() {
        for job in linux_jobs() {
            let a = act_args(job, "linux/arm64", None, None);
            let at = |flag: &str| a[a.iter().position(|x| x == flag).unwrap() + 1].clone();
            assert_eq!(at("-j"), job.name);
            assert_eq!(at("-W"), job.workflow, "{}", job.name);
        }
        assert!(
            linux_jobs().iter().any(|job| job.workflow != CI_WORKFLOW),
            "a job outside ci.yml must reach act, or the tier it guards runs nowhere"
        );
    }

    /// Hosted runners are a non-root user under a real init. A root container with no reaper
    /// turns every permission-based fault test and every descendant-reaping test red for a
    /// reason hosted CI never produces.
    #[test]
    fn the_container_mirrors_a_hosted_runner_non_root_with_an_init() {
        assert_eq!(UBUNTU_IMAGE, format!("ubuntu-latest={RUNNER_IMAGE}"));
        let (repo, digest) = RUNNER_IMAGE
            .split_once("@sha256:")
            .expect("pinned by digest");
        assert_eq!(repo, "catthehacker/ubuntu");
        assert_eq!(digest.len(), 64, "{RUNNER_IMAGE}");
        assert!(
            digest.chars().all(|c| c.is_ascii_hexdigit()),
            "{RUNNER_IMAGE}"
        );
        assert!(!UBUNTU_IMAGE.contains(":runner-latest"), "{UBUNTU_IMAGE}");
        for opts in [None, Some("-v /a:/b")] {
            let a = act_args(j("lint"), "linux/arm64", opts, None);
            let i = a.iter().position(|x| x == "--container-options").unwrap();
            assert_eq!(
                a[i + 1].split_whitespace().next(),
                Some(CONTAINER_INIT),
                "{a:?}"
            );
            assert_eq!(
                a.iter().filter(|x| *x == "--container-options").count(),
                1,
                "act keeps only one --container-options: {a:?}"
            );
        }
    }

    /// This tier exists to produce reds, and act keeps a failed workflow's container and both of
    /// its volumes. Without this flag every distinct job leaks one of each, on a host many agents
    /// share, and nothing in the tree reclaims them.
    #[test]
    fn a_failed_run_does_not_leave_its_container_behind() {
        for opts in [None, Some("-v /a:/b")] {
            let a = act_args(j("lint"), "linux/arm64", opts, None);
            assert!(a.iter().any(|x| x == "--rm"), "{a:?}");
            assert!(!a.iter().any(|x| x == "-r" || x == "--reuse"), "{a:?}");
        }
    }

    /// Root in the job container is refused before any job runs, never reported as a job's red.
    #[test]
    fn a_root_container_fails_the_run_and_a_runner_one_passes() {
        assert_eq!(judge_uid("1001\n").unwrap(), 1001);
        let e = judge_uid("0\n").unwrap_err().to_string();
        assert!(e.contains("uid 0"), "{e}");
        for junk in ["", "root", "-1"] {
            assert!(judge_uid(junk).is_err(), "{junk:?}");
        }
        let a = uid_probe_args("linux/arm64");
        let at = |flag: &str| a[a.iter().position(|x| x == flag).unwrap() + 1].clone();
        assert_eq!(at("--platform"), "linux/arm64");
        assert_eq!(at("--entrypoint"), "id");
        assert!(!a.iter().any(|x| x == "--user"), "{a:?}");
        assert_eq!(a[a.len() - 2..], [RUNNER_IMAGE, "-u"]);
        assert_eq!(a.iter().filter(|x| *x == "-u").count(), 1, "{a:?}");
    }

    /// A root-owned cache left by any earlier root run must end up `runner`'s, via the image's
    /// own `chown` as root, on the architecture the jobs run on so no second image is pulled.
    #[test]
    fn the_tool_cache_is_handed_to_runner_as_root_on_the_job_architecture() {
        let a = toolcache_owner_args("linux/arm64");
        let at = |flag: &str| a[a.iter().position(|x| x == flag).unwrap() + 1].clone();
        assert_eq!(a[0], "run");
        assert!(a.iter().any(|x| x == "--rm"), "{a:?}");
        assert_eq!(at("--platform"), "linux/arm64");
        assert_eq!(at("--user"), "0");
        assert_eq!(at("-v"), format!("{TOOLCACHE_VOLUME}:/t"));
        assert_eq!(at("--entrypoint"), "chown");
        assert_eq!(a[a.len() - 4..], [RUNNER_IMAGE, "-R", RUNNER_IDS, "/t"]);
    }

    /// The bridge reaches act as ONE argument; act splits it itself.
    #[test]
    fn container_options_are_passed_through_as_a_single_argument() {
        let a = act_args(j("lint"), "linux/arm64", Some("-v /a:/b -v /c:/d:ro"), None);
        let i = a.iter().position(|x| x == "--container-options").unwrap();
        assert_eq!(a[i + 1], format!("{CONTAINER_INIT} -v /a:/b -v /c:/d:ro"));
    }

    /// Cargo inside the container sees every host core but only the VM's memory; the job count
    /// must follow memory, and a declaration must win or be refused, never half-read.
    #[test]
    fn cargo_jobs_follow_docker_memory_and_a_declaration_wins() {
        let gib = 1u64 << 30;
        assert_eq!(build_jobs(None, Some(8 * gib - 1)).unwrap(), Some(3));
        assert_eq!(build_jobs(None, Some(16 * gib)).unwrap(), Some(8));
        assert_eq!(build_jobs(None, Some(gib)).unwrap(), Some(1));
        assert_eq!(build_jobs(Some("  "), Some(4 * gib)).unwrap(), Some(2));
        assert_eq!(build_jobs(None, None).unwrap(), None);
        assert_eq!(build_jobs(Some("5"), Some(gib)).unwrap(), Some(5));
        for bad in ["0", "-1", "four", "2.5"] {
            let e = build_jobs(Some(bad), Some(gib)).unwrap_err().to_string();
            assert!(e.contains(BUILD_JOBS_ENV), "{e}");
        }
        let envs = |a: &[String]| -> Vec<String> {
            a.windows(2)
                .filter(|w| w[0] == "--env")
                .map(|w| w[1].clone())
                .collect()
        };
        let with = envs(&act_args(j("test"), "linux/arm64", None, Some(3)));
        assert!(with.contains(&"CARGO_BUILD_JOBS=3".to_owned()), "{with:?}");
        let without = envs(&act_args(j("test"), "linux/arm64", None, None));
        assert!(
            !without.iter().any(|e| e.starts_with("CARGO_BUILD_JOBS")),
            "{without:?}"
        );
    }

    /// One store for every pnpm call, wherever act mounts the workspace, so setup-node's cache
    /// step saves the path the install actually wrote.
    #[test]
    fn every_job_pins_the_pnpm_store_to_the_hosted_runner_default() {
        for jobs in [None, Some(2)] {
            let a = act_args(j("frontend-static"), "linux/arm64", None, jobs);
            let i = a.iter().position(|x| x == PNPM_STORE_ENV).unwrap();
            assert_eq!(a[i - 1], "--env", "{a:?}");
        }
        assert!(PNPM_STORE_ENV.starts_with("pnpm_config_store_dir=/home/runner/"));
    }

    /// A path act would split into two docker arguments must be refused, not mounted.
    #[test]
    fn a_mount_path_with_whitespace_is_refused() {
        assert!(mountable(Path::new("/tmp/plain")).is_ok());
        let e = mountable(Path::new("/tmp/two words"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("whitespace"), "{e}");
    }

    /// An ordinary repository needs no bridge: act copies its `.git` DIRECTORY with the tree.
    #[test]
    fn an_ordinary_repository_needs_no_bridge() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join(".git")).unwrap();
        assert_eq!(linked_gitdir(d.path()).unwrap(), None);
        let parent = tempfile::tempdir().unwrap();
        assert!(
            GitBridge::create(d.path(), parent.path())
                .unwrap()
                .is_none()
        );
    }

    /// The case that broke `lint`: a `.git` FILE naming a gitdir outside the copied tree. The
    /// bridge must copy that gitdir, repoint its `commondir` INTO the container, and mount the
    /// real common dir read-only — never at its own path, which is an ancestor of the worktree.
    #[test]
    fn a_linked_worktree_is_bridged_with_a_repointed_commondir() {
        let d = tempfile::tempdir().unwrap();
        let (common, gitdir, tree) = (
            d.path().join("bare"),
            d.path().join("bare/worktrees/wt"),
            d.path().join("bare/lanes/wt"),
        );
        std::fs::create_dir_all(gitdir.join("refs")).unwrap();
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::create_dir_all(common.join("objects")).unwrap();
        std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
        std::fs::write(gitdir.join("index"), "idx").unwrap();
        std::fs::write(gitdir.join("refs/x"), "r").unwrap();
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();

        assert_eq!(
            linked_gitdir(&tree).unwrap().unwrap(),
            gitdir.canonicalize().unwrap()
        );
        assert_eq!(common_dir(&gitdir).unwrap(), common.canonicalize().unwrap());

        let parent = tempfile::tempdir().unwrap();
        let b = GitBridge::create(&tree, parent.path()).unwrap().unwrap();
        let scratch = b.scratch.clone();
        // The gitdir's own contents are carried over, so the container has the real index.
        assert_eq!(
            std::fs::read_to_string(scratch.join("index")).unwrap(),
            "idx"
        );
        assert_eq!(
            std::fs::read_to_string(scratch.join("refs/x")).unwrap(),
            "r"
        );
        // ...but pointing INTO the container, never back at a host path that does not exist there.
        assert_eq!(
            std::fs::read_to_string(scratch.join("commondir"))
                .unwrap()
                .trim(),
            COMMON_MOUNT
        );
        let o = b.options().to_owned();
        assert!(
            o.contains(&format!(
                "{}:{}",
                scratch.display(),
                gitdir.canonicalize().unwrap().display()
            )),
            "{o}"
        );
        assert!(o.ends_with(&format!(":{COMMON_MOUNT}:ro")), "{o}");
        // The common dir is an ANCESTOR of the tree act copies; mounting it at its own path would
        // put the container's checkout inside the developer's live directory.
        assert!(tree.starts_with(&common));
        assert!(
            !o.contains(&format!("{}:{}", common.display(), common.display())),
            "{o}"
        );
        drop(b);
        assert!(!scratch.exists(), "the bridge must remove its scratch copy");
    }

    #[test]
    fn the_container_architecture_is_the_hosts_and_amd64_is_what_hosted_ci_is() {
        assert_eq!(HOSTED_ARCH, "linux/amd64");
        assert_eq!(
            native_arch(),
            match std::env::consts::ARCH {
                "x86_64" => "linux/amd64",
                "aarch64" => "linux/arm64",
                _ => HOSTED_ARCH,
            }
        );
    }

    #[test]
    fn a_declared_architecture_wins_and_a_blank_one_is_no_declaration() {
        assert_eq!(arch_from(Some("linux/amd64")), "linux/amd64");
        assert_eq!(arch_from(Some("  linux/arm64  ")), "linux/arm64");
        for blank in [None, Some(""), Some("   ")] {
            assert_eq!(arch_from(blank), native_arch(), "{blank:?}");
        }
    }

    #[test]
    fn a_non_hosted_architecture_says_what_it_does_not_verify() {
        let same = arch_note(HOSTED_ARCH);
        assert!(same.contains("the same as the hosted runners"), "{same}");
        assert!(!same.contains("NOT VERIFIED"), "{same}");
        let other = arch_note("linux/arm64");
        for w in ["linux/arm64", HOSTED_ARCH, "VERIFIED", "NOT VERIFIED"] {
            assert!(other.contains(w), "{other}");
        }
    }

    /// Real act output, captured on this host: an amd64 image under QEMU cannot start `node`,
    /// so `actions/setup-node` dies before the job's `cargo xtask ci-job` step exists.
    const UNPROVISIONABLE: &str = "\
[ci/frontend]   \u{1f433}  docker exec cmd=[node /var/run/act/actions/actions-setup-node@v4/dist/setup/index.js] user= workdir=
[ci/frontend]   | OCI runtime exec failed: exec failed: unable to start container process: exec: \"node\": executable file not found in $PATH
[ci/frontend]   \u{274c}  Failure - Main Install Node [1.21046575s]
[ci/frontend] exitcode '127': command not found, please refer to https://github.com/nektos/act/issues/107 for more information
";

    /// The same job provisioned, reaching its checks, which judged it red.
    const OUR_CHECK_FAILED: &str = "\
[ci/frontend]   \u{2705}  Success - Main Install Node [5.5s]
[ci/frontend]   | \u{25b6} tsc --noEmit -p tsconfig.json
[ci/frontend]   | src/App.tsx(1,7): error TS2322: Type 'number' is not assignable to type 'string'.
[ci/frontend]   | ci-job summary:
[ci/frontend]   |   FAIL          frontend-static
[ci/frontend]   | CI_JOB_RESULT: FAIL (1 failed)
[ci/frontend]   \u{274c}  Failure - Main Checks
[ci/frontend] exitcode '1': failure
";

    #[test]
    fn the_unprovisionable_tiers_are_readable_back_out_of_a_run() {
        let log = format!(
            "act summary (linux/amd64):\n  SKIPPED  frontend-static (Linux, act) — x\n\n\
             \x1b[33m{NOT_COVERED}frontend-static, test. A job that could not be provisioned \
             did not fail.\x1b[0m\nACT_RESULT: PASS (2 SKIPPED)\n"
        );
        assert_eq!(not_covered(&log), ["frontend-static", "test"]);
        assert!(not_covered("ACT_RESULT: PASS\n").is_empty());
        assert!(not_covered("").is_empty());
    }

    #[test]
    fn a_provisioning_fault_skips_and_a_real_red_fails() {
        assert_eq!(classify(true, ""), JobVerdict::Pass);
        let JobVerdict::Skipped(why) = classify(false, UNPROVISIONABLE) else {
            panic!("a container that could not start node must SKIP, not fail");
        };
        assert!(why.contains("OCI runtime exec failed"), "{why}");
        assert!(why.contains("no check of ours ran"), "{why}");
        let JobVerdict::Fail(why) = classify(false, OUR_CHECK_FAILED) else {
            panic!("a check of ours that ran and went red must FAIL");
        };
        assert!(why.contains(CHECK_VERDICT), "{why}");
    }

    /// The laundering case the skip exists to not create: a real red that ALSO carries a
    /// provisioning marker. Our verdict having been printed outranks the marker.
    #[test]
    fn a_provisioning_marker_never_rescues_a_check_that_reported() {
        let mixed = format!("{UNPROVISIONABLE}{OUR_CHECK_FAILED}");
        assert!(matches!(classify(false, &mixed), JobVerdict::Fail(_)));
        assert!(matches!(
            classify(false, &format!("{OUR_CHECK_FAILED}{UNPROVISIONABLE}")),
            JobVerdict::Fail(_)
        ));
    }

    /// A provisioning marker printed by OUR OWN checks is a string, not a fault. Once
    /// [`CHECKS_BEGAN`] has gone by the container runtime is no longer the author, so a marker
    /// after it must not buy a skip — the log is the thing being judged, and an oracle that reads
    /// its own subject's output cannot discriminate.
    #[test]
    fn a_marker_our_own_checks_printed_does_not_buy_a_skip() {
        for m in PROVISIONING_FAULTS {
            let ours = format!(
                "[ci/lint] | \u{25a0} ci-job lint\n\
                 [ci/lint] | \u{25b6} test-doubles-guard\n\
                 [ci/lint] | thread 'x' panicked: expected {m}\n\
                 [ci/lint] exitcode '101': failure\n"
            );
            let JobVerdict::Fail(why) = classify(false, &ours) else {
                panic!("a marker inside our own output must not skip: {m}");
            };
            assert!(why.contains("does not recognise"), "{why}");
        }
    }

    /// The same marker BEFORE our checks begin is act's, and still skips — the bound must
    /// discriminate rather than simply refuse everything.
    #[test]
    fn a_marker_before_our_checks_begin_still_skips() {
        for m in PROVISIONING_FAULTS {
            let act = format!("[ci/lint] {m}\n[ci/lint] | \u{25a0} ci-job lint\n");
            assert!(
                matches!(classify(false, &act), JobVerdict::Skipped(_)),
                "{m}"
            );
        }
    }

    /// A `run:` step whose command is missing exits 127 too — inside a started process, so no
    /// OCI line. Unrecognised is not a pass.
    #[test]
    fn an_unrecognised_death_fails_rather_than_skipping() {
        for log in [
            "",
            "[ci/lint] | /var/run/act/workflow/0: line 2: cargo: command not found\n\
             [ci/lint] exitcode '127': command not found\n",
            "[ci/lint] Error: Unable to resolve action `actions/checkout@v9`\n",
            "[ci/lint] | yaml: line 12: did not find expected key\n",
        ] {
            let JobVerdict::Fail(why) = classify(false, log) else {
                panic!("unrecognised death must FAIL: {log:?}");
            };
            assert!(why.contains("does not recognise"), "{why}");
        }
    }

    #[test]
    fn every_provisioning_marker_is_one_no_check_of_ours_can_print() {
        for m in PROVISIONING_FAULTS {
            assert!(matches!(classify(false, m), JobVerdict::Skipped(_)), "{m}");
            // Paired with our verdict token it must still fail: the markers are a last resort,
            // never an override.
            assert!(
                matches!(
                    classify(false, &format!("{m}\n{CHECK_VERDICT} FAIL (1 failed)\n")),
                    JobVerdict::Fail(_)
                ),
                "{m}"
            );
        }
    }

    /// A log is bytes, not text: a compiler quoting a source fragment, a test fixture, or a
    /// dependency's own diagnostic can put any byte on the wire. Abandoning the stream there
    /// would truncate the scan, stop the live echo, and SIGPIPE the child — killing the run this
    /// code exists to observe, then reporting a reason it invented itself.
    #[test]
    fn a_non_utf8_byte_stops_neither_the_scan_nor_the_child() {
        let mut c = Command::new("sh");
        c.arg("-c").arg(format!(
            "printf 'before\\n'; printf '\\377\\376 bad\\n'; \
             i=0; while [ $i -lt 4000 ]; do printf 'filler %d\\n' $i; i=$((i+1)); done; \
             printf '{CHECK_VERDICT} FAIL (1 failed)\\n'; exit 7"
        ));
        let (status, scan) = run_scanning(c).expect("spawn");
        assert_eq!(status.code(), Some(7), "child must reach its own exit");
        let v = scan.verdict(status.success());
        assert!(
            matches!(&v, JobVerdict::Fail(w) if w.contains("reached our checks")),
            "the verdict token AFTER the bad byte must still be seen: {v:?}"
        );
    }
}
