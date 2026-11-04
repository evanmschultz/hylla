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
use std::time::{Duration, Instant};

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
pub const ARCH_ENV: &str = "XTASK_ACT_ARCH";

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
/// The one Linux runner label the workflows name. act runs a job only when `-P` maps its
/// `runs-on` label, so a workflow job on any other Linux label is skipped by act, and the local
/// tier passes without running it; `workflow_drift` refuses that label.
pub const UBUNTU_LABEL: &str = "ubuntu-24.04";

/// act's default Ubuntu image is a bare Node image without sudo or the runner toolset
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
/// Re-evaluate when [`UBUNTU_LABEL`] moves a major Ubuntu release.
pub const RUNNER_IMAGE: &str = "catthehacker/ubuntu@sha256:\
     27043bae70b35fd8a5af1ca3a7e3e45e33595a9b7701cd7cc9232027d9fca773";
/// `-P` takes `<label>=<image>`: [`UBUNTU_LABEL`] mapped to [`RUNNER_IMAGE`].
pub const UBUNTU_IMAGE: &str = "ubuntu-24.04=catthehacker/ubuntu@sha256:\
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

fn container_uid(docker: &Path, arch: &str) -> Result<u32> {
    let out = Command::new(docker)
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

/// Hands a shared volume to `runner`.
///
/// For the tool cache: any act run as root on this host — the `act-` image, from any checkout — leaves the
/// cached toolchains root-owned, and `runner` then cannot `npm install -g` into them: the job dies
/// with `EACCES` in setup, before any check, for a reason a hosted runner never has. Idempotent,
/// and root keeps full access, so no other user of the volume loses anything.
///
/// The same holds for every other shared volume a job writes as `runner`: docker creates a new
/// named volume root-owned, so without this the first job to write one dies with `EACCES`.
pub fn volume_owner_args(arch: &str, volume: &str) -> Vec<String> {
    [
        "run",
        "--rm",
        "--platform",
        arch,
        "--user",
        "0",
        "-v",
        &format!("{volume}:{VOLUME_ROOT}"),
        "--entrypoint",
        "chown",
        RUNNER_IMAGE,
        "-R",
        RUNNER_IDS,
        VOLUME_ROOT,
    ]
    .map(str::to_owned)
    .to_vec()
}

/// Linux cargo build output, kept across act runs so a push rebuilds only what changed. Hosted CI
/// gets the dependency half of this from `Swatinem/rust-cache`; without it every local Linux job
/// compiles the whole dependency graph from nothing. Tests still all run: this caches
/// compilation, never results.
///
/// **Our own crates are reused only by the pre-push hook's reused checkout, and only while a push
/// holds it.** Cargo hashes a path package's id relative to its workspace root and judges it
/// fresh by file mtimes, so every checkout's build of our crates lands under the same names, and a
/// checkout whose sources are older than ANOTHER checkout's build reuses that build — its job
/// passes on code it does not contain. Even ONE checkout is not safe from itself: act copies the
/// tree when a job starts, cargo stamps a crate's build when its compile starts, and an edit made
/// between the two is older than the build of the code before it. Only `prepush::REUSED_DIR`'s
/// checkout rules that out: its push holds `prepush::REUSED_LOCK` throughout, and only git moves
/// it, rewriting every changed file with the current time. So [`OWNER_FILE`] only ever names that
/// checkout ([`claim`]); a job from any other checkout removes every entry of ours and clears the
/// record, every job. All of it under [`TARGET_LOCK`], held until the run's last job ends, so no
/// other checkout builds ours in between.
pub const TARGET_VOLUME: &str = "hylla-lin-target";
pub const TARGET_MOUNT: &str = "/act-cargo-target";
/// Where every job builds: a directory inside [`TARGET_VOLUME`], never its root.
///
/// The root is where an xtask from before [`OWNER_FILE`] builds, and such an xtask neither reads
/// nor updates the file, so a build of ours it left there would be trusted under whatever checkout
/// the file names. None builds in here: everything here was built under the claim.
pub const TARGET_SUBDIR: &str = "owned";
/// The canonical host path of the reused pre-push checkout, when [`TARGET_SUBDIR`] holds only its
/// builds of our crates. Absent or empty means unknown, which is never a match.
pub const OWNER_FILE: &str = ".hylla-checkout";

/// `CARGO_TARGET_DIR` inside a job container.
pub fn target_dir() -> String {
    format!("{TARGET_MOUNT}/{TARGET_SUBDIR}")
}

/// [`TARGET_SUBDIR`] as the maintenance containers see it.
fn volume_target() -> String {
    format!("{VOLUME_ROOT}/{TARGET_SUBDIR}")
}
/// Downloaded and extracted crates, kept for the same reason. It must sit at `CARGO_HOME/registry`
/// because cargo has no setting for the registry alone, and a stable source path is also what lets
/// the target volume's dependency artifacts stay fresh from one run to the next.
pub const REGISTRY_VOLUME: &str = "hylla-cargo-reg";
/// `dtolnay/rust-toolchain`'s own default, declared so the registry mount and cargo agree.
pub const CARGO_HOME: &str = "/home/runner/.cargo";

/// Every shared volume a job container writes as `runner`.
pub const RUNNER_VOLUMES: &[&str] = &[TOOLCACHE_VOLUME, TARGET_VOLUME, REGISTRY_VOLUME];

/// The cache mounts, as `--container-options` text.
///
/// The image has no `CARGO_HOME`, and docker creates a missing mount point's parents ROOT-owned,
/// so mounting the registry alone would leave `CARGO_HOME` unwritable and rustup's install would
/// fail with `EACCES`. A runner-owned tmpfs gives `CARGO_HOME` a writable, per-container parent;
/// the rest of it (rustup's bin, git checkouts) stays per container, so concurrent runs never
/// overwrite a binary another container is executing.
pub fn cache_options() -> String {
    let (uid, gid) = RUNNER_IDS.split_once(':').expect("RUNNER_IDS is uid:gid");
    format!(
        "--tmpfs {CARGO_HOME}:uid={uid},gid={gid},mode=0755,exec \
         -v {TARGET_VOLUME}:{TARGET_MOUNT} -v {REGISTRY_VOLUME}:{CARGO_HOME}/registry"
    )
}

/// Never fails the run: a job that still meets a root-owned volume fails loudly on its own, and
/// this line says why before it does.
fn hand_volumes_to_runner(docker: &Path, arch: &str) {
    for vol in RUNNER_VOLUMES {
        match Command::new(docker)
            .args(volume_owner_args(arch, vol))
            .status()
        {
            Ok(s) if s.success() => {}
            Ok(s) => println!(
                "\x1b[31mact: could not hand {vol} to {RUNNER_IDS} (docker exited {s}); a step \
                 writing it will fail with EACCES\x1b[0m"
            ),
            Err(e) => println!(
                "\x1b[31mact: could not run docker to hand {vol} to {RUNNER_IDS} ({e})\x1b[0m"
            ),
        }
    }
}

/// Where a volume sits inside the one-shot maintenance containers.
const VOLUME_ROOT: &str = "/t";

/// The build-dir subdirectories holding one entry per compiled unit, each named after its package
/// or crate plus cargo's metadata hash: the entries `cargo clean -p` removes for a package.
///
/// WHY not `cargo clean --workspace`, which cargo documents for exactly this: it needs a cargo and
/// the checkout in a container holding the volume, and the image has no cargo until a job's own
/// toolchain step installs one — after `cargo xtask` would already have been built from the
/// stale entries. The layout is documented as internal to cargo and subject to change, so the
/// selection below is written to fail CLOSED: it keeps only what it can name as a dependency, and
/// a layout it does not recognise costs a rebuild, never a reused build of ours.
const UNIT_DIRS: &[&str] = &[".fingerprint", "build", "deps", "examples", "incremental"];

/// `find` arguments listing every entry directly inside a unit dir, at any profile depth
/// (`debug/`, `<triple>/debug/`, `llvm-cov-target/<triple>/debug/`), without descending into one:
/// a build script's output tree is large, and is judged by its own name.
pub fn unit_listing_args(root: &str) -> Vec<String> {
    let mut a: Vec<String> = [root, "-mindepth", "2", "-maxdepth", "5", "("]
        .map(str::to_owned)
        .to_vec();
    for (i, d) in UNIT_DIRS.iter().enumerate() {
        if i > 0 {
            a.push("-o".to_owned());
        }
        a.push("-path".to_owned());
        a.push(format!("*/{d}/*"));
    }
    a.extend([")", "-prune", "-print"].map(str::to_owned));
    a
}

/// A root container over [`TARGET_VOLUME`]: root, because a unit a root-run job left behind must
/// go too.
fn target_volume_args(arch: &str, stdin: bool, entrypoint: &str) -> Vec<String> {
    let mut a: Vec<String> = ["run", "--rm"].map(str::to_owned).to_vec();
    if stdin {
        a.push("-i".to_owned());
    }
    a.extend(
        [
            "--platform",
            arch,
            "--user",
            "0",
            "-v",
            &format!("{TARGET_VOLUME}:{VOLUME_ROOT}"),
            "--entrypoint",
            entrypoint,
            RUNNER_IMAGE,
        ]
        .map(str::to_owned),
    );
    a
}

pub fn list_units_args(arch: &str) -> Vec<String> {
    let mut a = target_volume_args(arch, false, "find");
    a.extend(unit_listing_args(&volume_target()));
    a
}

/// Makes [`TARGET_SUBDIR`] exist and belong to `runner` — docker creates nothing inside a volume,
/// and a root-owned one would fail the job's build with `EACCES` — then prints [`OWNER_FILE`], or
/// nothing when there is none.
pub fn read_owner_args(arch: &str) -> Vec<String> {
    let (dir, file) = (volume_target(), format!("{}/{OWNER_FILE}", volume_target()));
    let mut a = target_volume_args(arch, false, "sh");
    a.push("-c".to_owned());
    a.push(format!(
        "mkdir -p {dir} && chown {RUNNER_IDS} {dir} && if [ -f {file} ]; then cat {file}; fi"
    ));
    a
}

/// Writes [`OWNER_FILE`] from stdin, byte for byte.
pub fn write_owner_args(arch: &str) -> Vec<String> {
    let mut a = target_volume_args(arch, true, "tee");
    a.push(format!("{}/{OWNER_FILE}", volume_target()));
    a
}

/// What a job may reuse from [`TARGET_VOLUME`], settled before it runs.
#[derive(Debug, PartialEq, Eq)]
pub enum Claim {
    /// The reused pre-push checkout built what is there; cargo's own freshness check decides
    /// what rebuilds.
    Reused,
    /// The reused pre-push checkout found builds of ours it cannot vouch for and removed this
    /// many entries; the record now names it.
    Cleaned(usize),
    /// A checkout that never reuses: this many entries of ours were removed, and the record
    /// names no checkout.
    Purged(usize),
}

/// Settles what the job from `here` may reuse, given the recorded owner. `reusable` is whether
/// `here` is the reused pre-push checkout with a push holding it
/// (`prepush::reused_checkout_in_use`).
///
/// A reusable checkout reuses on an exact match and otherwise cleans, then records itself: a
/// missing record (a new volume, a `cargo clean`) or a garbled one costs a rebuild, a wrong match a
/// false green. Any other checkout cleans every time and leaves NO record, since the reused
/// checkout would otherwise trust builds this one leaves. `record(None)` clears it. Each record is
/// written only after the clean succeeded and before the job builds, so it never names a checkout
/// whose builds are not the only ones of ours there.
pub fn claim(
    owner: Option<&str>,
    here: &str,
    reusable: bool,
    clean: impl FnOnce() -> Result<usize>,
    record: impl FnOnce(Option<&str>) -> Result<()>,
) -> Result<Claim> {
    if !reusable {
        let n = clean()?;
        if owner.is_some() {
            record(None).context("clearing the record of which checkout built the target")?;
        }
        return Ok(Claim::Purged(n));
    }
    if owner == Some(here) {
        return Ok(Claim::Reused);
    }
    let n = clean()?;
    record(Some(here)).context("recording which checkout the target now belongs to")?;
    Ok(Claim::Cleaned(n))
}

/// The key [`OWNER_FILE`] holds for `root`: its canonical path, since one directory reached by
/// two spellings is still one set of files.
pub fn checkout_key(root: &Path) -> Result<String> {
    let p = root
        .canonicalize()
        .with_context(|| format!("resolving {}", root.display()))?;
    p.to_str()
        .map(str::to_owned)
        .with_context(|| format!("{} is not UTF-8", p.display()))
}

fn read_owner(docker: &Path, arch: &str) -> Result<Option<String>> {
    let out = Command::new(docker)
        .args(read_owner_args(arch))
        .stdin(Stdio::null())
        .output()
        .context("running docker to read the target volume's owner")?;
    if !out.status.success() {
        bail!(
            "`docker {}` exited {}: {}",
            read_owner_args(arch).join(" "),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    Ok((!text.is_empty()).then_some(text))
}

fn write_owner(docker: &Path, arch: &str, here: &str) -> Result<()> {
    let mut child = Command::new(docker)
        .args(write_owner_args(arch))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .context("running docker to record the target volume's owner")?;
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().expect("stdin piped");
        stdin
            .write_all(here.as_bytes())
            .context("handing the owner to docker")?;
    }
    let status = child.wait().context("waiting on docker")?;
    if !status.success() {
        bail!(
            "`docker {}` exited {status}",
            write_owner_args(arch).join(" ")
        );
    }
    Ok(())
}

/// [`claim`] against the real volume. An empty record is no record ([`read_owner`]).
fn claim_target(
    docker: &Path,
    root: &Path,
    here: &str,
    reusable: bool,
    arch: &str,
) -> Result<Claim> {
    let owner = read_owner(docker, arch)?;
    claim(
        owner.as_deref(),
        here,
        reusable,
        || clean_workspace_units(docker, root, arch),
        |h| write_owner(docker, arch, h.unwrap_or("")),
    )
}

/// Paths arrive NUL-separated on stdin: an argv would cap how many one run can remove.
pub fn remove_units_args(arch: &str) -> Vec<String> {
    let mut a = target_volume_args(arch, true, "xargs");
    a.extend(["-0", "rm", "-rf", "--"].map(str::to_owned));
    a
}

/// The package and crate names that may keep their build entries: every registry or git package
/// in `Cargo.lock`, minus any name a path package also has.
///
/// A path package is ours or a checkout's own — its freshness rests on mtimes, which is the whole
/// hazard — so a name it shares with a dependency is removed rather than guessed at: the cost of
/// the wrong guess one way is a rebuild, the other way a false green.
pub fn dependency_names(lock: &str) -> Result<std::collections::BTreeSet<String>> {
    let doc: toml::Table = lock.parse().context("parsing Cargo.lock")?;
    let pkgs = doc
        .get("package")
        .and_then(toml::Value::as_array)
        .filter(|p| !p.is_empty())
        .context("Cargo.lock lists no [[package]]")?;
    let (mut sourced, mut local) = (
        std::collections::BTreeSet::new(),
        std::collections::BTreeSet::new(),
    );
    for p in pkgs {
        let name = p
            .get("name")
            .and_then(toml::Value::as_str)
            .context("a Cargo.lock [[package]] has no name")?;
        let set = if p.get("source").is_some() {
            &mut sourced
        } else {
            &mut local
        };
        // Build and fingerprint entries carry the package name, deps and incremental the crate's.
        set.insert(name.to_owned());
        set.insert(name.replace('-', "_"));
    }
    Ok(sourced.difference(&local).cloned().collect())
}

/// The package or crate an entry belongs to — its name up to the first `.`, less cargo's 16-hex
/// metadata hash — and that hash. An `incremental` session dir carries a hash of another shape,
/// and a crate name holds no `-`, so there the last `-` is the separator. A name without a
/// recognisable hash is taken whole, which can only fail to match a dependency.
fn unit_owner<'a>(dir: &str, name: &'a str) -> (&'a str, Option<&'a str>) {
    let stem = name.split('.').next().unwrap_or(name);
    match stem.rsplit_once('-') {
        Some((owner, _)) if dir == "incremental" => (owner, None),
        Some((owner, hash))
            if hash.len() == 16
                && hash
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) =>
        {
            (owner, Some(hash))
        }
        _ => (stem, None),
    }
}

/// The entries of `listing` (one path per line, from [`unit_listing_args`]) that are not a
/// dependency's: every build of our own crates, and of anything else not named in `keep`.
///
/// A dependency's `deps/` outputs are named after its LIB target, which need not be its package
/// name (`rustls-webpki` builds `libwebpki-<hash>.rlib`), and a lockfile names only packages. They
/// carry the same hash as the unit's `.fingerprint/<package>-<hash>` entry, so an entry whose hash
/// is a kept fingerprint's is kept too. Without that each such crate, and everything above it,
/// would rebuild on every job.
///
/// A profile dir is one holding a `.fingerprint` entry, which keeps a `build/` or `deps/` that is
/// merely a directory name in some other tree — rustdoc's `doc/src/<crate>/build/` — out of it.
/// A profile dir with no fingerprint at all is rebuilt whole by cargo anyway. Unit entries with
/// no fingerprint ANYWHERE mean cargo keeps its fingerprints somewhere this does not look, so
/// nothing here would be removed: that refuses rather than reporting a clean.
pub fn workspace_units(
    listing: &str,
    keep: &std::collections::BTreeSet<String>,
) -> Result<Vec<String>> {
    let paths: Vec<&Path> = listing
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.is_empty())
        .map(Path::new)
        .collect();
    let profiles: std::collections::BTreeSet<&Path> = paths
        .iter()
        .filter_map(|p| {
            let parent = p.parent()?;
            (parent.file_name()? == ".fingerprint")
                .then(|| parent.parent())
                .flatten()
        })
        .collect();
    if profiles.is_empty()
        && let Some(p) = paths.first()
    {
        bail!(
            "the target volume holds build entries ({}) but no `.fingerprint` entry: an \
             unrecognised cargo layout, so none of our crates' builds could be found to remove",
            p.display()
        );
    }
    // (unit dir, entry name), for every entry inside a profile dir's unit dirs.
    let units: Vec<(&Path, &str, &str)> = paths
        .into_iter()
        .filter_map(|p| {
            let parent = p.parent()?;
            let dir = parent.file_name()?.to_str()?;
            let name = p.file_name()?.to_str()?;
            (UNIT_DIRS.contains(&dir) && parent.parent().is_some_and(|g| profiles.contains(g)))
                .then_some((p, dir, name))
        })
        .collect();
    let kept_hashes: std::collections::BTreeSet<&str> = units
        .iter()
        .filter(|(_, dir, _)| *dir == ".fingerprint")
        .filter_map(|(_, dir, name)| match unit_owner(dir, name) {
            (owner, Some(hash)) if keep.contains(owner) => Some(hash),
            _ => None,
        })
        .collect();
    Ok(units
        .into_iter()
        .filter(|(_, dir, name)| {
            let (owner, hash) = unit_owner(dir, name);
            !keep.contains(owner) && !hash.is_some_and(|h| kept_hashes.contains(h))
        })
        .map(|(p, _, _)| p.to_string_lossy().into_owned())
        .collect())
}

/// Removes every build entry of ours from [`TARGET_SUBDIR`]; returns how many went.
fn clean_workspace_units(docker: &Path, root: &Path, arch: &str) -> Result<usize> {
    let lock = root.join("Cargo.lock");
    let keep = dependency_names(
        &std::fs::read_to_string(&lock).with_context(|| format!("reading {}", lock.display()))?,
    )
    .with_context(|| lock.display().to_string())?;
    let out = Command::new(docker)
        .args(list_units_args(arch))
        .output()
        .context("running docker to list the target volume")?;
    if !out.status.success() {
        bail!(
            "`docker {}` exited {}: {}",
            list_units_args(arch).join(" "),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let doomed = workspace_units(&String::from_utf8_lossy(&out.stdout), &keep)?;
    if doomed.is_empty() {
        return Ok(0);
    }
    let inside = format!("{}/", volume_target());
    if let Some(p) = doomed
        .iter()
        .find(|p| !p.starts_with(&inside) || p.contains("/../"))
    {
        bail!("refusing to remove {p}: not inside the mounted volume");
    }
    let mut child = Command::new(docker)
        .args(remove_units_args(arch))
        .stdin(Stdio::piped())
        .spawn()
        .context("running docker to clean the target volume")?;
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().expect("stdin piped");
        stdin
            .write_all(doomed.join("\0").as_bytes())
            .context("handing the paths to remove to docker")?;
    }
    let status = child.wait().context("waiting on docker")?;
    if !status.success() {
        bail!(
            "`docker {}` exited {status}",
            remove_units_args(arch).join(" ")
        );
    }
    Ok(doomed.len())
}

/// The host lock an act run holds from before anything touches [`TARGET_VOLUME`] until its last
/// job ends, serialising act runs host-wide: correctness over speed.
///
/// Removing our entries closes the false green only if nothing rebuilds them from another
/// checkout before this job's cargo runs, and the jobs of two concurrent pushes interleave. The
/// volume belongs to the Docker daemon, so every clone on the host shares it, and the lock lives
/// where every clone agrees: under the declared scratch root (see [`target_lock_dir`]).
///
/// The OS drops a `flock` only when every descriptor of it is closed, and each act process is
/// handed one as its stdin, so a killed xtask frees the lock only once its act is gone too. That
/// is NOT as long as the job lives, and cannot be: act's output is piped to this process, so
/// once xtask dies act dies at its next log line (Go exits on a write to a broken stdout or
/// stderr), while its job container and the step inside it run on. Measured with act 0.2.89:
/// act gone 0.2s after its reader, the container and its step still running. So a killed run
/// frees the lock with a build still going, and [`refuse_running_writers`] is what fails the
/// next run closed. The copy still earns its place: while act lives it may start a container
/// or a step, and no other run may begin until it cannot.
///
/// It must never be deleted while held: the next run would lock a new file beside the holder.
/// It is a regular file, and `reap.py sweep` removes only directories and links at the root.
pub const TARGET_LOCK: &str = "hylla-lin-target.lock";

/// Declares, in whole seconds, how long a run waits for another run's [`TARGET_LOCK`] before
/// its jobs fail. Undeclared, a held lock fails them at once: an unbounded wait behind a wedged
/// run is a hang, and a hang reports nothing.
pub const LOCK_WAIT_ENV: &str = "XTASK_ACT_LOCK_WAIT_SECS";

/// How often a waiting run retries the lock. `flock` has no timed wait.
const LOCK_POLL: Duration = Duration::from_millis(250);

/// The declared [`LOCK_WAIT_ENV`]; a blank one is no declaration, a malformed one fails the run
/// before any job.
pub fn lock_wait(declared: Option<&str>) -> Result<Option<Duration>> {
    match declared.map(str::trim) {
        Some(d) if !d.is_empty() => match d.parse::<u64>() {
            Ok(n) => Ok(Some(Duration::from_secs(n))),
            Err(_) => bail!("{LOCK_WAIT_ENV}={d:?} is not a whole number of seconds"),
        },
        _ => Ok(None),
    }
}

/// The checkout's own copy of the scratch-root tool: the one reader of the declaration, so this
/// and the cargo guard can never disagree about where scratch lives.
pub const REAP_TOOL: &str = ".claude/tools/reap.py";

fn reap_root_command(python: &Path, root: &Path) -> Command {
    let mut c = Command::new(python);
    c.arg("-B")
        .arg(root.join(REAP_TOOL))
        .arg("root")
        .current_dir(root)
        .stdin(Stdio::null());
    c
}

fn reap_root(mut cmd: Command) -> Result<PathBuf> {
    let out = cmd
        .output()
        .context("running reap.py to find the declared scratch root")?;
    if !out.status.success() {
        bail!(
            "`reap.py root` exited {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let output =
        std::str::from_utf8(&out.stdout).context("`reap.py root` returned non-UTF-8 output")?;
    let dir = PathBuf::from(output.trim());
    if !dir.is_absolute() || !dir.is_dir() {
        bail!(
            "`reap.py root` answered {:?}, which is not an existing absolute directory",
            dir.display().to_string()
        );
    }
    Ok(dir)
}

/// Where [`TARGET_LOCK`] lives: the declared scratch root, as `reap.py root` resolves it.
///
/// A git common dir is one per clone and a temp dir one per shell's `TMPDIR`, so either lets two
/// runs that share the volume hold two different locks. An undeclared or unmarked root FAILS the
/// run, never falls back: an unlocked job could pass on another checkout's build.
pub(crate) fn target_lock_dir(python: &Path, root: &Path) -> Result<PathBuf> {
    reap_root(reap_root_command(python, root))
}

/// Takes [`TARGET_LOCK`] in `dir`, waiting at most `wait` for another run to let go of it.
fn lock_target_volume(dir: &Path, wait: Option<Duration>) -> Result<std::fs::File> {
    let p = dir.join(TARGET_LOCK);
    let f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&p)
        .with_context(|| format!("opening {}", p.display()))?;
    acquire(|| f.try_lock(), wait, &p.display().to_string())?;
    Ok(f)
}

/// The waiting policy over one lock attempt, apart from the file, so every outcome of
/// `try_lock` is testable, including an I/O error no ordinary file produces on demand.
///
/// Only [`std::fs::TryLockError::WouldBlock`] means another run holds it; any other error means
/// this run cannot know, and running unlocked is the outcome the lock exists to rule out.
fn acquire(
    mut try_lock: impl FnMut() -> std::result::Result<(), std::fs::TryLockError>,
    wait: Option<Duration>,
    what: &str,
) -> Result<()> {
    let start = Instant::now();
    let mut announced = false;
    loop {
        match try_lock() {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::Error(e)) => {
                return Err(e).with_context(|| format!("locking {what}"));
            }
            Err(std::fs::TryLockError::WouldBlock) => {}
        }
        let Some(limit) = wait else {
            bail!(
                "another act run holds {what}, and no wait is declared: set {LOCK_WAIT_ENV} to \
                 the seconds a run may wait for it"
            );
        };
        let waited = start.elapsed();
        if waited >= limit {
            bail!(
                "another act run still holds {what} after the declared {LOCK_WAIT_ENV}={}s; if it \
                 is wedged, `lsof {what}` names it",
                limit.as_secs()
            );
        }
        if !announced {
            println!(
                "act: another act run holds {what}; waiting up to {}s ({LOCK_WAIT_ENV}) so neither \
                 judges the other's build of our crates",
                limit.as_secs()
            );
            announced = true;
        }
        std::thread::sleep((limit - waited).min(LOCK_POLL));
    }
}

/// `docker ps` arguments naming every RUNNING container that mounts [`TARGET_VOLUME`].
pub fn volume_users_args() -> Vec<String> {
    [
        "ps",
        "--no-trunc",
        "--filter",
        &format!("volume={TARGET_VOLUME}"),
        "--format",
        "{{.ID}} {{.Names}}",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// Refuses while any container still mounts [`TARGET_VOLUME`]; called under the lock.
///
/// The lock proves no other run's xtask or act is alive, not that no container is: act removes
/// its job container only on its own way out, so an act killed by its broken output pipe leaves
/// the container running, and the step inside it building into the volume. Under the lock no
/// container of ours is running, so any found is such an orphan, and a job beside it could pass
/// on its build. A `docker ps` that fails says nothing about orphans, so it fails the run too.
fn refuse_running_writers(docker: &Path) -> Result<()> {
    let out = Command::new(docker)
        .args(volume_users_args())
        .stdin(Stdio::null())
        .output()
        .context("running docker to list containers using the target volume")?;
    if !out.status.success() {
        bail!(
            "`docker {}` exited {}: {}",
            volume_users_args().join(" "),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    if let Some(cmd) = orphan_removal(&String::from_utf8_lossy(&out.stdout)) {
        bail!(
            "a killed act run left a container still building in {TARGET_VOLUME}. If no other \
             push is running, remove it and push again:\n{cmd}"
        );
    }
    Ok(())
}

/// The one command that removes every container `listing` names, or `None` for none.
///
/// `listing` is [`volume_users_args`]'s output, one `<id> <names>` per line. The name is what a
/// reader can check against `docker ps`; the id stands in only when docker printed no name.
pub fn orphan_removal(listing: &str) -> Option<String> {
    let names: Vec<&str> = listing
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| match l.split_once(' ') {
            Some((id, names)) => names
                .split(',')
                .map(str::trim)
                .find(|n| !n.is_empty())
                .unwrap_or(id),
            None => l,
        })
        .collect();
    (!names.is_empty()).then(|| format!("docker rm -f {}", names.join(" ")))
}

/// Every job of one run under ONE hold of the lock `lock` returns, taken before anything touches
/// the volume and released after the last job ends. `run` is handed the guard so it can pass the
/// lock on to the job's own process.
///
/// A lock that fails FAILS every job, and a clean that fails fails its job, without running it,
/// never a named skip: running it could pass on another checkout's build, which is the one
/// outcome this exists to rule out.
///
/// The guard is generic so a test can observe exactly when it is dropped: a second `flock` probe
/// from the same process can read a released lock as still held while other threads spawn
/// children, so it cannot tell a guard dropped early from one held.
fn guarded_run<J, Held>(
    jobs: &[J],
    lock: impl FnOnce() -> Result<Held>,
    mut clean: impl FnMut(&J) -> Result<Claim>,
    mut run: impl FnMut(&J, &Held) -> JobVerdict,
) -> Vec<JobVerdict> {
    let held = match lock() {
        Ok(h) => h,
        Err(e) => {
            let why =
                format!("could not start safely under the {TARGET_VOLUME} lock; not run: {e:#}");
            return jobs.iter().map(|_| JobVerdict::Fail(why.clone())).collect();
        }
    };
    let verdicts = jobs
        .iter()
        .map(|j| match clean(j) {
            Ok(c) => {
                match c {
                    Claim::Reused => println!(
                        "act: {TARGET_VOLUME} holds this checkout's own build; cargo rebuilds \
                         only what changed"
                    ),
                    Claim::Cleaned(n) => println!(
                        "act: removed {n} build entries of our own crates from {TARGET_VOLUME}: \
                         no record says this checkout built them"
                    ),
                    Claim::Purged(n) => println!(
                        "act: removed {n} build entries of our own crates from {TARGET_VOLUME}: \
                         only the pre-push hook's reused checkout keeps them, because cargo cannot \
                         see an edit made to a working tree while a job runs"
                    ),
                }
                run(j, &held)
            }
            Err(e) => JobVerdict::Fail(format!(
                "could not remove our crates' build entries from {TARGET_VOLUME}, so the job could \
                 pass on another checkout's build; not run: {e:#}"
            )),
        })
        .collect();
    drop(held);
    verdicts
}

/// Declares how many jobs cargo runs inside the act container.
pub const BUILD_JOBS_ENV: &str = "XTASK_ACT_BUILD_JOBS";
/// Memory budgeted per cargo job when nothing is declared.
///
/// Cargo defaults to one job per core the container sees, which is every host core, while the
/// Docker VM holds a fraction of host memory. Measured: a 12-job build of the foundation test
/// binaries in a 7.7 GiB VM — each statically linking the storage engine, pdfium and the
/// grammars — had `ld` killed by signal 9, a red that says nothing about the code. A hosted
/// runner never meets it: it has as many cores as its memory can link for.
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

fn docker_memory(docker: &Path) -> Option<u64> {
    let out = Command::new(docker)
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

    pub fn label(self) -> &'static str {
        match self {
            Runner::Standalone => "act",
            Runner::GhExtension => "gh act",
        }
    }
}

/// The programs an act run shells out to. Production takes each from `PATH`; a test hands in
/// recording stand-ins so what [`run_jobs`] does around each job is observable without Docker.
pub(crate) struct Programs {
    pub docker: PathBuf,
    pub act: PathBuf,
    /// Arguments that precede act's own, as [`Runner::program`] gives them.
    pub act_prefix: Vec<String>,
    pub python: PathBuf,
    pub label: &'static str,
    /// Reads a declaration ([`LOCK_WAIT_ENV`], [`ARCH_ENV`], [`BUILD_JOBS_ENV`]). The process
    /// environment in production; a test hands in its own, so what a declaration does to a run
    /// is observable without racing other tests over the process environment.
    pub env: Declarations,
}

/// How [`Programs`] reads a declaration by name.
pub(crate) type Declarations = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

impl Programs {
    pub fn on_path(runner: Runner) -> Self {
        let (prog, prefix) = runner.program();
        Programs {
            docker: "docker".into(),
            act: prog.into(),
            act_prefix: prefix.iter().map(|s| s.to_string()).collect(),
            python: "python3".into(),
            label: runner.label(),
            env: Box::new(|k| std::env::var(k).ok()),
        }
    }

    fn act_command(&self, args: &[String]) -> Command {
        let mut c = Command::new(&self.act);
        c.args(&self.act_prefix).args(args);
        c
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
/// runs nothing when the job lives elsewhere. The event is `workflow_dispatch`, which every
/// workflow holding a per-push job declares and which selects every job; none of them runs on
/// `push` (DL-676 item 7).
pub fn act_args(
    job: &Job,
    arch: &str,
    container_options: Option<&str>,
    build_jobs: Option<u64>,
) -> Vec<String> {
    let mut a: Vec<String> = [
        "workflow_dispatch",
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
        // act re-resolves every image against the registry by default. [`RUNNER_IMAGE`] is a
        // digest, so a present copy IS that image; an absent one is still pulled.
        "--pull=false",
    ]
    .map(str::to_owned)
    .to_vec();
    a.push("--container-options".to_owned());
    a.push(match container_options {
        Some(o) => format!("{CONTAINER_INIT} {} {o}", cache_options()),
        None => format!("{CONTAINER_INIT} {}", cache_options()),
    });
    a.push("--env".to_owned());
    a.push(PNPM_STORE_ENV.to_owned());
    a.push("--env".to_owned());
    a.push(format!("CARGO_TARGET_DIR={}", target_dir()));
    a.push("--env".to_owned());
    a.push(format!("CARGO_HOME={CARGO_HOME}"));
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
fn sweep_agent_resources(python: &Path, root: &Path) {
    println!("\n\x1b[1m■ act teardown: containers, volumes, orphaned simulators\x1b[0m");
    match Command::new(python)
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
    run_jobs_with(root, &Programs::on_path(runner), jobs)
}

fn run_jobs_with(root: &Path, p: &Programs, jobs: &[&Job]) -> Result<()> {
    let lock_wait = lock_wait((p.env)(LOCK_WAIT_ENV).as_deref())?;
    let arch = arch_from((p.env)(ARCH_ENV).as_deref());
    println!("\nact: {}", arch_note(&arch));
    let here = checkout_key(root)?;
    let bridge = if linked_gitdir(root)?.is_some() {
        GitBridge::create(root, &target_lock_dir(&p.python, root)?)?
    } else {
        None
    };
    if bridge.is_some() {
        println!(
            "act: {} is a linked worktree; bridging its repository into the container so our \
             checks judge the code and not a checkout artefact.",
            root.display()
        );
    }
    match container_uid(&p.docker, &arch) {
        Ok(uid) => println!("act: job steps run as uid {uid}"),
        Err(e) => {
            println!("\x1b[31m{e:#}\x1b[0m\nACT_RESULT: FAIL (container user)");
            return Err(e);
        }
    }
    let build_jobs = build_jobs((p.env)(BUILD_JOBS_ENV).as_deref(), docker_memory(&p.docker))?;
    match build_jobs {
        Some(n) => {
            println!("act: CARGO_BUILD_JOBS={n} in the container ({BUILD_JOBS_ENV} overrides)")
        }
        None => println!(
            "act: Docker's memory is unreadable, so cargo runs one job per core; a linker killed \
             by signal 9 is memory, not code — set {BUILD_JOBS_ENV}"
        ),
    }
    let args_of = |j: &Job| {
        act_args(
            j,
            &arch,
            bridge.as_ref().map(GitBridge::options),
            build_jobs,
        )
    };
    let reusable = std::cell::Cell::new(false);
    let verdicts = guarded_run(
        jobs,
        || {
            let scratch = target_lock_dir(&p.python, root)?;
            let held = lock_target_volume(&scratch, lock_wait)?;
            refuse_running_writers(&p.docker)?;
            // Under the lock too, so another run's chown container is never running when this
            // run looks for orphans, and read as one.
            hand_volumes_to_runner(&p.docker, &arch);
            // Undecidable is the same answer as "not the reused checkout": a purge, which costs
            // a rebuild and never a false green.
            reusable.set(
                crate::prepush::reused_checkout_in_use(&scratch, root).unwrap_or_else(|e| {
                    println!("act: {e:#}; so this run keeps none of our crates' builds");
                    false
                }),
            );
            Ok(held)
        },
        |j| {
            println!("\n\x1b[1m■ {} {}\x1b[0m", p.label, args_of(j).join(" "));
            claim_target(&p.docker, root, &here, reusable.get(), &arch)
        },
        |j, held| {
            let mut c = p.act_command(&args_of(j));
            c.current_dir(root);
            // No argument here makes act prompt for input; as a copy of the lock, its stdin keeps
            // the lock held for as long as act lives, even when this process is killed.
            match held.try_clone() {
                Ok(f) => {
                    c.stdin(Stdio::from(f));
                }
                Err(e) => {
                    return JobVerdict::Fail(format!(
                        "could not hand the {TARGET_VOLUME} lock to {}, so a killed run would \
                         free it while the job still builds; not run: {e}",
                        p.label
                    ));
                }
            }
            match run_scanning(c) {
                Ok((status, scan)) => scan.verdict(status.success()),
                Err(e) => JobVerdict::Fail(format!("could not run {}: {e}", p.label)),
            }
        },
    );
    let results: Vec<(&str, JobVerdict)> = jobs.iter().map(|j| j.name).zip(verdicts).collect();
    sweep_agent_resources(&p.python, root);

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
        // The reasons again, once each: the error is the last thing a reader sees, and a reason
        // like an orphan's removal command is what they must act on.
        let mut why: Vec<&str> = Vec::new();
        for (_, v) in &results {
            if let JobVerdict::Fail(w) = v
                && !why.contains(&w.as_str())
            {
                why.push(w);
            }
        }
        bail!("act: {} failed:\n{}", failed.join(", "), why.join("\n"))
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
        let p = Path::new(crate::test_package_dir())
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
                "test",
                "e2e"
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
            let c = Programs::on_path(r).act_command(&args);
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
        assert!(at("-P").starts_with(&format!("{UBUNTU_LABEL}=")));
        assert_eq!(
            at("--container-options").split_whitespace().next(),
            Some(CONTAINER_INIT)
        );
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
        assert_eq!(UBUNTU_IMAGE, format!("{UBUNTU_LABEL}={RUNNER_IMAGE}"));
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
        let a = volume_owner_args("linux/arm64", TOOLCACHE_VOLUME);
        let at = |flag: &str| a[a.iter().position(|x| x == flag).unwrap() + 1].clone();
        assert_eq!(a[0], "run");
        assert!(a.iter().any(|x| x == "--rm"), "{a:?}");
        assert_eq!(at("--platform"), "linux/arm64");
        assert_eq!(at("--user"), "0");
        assert_eq!(at("-v"), format!("{TOOLCACHE_VOLUME}:/t"));
        assert_eq!(at("--entrypoint"), "chown");
        assert_eq!(a[a.len() - 4..], [RUNNER_IMAGE, "-R", RUNNER_IDS, "/t"]);
    }

    /// Pairs of `flag value` inside the one `--container-options` string act receives.
    fn container_opts(a: &[String]) -> Vec<(String, String)> {
        let i = a.iter().position(|x| x == "--container-options").unwrap();
        let toks: Vec<&str> = a[i + 1].split_whitespace().collect();
        toks.windows(2)
            .filter(|w| w[0].starts_with('-') && !w[1].starts_with('-'))
            .map(|w| (w[0].to_owned(), w[1].to_owned()))
            .collect()
    }

    fn env_of(a: &[String], key: &str) -> Option<String> {
        a.windows(2)
            .filter(|w| w[0] == "--env")
            .find_map(|w| w[1].strip_prefix(&format!("{key}=")).map(str::to_owned))
    }

    /// Without both caches every push rebuilds the whole Linux dependency graph from nothing.
    /// The names are the volumes `devices.py` keeps; the mounts must be where cargo looks.
    #[test]
    fn every_linux_job_builds_into_the_persistent_target_and_registry_volumes() {
        for job in linux_jobs() {
            for bridge in [None, Some("-v /a:/b")] {
                let a = act_args(job, "linux/arm64", bridge, None);
                let opts = container_opts(&a);
                let mount = |vol: &str| {
                    opts.iter()
                        .find_map(|(f, v)| {
                            (f == "-v")
                                .then(|| v.strip_prefix(&format!("{vol}:")))
                                .flatten()
                        })
                        .unwrap_or_else(|| panic!("{} mounts no {vol}: {a:?}", job.name))
                        .to_owned()
                };
                let target = env_of(&a, "CARGO_TARGET_DIR").expect("CARGO_TARGET_DIR");
                // Inside the volume, never its root: see TARGET_SUBDIR.
                assert_eq!(
                    target,
                    format!("{}/{TARGET_SUBDIR}", mount("hylla-lin-target")),
                    "{a:?}"
                );
                let home = env_of(&a, "CARGO_HOME").expect("CARGO_HOME");
                assert_eq!(
                    mount("hylla-cargo-reg"),
                    format!("{home}/registry"),
                    "{a:?}"
                );
                // docker creates a missing mount point's parents as root, and rustup must write
                // CARGO_HOME/bin as `runner`: the parent is a runner-owned tmpfs, not a root dir.
                let (uid, gid) = RUNNER_IDS.split_once(':').unwrap();
                let tmpfs = opts
                    .iter()
                    .find_map(|(f, v)| (f == "--tmpfs").then_some(v.clone()))
                    .unwrap_or_else(|| panic!("no tmpfs CARGO_HOME: {a:?}"));
                let (path, flags) = tmpfs.split_once(':').expect("tmpfs options");
                assert_eq!(path, home, "{a:?}");
                let flags: Vec<&str> = flags.split(',').collect();
                for want in [&*format!("uid={uid}"), &*format!("gid={gid}"), "exec"] {
                    assert!(flags.contains(&want), "{tmpfs}");
                }
                if let Some(b) = bridge {
                    assert!(a.iter().any(|x| x.ends_with(b)), "bridge lost: {a:?}");
                }
            }
        }
    }

    /// A root-owned cache volume is unwritable for `runner`; each one is handed over before a job.
    #[test]
    fn every_shared_volume_is_handed_to_runner() {
        for vol in [TOOLCACHE_VOLUME, "hylla-lin-target", "hylla-cargo-reg"] {
            assert!(
                RUNNER_VOLUMES.contains(&vol),
                "{vol} is not handed to runner"
            );
            let a = volume_owner_args("linux/arm64", vol);
            let at = |flag: &str| a[a.iter().position(|x| x == flag).unwrap() + 1].clone();
            assert_eq!(at("--user"), "0");
            assert_eq!(at("-v"), format!("{vol}:/t"));
            assert_eq!(a[a.len() - 4..], [RUNNER_IMAGE, "-R", RUNNER_IDS, "/t"]);
        }
    }

    /// The bridge reaches act as ONE argument; act splits it itself.
    #[test]
    fn container_options_are_passed_through_as_a_single_argument() {
        let a = act_args(j("lint"), "linux/arm64", Some("-v /a:/b -v /c:/d:ro"), None);
        let i = a.iter().position(|x| x == "--container-options").unwrap();
        assert!(a[i + 1].starts_with(CONTAINER_INIT), "{a:?}");
        assert!(a[i + 1].ends_with(" -v /a:/b -v /c:/d:ro"), "{a:?}");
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

    fn names(n: &[&str]) -> std::collections::BTreeSet<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    const LOCK: &str = r#"
version = 4

[[package]]
name = "serde-json"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "bage"
version = "0.3.0"
source = "git+https://github.com/x/bage?tag=v0.3.0#abc"

[[package]]
name = "hylla-model"
version = "0.0.0"

[[package]]
name = "rustls-webpki"
version = "0.103.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "shadowed"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "shadowed"
version = "0.0.0"
"#;

    /// Only a registry or git package keeps its build entries; a path package never does, and a
    /// name a path package shares is not kept for the dependency either.
    #[test]
    fn only_registry_and_git_packages_keep_their_build_entries() {
        let k = dependency_names(LOCK).unwrap();
        assert_eq!(
            k,
            names(&[
                "bage",
                "rustls-webpki",
                "rustls_webpki",
                "serde-json",
                "serde_json"
            ])
        );
        for bad in ["", "version = 4\n", "[[package]]\nversion = \"1\"\n", "{"] {
            assert!(dependency_names(bad).is_err(), "{bad:?}");
        }
    }

    /// The listing reaches every profile depth and stops at each unit, as a real `find` reads it.
    #[test]
    fn the_listing_names_every_unit_dir_and_does_not_descend_into_a_unit() {
        let a = unit_listing_args("/t");
        assert_eq!(a[..5], ["/t", "-mindepth", "2", "-maxdepth", "5"]);
        for d in UNIT_DIRS {
            assert!(a.contains(&format!("*/{d}/*")), "{d}: {a:?}");
        }
        assert_eq!(a[a.len() - 3..], [")", "-prune", "-print"]);
        let l = list_units_args("linux/arm64");
        let at = |flag: &str| l[l.iter().position(|x| x == flag).unwrap() + 1].clone();
        assert_eq!(at("--user"), "0");
        assert_eq!(at("--platform"), "linux/arm64");
        assert_eq!(at("-v"), format!("{TARGET_VOLUME}:/t"));
        assert_eq!(at("--entrypoint"), "find");
        assert_eq!(at(RUNNER_IMAGE), "/t/owned");
        let r = remove_units_args("linux/arm64");
        let at = |flag: &str| r[r.iter().position(|x| x == flag).unwrap() + 1].clone();
        assert!(r.contains(&"-i".to_owned()), "{r:?}");
        assert_eq!(at("-v"), format!("{TARGET_VOLUME}:/t"));
        assert_eq!(at("--entrypoint"), "xargs");
        assert_eq!(r[r.len() - 5..], [RUNNER_IMAGE, "-0", "rm", "-rf", "--"]);
    }

    /// Every entry of ours goes, at every profile depth, whatever shape it has; every
    /// dependency's stays; a `build/` that is not in a profile dir is not touched.
    #[test]
    fn every_build_entry_of_ours_goes_and_every_dependencys_stays() {
        let keep = dependency_names(LOCK).unwrap();
        // One hash per unit, as cargo mints them.
        let (m, m2, x, fx, sh) = (
            "0123456789abcdef",
            "0123456789abcde0",
            "0123456789abcde1",
            "0123456789abcde2",
            "0123456789abcde3",
        );
        let (s, b, w) = ("1111111111111111", "2222222222222222", "3333333333333333");
        let ours = [
            format!("/t/debug/.fingerprint/hylla-model-{m}"),
            format!("/t/debug/build/hylla-model-{m}"),
            format!("/t/debug/deps/hylla_model-{m}"),
            format!("/t/debug/deps/hylla_model-{m}.d"),
            format!("/t/debug/deps/libhylla_model-{m}.rlib"),
            format!("/t/debug/deps/libhylla_model-{m}.rmeta"),
            format!("/t/debug/deps/hylla_model-{m}.hylla_model.a1b2-cgu.0.rcgu.o"),
            format!("/t/debug/examples/demo-{m}"),
            "/t/debug/incremental/hylla_model-1x2y3z4w5v6u".to_owned(),
            format!("/t/x86_64-unknown-linux-gnu/debug/.fingerprint/hylla-model-{m2}"),
            format!("/t/llvm-cov-target/x86_64-unknown-linux-gnu/debug/.fingerprint/xtask-{x}"),
            format!("/t/llvm-cov-target/x86_64-unknown-linux-gnu/debug/deps/hylla_model-{m2}"),
            // A path package sharing a registry name is ours until proven otherwise.
            format!("/t/debug/.fingerprint/shadowed-{sh}"),
            // A fixture crate a test built, named nowhere in the lock.
            format!("/t/debug/.fingerprint/fixture-{fx}"),
            // A layout without the hash: taken whole, and still not a dependency.
            "/t/debug/.fingerprint/hylla-model".to_owned(),
        ];
        let deps = [
            format!("/t/debug/.fingerprint/serde-json-{s}"),
            format!("/t/debug/build/serde-json-{s}"),
            format!("/t/debug/deps/serde_json-{s}.d"),
            format!("/t/debug/deps/libserde_json-{s}.rlib"),
            format!("/t/debug/.fingerprint/bage-{b}"),
            format!("/t/debug/deps/libbage-{b}.rmeta"),
            "/t/debug/incremental/serde_json-1x2y3z4w5v6u".to_owned(),
            format!("/t/x86_64-unknown-linux-gnu/debug/deps/libbage-{b}.rlib"),
            "/t/debug/.fingerprint/serde-json".to_owned(),
            // A lib named other than its package: kept through its fingerprint's hash.
            format!("/t/debug/.fingerprint/rustls-webpki-{w}"),
            format!("/t/debug/deps/libwebpki-{w}.rlib"),
            format!("/t/debug/deps/webpki-{w}.d"),
            // Not a profile dir: rustdoc's source tree for a crate with a `build` module.
            "/t/doc/src/hylla_model/build/mod.rs.html".to_owned(),
        ];
        let listing = ours
            .iter()
            .chain(&deps)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        let mut got = workspace_units(&listing, &keep).unwrap();
        got.sort();
        let mut want = ours.to_vec();
        want.sort();
        assert_eq!(got, want);
        // No lock names nothing: every entry in a profile dir goes.
        assert_eq!(
            workspace_units(&listing, &names(&[])).unwrap().len(),
            ours.len() + deps.len() - 1
        );
        // An empty volume has nothing of ours in it.
        assert!(workspace_units("", &keep).unwrap().is_empty());
    }

    /// Build entries with no fingerprint anywhere are a layout this cannot read. Reporting a
    /// clean of nothing there would reopen the false green, so it refuses.
    #[test]
    fn a_layout_with_no_fingerprints_is_refused_not_reported_clean() {
        let listing = "/t/debug/build/hylla-model/0123456789abcdef\n\
                       /t/debug/deps/libhylla_model-0123456789abcdef.rlib\n";
        let e = workspace_units(listing, &names(&["serde"]))
            .unwrap_err()
            .to_string();
        assert!(e.contains("unrecognised cargo layout"), "{e}");
    }

    /// A lock guard that records its own drop, so "held" is a fact about the guard
    /// [`guarded_run`] was handed rather than a second probe of the OS lock.
    struct Recorded<'a>(&'a std::cell::Cell<bool>, u32);

    impl Drop for Recorded<'_> {
        fn drop(&mut self) {
            self.0.set(false);
        }
    }

    /// The lock is taken first, once, and held until the last job ends; each job cleans before
    /// it runs and is handed the guard; a failed clean fails only its own job, unrun; a failed
    /// lock fails every job with nothing cleaned or run.
    #[test]
    fn every_job_runs_only_after_its_clean_and_under_one_hold_of_the_lock() {
        let held = std::cell::Cell::new(false);
        let order = std::cell::RefCell::new(Vec::new());
        let lock = || {
            order.borrow_mut().push(("lock", "", held.get()));
            held.set(true);
            Ok(Recorded(&held, 7))
        };
        let v = guarded_run(
            &["a", "b"],
            lock,
            |j| {
                order.borrow_mut().push(("clean", *j, held.get()));
                Ok(Claim::Cleaned(3))
            },
            |j, g: &Recorded| {
                assert_eq!(g.1, 7, "the job must be handed the guard the lock returned");
                order.borrow_mut().push(("run", *j, held.get()));
                JobVerdict::Pass
            },
        );
        assert_eq!(v, [JobVerdict::Pass, JobVerdict::Pass]);
        assert_eq!(
            *order.borrow(),
            [
                ("lock", "", false),
                ("clean", "a", true),
                ("run", "a", true),
                ("clean", "b", true),
                ("run", "b", true)
            ]
        );
        assert!(!held.get(), "the lock must be released when the run ends");

        let ran = std::cell::RefCell::new(Vec::new());
        let v = guarded_run(
            &["a", "b"],
            || {
                held.set(true);
                Ok(Recorded(&held, 0))
            },
            |j| {
                if *j == "a" {
                    bail!("docker gone")
                }
                Ok(Claim::Reused)
            },
            |j, _| {
                ran.borrow_mut().push((*j, held.get()));
                JobVerdict::Pass
            },
        );
        assert_eq!(
            *ran.borrow(),
            [("b", true)],
            "only the job whose clean succeeded runs, still under the lock"
        );
        assert!(!held.get(), "a failed clean must still release the lock");
        assert!(
            matches!(&v[0], JobVerdict::Fail(w) if w.contains("docker gone") && w.contains("not run")),
            "{v:?}"
        );
        assert_eq!(v[1], JobVerdict::Pass);

        let (cleaned, ran) = (std::cell::Cell::new(false), std::cell::Cell::new(false));
        let v = guarded_run(
            &["a", "b"],
            || -> Result<()> { bail!("lock file unwritable") },
            |_| {
                cleaned.set(true);
                Ok(Claim::Cleaned(0))
            },
            |_, _| {
                ran.set(true);
                JobVerdict::Pass
            },
        );
        assert!(
            !cleaned.get() && !ran.get(),
            "a run that could not lock must neither clean nor run"
        );
        assert_eq!(v.len(), 2);
        for v in &v {
            assert!(
                matches!(v, JobVerdict::Fail(w) if w.contains("lock file unwritable") && w.contains("not run")),
                "{v:?}"
            );
        }
    }

    /// Two separate clones, each asking its own copy of the real `reap.py`, resolve the lock to
    /// the one declared scratch root, so they serialise though their git common dirs differ. An
    /// undeclared root, an unmarked one, and a checkout with no tool are errors, never a fallback.
    #[cfg(unix)]
    #[test]
    fn every_clone_on_the_host_shares_the_lock_under_the_declared_scratch_root() {
        let d = tempfile::tempdir().unwrap();
        let scratch = d.path().join("scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        let real = scratch.canonicalize().unwrap();
        std::fs::write(real.join(".hylla-scratch-root"), real.display().to_string()).unwrap();
        let tool = Path::new(crate::test_package_dir())
            .parent()
            .unwrap()
            .join(REAP_TOOL);
        let clones: Vec<PathBuf> = ["clone-a", "clone-b"]
            .iter()
            .map(|c| {
                let root = d.path().join(c);
                let to = root.join(REAP_TOOL);
                std::fs::create_dir_all(to.parent().unwrap()).unwrap();
                std::fs::copy(&tool, &to).unwrap();
                std::fs::create_dir_all(root.join(".git")).unwrap();
                root
            })
            .collect();
        let ask = |root: &Path, declared: Option<&Path>| {
            let mut c = reap_root_command(Path::new("python3"), root);
            c.env_remove("CASCADE_SCRATCH_REQUIRE_MOUNT");
            match declared {
                Some(p) => c.env("CASCADE_SCRATCH_ROOT", p),
                None => c.env_remove("CASCADE_SCRATCH_ROOT"),
            };
            reap_root(c).map_err(|e| format!("{e:#}"))
        };
        for c in &clones {
            assert_eq!(ask(c, Some(&scratch)).unwrap(), real, "{}", c.display());
        }

        let e = ask(&clones[0], None).unwrap_err();
        assert!(e.contains("CASCADE_SCRATCH_ROOT"), "{e}");
        let unmarked = d.path().join("unmarked");
        std::fs::create_dir_all(&unmarked).unwrap();
        let e = ask(&clones[0], Some(&unmarked)).unwrap_err();
        assert!(e.contains(".hylla-scratch-root"), "{e}");
        let bare = d.path().join("no-tool");
        std::fs::create_dir_all(&bare).unwrap();
        assert!(ask(&bare, Some(&scratch)).is_err());
    }

    /// Whether a separate process can take the lock at `path` now: `held` or `free`. Separate,
    /// so it takes the lock through its own open file and no descriptor of this process counts.
    #[cfg(unix)]
    const LOCK_PROBE: &str = "import fcntl, sys\n\
         with open(sys.argv[1], 'a') as f:\n\
         \x20   try:\n\
         \x20       fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)\n\
         \x20       print('free')\n\
         \x20   except BlockingIOError:\n\
         \x20       print('held')\n";

    #[cfg(unix)]
    fn probe_lock(lock: &Path) -> String {
        let out = Command::new("python3")
            .args(["-B", "-c", LOCK_PROBE])
            .arg(lock)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// A stand-in for docker, act and python, recording what [`run_jobs_with`] does to the host
    /// and whether the REAL lock file is held at each step. The fake python answers `reap.py
    /// root` with `scratch` (refusing while `root.fails` exists, answering `root.answer`'s text
    /// while that does). docker's orphan listing fails while `ps.fails` exists, else prints the
    /// file `ps`, plus the container named in `ctr` (`<pid> <name>`) while that pid lives. The
    /// volume's owner record is the file `owner`; writing it fails while `tee.fails` exists. act
    /// records whether its stdin IS the lock file, and its whole argv. Every declaration reads as
    /// undeclared.
    #[cfg(unix)]
    struct FakeHost {
        _d: Option<tempfile::TempDir>,
        base: PathBuf,
        root: PathBuf,
        lock: PathBuf,
        events: PathBuf,
        programs: Programs,
    }

    #[cfg(unix)]
    impl FakeHost {
        const OURS: [&str; 2] = [
            "/t/owned/debug/.fingerprint/hylla-model-0123456789abcdef",
            "/t/owned/debug/deps/libhylla_model-0123456789abcdef.rlib",
        ];

        fn new(rm_exit: u8) -> Self {
            let d = tempfile::tempdir().unwrap();
            let base = d.path().to_path_buf();
            let mut h = Self::at(&base, rm_exit, &format!("echo '{CHECK_VERDICT} PASS'"));
            h._d = Some(d);
            h
        }

        /// `act_tail` is the fake act's body after it records itself.
        fn at(base: &Path, rm_exit: u8, act_tail: &str) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let d = base;
            let root = d.join("root");
            let scratch = d.join("scratch");
            std::fs::create_dir_all(&scratch).unwrap();
            let lock = scratch.join(TARGET_LOCK);
            std::fs::create_dir_all(root.join(".git")).unwrap();
            std::fs::write(
                root.join("Cargo.lock"),
                "version = 4\n\n[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\n\
                 source = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n\
                 [[package]]\nname = \"hylla-model\"\nversion = \"0.0.0\"\n",
            )
            .unwrap();
            let listing = d.join("listing");
            std::fs::write(
                &listing,
                format!(
                    "{}\n/t/owned/debug/.fingerprint/serde-fedcba9876543210\n{}\n\
                     /t/owned/debug/deps/libserde-fedcba9876543210.rlib\n",
                    Self::OURS[0],
                    Self::OURS[1]
                ),
            )
            .unwrap();
            let events = d.join("events");
            let probe = d.join("probe.py");
            std::fs::write(&probe, LOCK_PROBE).unwrap();
            let held = format!("$(python3 -B '{}' '{}')", probe.display(), lock.display());
            let ev = events.display();
            let (base_s, lock_s) = (d.display(), lock.display());
            let script = |name: &str, body: String| {
                let p = d.join(name);
                std::fs::write(
                    &p,
                    format!("#!/bin/sh\n[ \"$1\" = warmup ] && exit 0\n{body}"),
                )
                .unwrap();
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
                // A child another test thread forked while the file was open for writing makes
                // exec fail with ETXTBSY until that child execs; wait it out before the run.
                let ready = (0..200).any(|_| {
                    let ok = Command::new(&p).arg("warmup").status().is_ok();
                    if !ok {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    ok
                });
                assert!(ready, "{} never became executable", p.display());
                p
            };
            let docker = script(
                "docker",
                format!(
                    "case \" $* \" in\n\
                     *\" info \"*) echo 8589934592 ;;\n\
                     *\" ps --no-trunc \"*) echo \"ps {held}\" >> '{ev}'; \
                     if [ -e '{base_s}/ps.fails' ]; then \
                     echo 'Cannot connect to the Docker daemon' >&2; exit 1; fi; \
                     if [ -e '{base_s}/ps' ]; then cat '{base_s}/ps'; fi; \
                     if [ -e '{base_s}/ctr' ]; then read pid name < '{base_s}/ctr'; \
                     if kill -0 \"$pid\" 2>/dev/null; then echo \"c0ffee $name\"; fi; fi ;;\n\
                     *\" --entrypoint id \"*) echo 1001 ;;\n\
                     *\" --entrypoint chown \"*) echo \"chown {held}\" >> '{ev}' ;;\n\
                     *\" --entrypoint sh \"*) echo \"owner {held}\" >> '{ev}'; \
                     if [ -e '{base_s}/owner' ]; then cat '{base_s}/owner'; fi ;;\n\
                     *\" --entrypoint tee \"*) cat > '{base_s}/owner.part'; \
                     echo \"claim {held} $(cat '{base_s}/owner.part')\" >> '{ev}'; \
                     if [ -e '{base_s}/tee.fails' ]; then exit 1; fi; \
                     mv '{base_s}/owner.part' '{base_s}/owner' ;;\n\
                     *\" --entrypoint find \"*) echo \"find {held}\" >> '{ev}'; cat '{}' ;;\n\
                     *\" --entrypoint xargs \"*) echo \"rm {held} $(tr '\\000' ' ')\" >> '{ev}'; \
                     exit {rm_exit} ;;\n\
                     *) echo \"unexpected docker $*\" >> '{ev}'; exit 9 ;;\n\
                     esac\n",
                    listing.display()
                ),
            );
            let act = script(
                "act",
                format!(
                    "s=$(python3 -B -c 'import os, sys\n\
                     a, b = os.fstat(0), os.stat(sys.argv[1])\n\
                     print(\"stdin-lock\" if (a.st_dev, a.st_ino) == (b.st_dev, b.st_ino) \
                     else \"stdin-other\")' '{lock_s}')\n\
                     echo \"act {held} $s $3\" >> '{ev}'\n\
                     printf '%s\\n' \"$@\" '{ARGV_END}' >> '{base_s}/act.argv'\n{act_tail}\n"
                ),
            );
            let python = script(
                "python",
                format!(
                    "case \"$3\" in\n\
                     root) if [ -e '{base_s}/root.fails' ]; then \
                     echo 'CASCADE_SCRATCH_ROOT is not declared' >&2; exit 1; fi; \
                     if [ -e '{base_s}/root.answer' ]; then cat '{base_s}/root.answer'; exit 0; fi; \
                     echo '{}' ;;\n\
                     sweep) echo sweep >> '{ev}' ;;\n\
                     *) echo \"unexpected python $*\" >> '{ev}'; exit 9 ;;\n\
                     esac\n",
                    scratch.display()
                ),
            );
            FakeHost {
                _d: None,
                base: d.to_path_buf(),
                root,
                lock,
                events,
                programs: Programs {
                    docker,
                    act,
                    act_prefix: Vec::new(),
                    python,
                    label: "fake act",
                    env: Box::new(|_| None),
                },
            }
        }

        fn events(&self) -> Vec<String> {
            std::fs::read_to_string(&self.events)
                .unwrap_or_default()
                .lines()
                .map(|l| l.trim_end().to_owned())
                .collect()
        }

        /// A checkout at the reused pre-push checkout's path under the fake scratch root, holding
        /// what the fake root holds.
        fn reused_root(&self) -> PathBuf {
            let co = self
                .lock
                .parent()
                .unwrap()
                .join(crate::prepush::REUSED_DIR)
                .join("checkout");
            std::fs::create_dir_all(co.join(".git")).unwrap();
            std::fs::copy(self.root.join("Cargo.lock"), co.join("Cargo.lock")).unwrap();
            co
        }

        /// The argv the fake act received, one entry per job it ran.
        fn act_argvs(&self) -> Vec<Vec<String>> {
            let all = std::fs::read_to_string(self.base.join("act.argv")).unwrap_or_default();
            let mut runs = vec![Vec::new()];
            for l in all.lines() {
                if l == ARGV_END {
                    runs.push(Vec::new());
                } else {
                    runs.last_mut().unwrap().push(l.to_owned());
                }
            }
            if runs.last().is_some_and(Vec::is_empty) {
                runs.pop();
            }
            runs
        }
    }

    /// Ends one act run's argv in the fake act's record; no argument act is given is this.
    #[cfg(unix)]
    const ARGV_END: &str = "=== end of argv ===";

    #[cfg(unix)]
    fn two_linux_jobs() -> Vec<&'static Job> {
        let jobs: Vec<_> = linux_jobs().into_iter().take(2).collect();
        assert_eq!(
            jobs.len(),
            2,
            "the run needs two Linux jobs to show a per-job clean"
        );
        jobs
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_worktree_uses_the_injected_resolver_and_preserves_its_refusal() {
        let mut h = FakeHost::new(0);
        let tree = h.base.join("linked");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", h.root.display())).unwrap();
        let interpreter = h.programs.python.clone();
        std::fs::write(&interpreter, format!("#!/bin/sh\nprintf 'injected-resolver' > '{}'\nprintf 'linked scratch marker refused' >&2\nexit 7\n", h.events.display())).unwrap();
        h.root = tree;
        let error = run_jobs_with(&h.root, &h.programs, &two_linux_jobs()).unwrap_err();
        assert!(
            format!("{error:#}").contains("linked scratch marker refused"),
            "{error:#}"
        );
        assert_eq!(h.events(), ["injected-resolver"]);
        assert!(!h.lock.exists());
        assert!(h.act_argvs().is_empty());
    }

    /// The wiring, end to end through [`run_jobs`]'s own body: with the lock under the declared
    /// scratch root held throughout, the run looks for orphan writers and hands the volumes over
    /// once. A job from a working tree removes our entries (and only ours) and clears the record,
    /// every job, even when the record names that very tree. Every job runs with the lock as
    /// stdin.
    #[cfg(unix)]
    #[test]
    fn every_act_job_claims_then_runs_under_the_scratch_root_lock() {
        let h = FakeHost::new(0);
        let here = checkout_key(&h.root).unwrap();
        std::fs::write(h.base.join("owner"), &here).unwrap();
        let jobs = two_linux_jobs();
        run_jobs_with(&h.root, &h.programs, &jobs).unwrap();
        let rm = format!("rm held {} {}", FakeHost::OURS[0], FakeHost::OURS[1]);
        let mut want = vec!["ps held".to_owned()];
        want.extend(RUNNER_VOLUMES.iter().map(|_| "chown held".to_owned()));
        want.extend([
            "owner held".to_owned(),
            "find held".to_owned(),
            rm.clone(),
            "claim held".to_owned(),
            format!("act held stdin-lock {}", jobs[0].name),
            "owner held".to_owned(),
            "find held".to_owned(),
            rm,
            format!("act held stdin-lock {}", jobs[1].name),
            "sweep".to_owned(),
        ]);
        assert_eq!(h.events(), want);
        assert_eq!(probe_lock(&h.lock), "free", "the run must release the lock");
        assert_eq!(std::fs::read_to_string(h.base.join("owner")).unwrap(), "");
    }

    /// The reused pre-push checkout, while a push holds it: its first job cleans and records it,
    /// every later job reuses, and the next run reuses too. The same directory with no push
    /// holding it is a working tree like any other.
    #[cfg(unix)]
    #[test]
    fn the_reused_checkout_keeps_its_build_only_while_a_push_holds_it() {
        let h = FakeHost::new(0);
        std::fs::write(h.base.join("owner"), "/some/other/checkout").unwrap();
        let scratch = h.lock.parent().unwrap();
        let jobs = two_linux_jobs();
        let rm = format!("rm held {} {}", FakeHost::OURS[0], FakeHost::OURS[1]);

        // No push has ever held it, so no lock of this test can linger into the check.
        let co = h.reused_root();
        run_jobs_with(&co, &h.programs, &jobs).unwrap();
        let ev = h.events();
        assert_eq!(ev.iter().filter(|l| **l == rm).count(), 2, "{ev:?}");
        assert_eq!(std::fs::read_to_string(h.base.join("owner")).unwrap(), "");

        let push = crate::prepush::ReusedCheckout::take(scratch)
            .unwrap()
            .unwrap();
        assert_eq!(push.path(), co);
        let here = checkout_key(&co).unwrap();
        std::fs::remove_file(&h.events).unwrap();
        run_jobs_with(&co, &h.programs, &jobs).unwrap();
        let mut want = vec!["ps held".to_owned()];
        want.extend(RUNNER_VOLUMES.iter().map(|_| "chown held".to_owned()));
        want.extend([
            "owner held".to_owned(),
            "find held".to_owned(),
            rm,
            format!("claim held {here}"),
            format!("act held stdin-lock {}", jobs[0].name),
            "owner held".to_owned(),
            format!("act held stdin-lock {}", jobs[1].name),
            "sweep".to_owned(),
        ]);
        assert_eq!(h.events(), want);
        assert_eq!(std::fs::read_to_string(h.base.join("owner")).unwrap(), here);

        std::fs::remove_file(&h.events).unwrap();
        run_jobs_with(&co, &h.programs, &jobs).unwrap();
        let ev = h.events();
        assert!(
            !ev.iter()
                .any(|l| l.starts_with("find ") || l.starts_with("rm ") || l.starts_with("claim ")),
            "{ev:?}"
        );
        drop(push);
    }

    /// A record that cannot be written or cleared fails the job unrun: running it would leave
    /// builds of this checkout under a record naming another, which that other would trust.
    #[cfg(unix)]
    #[test]
    fn a_claim_that_cannot_be_recorded_fails_the_job_unrun() {
        let h = FakeHost::new(0);
        std::fs::write(h.base.join("tee.fails"), "").unwrap();
        let push = crate::prepush::ReusedCheckout::take(h.lock.parent().unwrap())
            .unwrap()
            .unwrap();
        let co = h.reused_root();
        assert_eq!(push.path(), co);
        let e = format!(
            "{:#}",
            run_jobs_with(&co, &h.programs, &two_linux_jobs()).unwrap_err()
        );
        assert!(e.contains("recording which checkout"), "{e}");
        let ev = h.events();
        assert!(!ev.iter().any(|l| l.starts_with("act ")), "{ev:?}");
        assert!(!h.base.join("owner").exists());

        // A working tree that cannot clear a record naming the reused checkout.
        std::fs::remove_file(&h.events).unwrap();
        let named = checkout_key(&co).unwrap();
        std::fs::write(h.base.join("owner"), &named).unwrap();
        let e = format!(
            "{:#}",
            run_jobs_with(&h.root, &h.programs, &two_linux_jobs()).unwrap_err()
        );
        assert!(e.contains("clearing the record"), "{e}");
        let ev = h.events();
        assert!(!ev.iter().any(|l| l.starts_with("act ")), "{ev:?}");
        drop(push);
    }

    /// For the reused checkout only an exact match reuses: no record, another checkout, and a
    /// record that differs by a byte all clean first and then record it. Any other checkout cleans
    /// every time, the record naming itself included, and clears whatever record there is. A failed
    /// clean records nothing.
    #[test]
    fn only_the_reused_checkout_the_volume_names_reuses_its_build() {
        let here = "/v/hylla-prepush/checkout";
        let run = |owner: Option<&str>, reusable: bool, clean_ok: bool| {
            let recorded = std::cell::RefCell::new(None);
            let r = claim(
                owner,
                here,
                reusable,
                || {
                    if clean_ok {
                        Ok(5)
                    } else {
                        bail!("docker gone")
                    }
                },
                |h| {
                    *recorded.borrow_mut() = Some(h.map(str::to_owned));
                    Ok(())
                },
            );
            (r.map_err(|e| e.to_string()), recorded.into_inner())
        };
        assert_eq!(run(Some(here), true, true), (Ok(Claim::Reused), None));
        let others = [
            Some(""),
            Some("/v/hylla-prepush-abc/checkout"),
            Some("/v/hylla-prepush/checkout\n"),
            Some("/v/hylla-prepush/checkou"),
        ];
        for owner in std::iter::once(None).chain(others) {
            assert_eq!(
                run(owner, true, true),
                (Ok(Claim::Cleaned(5)), Some(Some(here.to_owned()))),
                "{owner:?}"
            );
            let (r, rec) = run(owner, true, false);
            assert!(r.is_err() && rec.is_none(), "{owner:?}");
        }
        for owner in std::iter::once(Some(here)).chain(others) {
            assert_eq!(
                run(owner, false, true),
                (Ok(Claim::Purged(5)), Some(None)),
                "{owner:?}"
            );
            let (r, rec) = run(owner, false, false);
            assert!(r.is_err() && rec.is_none(), "{owner:?}");
        }
        assert_eq!(run(None, false, true), (Ok(Claim::Purged(5)), None));
    }

    /// The owner record lives beside the builds it vouches for, is written as root from stdin, and
    /// the read makes the build dir `runner`'s before any job writes it.
    #[test]
    fn the_owner_record_is_read_and_written_inside_the_target_dir() {
        let r = read_owner_args("linux/arm64");
        let at =
            |a: &[String], flag: &str| a[a.iter().position(|x| x == flag).unwrap() + 1].clone();
        assert_eq!(at(&r, "--user"), "0");
        assert_eq!(at(&r, "-v"), format!("{TARGET_VOLUME}:/t"));
        assert_eq!(at(&r, "--entrypoint"), "sh");
        let script = r.last().unwrap();
        assert!(script.contains("mkdir -p /t/owned"), "{script}");
        assert!(
            script.contains(&format!("chown {RUNNER_IDS} /t/owned")),
            "{script}"
        );
        assert!(script.contains("cat /t/owned/.hylla-checkout"), "{script}");
        let w = write_owner_args("linux/arm64");
        assert!(w.contains(&"-i".to_owned()), "{w:?}");
        assert_eq!(at(&w, "--entrypoint"), "tee");
        assert_eq!(w.last().unwrap(), "/t/owned/.hylla-checkout");
        assert_eq!(target_dir(), "/act-cargo-target/owned");
    }

    /// A pinned digest cannot move, so act must not re-resolve it against the registry each job.
    #[test]
    fn act_does_not_force_a_pull_of_the_pinned_image() {
        let a = act_args(j("test"), "linux/arm64", None, None);
        assert!(a.contains(&"--pull=false".to_owned()), "{a:?}");
        assert!(!a.iter().any(|x| x == "-p" || x == "--pull"), "{a:?}");
    }

    /// A clean that fails fails every job, which then never runs: blocked, never a named skip.
    #[cfg(unix)]
    #[test]
    fn a_failed_clean_fails_the_run_and_no_job_runs() {
        let h = FakeHost::new(1);
        let jobs = two_linux_jobs();
        let e = format!(
            "{:#}",
            run_jobs_with(&h.root, &h.programs, &jobs).unwrap_err()
        );
        for j in &jobs {
            assert!(e.contains(j.name), "{e}");
        }
        let ev = h.events();
        assert!(!ev.iter().any(|l| l.starts_with("act ")), "{ev:?}");
        assert_eq!(
            ev.iter().filter(|l| l.starts_with("rm held ")).count(),
            2,
            "{ev:?}"
        );
    }

    /// A test that runs the fake host on a thread of its own still removes the host's folder:
    /// the process ends when the test does, and a removal left to that thread is cut short.
    /// Each runs alone in a child of this binary whose temporary folder is this test's own.
    #[cfg(unix)]
    #[test]
    fn a_fake_host_run_on_a_thread_leaves_nothing_behind() {
        for test in [
            "act::tests::a_held_lock_with_no_declared_wait_fails_the_run_and_nothing_touches_the_volume",
            "act::tests::a_declared_lock_wait_bounds_the_run",
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let out = Command::new(std::env::current_exe().unwrap())
                .args([test, "--exact", "--test-threads=1"])
                .env("TMPDIR", tmp.path())
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success() && stdout.contains("1 passed"),
                "{test} did not run and pass alone: {stdout}{}",
                String::from_utf8_lossy(&out.stderr)
            );
            let left: Vec<_> = std::fs::read_dir(tmp.path())
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            assert!(left.is_empty(), "{test} left {left:?}");
        }
    }

    /// No declared scratch root, no lock, and nothing touches the volume: every job fails, and
    /// no temp dir stands in for the root.
    #[cfg(unix)]
    #[test]
    fn an_undeclared_scratch_root_fails_the_run_and_nothing_touches_the_volume() {
        let h = FakeHost::new(0);
        std::fs::write(h.base.join("root.fails"), "").unwrap();
        let jobs = two_linux_jobs();
        let e = format!(
            "{:#}",
            run_jobs_with(&h.root, &h.programs, &jobs).unwrap_err()
        );
        for j in &jobs {
            assert!(e.contains(j.name), "{e}");
        }
        assert_eq!(h.events(), ["sweep"]);
    }

    /// A lock another run holds, with no wait declared, fails every job at once and nothing
    /// touches the volume.
    #[cfg(unix)]
    #[test]
    fn a_held_lock_with_no_declared_wait_fails_the_run_and_nothing_touches_the_volume() {
        let h = FakeHost::new(0);
        let other = lock_target_volume(h.lock.parent().unwrap(), None).unwrap();
        let jobs = two_linux_jobs();
        let names: Vec<&str> = jobs.iter().map(|j| j.name).collect();
        // On a thread, so a wait that ignores "undeclared" fails this test instead of hanging it.
        let (tx, rx) = std::sync::mpsc::channel();
        let run = std::thread::spawn(move || {
            let start = Instant::now();
            let r = run_jobs_with(&h.root, &h.programs, &jobs).map_err(|e| format!("{e:#}"));
            tx.send((r, start.elapsed(), h.events())).unwrap();
        });
        let got = rx.recv_timeout(Duration::from_secs(20));
        drop(other);
        let (r, took, events) = got.expect("an undeclared wait must fail at once, never wait");
        // The host's folder goes when the thread drops it; the process must not end first.
        run.join().unwrap();
        let e = r.unwrap_err();
        for n in names {
            assert!(e.contains(n), "{e}");
        }
        assert!(
            e.contains(LOCK_WAIT_ENV) && e.contains("no wait is declared"),
            "{e}"
        );
        assert!(took < Duration::from_secs(5), "waited undeclared: {took:?}");
        assert_eq!(events, ["sweep"]);
    }

    /// A container still mounting the volume under the lock is an orphan of a killed run: the run
    /// fails before any clean, handover or job.
    #[cfg(unix)]
    #[test]
    fn a_container_left_on_the_volume_fails_the_run_before_any_clean() {
        let h = FakeHost::new(0);
        std::fs::write(h.base.join("ps"), "0123abcd act-orphan-lint\n").unwrap();
        let jobs = two_linux_jobs();
        let e = format!(
            "{:#}",
            run_jobs_with(&h.root, &h.programs, &jobs).unwrap_err()
        );
        for j in &jobs {
            assert!(e.contains(j.name), "{e}");
        }
        assert_eq!(h.events(), ["ps held", "sweep"]);

        let e = format!(
            "{:#}",
            refuse_running_writers(&h.programs.docker).unwrap_err()
        );
        assert!(
            e.lines().any(|l| l == "docker rm -f act-orphan-lint"),
            "the refusal must end with the exact command that removes the orphan: {e}"
        );
        std::fs::remove_file(h.base.join("ps")).unwrap();
        refuse_running_writers(&h.programs.docker).unwrap();
        assert!(volume_users_args().contains(&format!("volume={TARGET_VOLUME}")));
    }

    /// One command removes every orphan, by the name `docker ps` shows; the id only when there is
    /// no name.
    #[test]
    fn the_orphan_removal_is_one_exact_command() {
        assert_eq!(orphan_removal(""), None);
        assert_eq!(orphan_removal("\n  \n"), None);
        assert_eq!(
            orphan_removal("0123 act-ci-lint\n4567 act-ci-test,alias\n89ab\n").as_deref(),
            Some("docker rm -f act-ci-lint act-ci-test 89ab")
        );
    }

    /// A `docker ps` that fails has said nothing about orphans: the run fails, it never reads the
    /// silence as "none", and nothing touches the volume.
    #[cfg(unix)]
    #[test]
    fn a_failing_docker_ps_fails_the_run_rather_than_reading_as_no_orphans() {
        let h = FakeHost::new(0);
        std::fs::write(h.base.join("ps.fails"), "").unwrap();
        let jobs = two_linux_jobs();
        let e = format!(
            "{:#}",
            run_jobs_with(&h.root, &h.programs, &jobs).unwrap_err()
        );
        for j in &jobs {
            assert!(e.contains(j.name), "{e}");
        }
        assert_eq!(h.events(), ["ps held", "sweep"]);
        let e = format!(
            "{:#}",
            refuse_running_writers(&h.programs.docker).unwrap_err()
        );
        assert!(e.contains("Cannot connect to the Docker daemon"), "{e}");
    }

    /// `reap.py root` answering anything but an existing absolute directory fails the run: a
    /// relative answer would put the lock under each checkout's own working directory, one lock
    /// per clone.
    #[cfg(unix)]
    #[test]
    fn a_blank_or_relative_scratch_root_answer_fails_the_run() {
        let h = FakeHost::new(0);
        let answer = h.base.join("root.answer");
        // Asked directly, so a missing check cannot take a lock in this process's own directory.
        for bad in ["", ".", "src", "rel/dir"] {
            std::fs::write(&answer, bad).unwrap();
            let e = format!(
                "{:#}",
                target_lock_dir(&h.programs.python, &h.root).unwrap_err()
            );
            assert!(
                e.contains("not an existing absolute directory"),
                "{bad:?}: {e}"
            );
        }
        let jobs = two_linux_jobs();
        for bad in ["rel/does-not-exist", "/does/not/exist"] {
            std::fs::write(&answer, bad).unwrap();
            // Absent before the first run; each run is judged on its own events.
            let _ = std::fs::remove_file(&h.events);
            let e = format!(
                "{:#}",
                run_jobs_with(&h.root, &h.programs, &jobs).unwrap_err()
            );
            assert!(
                e.contains("not an existing absolute directory"),
                "{bad:?}: {e}"
            );
            assert_eq!(h.events(), ["sweep"], "{bad:?}");
        }
    }

    /// The declared wait reaches the run: a held lock fails it after the declared seconds, naming
    /// them, and nothing touches the volume.
    #[cfg(unix)]
    #[test]
    fn a_declared_lock_wait_bounds_the_run() {
        let mut h = FakeHost::new(0);
        h.programs.env = Box::new(|k| (k == LOCK_WAIT_ENV).then(|| "1".to_owned()));
        let other = lock_target_volume(h.lock.parent().unwrap(), None).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let run = std::thread::spawn(move || {
            let start = Instant::now();
            let r = run_jobs_with(&h.root, &h.programs, &two_linux_jobs())
                .map_err(|e| format!("{e:#}"));
            tx.send((r, start.elapsed(), h.events())).unwrap();
        });
        let got = rx.recv_timeout(Duration::from_secs(20));
        drop(other);
        let (r, took, events) = got.expect("the declared 1s wait did not bound the run");
        // The host's folder goes when the thread drops it; the process must not end first.
        run.join().unwrap();
        let e = r.unwrap_err();
        assert!(
            e.contains("still holds") && e.contains(&format!("{LOCK_WAIT_ENV}=1s")),
            "{e}"
        );
        assert!(took >= Duration::from_secs(1), "gave up after {took:?}");
        // The declared second, a few polls, and the fake programs around it: a wait honoured
        // late by any multiple overruns this.
        assert!(
            took < Duration::from_secs(3),
            "overran the declared 1s: {took:?}"
        );
        assert_eq!(events, ["sweep"]);
    }

    /// The declared container architecture and cargo job count reach every job act runs; with
    /// neither declared, act gets the native architecture and the count Docker's memory gives.
    #[cfg(unix)]
    #[test]
    fn declared_arch_and_build_jobs_reach_every_act_job() {
        const ARCH: &str = "linux/riscv64";
        assert_ne!(
            native_arch(),
            ARCH,
            "the declared arch must differ from the default"
        );
        let jobs = two_linux_jobs();
        let run = |env: Declarations| {
            let mut h = FakeHost::new(0);
            h.programs.env = env;
            run_jobs_with(&h.root, &h.programs, &jobs).unwrap();
            let argvs = h.act_argvs();
            assert_eq!(argvs.len(), jobs.len(), "{argvs:?}");
            argvs
        };
        let after = |argv: &[String], flag: &str| {
            let i = argv.iter().position(|a| a == flag);
            i.and_then(|i| argv.get(i + 1)).cloned()
        };
        let cargo_jobs = |argv: &[String]| -> Vec<String> {
            argv.iter()
                .enumerate()
                .filter(|(_, a)| a.starts_with("CARGO_BUILD_JOBS"))
                .map(|(i, a)| {
                    assert_eq!(argv[i - 1], "--env", "{argv:?}");
                    a.clone()
                })
                .collect()
        };

        let declared = run(Box::new(|k| match k {
            ARCH_ENV => Some(ARCH.to_owned()),
            BUILD_JOBS_ENV => Some("2".to_owned()),
            _ => None,
        }));
        for argv in &declared {
            assert_eq!(
                after(argv, "--container-architecture").as_deref(),
                Some(ARCH),
                "{argv:?}"
            );
            assert_eq!(cargo_jobs(argv), ["CARGO_BUILD_JOBS=2"], "{argv:?}");
        }

        // The fake `docker info` answers 8 GiB.
        let undeclared = run(Box::new(|_| None));
        for argv in &undeclared {
            assert_eq!(
                after(argv, "--container-architecture").as_deref(),
                Some(native_arch()),
                "{argv:?}"
            );
            assert_eq!(cargo_jobs(argv), ["CARGO_BUILD_JOBS=4"], "{argv:?}");
        }
    }

    /// A malformed declaration fails the run before anything runs, naming the setting.
    #[cfg(unix)]
    #[test]
    fn a_malformed_lock_wait_fails_the_run_before_anything_runs() {
        let mut h = FakeHost::new(0);
        h.programs.env = Box::new(|k| (k == LOCK_WAIT_ENV).then(|| "ten".to_owned()));
        let e = format!(
            "{:#}",
            run_jobs_with(&h.root, &h.programs, &two_linux_jobs()).unwrap_err()
        );
        assert!(e.contains(LOCK_WAIT_ENV), "{e}");
        assert_eq!(h.events(), Vec::<String>::new());
    }

    /// Production reads declarations from the process environment.
    #[test]
    fn declarations_come_from_the_process_environment() {
        let env = Programs::on_path(Runner::Standalone).env;
        assert!(std::env::var("PATH").is_ok());
        assert_eq!(env("PATH"), std::env::var("PATH").ok());
    }

    #[cfg(unix)]
    const KILL_PROBE_ENV: &str = "XTASK_ACT_KILL_PROBE_DIR";

    /// The xtask [`a_killed_run_frees_the_lock_with_act_and_its_orphan_fails_the_next_run`] runs
    /// and then kills: a real run through [`run_jobs_with`] whose act behaves as a real act does.
    /// It starts a stand-in job container (a detached process holding neither the lock nor a
    /// pipe), stays quiet until told to go, then logs a line every 50ms, as act does while a step
    /// runs.
    #[cfg(unix)]
    #[test]
    #[ignore = "run and killed only by a_killed_run_frees_the_lock_with_act_and_its_orphan_fails_the_next_run"]
    fn kill_probe_xtask() {
        let Ok(dir) = std::env::var(KILL_PROBE_ENV) else {
            return;
        };
        let base = PathBuf::from(dir);
        let b = base.display();
        let h = FakeHost::at(
            &base,
            0,
            &format!(
                "sleep 120 </dev/null >/dev/null 2>&1 &\n\
                 echo \"$! act-orphan-job\" > '{b}/ctr'\n\
                 echo $$ > '{b}/act.pid.part'\nmv '{b}/act.pid.part' '{b}/act.pid'\n\
                 while [ ! -e '{b}/go' ]; do sleep 0.05; done\n\
                 while :; do echo '[ci/job] | step output'; sleep 0.05; done"
            ),
        );
        // The verdict is never read: this process is killed while the job runs.
        let _ = run_jobs_with(&h.root, &h.programs, &two_linux_jobs()[..1]);
    }

    /// SIGKILL to xtask alone, the case no handler can clean up after, with an act that behaves
    /// like the real one. While act lives it holds the lock, so no run starts beside it. Once it
    /// logs into its dead pipe it dies and the lock goes free, but its job container runs on:
    /// the next run must fail closed, naming the exact command, before it cleans or builds. Once
    /// the container is gone, runs pass again.
    #[cfg(unix)]
    #[test]
    fn a_killed_run_frees_the_lock_with_act_and_its_orphan_fails_the_next_run() {
        let d = tempfile::tempdir().unwrap();
        let mut xtask = Command::new(std::env::current_exe().unwrap())
            .args([
                "act::tests::kill_probe_xtask",
                "--exact",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(KILL_PROBE_ENV, d.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid_file = d.path().join("act.pid");
        let deadline = Instant::now() + Duration::from_secs(60);
        while !pid_file.exists() {
            if let Some(s) = xtask.try_wait().unwrap() {
                panic!("the xtask exited {s} before its act job started");
            }
            assert!(Instant::now() < deadline, "the act job never started");
            std::thread::sleep(Duration::from_millis(20));
        }
        let act = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .to_owned();
        let alive = |pid: &str| {
            Command::new("kill")
                .args(["-0", pid])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        };
        let ctr = std::fs::read_to_string(d.path().join("ctr"))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned();
        let lock = d.path().join("scratch").join(TARGET_LOCK);
        let wait_gone = |pid: &str| {
            let until = Instant::now() + Duration::from_secs(10);
            while alive(pid) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
            !alive(pid)
        };

        let while_running = probe_lock(&lock);
        xtask.kill().unwrap();
        xtask.wait().unwrap();
        let act_outlived = alive(&act);
        let while_act_lives = probe_lock(&lock);
        std::fs::write(d.path().join("go"), "").unwrap();
        let act_died_logging = wait_gone(&act);
        let after_act = probe_lock(&lock);
        let orphan_runs = alive(&ctr);

        let jobs = &two_linux_jobs()[..1];
        let next = FakeHost::at(d.path(), 0, &format!("echo '{CHECK_VERDICT} PASS'"));
        // Absent when the killed run recorded nothing; each run is judged on its own events.
        let _ = std::fs::remove_file(&next.events);
        let refused = run_jobs_with(&next.root, &next.programs, jobs).map_err(|e| format!("{e:#}"));
        let refused_events = next.events();

        Command::new("kill").arg(&ctr).status().unwrap();
        let orphan_removed = wait_gone(&ctr);
        let _ = std::fs::remove_file(&next.events);
        let after_removal = run_jobs_with(&next.root, &next.programs, jobs);
        let after_removal_events = next.events();

        for pid in [&act, &ctr] {
            Command::new("kill")
                .args(["-9", pid])
                .stderr(Stdio::null())
                .status()
                .unwrap();
            assert!(wait_gone(pid), "stand-in {pid} survived kill -9");
        }
        assert_eq!(
            while_running, "held",
            "the run must hold the lock while its job runs"
        );
        assert!(
            act_outlived,
            "act must outlive the killed xtask to prove anything"
        );
        assert_eq!(
            while_act_lives, "held",
            "act outlived the killed xtask with the lock free, so a run could start beside it"
        );
        assert!(
            act_died_logging,
            "act must die at its first line into the dead pipe, as act does"
        );
        assert_eq!(after_act, "free", "the lock goes when act does");
        assert!(
            orphan_runs,
            "the job container must outlive act, as a real one does"
        );
        let e = refused.expect_err("a run beside a killed run's container must fail");
        assert!(
            e.lines().any(|l| l == "docker rm -f act-orphan-job"),
            "the refusal must end with the exact command: {e}"
        );
        assert_eq!(
            refused_events,
            ["ps held", "sweep"],
            "nothing may touch the volume"
        );
        assert!(orphan_removed);
        after_removal.expect("with the orphan gone, the run must pass");
        assert!(
            after_removal_events.contains(&format!("act held stdin-lock {}", jobs[0].name)),
            "{after_removal_events:?}"
        );
    }

    /// A second act run waits, within the declared wait, for the first rather than building into
    /// the volume beside it.
    #[test]
    fn a_second_run_waits_for_the_lock() {
        let d = tempfile::tempdir().unwrap();
        let first = lock_target_volume(d.path(), None).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let dir = d.path().to_path_buf();
        let t = std::thread::spawn(move || {
            let _second = lock_target_volume(&dir, Some(Duration::from_secs(30))).unwrap();
            tx.send(()).unwrap();
        });
        assert!(
            rx.recv_timeout(Duration::from_millis(300)).is_err(),
            "the second run took the lock while the first held it"
        );
        drop(first);
        rx.recv_timeout(Duration::from_secs(10))
            .expect("the second run never got the lock after the first let go");
        t.join().unwrap();
    }

    /// A lock still held when the declared wait runs out fails loudly, naming the declaration;
    /// with none declared it fails at once rather than waiting unbounded.
    #[test]
    fn a_held_lock_fails_after_the_declared_wait_and_at_once_when_none_is_declared() {
        let d = tempfile::tempdir().unwrap();
        let _first = lock_target_volume(d.path(), None).unwrap();

        let start = Instant::now();
        let e = format!(
            "{:#}",
            lock_target_volume(d.path(), Some(Duration::from_secs(1))).unwrap_err()
        );
        let took = start.elapsed();
        assert!(
            e.contains(LOCK_WAIT_ENV) && e.contains("still holds"),
            "{e}"
        );
        assert!(took >= Duration::from_secs(1), "gave up after {took:?}");
        assert!(took < Duration::from_secs(2), "overran the wait: {took:?}");

        let start = Instant::now();
        let e = format!("{:#}", lock_target_volume(d.path(), None).unwrap_err());
        assert!(
            e.contains(LOCK_WAIT_ENV) && e.contains("no wait is declared"),
            "{e}"
        );
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "waited undeclared"
        );
    }

    /// An I/O error from `flock` is not "someone else holds it": the run fails, never proceeds
    /// unlocked and never waits it out.
    #[test]
    fn a_lock_error_fails_the_run_rather_than_running_unlocked() {
        let calls = std::cell::Cell::new(0);
        let e = acquire(
            || {
                calls.set(calls.get() + 1);
                Err(std::fs::TryLockError::Error(std::io::Error::other(
                    "no locks on this filesystem",
                )))
            },
            Some(Duration::from_secs(30)),
            "the lock",
        )
        .unwrap_err();
        assert!(
            format!("{e:#}").contains("no locks on this filesystem"),
            "{e:#}"
        );
        assert_eq!(calls.get(), 1, "an error must not be retried as a wait");

        let tries = std::cell::Cell::new(0);
        acquire(
            || {
                tries.set(tries.get() + 1);
                if tries.get() < 3 {
                    Err(std::fs::TryLockError::WouldBlock)
                } else {
                    Ok(())
                }
            },
            Some(Duration::from_secs(30)),
            "the lock",
        )
        .unwrap();
        assert_eq!(tries.get(), 3);
    }

    /// The declared wait is the limit, not a floor: attempts stop once it is spent. Counted
    /// rather than timed, because a loaded host only ever makes a sleep longer, so fewer attempts.
    #[test]
    fn a_held_lock_is_tried_no_longer_than_the_declared_wait() {
        let limit = Duration::from_secs(1);
        let tries = std::cell::Cell::new(0u32);
        let start = Instant::now();
        acquire(
            || {
                tries.set(tries.get() + 1);
                Err(std::fs::TryLockError::WouldBlock)
            },
            Some(limit),
            "the lock",
        )
        .unwrap_err();
        assert!(
            start.elapsed() >= limit,
            "gave up after {:?}",
            start.elapsed()
        );
        let most = (limit.as_millis() / LOCK_POLL.as_millis()) as u32 + 2;
        assert!(
            tries.get() <= most,
            "{} attempts over a declared {limit:?} polled every {LOCK_POLL:?}",
            tries.get()
        );
    }

    /// The same arm, from the real OS: macOS refuses `flock` on a pipe with `ENOTSUP`.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_real_flock_error_fails_the_run() {
        let (r, _w) = std::io::pipe().unwrap();
        let f = std::fs::File::from(std::os::fd::OwnedFd::from(r));
        let e = acquire(|| f.try_lock(), Some(Duration::from_secs(30)), "a pipe").unwrap_err();
        assert!(format!("{e:#}").contains("locking a pipe"), "{e:#}");
    }

    #[test]
    fn the_lock_wait_is_a_declared_whole_number_of_seconds() {
        assert_eq!(lock_wait(None).unwrap(), None);
        assert_eq!(lock_wait(Some("  ")).unwrap(), None);
        assert_eq!(lock_wait(Some("0")).unwrap(), Some(Duration::ZERO));
        assert_eq!(
            lock_wait(Some(" 900 ")).unwrap(),
            Some(Duration::from_secs(900))
        );
        for bad in ["-1", "1.5", "ten", "5s"] {
            let e = lock_wait(Some(bad)).unwrap_err().to_string();
            assert!(e.contains(LOCK_WAIT_ENV), "{bad}: {e}");
        }
    }

    /// The false green, reproduced with a real cargo, and closed by [`claim`] over the real
    /// listing and selection: two checkouts of one crate share a target dir, the second's code is
    /// WRONG and its files are older than the first's build. Cargo reuses the first's build and
    /// the wrong code passes; once the second checkout claims the dir the same command compiles it
    /// and fails, while the dependency standing in for a registry crate is still reused. The
    /// reused checkout's next run reuses its own build, and still rebuilds what it changes.
    #[test]
    fn another_checkouts_build_of_our_crate_cannot_pass_a_job() {
        let p = CargoProbe::new();
        // The wrong code is the reused pre-push checkout's, with a push holding it: the one
        // checkout that ever reuses, so the one whose record another checkout could exploit.
        let push = crate::prepush::ReusedCheckout::take(&p.scratch())
            .unwrap()
            .unwrap();
        let wrong = p.checkout(&push.path(), 2, Some(CargoProbe::past()));
        let right = p.checkout(&p.dir("a"), 1, None);

        assert_eq!(p.claim_for(&right), Claim::Purged(0));
        let (ok, out) = p.cargo_test(&right);
        assert!(ok, "the right checkout must pass: {out}");
        let (ok, out) = p.cargo_test(&wrong);
        assert!(
            ok,
            "PRECONDITION: cargo no longer reuses another checkout's build by mtime, so this test \
             no longer reproduces the hazard; re-judge the claim: {out}"
        );

        // Another checkout: the right one's build of ours must go before the wrong one builds.
        assert!(
            matches!(p.claim_for(&wrong), Claim::Cleaned(n) if n > 0),
            "the wrong checkout was handed the right one's build"
        );
        let (ok, out) = p.cargo_test(&wrong);
        assert!(
            !ok,
            "the wrong checkout passed on another checkout's build: {out}"
        );
        assert!(out.contains("left: 2"), "{out}");
        assert!(out.contains("Compiling probe"), "{out}");
        assert!(
            out.contains("Fresh cached"),
            "the dependency must be reused: {out}"
        );

        // The same checkout again: its own build is reused, and a change it makes is rebuilt.
        assert_eq!(p.claim_for(&wrong), Claim::Reused);
        let (_, out) = p.cargo_test(&wrong);
        assert!(out.contains("Fresh probe"), "{out}");
        p.write_lib(&wrong, 1, None);
        assert_eq!(p.claim_for(&wrong), Claim::Reused);
        let (ok, out) = p.cargo_test(&wrong);
        assert!(ok, "the fixed code must pass: {out}");
        assert!(out.contains("Compiling probe"), "{out}");
        assert!(out.contains("Fresh cached"), "{out}");

        // And back: the first checkout never runs on the second one's build, and leaves the
        // reused checkout no record to trust its own build by.
        assert!(matches!(p.claim_for(&right), Claim::Purged(n) if n > 0));
        let (_, out) = p.cargo_test(&right);
        assert!(out.contains("Compiling probe"), "{out}");
        assert!(matches!(p.claim_for(&wrong), Claim::Cleaned(n) if n > 0));
        drop(push);
    }

    /// The hazard a checkout meets from ITSELF: act copies the tree when the job starts, but cargo
    /// stamps a crate's build when that crate's compile starts, which is later. An edit landing
    /// between the two is older than a build of the code from before it, so cargo judges the
    /// edited file fresh and reuses the old build. A working tree is edited while jobs run, so
    /// every run from one purges our crates, its own included.
    #[test]
    fn a_working_tree_edited_after_the_act_copy_never_passes_on_its_own_stale_build() {
        let p = CargoProbe::new();
        let lane = p.checkout(&p.dir("lane"), 1, None);
        assert_eq!(p.claim_for(&lane), Claim::Purged(0));
        let (ok, out) = p.cargo_test(&lane);
        assert!(ok, "the unedited tree must pass: {out}");

        // Wrong code, stamped older than the build: the edit made during the last run.
        p.write_lib(&lane, 2, Some(CargoProbe::past()));
        let (ok, out) = p.cargo_test(&lane);
        assert!(
            ok,
            "PRECONDITION: cargo no longer reuses a build newer than an edited file, so this test \
             no longer reproduces the hazard; re-judge the claim: {out}"
        );

        assert!(matches!(p.claim_for(&lane), Claim::Purged(n) if n > 0));
        let (ok, out) = p.cargo_test(&lane);
        assert!(
            !ok,
            "a working tree passed on its own build from before an edit: {out}"
        );
        assert!(out.contains("left: 2"), "{out}");
        assert!(out.contains("Compiling probe"), "{out}");
    }

    /// A crate `probe` over a path dependency `cached` that stands in for a registry crate, built
    /// by a real cargo into ONE target dir every checkout shares, as the act volume is shared.
    /// `is_one` passes only when `v()` is 1. The owner record is a file standing in for the one
    /// in the volume.
    struct CargoProbe {
        d: tempfile::TempDir,
        target: PathBuf,
        record: PathBuf,
    }

    impl CargoProbe {
        fn new() -> Self {
            let d = tempfile::tempdir().unwrap();
            let target = d.path().join("shared-target");
            std::fs::create_dir_all(&target).unwrap();
            let record = d.path().join("owner");
            CargoProbe { d, target, record }
        }

        fn past() -> std::time::SystemTime {
            std::time::SystemTime::now() - Duration::from_secs(3600)
        }

        fn dir(&self, name: &str) -> PathBuf {
            self.d.path().join(name)
        }

        fn write(p: &Path, body: &str, age: Option<std::time::SystemTime>) {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
            if let Some(t) = age {
                std::fs::File::options()
                    .write(true)
                    .open(p)
                    .unwrap()
                    .set_modified(t)
                    .unwrap();
            }
        }

        fn write_lib(&self, root: &Path, value: u32, age: Option<std::time::SystemTime>) {
            Self::write(
                &root.join("src/lib.rs"),
                &format!(
                    "pub fn v() -> u32 {{ cached::zero() + {value} }}\n\
                     #[test]\nfn is_one() {{ assert_eq!(v(), 1); }}\n"
                ),
                age,
            );
        }

        fn checkout(&self, root: &Path, value: u32, age: Option<std::time::SystemTime>) -> PathBuf {
            Self::write(
                &root.join("Cargo.toml"),
                "[package]\nname = \"probe\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n\
                 [dependencies]\ncached = { path = \"cached\" }\n\n[workspace]\n",
                age,
            );
            self.write_lib(root, value, age);
            Self::write(
                &root.join("cached/Cargo.toml"),
                "[package]\nname = \"cached\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
                age,
            );
            Self::write(
                &root.join("cached/src/lib.rs"),
                "pub fn zero() -> u32 { 0 }\n",
                age,
            );
            root.to_path_buf()
        }

        /// Whether `cargo test` passed, and everything it printed.
        fn cargo_test(&self, root: &Path) -> (bool, String) {
            // Colour off: CI declares `CARGO_TERM_COLOR=always`, which splits "Compiling probe"
            // with escape codes and hides the words this test reads.
            let o = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned()))
                .args([
                    "test",
                    "--offline",
                    "-v",
                    "--color",
                    "never",
                    "--target-dir",
                ])
                .arg(&self.target)
                .current_dir(root)
                .env_remove("CARGO_TARGET_DIR")
                .output()
                .unwrap();
            (
                o.status.success(),
                format!(
                    "{}{}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                ),
            )
        }

        /// The scratch root the reused pre-push checkout lives under.
        fn scratch(&self) -> PathBuf {
            self.dir("scratch")
        }

        /// The production decision over the real listing and selection.
        fn claim_for(&self, root: &Path) -> Claim {
            let owner = std::fs::read_to_string(&self.record)
                .ok()
                .filter(|o| !o.is_empty());
            claim(
                owner.as_deref(),
                &checkout_key(root).unwrap(),
                crate::prepush::reused_checkout_in_use(&self.scratch(), root).unwrap(),
                || {
                    let listing = Command::new("find")
                        .args(unit_listing_args(self.target.to_str().unwrap()))
                        .output()?;
                    assert!(listing.status.success(), "{listing:?}");
                    let doomed = workspace_units(
                        &String::from_utf8_lossy(&listing.stdout),
                        &names(&["cached"]),
                    )?;
                    assert!(!doomed.iter().any(|p| p.contains("cached")), "{doomed:?}");
                    for p in &doomed {
                        let p = Path::new(p);
                        if p.is_dir() {
                            std::fs::remove_dir_all(p)?;
                        } else {
                            std::fs::remove_file(p)?;
                        }
                    }
                    Ok(doomed.len())
                },
                |h| Ok(std::fs::write(&self.record, h.unwrap_or(""))?),
            )
            .unwrap()
        }
    }
}
