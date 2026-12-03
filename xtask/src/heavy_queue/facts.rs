//! The production [`FactsReader`]: what the submit check and the dispatch recheck need, read from
//! the repository's git metadata, the request's checkout and the service's own state folder. It
//! starts no process, opens every file without blocking and reads only regular files of bounded
//! size, so a read just before a run takes a slot stays short. The service makes it with its lock
//! let go.
//!
//! Worktrees: only the operator names a trusted root. Those are the main checkout and the
//! repository's common git folder: the main checkout's `.git` when it is a folder, or, when it is a
//! file (a bare repository whose worktree the main checkout is), the config's `git_common_dir`,
//! without which a bare layout registers nothing. These roots are canonicalized once per read and
//! kept in both spellings. A lane is known by its own folder: no config names it. The request's
//! checkout becomes a root of the read only when git metadata names it, compared in memory: an
//! admin folder in the common folder's `worktrees` names the checkout's `.git` in its `gitdir`
//! (relative to the admin folder when not absolute), and no admin folder that does not names a
//! checkout of the same folder name ([`named_lane`]). Until then the requested path is never
//! looked up. Then the requested path must resolve to itself: its canonical path is that spelling,
//! compared by components. A path through a link, which a writer with the service user's rights
//! could point at another lane, registers nothing, and the request gets the one reason an unbound
//! checkout gets. Last, a second read of the registrations confirms that the checkout's `.git`
//! file names that admin folder back. A stale entry, a removed worktree, a copied `.git` file or a
//! pointer to any other folder names none, and nothing a pointer names outside the roots is
//! looked up. The main checkout counts too, as `git worktree list` names it; in the bare layout it
//! must itself be confirmed so, and its admin folder's `commondir` must name the common folder.
//! No other checkout's `.git` or run inputs are read: only the request's own.
//!
//! The held root: once the requested path resolves to itself, the read opens that folder once as
//! a directory handle, checks the path the system holds for the handle is the canonical path
//! ([`open_root`]), and takes the folder's device and inode from that same handle (fstat(2)), never
//! from a separate look at the path. Every later read under that checkout in the same read walks
//! from that retained handle and never reopens the path: the registration read of its `.git` and
//! its run inputs (the gate marker, the cargo config chain, the configs between the working
//! directory and the checkout, the toolchain files). An open of the folder the system refuses for
//! lack of resources refuses the whole scan as unavailable, as resolution does; any other failed
//! open unbinds the checkout.
//!
//! The checkout's `.git` is its own evidence. A read of it refused by a read budget (more nested
//! folders than one walk holds open, more symbolic links than one read follows, more bytes than one
//! read takes) or by any other refusal of that one file, save a lack of system resources, leaves
//! the checkout unproven: it is not registered, so the request is refused as a missing
//! registration is, and only its denial's operator detail names which refusal it was. A missing
//! `.git`, or one that names no admin folder or another one, is plainly not registered, with no
//! diagnostic. What every request shares (the common folder, its `worktrees` listing and its
//! bounds, an admin folder's `gitdir` and `commondir`, the recheck of the held folders, and the
//! bare layout's main checkout) still refuses the whole scan when it cannot be trusted. So does a
//! read of the checkout's `.git` that the system refuses for lack of resources (`EMFILE`,
//! `ENFILE`, `ENOMEM`): that says nothing about the checkout, so the scan is reported
//! unavailable. The same holds one step earlier, when resolving the requested path meets a lack of
//! resources: every well-formed request gets the fixed reason, with an operator detail naming that
//! path and the error. Any other failure to resolve the path (`ENOENT`, `EACCES`, a `..` part)
//! unbinds the checkout, and only its denial's detail names the cause. In the bare layout, main's
//! own `.git` left unproven by any refusal refuses the whole scan, since main's registration is
//! every lane's evidence.
//!
//! Limit: the metadata files inside the authorized roots are mutable inputs owned by the same
//! user as the service. A writer with that user's rights can register any folder as a worktree,
//! and so as a lane, or unregister one; no folder counts without git metadata that names it.
//!
//! The run: the reader names its one working directory, the canonical checkout or, for a
//! `playwright` or `knip` run, its `app` folder, or for a `vitest` run, the `app` or `mobile`
//! folder it names ([`run_cwd`]), and its one
//! environment ([`JobEnv`]): the allow-listed keys of the service's env, `PATH` from config, an
//! owned `CARGO_HOME` and `HOME` under the service's `state_dir`, and `CARGO_NET_OFFLINE=true`.
//! Everything below is read against exactly that directory and that environment, and the service
//! starts the run with them. The operator's home and Cargo home are never read: only the service's
//! env keys a run gets, and the one jobs key the check refuses, are read from its env, by name,
//! and the run's own folders must not exist yet, since the service makes them fresh at admission.
//!
//! Under `run_env = "operator"` the run's environment holds the service's own `HOME`, and when it
//! has them its `CARGO_HOME`, `RUSTUP_HOME` and `TMPDIR`, and no `CARGO_NET_OFFLINE`: nothing is
//! sealed. The reader then takes those keys from the service's env too, and reads the config files
//! of the Cargo home the run really uses ([`check_operator_cargo_home`]) in place of proving the
//! owned one empty. It reads nothing else there and nothing else of the operator's home. The run's
//! owned folders are still named and must still not exist yet.
//!
//! Jobs and build folder: cargo run in a checkout reads its `.cargo/config.toml`, and the tracked
//! one includes `../.hylla/cargo-build.toml` (relative to `.cargo`), which the worktree hook writes
//! with `[build] target-dir` and `jobs`. Cargo ranks the including file's own keys over an
//! included file's and a later include over an earlier one, and reads `.cargo/config` instead when
//! it exists. So the cap and the folder are taken from `.hylla/cargo-build.toml` only when the
//! chain is exactly that: no `.cargo/config`, a `.cargo/config.toml` that includes that one file
//! and nothing else and sets neither `build.jobs` nor `build.target-dir` itself, and an included
//! file that holds only those two keys. The checkout's config may hold only `include`, `[build]`
//! and the one reviewed alias `xtask`: an `[env]` table could hand `CARGO_BUILD_JOBS` to every
//! cargo an `xtask` run starts, and an alias for `clippy`, `fmt`, `nextest` or `xtask`, which
//! are no cargo built-ins, could replace the admitted subcommand with one that sets its own jobs.
//!
//! Config files in folders above the run's working directory rank below the checkout's own, so
//! neither key can come from them; but cargo merges their aliases and `[env]` too. Those in a
//! folder between the working directory and the checkout are read, and one that aliases an
//! admitted subcommand, sets `CARGO_BUILD_JOBS` in `[env]` or includes a file the reader does not
//! follow proves no cap. Those above the checkout are never read, not even looked for: the
//! checkouts sit below the operator's home, so a folder there may hold the operator's Cargo home,
//! and cargo reads every one of them for a run in the checkout whatever `CARGO_HOME` says. That is
//! one more reason no repository job is qualified here: a reader that qualifies one must start its
//! run where no folder above it can be the operator's. The run's owned `CARGO_HOME` must hold no
//! config file at all. Under `run_env = "operator"` the folders above the checkout are still never
//! read. Their `build.jobs` and `target-dir` rank below the checkout's own, but an alias or an
//! `[env]` there reaches the run unproven, as it does for a plain `cargo xtask heavy-run`. So an
//! `[env] CARGO_BUILD_JOBS` there reaches every process cargo starts for the run, and a cargo that
//! such a process starts in turn (`cargo xtask` is `cargo run`) takes it over the checkout's cap:
//! there the admitted jobs cap is not proven. This includes `.cargo` in the operator's home when
//! the checkout lies below it and `CARGO_HOME` names another folder.
//!
//! Rustup picks the cargo that runs from a toolchain file in the checkout, when the configured
//! cargo is its proxy. So the checkout's `rust-toolchain` and `rust-toolchain.toml` must match the
//! main checkout's byte for byte, either present in both or absent in both. Under
//! `run_env = "operator"` rustup also reads the run's `RUSTUP_HOME`, whose `settings.toml` may hold
//! a directory override that ranks above those files. The reader never reads it, so there the
//! toolchain that runs is not proven.
//!
//! Any other shape, or a file that cannot be read or parsed, proves no cap, and the reason says
//! which, naming the file by its path inside the checkout. A parse error is reported by its file,
//! line and column only: a parser's own message quotes the source line, and the reason reaches the
//! requester and the audit log.
//!
//! Every file is read only from the folder it is authorized under ([`Root`]): the checkout's
//! files from the checkout, the main checkout's from the main checkout, a worktree admin folder's
//! `gitdir` and `commondir` from the handle on the common git folder's `worktrees` that was
//! listed, never by path (a link at either is refused unread), and a worktree's `.git` file from
//! that worktree. Any other path is walked one name at a time from an open handle on that folder, and a symbolic link is
//! resolved from its own text, so in a tree that stays still, a link that leads out of the folder
//! is refused before anything outside is opened or looked up. The opened handle's own path is
//! checked too, and a file with a second name is refused, so neither a symbolic nor a hard link
//! leads out of that folder, and no line of the file it leads to reaches a reason. A check that
//! only asks whether something stands at a path in the checkout (the gate marker, `.cargo/config`,
//! a config file between the working directory and the checkout) walks the same way and opens
//! nothing: a folder on the way linked out of the checkout, or a link at the name whose target
//! leads out, gets the same fixed refusal, whether anything lies outside or not. The checkout's
//! files are read only once git names the checkout a worktree. An input outside the checkout that
//! the reader cannot read, or a run's owned folder it cannot prove fresh, reaches only the
//! operator's audit log, since its path lies outside the checkout; the requester hears a fixed
//! reason.
//!
//! Build folder: the requester's `.hylla/cargo-build.toml` names the `target-dir`, so that path is
//! never looked up as written. It is compared in memory with the checkout's own build folder on
//! each build volume the operator assigns (the config's `build_volumes`, or its `disk` alone),
//! `hylla-build-<checkout folder name>`, named by the check's own definition. Only the one that
//! matches is looked at, walked from its own build volume the same way and never followed: a
//! folder there is the own folder; a link there stands for the path its own text names, which the
//! check refuses, with nothing looked up at its target.
//! Any other path is refused as not this worktree's own, with nothing looked up there. A build
//! volume that cannot be resolved reaches only the operator's audit log.
//!
//! Limits of every walk: they hold for a tree that stays still. Each root (the checkout, the main
//! checkout, the common git folder, the build volume) is opened by its path, so a folder above it
//! swapped for a link in that moment opens an outside folder before the handle check refuses it. A
//! holder's checkout is opened by its path once per read too, under the same check, and so is the
//! folder above it, its parent, which the read keeps as a second handle with the checkout's last
//! name; it is never looked up by path again in that read. A failed open of the parent counts as a
//! failed open of the checkout: a lack of resources makes the scan unavailable, any other failure
//! unbinds that holder alone. A held checkout moved after that open is still read from the folder
//! its handle holds, never from whatever now stands at its path: the handle proves continuity with
//! the folder opened, not that the folder is still where the operator named it. So, last, once the
//! requesting holder's run inputs have all been read from its handle, the read checks that handle
//! once more: the path the system holds for it (`F_GETPATH`) must equal the holder's canonical
//! path, compared by components, and its device and inode (fstat(2)) must be those taken when it
//! was opened (both come from fstat(2) on the same handle, so that comparison fails only for an
//! injected identity). Then the checkout's name is looked at in the held parent without following a
//! link (`fstatat(2)` with `AT_SYMLINK_NOFOLLOW`): it must be a folder with the device and inode
//! taken when the checkout was opened. That look does not depend on what `F_GETPATH` reports, so a
//! folder removed or moved away and another folder or a link put at its name is refused even if the
//! system still reports the old path for the held handle. The look covers the last name only: a
//! folder above the parent swapped away leaves the held parent holding the original name, and that
//! case is refused by the `F_GETPATH` comparison on the held checkout. The entry is only looked at,
//! never opened, read or adopted. When anything differs, nothing stands at the name, or it cannot
//! be read, the requester is refused as an unbound checkout is, with no usable job, and an operator
//! detail naming the requested path and, when it is known, where the held folder now stands; the
//! requester's reason names only the checkout as the request wrote it. A lack of system resources
//! at either look makes the scan unavailable, as elsewhere. That check is evidence for its own
//! moment only: it does not bind a later process start to the folder checked, since a writer with
//! the service user's rights can move the folder just after it. A run that must hold against such a
//! writer would have to start in the verified folder itself (from its handle, for example by
//! `fchdir(2)`), which this reader does not give: sealed, no repository job starts here; under
//! `run_env = "operator"` a repository job starts by the checkout's path, which keeps honest agents
//! in order and does not defend against a hostile process of the service's user. Nothing here
//! proves who the requester is. A folder the walk already holds, renamed out of its root by a
//! writer with the service user's rights, lets the next names be looked up there. And everything
//! inside the roots is a mutable input owned by that same user: such a writer may change it between
//! two looks.
//!
//! Worktree registrations: the admin files are read from the listed handle, which gives handle
//! continuity. After the reads, the `worktrees` handle and each admin handle read from are checked
//! once more: each must still lie inside the common git folder and be owned by the service's
//! effective user, as the common folder's handle must be when it is opened. That is authorization
//! at that moment. A rename inside the common folder is allowed; a handle that has left it, or a
//! place or owner that cannot be read, refuses admission. The folder now standing at the old path
//! is never used in its place. This recheck is no proof against concurrent mutation: a writer with
//! the service user's rights can move a folder between the check and a later use. Live submissions
//! stay off for that reason too. Open limit: a checkout's own files have no owner check yet.
//!
//! Dependencies: sealed, a repository job is qualified only with separately provisioned, verified
//! read-only dependency inputs. None exist yet, so this reader marks every repository job
//! unqualified ([`NO_OFFLINE_INPUTS`]); nothing here fetches or copies dependencies. Under
//! `run_env = "operator"` a repository job is qualified: the run fetches what it needs into the
//! operator's own Cargo home, as a plain `cargo xtask heavy-run` does. A reader made
//! by [`GitFactsReader::fixture_job_only`] qualifies the request instead, for a service whose
//! runner is the fixture runner: that runner ignores the request's program and builds only its own
//! dependency-free package in its own folders, so no repository dependency and no checkout config
//! reaches the job.
//!
//! A checkout holding `.hylla/gate-checkout` is the gate's, which takes every core and is never a
//! queue job. Anything at that path marks it, a dangling link too, and a path that cannot be looked
//! at from the checkout, a link on the way out of it among them, marks it and denies the request
//! with the fixed reason.
//!
//! Nothing reachable from a live socket builds this reader: `heavy serve` refuses before any
//! service exists. Tests construct it, and so does `heavy serve-fixture` (`demo`), fixture-only,
//! for a private service with no socket over the worktree it makes itself.

use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use super::config::{Config, RunEnv};
use super::request::{
    AppProgram, BASE_ENV, Facts, JOBS_ENV, JobEnv, JobsCap, NO_OFFLINE_INPUTS, OPERATOR_ENV,
    Request, RunHome, UNREADABLE_ENTRY_MAX, app_program_bin, cut_to, own_build_folder, own_volume,
    run_cwd, toml_jobs,
};
use super::service::{FactsReader, effective_uid};
use crate::tauri_crates::{TAURI_MANIFESTS, sibling_target_dir};

/// The gate checkout's marker, relative to a checkout. The binary's `gate_checkout::MARKER` names
/// the same file; this library cannot reach the binary's modules.
pub const GATE_CHECKOUT: &str = ".hylla/gate-checkout";
/// The config file cargo reads in a checkout, relative to it.
const CARGO_CONFIG: &str = ".cargo/config.toml";
/// The older name cargo reads in place of [`CARGO_CONFIG`] when it exists.
const CARGO_CONFIG_LEGACY: &str = ".cargo/config";
/// The one include [`CARGO_CONFIG`] may make, as it writes it, relative to its own folder.
const BUILD_INCLUDE: &str = "../.hylla/cargo-build.toml";
/// The included file, relative to the checkout.
const CARGO_BUILD: &str = ".hylla/cargo-build.toml";
/// The top-level keys [`CARGO_CONFIG`] may hold.
const CHECKOUT_KEYS: [&str; 3] = ["include", "alias", "build"];
/// The one alias [`CARGO_CONFIG`] may define, as the repository tracks it.
const REVIEWED_ALIAS: (&str, &str) = ("xtask", "run --quiet --package xtask --");
/// The subcommands the allow-list admits that are no cargo built-ins, so an alias can replace them.
const ALIASABLE: [&str; 4] = ["clippy", "fmt", "nextest", "xtask"];
/// The top-level keys cargo defines for a config file. A reason names a key only when it is one
/// of these, so no word a config file holds reaches a reply, a notice or the audit log.
const CARGO_TOP_KEYS: [&str; 21] = [
    "alias",
    "build",
    "cache",
    "cargo-new",
    "credential-alias",
    "doc",
    "env",
    "future-incompat-report",
    "http",
    "include",
    "install",
    "net",
    "patch",
    "paths",
    "profile",
    "registries",
    "registry",
    "resolver",
    "source",
    "target",
    "term",
];
/// The `[build]` keys cargo defines, named in a reason as [`CARGO_TOP_KEYS`] are.
const CARGO_BUILD_KEYS: [&str; 14] = [
    "build-dir",
    "dep-info-basedir",
    "incremental",
    "jobs",
    "pipelining",
    "rustc",
    "rustc-wrapper",
    "rustc-workspace-wrapper",
    "rustdoc",
    "rustdocflags",
    "rustflags",
    "target",
    "target-dir",
    "warnings",
];
/// The files rustup reads to pick a toolchain, relative to a checkout.
const TOOLCHAIN_FILES: [&str; 2] = ["rust-toolchain", "rust-toolchain.toml"];
/// The most bytes the reader reads from one file: far above any real cargo config, toolchain file
/// or git pointer, and small enough that one read stays short.
const READ_MAX: u64 = 1 << 20;
/// Why a request's checkout has no facts read: it is none of the operator's checkouts, or git does
/// not register it.
const NO_WORKTREE: &str = "the checkout is no worktree git names";
/// What stands in a reason for an input outside the checkout the reader could not prove. Its
/// entry in `unreadable` denies first, so no requester hears this.
const OUTSIDE_UNPROVEN: &str = "an input outside the checkout is not proven";

/// Reads [`Facts`] from the main checkout at `main`, the request's checkout and the run's owned
/// folders.
#[derive(Debug, Clone)]
pub struct GitFactsReader {
    main: PathBuf,
    env: Option<Vec<(String, String)>>,
    job: JobKind,
}

/// Which job an admitted request leads to, which decides its dependency inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobKind {
    /// The request's own program in its checkout, which has no verified offline inputs.
    Repository,
    /// The fixture runner's own dependency-free job.
    Fixture,
}

impl GitFactsReader {
    /// A reader for the main checkout at `main`, taking the service's environment from this
    /// process at each read: only the keys a run gets and the jobs key the check refuses
    /// ([`service_env_keys`]).
    pub fn new(main: impl Into<PathBuf>) -> Self {
        Self {
            main: main.into(),
            env: None,
            job: JobKind::Repository,
        }
    }

    /// Qualifies every request whose other facts pass, for a service whose runner is the fixture
    /// runner, which starts no request's program and needs no dependency input. Never for a runner
    /// that starts the request's own program.
    pub fn fixture_job_only(mut self) -> Self {
        self.job = JobKind::Fixture;
        self
    }

    /// Takes `env` as the service's environment, with the same keys kept, so a test does not
    /// depend on its own.
    pub fn with_env(mut self, env: Vec<(String, String)>) -> Self {
        self.env = Some(env);
        self
    }

    /// The service's environment, only the keys [`service_env_keys`] names for `run_env`: each is
    /// read by name, and no other value is.
    fn service_env(&self, run_env: RunEnv) -> Vec<(String, String)> {
        // Under run_env = "operator" this reads the service's own home, Cargo home and rustup home.
        // MARK(run-service-runs-are-not-sealed-under-run-env-operator-2026-11-21): the operator's own home, Cargo home and network; nothing is sealed.
        match &self.env {
            Some(env) => env
                .iter()
                .filter(|(k, _)| service_env_keys(run_env).any(|key| key == k.as_str()))
                .cloned()
                .collect(),
            None => service_env_keys(run_env)
                .filter_map(|key| {
                    let value = std::env::var_os(key)?;
                    Some((key.to_string(), value.to_string_lossy().into_owned()))
                })
                .collect(),
        }
    }
}

/// The service's env keys the reader takes for `run_env`: those a run gets and the one the check
/// refuses. Sealed, the operator's `HOME` and `CARGO_HOME` are not among them, so neither is ever
/// read or reaches a run. Under `run_env = "operator"` the [`OPERATOR_ENV`] keys are, since the
/// run gets them.
fn service_env_keys(run_env: RunEnv) -> impl Iterator<Item = &'static str> {
    let operator: &'static [&'static str] = match run_env {
        RunEnv::Sealed => &[],
        RunEnv::Operator => {
            // MARK(run-service-runs-are-not-sealed-under-run-env-operator-2026-11-21): the operator's own home, Cargo home and network; nothing is sealed.
            &OPERATOR_ENV
        }
    };
    BASE_ENV
        .into_iter()
        .chain(operator.iter().copied())
        .chain([JOBS_ENV])
}

impl FactsReader for GitFactsReader {
    fn read(&self, config: &Config, request: &Request) -> Facts {
        self.read_hooked(config, request, &Hooks::PRODUCTION)
    }
}

/// How a read resolves the requested checkout. Production resolves with
/// [`Authorized::of`]; a test injects an error at this step.
type Resolve = dyn Fn(&Path) -> io::Result<Authorized>;

/// How a read opens a holder's resolved canonical checkout as the folder handle it keeps.
/// Production opens with [`open_holder_root`]; a test injects an error at this step.
type OpenRoot<'a> = dyn Fn(&Path) -> io::Result<File> + 'a;

/// The steps of a read a test can replace, each named for the step it performs. Production reads
/// with [`Hooks::PRODUCTION`]; a test overrides the fields for the steps it faults.
struct Hooks<'a> {
    /// Resolves the requested checkout.
    resolve: &'a Resolve,
    /// Opens a holder's resolved canonical checkout ([`hold`]).
    open: &'a OpenRoot<'a>,
    /// Opens the folder above a holder's resolved canonical checkout ([`hold`]).
    open_parent: &'a OpenParent<'a>,
    /// Takes the requester's retained handle's place for the last check ([`in_place`]).
    place: &'a Place<'a>,
    /// Looks at the requester's name in its held parent for the last check
    /// ([`in_place`]).
    entry: &'a Entry<'a>,
}

impl Hooks<'static> {
    /// The real step behind each hook.
    const PRODUCTION: Hooks<'static> = Hooks {
        resolve: &Authorized::of,
        open: &open_holder_root,
        open_parent: &open_checkout_parent,
        place: &held_place,
        entry: &entry_at,
    };
}

impl GitFactsReader {
    /// [`FactsReader::read`], taking each replaceable step from `hooks`.
    fn read_hooked(&self, config: &Config, request: &Request, hooks: &Hooks<'_>) -> Facts {
        let Hooks {
            resolve,
            open,
            open_parent,
            place,
            entry,
        } = *hooks;
        let service_env = self.service_env(config.run_env);
        let mut unreadable = Vec::new();
        let main = match Authorized::of(&self.main) {
            Ok(main) => Some(main),
            Err(e) => {
                unreadable.push(format!(
                    "the main checkout {} cannot be resolved ({e})",
                    self.main.display()
                ));
                None
            }
        };
        let main_checkout = main
            .as_ref()
            .map_or_else(|| self.main.clone(), |main| main.canonical.clone());
        // The request's checkout is a root only once an admin folder of the repository names it
        // and no other admin folder names a checkout of the same folder name, both compared in
        // memory with nothing looked up at the path ([`named_lane`]); then only when its path
        // resolves to itself ([`holder_root`]) and its folder opens as the handle this read keeps
        // ([`hold`]). A resolution or open the system refuses for lack of resources says nothing
        // about the checkout, so it refuses the whole scan instead of unbinding the checkout.
        let path = request.checkout.as_path();
        let mut short = Vec::new();
        let mut listed = None;
        let own_root: Result<Authorized, String> = match &main {
            None => Err(NO_WORKTREE.to_string()),
            Some(main) => match worktrees(main, &[], config.git_common_dir.as_deref()) {
                Err(why) => {
                    unreadable.push(why);
                    Err(NO_WORKTREE.to_string())
                }
                Ok(scan) => {
                    let named = named_lane(&scan.named, &lexical(path));
                    listed = Some(scan);
                    named.and_then(|()| match holder_root(path, resolve) {
                        Ok(root) => hold(root, open, open_parent).map_err(|e| {
                            if scan_unavailable(e.error()) {
                                short.push(match &e {
                                    HoldError::Checkout(e) => no_resources_opening(path, e),
                                    HoldError::Parent(above, e) => {
                                        no_resources_opening_parent(path, above, e)
                                    }
                                });
                            }
                            format!("cannot be opened as a folder ({e})")
                        }),
                        Err(why) => {
                            if let HolderRootError::Unresolved(e) = &why
                                && scan_unavailable(e)
                            {
                                short.push(no_resources_resolving(path, e));
                            }
                            Err(why.to_string())
                        }
                    })
                }
            },
        };
        let scan_short = !short.is_empty();
        unreadable.extend(short);
        let mut bound = own_root
            .as_ref()
            .map(|own| own.canonical.clone())
            .map_err(Clone::clone);
        // The request's own root, with its retained handles: its run inputs are read from them.
        let own_root = own_root.ok();
        let holders: Vec<Authorized> = own_root.iter().cloned().collect();
        let own_held = own_root.as_ref().and_then(|own| own.held.clone());
        let scan = match (&main, own_root.is_some(), scan_short) {
            (_, _, true) | (None, _, _) => None,
            // No root of the request's: the first scan, which read no checkout's `.git`, stands.
            (Some(_), false, false) => listed.map(Ok),
            (Some(main), true, false) => {
                Some(worktrees(main, &holders, config.git_common_dir.as_deref()))
            }
        };
        let (worktrees, holder_unproven) = match scan {
            None => (Vec::new(), None),
            Some(Ok(scan)) => {
                let own = bound.as_ref().ok();
                let diagnostic = scan
                    .unproven
                    .into_iter()
                    .find(|(tree, _)| Some(tree) == own)
                    .map(|(_, why)| why);
                (scan.trees, diagnostic)
            }
            Some(Err(why)) => {
                unreadable.push(why);
                (Vec::new(), None)
            }
        };
        // Every entry so far is a read of who the checkout is; the run inputs come after.
        let mut identity_unreadable = !unreadable.is_empty();
        // The request's path is matched in memory against the main checkout and its own root, and
        // is looked up only once an admin folder names it, so what lies at a path no admin folder
        // names cannot change the facts.
        let checkout = main
            .iter()
            .chain(&holders)
            .find(|root| root.names(&request.checkout))
            .map(|root| root.canonical.clone());
        // Only the request's own bound checkout has its run inputs read.
        let ours = checkout
            .as_ref()
            .filter(|root| bound.as_ref().is_ok_and(|own| own == *root));
        // The checkout's own files are read only once git names it a worktree: a folder the
        // request names authorizes no read by itself.
        let authorized = ours.filter(|root| worktrees.contains(root));
        // The run starts where the argv check says it does: the checkout itself, or a folder of it.
        let mut job = match ours {
            None => Err(NO_WORKTREE.to_string()),
            Some(root) => fresh_job(JobEnv::new(
                config,
                request,
                run_cwd(root, &request.argv),
                &service_env,
            ))
            .map_err(|why| outside(&mut unreadable, why)),
        };
        let (gate_marked, build_folder, build_folder_is_dir, tauri_crates, config_jobs) =
            match authorized {
                None => (false, None, false, Vec::new(), Err(NO_WORKTREE.to_string())),
                Some(root) => {
                    // `root` is the requester's bound checkout, so `own_held` is its handle.
                    let checkout = Root::checkout(root).held_by(own_held.as_deref());
                    let chain = build_table(checkout).and_then(|(from, build)| {
                        let folder = target_dir(root, &from, &build)?;
                        Ok((folder, from, build))
                    });
                    // The volume the named folder is this checkout's own on; with none, the
                    // check refuses the folder, and `disk` stands for the Tauri siblings' look.
                    let volume = chain
                        .as_ref()
                        .ok()
                        .and_then(|(folder, _, _)| own_volume(config, root, folder))
                        .unwrap_or(config.disk.as_path());
                    let tauri = tauri_crates(
                        checkout,
                        root,
                        own_build_folder(volume, root).as_deref(),
                        volume,
                    );
                    // The gate mark decides whether the checkout is a lane at all.
                    let gate_marked = gate_mark(checkout).unwrap_or_else(|why| {
                        unreadable.push(why);
                        identity_unreadable = true;
                        true
                    });
                    match chain {
                        // No folder is proven, so the reason goes where the check reports it.
                        Err(why) => (gate_marked, None, false, tauri, Err(why)),
                        Ok((folder, from, build)) => {
                            let own = own_build_folder(volume, root);
                            let (folder, is_dir) =
                                folder_state(folder, own.as_deref(), volume, &mut unreadable);
                            let jobs = jobs_cap(from, &build).and_then(|cap| {
                                let job = job.as_ref().map_err(Clone::clone)?;
                                check_outer_configs(checkout, &job.cwd)?;
                                match config.run_env {
                                    RunEnv::Sealed => {
                                        check_owned_cargo_home(&job.home)
                                            .map_err(|why| outside(&mut unreadable, why))?;
                                    }
                                    RunEnv::Operator => {
                                        check_operator_cargo_home(job, &mut unreadable)?;
                                    }
                                }
                                check_toolchain(&main_checkout, checkout, &mut unreadable)?;
                                Ok(cap)
                            });
                            (gate_marked, Some(folder), is_dir, tauri, jobs)
                        }
                    }
                }
            };
        // Only a playwright, knip or vitest run starts the checkout's own program, so only it
        // looks for one, and only for the file its words name.
        let playwright = match (authorized, app_program_bin(&request.argv)) {
            (Some(root), Some(bin)) => {
                app_program(Root::checkout(root).held_by(own_held.as_deref()), root, bin)
            }
            _ => Err(APP_PROGRAM_UNREAD.to_string()),
        };
        // Last, after every run input was read from the retained handle: the folder that handle
        // holds must still stand at the checkout's canonical path, and still be what its name there
        // names.
        if let Some(own) = own_root
            .as_ref()
            .filter(|own| own.held.is_some() && bound.is_ok())
        {
            match in_place(own, place, entry) {
                Ok(()) => {}
                Err(Unverified::Short(e)) => {
                    unreadable.push(no_resources_verifying(&own.canonical, &e));
                    identity_unreadable = true;
                    job = Err(UNVERIFIED.to_string());
                }
                Err(Unverified::Not(why)) => {
                    bound = Err(why);
                    job = Err(UNVERIFIED.to_string());
                }
            }
        }
        Facts {
            main_checkout,
            checkout,
            worktrees,
            gate_marked,
            build_folder,
            build_folder_is_dir,
            tauri_crates,
            config_jobs,
            unreadable,
            identity_unreadable,
            service_env,
            job,
            playwright,
            bound,
            holder_unproven,
            dependency_inputs: match (self.job, config.run_env) {
                (JobKind::Repository, RunEnv::Sealed) => Err(NO_OFFLINE_INPUTS.to_string()),
                (JobKind::Repository, RunEnv::Operator) => {
                    // The run uses the operator's own Cargo home and network.
                    // MARK(run-service-runs-are-not-sealed-under-run-env-operator-2026-11-21): the operator's own home, Cargo home and network; nothing is sealed.
                    Ok(())
                }
                (JobKind::Fixture, _) => Ok(()),
            },
        }
    }
}

/// What [`Facts::playwright`] holds when nothing was looked for: the request is no `playwright`,
/// `knip` or `vitest` run of a checkout git names.
const APP_PROGRAM_UNREAD: &str = "the checkout's own program was not read";

/// The checkout's own `bin` ([`app_program_bin`]) with the canonical path it reaches, or why it
/// may not run. The folder `bin` lies in (`app` or `mobile`), where the run starts, must be a
/// real folder of the checkout, not a link. The program is walked
/// to from the held checkout as a config file is: a link on the way or at its name is followed
/// name by name only while it stays inside the checkout, and one that leads out gets the fixed
/// refusal. What it reaches must be a regular file with one name and an execute bit, and the path
/// the system holds for the opened file, inside the checkout, is the path the run starts. A
/// reason names only paths inside the checkout. Only that file is proven: what it loads (a pnpm
/// shim's `NODE_PATH`, the `node` it finds on `PATH`) is not, and the folder is checked when the
/// facts are read, not again at the spawn.
fn app_program(checkout: Root<'_>, root: &Path, bin: &'static str) -> Result<AppProgram, String> {
    let folder = bin.split_once('/').map_or(bin, |(folder, _)| folder);
    match kind_inside(&root.join(folder), checkout) {
        Ok(Some(Kind::Folder)) => {}
        Ok(Some(Kind::Link)) => return Err(format!("{folder} in the checkout is a link")),
        Ok(None) => return Err(format!("{folder} in the checkout is missing")),
        Ok(Some(_)) => return Err(format!("{folder} in the checkout is not a folder")),
        Err(_) => return Err(format!("{folder} in the checkout cannot be read")),
    }
    let cannot = |e: io::Error| match e.kind() {
        ErrorKind::NotFound => format!("{bin} in the checkout is missing"),
        _ => format!("{bin} in the checkout cannot be run ({e})"),
    };
    let dir = resolved(checkout).map_err(cannot)?;
    let file = open_inside(&root.join(bin), checkout, &dir, WALK_HANDLES_MAX).map_err(cannot)?;
    one_regular_name(&file).map_err(cannot)?;
    confine(&file, checkout, &dir).map_err(cannot)?;
    if file.metadata().map_err(cannot)?.mode() & 0o111 == 0 {
        return Err(format!("{bin} in the checkout is not executable"));
    }
    let path = opened_path(&file).map_err(cannot)?;
    Ok(AppProgram { bin, path })
}

/// Keeps `why`, which names a path outside the checkout, for the operator alone, and gives what
/// stands in its place. The check denies on any `unreadable` entry before it looks at the rest,
/// so the requester hears only the fixed reason.
fn outside(unreadable: &mut Vec<String>, why: String) -> String {
    unreadable.push(why);
    OUTSIDE_UNPROVEN.to_string()
}

/// `job`, once its owned folders are proven not to exist yet: the service makes them fresh at
/// admission, so anything already there is another run's or a leftover, and never this run's.
fn fresh_job(job: JobEnv) -> Result<JobEnv, String> {
    let root = &job.home.root;
    match fs::symlink_metadata(root) {
        Ok(_) => Err(format!(
            "{} already exists; a run's owned folders are made fresh at its admission",
            root.display()
        )),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(job),
        Err(e) => Err(format!("{} cannot be read ({e})", root.display())),
    }
}

/// The requested checkout as a root, only when that path resolves to itself: its canonical path
/// equals the requested spelling, compared by components after [`lexical`]. A spelling through a
/// link resolves elsewhere, and counting it would let whoever points the link choose which lane's
/// files the request reads. So such a request has no root and registers nothing, and a lane names
/// its canonical path (`/private/tmp`, never `/tmp`, on macOS). `resolve` is
/// [`Authorized::of`] outside tests. The error keeps the resolution's own
/// io error, so the caller can tell a lack of system resources ([`scan_unavailable`]) from a
/// path that binds nothing.
fn holder_root(path: &Path, resolve: &Resolve) -> Result<Authorized, HolderRootError> {
    let root = resolve(path).map_err(HolderRootError::Unresolved)?;
    if root.given != root.canonical {
        return Err(HolderRootError::ResolvesElsewhere(root.canonical));
    }
    Ok(root)
}

/// Whether an admin folder of the repository names `lane`'s `.git` in its `gitdir`, and no
/// admin folder that does not names a checkout of `lane`'s folder name. Each of `named` is the
/// paths one admin folder's `gitdir` names ([`Scan::named`]); `lane` is the requested path after
/// [`lexical`]. Everything is compared in memory and nothing is looked up, so a path no admin
/// folder names is never opened. A folder name two lanes share would give both one holder and one
/// build folder, so neither is a lane. The error is for the operator alone; it completes "the
/// checkout".
fn named_lane(named: &[Vec<PathBuf>], lane: &Path) -> Result<(), String> {
    let dot_git = lane.join(".git");
    if !named.iter().any(|paths| paths.contains(&dot_git)) {
        return Err("is named by no worktree admin folder of this repository".to_string());
    }
    let name = lane.file_name();
    let shared = named
        .iter()
        .filter(|paths| !paths.contains(&dot_git))
        .flatten()
        .any(|path| {
            path.file_name() == Some(OsStr::new(".git"))
                && path.parent().and_then(Path::file_name) == name
        });
    if shared {
        return Err(format!(
            "has the folder name {:?}, which another worktree registered here has too; each lane \
             needs its own folder name",
            name.unwrap_or_default()
        ));
    }
    Ok(())
}

/// Why the requested checkout is no root ([`holder_root`]).
#[derive(Debug)]
enum HolderRootError {
    /// The requested path could not be resolved.
    Unresolved(io::Error),
    /// The requested path resolves to this other, canonical spelling.
    ResolvesElsewhere(PathBuf),
}

/// For the operator alone; it completes "the checkout".
impl std::fmt::Display for HolderRootError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unresolved(e) => write!(f, "cannot be resolved ({e})"),
            Self::ResolvesElsewhere(canonical) => {
                write!(f, "resolves elsewhere, to {}", canonical.display())
            }
        }
    }
}

/// `root`, a holder's checkout from [`holder_root`], with its folder opened once by `open` and
/// kept as [`Authorized::held`], and the device and inode fstat(2) gives for that same handle
/// kept as [`Authorized::identity`]. The identity comes from the handle every later read walks
/// from, never from a separate look at the path. The folder above the checkout is opened once
/// too, by its path under the same check as a root's ([`open_root`]), and kept as
/// [`Authorized::parent`] with the checkout's last name, so the last check looks at that name
/// from this handle and never by path. `open_parent` opens that folder, given the checkout. A
/// failure keeps its errno and says which of the two folders failed ([`HoldError`]).
fn hold(
    mut root: Authorized,
    open: &OpenRoot<'_>,
    open_parent: &OpenParent<'_>,
) -> Result<Authorized, HoldError> {
    let file = open(&root.canonical).map_err(HoldError::Checkout)?;
    let meta = file.metadata().map_err(HoldError::Checkout)?;
    let (Some(above), Some(name)) = (root.canonical.parent(), root.canonical.file_name()) else {
        return Err(HoldError::Checkout(io::Error::new(
            ErrorKind::InvalidInput,
            "the checkout has no folder above it",
        )));
    };
    let name = name.to_os_string();
    let parent =
        open_parent(&root.canonical).map_err(|e| HoldError::Parent(above.to_path_buf(), e))?;
    root.held = Some(Arc::new(file));
    root.identity = Some((meta.dev(), meta.ino()));
    root.parent = Some(Arc::new(parent));
    root.name = Some(name);
    Ok(root)
}

/// How the last check reads where a retained handle's folder stands now: the path the system
/// holds for it and its device and inode. Production reads with [`held_place`]; a test moves the
/// folder or injects an error at this step.
type Place<'a> = dyn Fn(&File) -> io::Result<(PathBuf, Identity)> + 'a;

/// The path the system holds for `held` ([`opened_path`]) and the device and inode fstat(2)
/// gives for that same handle.
fn held_place(held: &File) -> io::Result<(PathBuf, Identity)> {
    let path = opened_path(held)?;
    let meta = held.metadata()?;
    Ok((path, (meta.dev(), meta.ino())))
}

/// Why the requester's retained checkout is not verified at its canonical path ([`in_place`]).
enum Unverified {
    /// The system lacked the resources to tell ([`scan_unavailable`]): nothing about the holder.
    Short(io::Error),
    /// For the operator alone; it completes "the checkout".
    Not(String),
}

/// What the requester's job facts hold when its retained checkout is not verified at its
/// requested place: no run may start from them.
const UNVERIFIED: &str = "the checkout could no longer be verified at its requested place";

/// Whether `root`, the requester's retained checkout, still stands at its canonical path with the
/// device and inode taken when it was opened, and whether its last name in its held parent
/// ([`Authorized::parent`]) still names that folder. The handle is checked first, then the name is
/// looked at from the parent handle by `entry` without following a link: it must be a folder
/// with that device and inode. Missing, not a folder, another folder or a failed look refuses; a
/// lack of resources is [`Unverified::Short`]. The path is never reopened and the entry never
/// opened, so whatever now stands there is never read or adopted in its place. A pass is evidence
/// for this moment only and binds no later start to this folder.
fn in_place(root: &Authorized, place: &Place<'_>, entry: &Entry<'_>) -> Result<(), Unverified> {
    let (Some(held), Some(parent), Some(name)) = (
        root.held.as_deref(),
        root.parent.as_deref(),
        root.name.as_deref(),
    ) else {
        return Err(Unverified::Not(
            "could no longer be verified at its requested place: no folder handle was held for \
             it in this read"
                .to_string(),
        ));
    };
    let (own, identity) = (root.canonical.as_path(), root.identity);
    let (now, id) = place(held).map_err(|e| {
        if scan_unavailable(&e) {
            Unverified::Short(e)
        } else {
            Unverified::Not(format!(
                "could no longer be verified at its requested place: the folder held for this \
                 read gives no path or identity ({e}); nothing at that path is read in its place"
            ))
        }
    })?;
    if !now.components().eq(own.components()) {
        return Err(Unverified::Not(format!(
            "could no longer be verified at its requested place: the folder held for this read \
             has moved and now stands at {}; nothing at that path is read in its place",
            now.display()
        )));
    }
    // Both identities come from fstat(2) on this same handle, so in a real read they always
    // match and this comparison fails only for an injected identity. The entry look below is
    // what sees a folder put at the path.
    if identity != Some(id) {
        return Err(Unverified::Not(
            "could no longer be verified at its requested place: the folder held for this read \
             no longer shows the device and inode taken when it was opened"
                .to_string(),
        ));
    }
    let not = |what: String| {
        Unverified::Not(format!(
            "could no longer be verified at its requested place: {what}; nothing at that path is \
             read in its place"
        ))
    };
    match entry(parent, name) {
        Err(e) if scan_unavailable(&e) => Err(Unverified::Short(e)),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            Err(not("nothing stands at that path now".to_string()))
        }
        Err(e) => Err(not(format!(
            "what stands at that path cannot be looked at ({e})"
        ))),
        Ok((kind, _)) if kind != libc::S_IFDIR => Err(not(
            "what stands at that path now is no folder, and a link there is not followed"
                .to_string(),
        )),
        Ok((_, at_name)) if Some(at_name) != identity => Err(not(
            "another folder, by device and inode, stands at that path now".to_string(),
        )),
        Ok(_) => Ok(()),
    }
}

/// How the last check looks at a held checkout's last name in its held parent folder, without
/// following a link: the file type bits and the device and inode of what stands there. Production
/// looks with [`entry_at`]; a test injects an identity or an error at this step.
type Entry<'a> = dyn Fn(&File, &OsStr) -> io::Result<(libc::mode_t, Identity)> + 'a;

/// What stands at `name` in the folder `parent` holds, by `fstatat(2)` with
/// `AT_SYMLINK_NOFOLLOW`: its file type bits and its device and inode, taken as
/// [`MetadataExt::dev`] and [`MetadataExt::ino`] take them. Nothing there is opened or read.
fn entry_at(parent: &File, name: &OsStr) -> io::Result<(libc::mode_t, Identity)> {
    let c_name = CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "a name holds a NUL byte"))?;
    let stat = stat_at(parent.as_raw_fd(), &c_name)?;
    // The field types differ by platform; these casts match the ones `MetadataExt` makes.
    #[allow(clippy::unnecessary_cast)]
    let identity = (stat.st_dev as u64, stat.st_ino as u64);
    Ok((stat.st_mode & libc::S_IFMT, identity))
}

/// A held folder's device and inode, from fstat(2) on its handle.
type Identity = (u64, u64);

/// The production open of a holder's canonical checkout `dir`: [`open_root`], whose check that
/// the handle's path is `dir` itself refuses a folder above it swapped for a link.
fn open_holder_root(dir: &Path) -> io::Result<File> {
    open_root(Root::checkout(dir), dir)
}

/// How a read opens the folder above a holder's canonical checkout, given that checkout, as the
/// parent handle it keeps ([`hold`]). Production opens with [`open_checkout_parent`]; a test
/// injects an error at this step.
type OpenParent<'a> = dyn Fn(&Path) -> io::Result<File> + 'a;

/// The production open of the folder above the canonical checkout `checkout`: [`open_root`]
/// under the same check as a root's, so the handle's path must be that folder itself.
fn open_checkout_parent(checkout: &Path) -> io::Result<File> {
    let above = checkout.parent().ok_or_else(|| {
        io::Error::new(
            ErrorKind::InvalidInput,
            "the checkout has no folder above it",
        )
    })?;
    open_root(Root::checkout_parent(above), above)
}

/// Which open failed when [`hold`] holds no handle, each with its error unchanged, so a lack of
/// resources keeps its errno ([`scan_unavailable`]) and the operator hears which folder lacked it.
enum HoldError {
    /// The checkout itself could not be opened, or its handle gave no identity.
    Checkout(io::Error),
    /// The folder above the checkout, this one, could not be opened.
    Parent(PathBuf, io::Error),
}

impl HoldError {
    /// The error of the open that failed.
    fn error(&self) -> &io::Error {
        match self {
            Self::Checkout(e) | Self::Parent(_, e) => e,
        }
    }
}

/// For the operator alone; it completes "cannot be opened as a folder (...)".
impl std::fmt::Display for HoldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Checkout(e) => write!(f, "{e}"),
            Self::Parent(above, e) => {
                write!(
                    f,
                    "the folder above it, {}, cannot be opened: {e}",
                    above.display()
                )
            }
        }
    }
}

/// A root of one read: the main checkout or the common git folder, which the operator names, or the
/// requested checkout once git metadata names it ([`named_lane`]). Only these are trusted roots. It
/// is canonicalized once per read, and both spellings are kept: a path git metadata names counts
/// only when it equals one of them in memory.
#[derive(Debug, Clone)]
struct Authorized {
    given: PathBuf,
    canonical: PathBuf,
    /// For the requested checkout, the folder handle the read opened once ([`hold`]): every later
    /// read under that checkout in the same read walks from it. `None` for every other root,
    /// which each read opens by its path.
    held: Option<Arc<File>>,
    /// The device and inode fstat(2) gave for [`Authorized::held`] when it was opened.
    identity: Option<Identity>,
    /// For the requested checkout, the handle on the folder above it, opened once with
    /// [`Authorized::held`] ([`hold`]): the last check looks at [`Authorized::name`] from it.
    parent: Option<Arc<File>>,
    /// For the requested checkout, its last name in [`Authorized::parent`].
    name: Option<OsString>,
}

impl Authorized {
    /// `given`, an operator's setting or a requested checkout git metadata names, in its own
    /// spelling and canonical. A `..` part is refused:
    /// files are opened through the given spelling, and a `..` after a link there names a folder
    /// other than the one its in-memory form names.
    fn of(given: &Path) -> io::Result<Self> {
        if given.components().any(|part| part == Component::ParentDir) {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "a `..` part is refused, never resolved",
            ));
        }
        Ok(Self {
            canonical: given.canonicalize()?,
            given: lexical(given),
            held: None,
            identity: None,
            parent: None,
            name: None,
        })
    }

    fn spellings(&self) -> [&Path; 2] {
        [&self.given, &self.canonical]
    }

    /// Whether `path`, normalized in memory, names this folder in either spelling.
    fn names(&self, path: &Path) -> bool {
        let path = lexical(path);
        self.spellings().contains(&path.as_path())
    }

    /// This folder's `name`, in either spelling.
    fn joined(&self, name: impl AsRef<Path>) -> [PathBuf; 2] {
        self.spellings().map(|spelling| spelling.join(&name))
    }
}

/// `path` with each `.` dropped and each `..` taking off the name before it, in memory only:
/// nothing is looked up, so what lies at a path metadata names cannot change the result. A `..`
/// at the root stays there, as the system resolves it.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !out.has_root() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The paths a pointer's `text` names from the folder `bases` spells, normalized in memory: the
/// text itself when absolute, else the text read from each spelling of its folder.
fn pointed(bases: &[PathBuf], text: &str) -> Vec<PathBuf> {
    let named = Path::new(text.trim_end_matches(['\n', '\r']));
    if named.is_absolute() {
        vec![lexical(named)]
    } else {
        bases
            .iter()
            .map(|base| lexical(&base.join(named)))
            .collect()
    }
}

/// The checkouts git registers, canonical and sorted.
///
/// Every root comes from the operator or from an earlier read of this metadata: the main checkout,
/// the common git folder, and the requested checkout once an admin folder named it
/// ([`named_lane`]). That folder is the main checkout's `.git` when it is a folder; when `.git` is
/// a file (a bare repository's layout) only the config's `git_common_dir` names it, and without
/// that key nothing is registered. Git metadata only confirms a registration between these roots:
/// an admin folder in the common folder's `worktrees` names a checkout's `.git` in its `gitdir`,
/// and that `.git` file names the admin folder back, each compared in memory with a root's
/// spellings. A `gitdir` that names no root is skipped with nothing looked up there, and a `.git`
/// that names an admin folder outside the common folder confirms nothing, so metadata never
/// nominates a root of its own. The main checkout counts by its `.git` folder; in the bare layout
/// it must be confirmed as a worktree too, and its admin folder's `commondir` must name the common
/// folder.
///
/// Each refusal names an operator's root or a metadata file inside one, never a pointer's text,
/// and reads alike whether a path a pointer names exists or not.
///
/// Selection holds every folder by its handle: the main checkout's `.git` is looked at and opened
/// from the main checkout's handle, `worktrees` from the common folder's, neither through a link,
/// and each handle must stand at the canonical path it was selected for ([`child_inside`]). The
/// admin folders are listed from the `worktrees` handle itself ([`folders_in`]). A `.git` or
/// `worktrees` that is a link is refused, so a folder outside the roots never becomes the common
/// folder or its list, and the refusal reaches only the operator's audit log. Each admin folder is
/// opened from that same `worktrees` handle, and its `gitdir` and `commondir` are read from the
/// admin folder's own handle ([`registrations`], [`read_admin_file`]); a `worktrees` folder with
/// more than [`ENTRIES_MAX`] entries of any kind, or more than [`ADMIN_ENTRIES_MAX`] admin folders,
/// is refused whole before any admin folder is opened. The files read are
/// those of the very folder that was listed, even after a rename moves it, never those of whatever
/// stands at its path by then. That is handle continuity, not authorization: after the last read, the
/// `worktrees` handle and each admin handle read from must still lie inside the common folder and
/// be owned by the service's effective user ([`still_authorized`]), and the common folder's handle
/// is held to the same owner when it is opened. A rename inside the common folder passes; a folder
/// moved out of it, or a place or owner that cannot be read, refuses the whole read with a fixed
/// text naming only the common folder, and `worktrees` is never reopened by path in its place.
/// The recheck is no proof against concurrent mutation: a writer with the service user's rights
/// can move a folder between the check and a later use. The common folder's own handle is still
/// acquired by its path, so a folder above it swapped for a link at that moment opens an outside
/// folder before the handle check ([`open_root`]) refuses it.
///
/// A holder whose own `.git` could not be read to prove its registration ([`registered`]) is
/// left out of the list and kept apart, with its diagnostic, in [`Worktrees::unproven`]; the rest
/// of the list stands. In the bare layout the main checkout is every holder's evidence, so its own
/// `.git` left unproven refuses the whole read, naming that refusal.
///
/// Limit: the metadata inside the operator's roots is a mutable input. Whoever writes there as the
/// same user can still register a checkout or drop one. A
/// checkout's own files have no owner check yet.
fn worktrees(
    main: &Authorized,
    holders: &[Authorized],
    common_setting: Option<&Path>,
) -> Result<Worktrees, String> {
    let no_main = |why: String| format!("{why}, so {} is no main checkout", main.given.display());
    let git = main.given.join(".git");
    let main_root = Root::main_checkout(&main.given);
    let main_handle = open_root(main_root, &main.canonical)
        .map_err(|e| format!("{} cannot be read ({e})", main.given.display()))?;
    // `.git` is looked at and opened from the main checkout's own handle, never by its path: a
    // link swapped in there names no folder of the operator's.
    let dot_git = child_inside(&main_handle, &main.canonical, main_root, ".git")
        .map_err(|e| format!("{} cannot be read ({e})", git.display()))?;
    let (bare, git_folder) = match dot_git {
        Child::Folder(folder) => (false, Some(folder)),
        Child::Regular => (true, None),
        Child::Other => {
            return Err(no_main(format!(
                "{} is neither a folder nor a file",
                git.display()
            )));
        }
    };
    let setting = common_setting
        .map(|dir| {
            Authorized::of(dir).map_err(|e| {
                format!(
                    "the config's git_common_dir {} cannot be resolved ({e})",
                    dir.display()
                )
            })
        })
        .transpose()?;
    let common = match setting {
        Some(common) if bare => common,
        None if bare => {
            return Err(no_main(format!(
                "{} is a file, as in a bare repository's layout, and the config names no \
                 git_common_dir; only the operator names the common git folder",
                git.display()
            )));
        }
        setting => {
            // The folder [`child_inside`] opened, at the path the system holds for its handle.
            let common = Authorized {
                given: git.clone(),
                canonical: main.canonical.join(".git"),
                held: None,
                identity: None,
                parent: None,
                name: None,
            };
            if setting.is_some_and(|named| named.canonical != common.canonical) {
                return Err(format!(
                    "the config's git_common_dir is not {}, the main checkout's git folder",
                    git.display()
                ));
            }
            common
        }
    };
    let common_root = Root::common(&common.canonical);
    // The ordinary layout keeps the `.git` handle it selected; the bare layout opens the
    // operator's folder and holds it to the same check of the handle's path.
    let common_handle = match git_folder {
        Some(folder) => folder,
        None => open_root(common_root, &common.canonical)
            .map_err(|e| format!("{} cannot be read ({e})", common.given.display()))?,
    };
    // The common folder is owned by the service's user, the same rule [`still_authorized`] holds
    // its `worktrees` and admin folders to after their reads.
    if !owner_of(&common_handle).is_ok_and(|uid| owned_by(uid, effective_uid())) {
        return Err(not_owned(&common));
    }
    let mut checkouts: Vec<&Authorized> = holders.iter().collect();
    let mut found = Vec::new();
    if bare {
        checkouts.push(main);
    } else {
        found.push(main.canonical.clone());
    }
    let admin_root = common.canonical.join("worktrees");
    // The admin folders are listed from the handle on `worktrees` itself, opened from the common
    // folder's handle without following a link, so what is listed is that folder of the common
    // folder and no other.
    let listed = child_inside(&common_handle, &common.canonical, common_root, "worktrees");
    let admin_folder = match listed {
        Ok(Child::Folder(folder)) => Some(folder),
        Ok(_) => return Err(format!("{} is not a folder", admin_root.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{} cannot be read ({e})", admin_root.display())),
    };
    // The admin folders are listed from the held handle and each is opened from it, and its files
    // are read from the admin folder's handle, so names and contents come from one folder.
    let scan = match &admin_folder {
        None => Scan {
            entries: Vec::new(),
            unproven: Vec::new(),
            named: Vec::new(),
        },
        Some(folder) => registrations(folder, &common, &checkouts, SCAN_LIMITS)?,
    };
    let unproven: Vec<(PathBuf, String)> = scan
        .unproven
        .into_iter()
        .map(|(tree, why)| (tree.canonical.clone(), why))
        .collect();
    let mut main_admin = None;
    for (admin, tree) in scan.entries {
        // A holder bound to the main checkout's path is the main checkout here too.
        if bare && tree.canonical == main.canonical {
            main_admin = Some(admin);
        }
        found.push(tree.canonical.clone());
    }
    if bare {
        let Some(admin) = main_admin else {
            if let Some((_, why)) = unproven.iter().find(|(tree, _)| *tree == main.canonical) {
                return Err(no_main(why.clone()));
            }
            return Err(no_main(format!(
                "{} names no worktree at {}",
                admin_root.display(),
                main.given.display()
            )));
        };
        check_commondir(&admin, &common).map_err(no_main)?;
        // `commondir` was read after [`registrations`] checked its handles, so the main admin
        // folder and its list are checked again after this last read.
        if let Some(listed) = &admin_folder {
            still_authorized(listed, [&admin.folder], &common, effective_uid())?;
        }
    }
    found.sort();
    found.dedup();
    Ok(Worktrees {
        trees: found,
        unproven,
        named: scan.named,
    })
}

/// What one read of the worktree registrations proves ([`worktrees`]).
#[derive(Debug)]
struct Worktrees {
    /// The main checkout and every checkout registered, canonical, sorted.
    trees: Vec<PathBuf>,
    /// Each checkout an admin folder names whose own `.git` could not be read to prove or
    /// disprove that registration, canonical, with the operator's diagnostic
    /// ([`unproven_dot_git`]). None of these is in `trees`.
    unproven: Vec<(PathBuf, String)>,
    /// For each admin folder with a `gitdir`, the paths its text names, never looked up.
    named: Vec<Vec<PathBuf>>,
}

/// An operator's `reason` that names a place inside a held folder, marked as where that folder was
/// last observed, which it may since have left.
fn last_seen(reason: String) -> String {
    format!("{reason} (its path as last observed)")
}

/// One admin folder of the listed `worktrees`, held by its handle.
#[derive(Debug)]
struct Admin {
    /// Its path in both spellings of the common folder, as metadata names it.
    paths: [PathBuf; 2],
    /// Where the listed folder stood when this entry was opened, joined with its name: the
    /// operator's reasons name this, not the path metadata names, so a renamed folder is never
    /// reported at a place it has left.
    shown: PathBuf,
    folder: File,
}

/// The admin folders of the `worktrees` folder `listed` holds, each with the checkout among
/// `checkouts` it registers ([`registered`]); an entry that registers none is left out.
///
/// The admin folders are listed from `listed` itself ([`folders_in`]) after the first check
/// below. Each admin folder is opened from `listed` itself, without following a link, and kept
/// only when its handle stands in the folder `listed` stands in at that moment
/// ([`child_inside`]). Its files are then read from that admin handle, so they are the files of
/// the folder that was listed, wherever a rename has since put it, and never those of whatever
/// now stands at its path. A name gone since the listing is skipped; anything else there but a
/// folder is an error naming the entry's path inside the common folder.
///
/// Reading from the listed handle gives handle continuity, not authorization. So before the first
/// entry is read `listed`, and once every entry is read `listed` and each admin handle opened from
/// it, must still lie inside the common folder and be owned by the service's user
/// ([`still_authorized`]); otherwise the whole read is refused, with no registration kept and
/// nothing reopened by path. The order matters: an entry's metadata is read and parsed before the
/// final check, so a folder that leaves the common folder during the loop may have its files read;
/// the final check then discards the result, so nothing outside is counted, not nothing read. A
/// rename inside the common folder passes only before `listed_at` is taken; one during the loop
/// fails the next entry's open, which refuses. Operator reasons name a folder's place as last
/// observed, which it may since have left.
///
/// Every admin handle opened is kept until the final check, so that check covers each folder read.
/// What bounds the handles is `limits.admins`: when `listed` holds more folders, the scan is
/// refused whole before any of them is opened ([`too_many_admins`]), with no partial set. What
/// bounds the listing itself is `limits.entries`, counted over entries of every kind: when
/// `listed` holds more, the scan is refused whole the same way ([`too_many_entries`]). Production
/// passes [`SCAN_LIMITS`]; a test passes small ones. `limits.walk` bounds the folder handles one
/// read of a holder's `.git` holds at once ([`registered`]), apart from the admin handles above.
/// When `limits.walk`, another read budget, or any other refusal of that one read leaves a
/// holder's `.git` unproven, the holder goes to [`Scan::unproven`] and nothing else is refused;
/// its admin folder still counts in the final check. A read the system refuses for lack of
/// resources refuses the whole scan instead ([`scan_unavailable`]).
fn registrations<'a>(
    listed: &File,
    common: &Authorized,
    checkouts: &[&'a Authorized],
    limits: ScanLimits,
) -> Result<Scan<'a>, String> {
    registrations_with(
        listed,
        common,
        checkouts,
        limits,
        &read_bounded_string_within,
    )
}

/// [`registrations`], reading each holder's `.git` with `read_dot_git`. Production passes
/// [`read_bounded_string_within`]; a test passes a read that fails with an injected error, so the
/// system's resource errors are checked without exhausting anything.
fn registrations_with<'a>(
    listed: &File,
    common: &Authorized,
    checkouts: &[&'a Authorized],
    limits: ScanLimits,
    read_dot_git: &DotGitRead,
) -> Result<Scan<'a>, String> {
    let root = Root::common(&common.canonical);
    let listed_at = opened_path(listed).map_err(|e| {
        format!(
            "{} cannot be read ({e})",
            common.canonical.join("worktrees").display()
        )
    })?;
    // Checked before any entry is read, so a listed folder already outside the common folder is
    // refused with the fixed text rather than by whatever its entries hold.
    still_authorized(listed, std::iter::empty(), common, effective_uid())?;
    // The listing ends before any admin folder is opened, so the handles kept below never exceed
    // `limits.admins`, and a refused listing opens none.
    let names = folders_in(listed, limits).map_err(|why| match why {
        Unlisted::Read(e) => format!(
            "{} cannot be read ({e})",
            common.canonical.join("worktrees").display()
        ),
        Unlisted::Entries => too_many_entries(&listed_at, limits.entries),
        Unlisted::Folders => too_many_admins(common, limits.admins),
    })?;
    let mut entries = Vec::new();
    let mut unproven = Vec::new();
    let mut named = Vec::new();
    // Admin folders read but registering no checkout: their reads count too.
    let mut unused = Vec::new();
    for name in &names {
        let paths = common.joined(Path::new("worktrees").join(name));
        let shown = listed_at.join(name);
        let folder = match child_inside(listed, &listed_at, root, name) {
            Ok(Child::Folder(folder)) => folder,
            Ok(_) => return Err(last_seen(format!("{} is not a folder", shown.display()))),
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(last_seen(format!(
                    "{} cannot be read ({e})",
                    shown.display()
                )));
            }
        };
        let admin = Admin {
            paths,
            shown,
            folder,
        };
        match registered(&admin, checkouts, limits.walk, read_dot_git, &mut named)? {
            Registration::Registered(tree) => entries.push((admin, tree)),
            Registration::NotRegistered => unused.push(admin.folder),
            Registration::HolderUnproven { tree, why } => {
                unproven.push((tree, why));
                unused.push(admin.folder);
            }
        }
    }
    let read = entries
        .iter()
        .map(|(admin, _)| &admin.folder)
        .chain(&unused);
    still_authorized(listed, read, common, effective_uid())?;
    Ok(Scan {
        entries,
        unproven,
        named,
    })
}

/// What one registration scan proves ([`registrations`]).
#[derive(Debug)]
struct Scan<'a> {
    /// Each admin folder kept, with the checkout it registers.
    entries: Vec<(Admin, &'a Authorized)>,
    /// Each checkout an admin folder names whose own `.git` could not be read to prove or
    /// disprove that registration, with the operator's diagnostic ([`unproven_dot_git`]).
    unproven: Vec<(&'a Authorized, String)>,
    /// For each admin folder with a `gitdir`, the paths its text names ([`pointed`]), in memory
    /// and never looked up.
    named: Vec<Vec<PathBuf>>,
}

/// Checks, at this moment, that the listed `worktrees` handle and each admin handle in `admins`
/// still lie inside the canonical common folder ([`under`], by components) and are owned by
/// `service`, the service's effective uid. A rename inside the common folder keeps a handle
/// authorized, whatever its new name; one that has left the folder, a path the system cannot give,
/// or an owner that cannot be read or is another user refuses. The refusal is a fixed text naming
/// only the common folder, for the operator alone.
///
/// Limit: this is a recheck, not proof against concurrent mutation. A writer with the service
/// user's rights can move a folder between this check and any later use. Folder ownership is not
/// requester authentication: it proves only that the service's own user owns the folder. It does
/// not cover the `gitdir` and `commondir` files themselves, a holder's `.git`, the main
/// checkout's handle or the checkouts.
fn still_authorized<'f>(
    listed: &'f File,
    admins: impl IntoIterator<Item = &'f File>,
    common: &Authorized,
    service: libc::uid_t,
) -> Result<(), String> {
    let root = Root::common(&common.canonical);
    for handle in std::iter::once(listed).chain(admins) {
        let inside =
            opened_path(handle).is_ok_and(|path| under(&path, root, &common.canonical).is_some());
        if !inside {
            return Err(left_common(common));
        }
        if !owner_of(handle).is_ok_and(|uid| owned_by(uid, service)) {
            return Err(not_owned(common));
        }
    }
    Ok(())
}

/// The refusal for a `worktrees` folder that lists more than `max` admin folders. It names the
/// common folder's `worktrees` and the bound, for the operator alone.
fn too_many_admins(common: &Authorized, max: usize) -> String {
    format!(
        "{} lists more than {max} worktree folders, the most one scan reads, so no registration \
         is proven",
        common.canonical.join("worktrees").display()
    )
}

/// The diagnostic for a holder's `.git` at `dot_git`, in the requested checkout, whose
/// read would hold more than `max` folder handles at once. It names that path and the bound, for
/// the operator alone.
fn too_deep_dot_git(dot_git: &Path, max: usize) -> String {
    format!(
        "{} lies under more than {max} nested folders, the most one read holds open, so no \
         registration is proven",
        dot_git.display()
    )
}

/// The refusal for a `worktrees` folder, last observed at `shown`, that holds more than `max`
/// entries of any kind. It names that folder and the bound, for the operator alone.
fn too_many_entries(shown: &Path, max: usize) -> String {
    last_seen(format!(
        "{} holds more than {max} entries, the most one scan inspects, so no registration is \
         proven",
        shown.display()
    ))
}

/// The refusal for a held folder no longer inside the common folder, or whose place cannot be
/// read. It names the common folder only, never where the folder went.
fn left_common(common: &Authorized) -> String {
    format!(
        "a worktree folder read from {} no longer lies inside it, or its place cannot be read, \
         so no registration is proven",
        common.canonical.display()
    )
}

/// The refusal for the common folder, or a folder read from it, not owned by the service's user.
fn not_owned(common: &Authorized) -> String {
    format!(
        "{} or a worktree folder read from it is not owned by the service's user, so no \
         registration is proven",
        common.canonical.display()
    )
}

/// Whether a file owned by `owner` is the service's, whose effective uid is `service`.
fn owned_by(owner: libc::uid_t, service: libc::uid_t) -> bool {
    owner == service
}

/// The owner of the open `file`, from fstat(2) on its handle.
fn owner_of(file: &File) -> io::Result<libc::uid_t> {
    Ok(file.metadata()?.uid())
}

/// What the held admin folder `admin` proves about the checkouts among `checkouts`: its `gitdir`,
/// read from the admin folder's handle ([`read_admin_file`]), names that checkout's `.git`, and
/// that `.git` file, read from the checkout, names the admin folder back by one of its paths.
///
/// [`Registration::NotRegistered`]: a missing `gitdir`; a `gitdir` that names no checkout of the
/// operator's, with nothing it names looked up; a checkout whose `.git` is missing, does not
/// start with `gitdir: `, or names another folder. That `.git` was read whole, or is not there,
/// so it proves the checkout is not this folder's.
///
/// [`Registration::HolderUnproven`]: the checkout's `.git` is there, but its read was refused, so
/// it proves nothing either way. The read holds at most `walk` folder handles at once, follows at
/// most [`LINKS_MAX`] links and takes at most [`READ_MAX`] bytes; a refusal by one of these
/// budgets ([`ReadLimit`]) or by any other check of that one file (a second name, not a regular
/// file, a link out of the checkout, not UTF-8, an error of the system other than a lack of
/// resources) concerns that holder alone. The diagnostic ([`unproven_dot_git`]) names only that
/// `.git`'s path in the requested checkout and which refusal it was, so the operator
/// tells it from a missing pointer.
///
/// An error, which refuses the whole scan: a `gitdir` that cannot be read, a link there among
/// them, naming only its path inside the common folder. That file is evidence every holder's
/// registration shares. A read of the checkout's `.git` the system refuses for lack of resources
/// ([`scan_unavailable`]) is an error too: it proves nothing about that holder, so the text
/// ([`no_resources`]) says the scan is unavailable. `read_dot_git` reads that `.git`
/// ([`registrations_with`]).
fn registered<'a>(
    admin: &Admin,
    checkouts: &[&'a Authorized],
    walk: usize,
    read_dot_git: &DotGitRead,
    named_out: &mut Vec<Vec<PathBuf>>,
) -> Result<Registration<'a>, String> {
    let admins = &admin.paths;
    let gitdir = admin.shown.join("gitdir");
    let text = match read_admin_file(&admin.folder, "gitdir") {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Registration::NotRegistered),
        Err(e) => {
            return Err(last_seen(format!(
                "{} cannot be read ({e})",
                gitdir.display()
            )));
        }
    };
    let named = pointed(admins, &text);
    named_out.push(named.clone());
    let Some(tree) = checkouts.iter().copied().find(|tree| {
        let dot_git = tree.joined(".git");
        named.iter().any(|path| dot_git.contains(path))
    }) else {
        return Ok(Registration::NotRegistered);
    };
    let dot_git = tree.given.join(".git");
    // Walked from the handle the read holds on the checkout, never by reopening its path.
    let checkout = Root::worktree(&tree.given).held_by(tree.held.as_deref());
    let back = match read_dot_git(&dot_git, checkout, walk) {
        Ok(back) => back,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Registration::NotRegistered),
        Err(e) if scan_unavailable(&e) => return Err(no_resources(&dot_git, &e)),
        Err(e) => {
            return Ok(Registration::HolderUnproven {
                tree,
                why: unproven_dot_git(&dot_git, &e, walk),
            });
        }
    };
    let Some(pointer) = back.trim_end_matches(['\n', '\r']).strip_prefix("gitdir: ") else {
        return Ok(Registration::NotRegistered);
    };
    let back = pointed(&tree.spellings().map(Path::to_path_buf), pointer);
    if back.iter().any(|path| admins.contains(path)) {
        Ok(Registration::Registered(tree))
    } else {
        Ok(Registration::NotRegistered)
    }
}

/// What one admin folder proves about the operator's checkouts ([`registered`]).
#[derive(Debug)]
enum Registration<'a> {
    /// The admin folder and this checkout's `.git` name each other.
    Registered(&'a Authorized),
    /// It registers no checkout.
    NotRegistered,
    /// It names `tree`'s `.git`, whose read was refused, so whether it registers `tree` is not
    /// proven. `why` is the operator's diagnostic.
    HolderUnproven { tree: &'a Authorized, why: String },
}

/// The operator's diagnostic for the holder's `.git` at `dot_git`, in the operator's configured
/// checkout, whose read `e` refused, `walk` being that read's folder handle bound: which read
/// budget fired ([`ReadLimit`]), or the read's own refusal. It names that path and the budget,
/// never a byte of the file, and is cut to [`UNREADABLE_ENTRY_MAX`].
fn unproven_dot_git(dot_git: &Path, e: &io::Error, walk: usize) -> String {
    let shown = dot_git.display();
    let text = match read_limit(e) {
        Some(ReadLimit::Walk) => too_deep_dot_git(dot_git, walk),
        Some(ReadLimit::Links) => format!(
            "{shown} passes more than {LINKS_MAX} symbolic links, the most one read follows, so \
             no registration is proven"
        ),
        Some(ReadLimit::Bytes) => format!(
            "{shown} is longer than {READ_MAX} bytes, the most one read takes, so no \
             registration is proven"
        ),
        None => format!("{shown} cannot be read ({e}), so no registration is proven"),
    };
    cut_to(&text, UNREADABLE_ENTRY_MAX)
}

/// How a registration scan reads a holder's `.git`: its path, the checkout it lies in, and the
/// walk's folder handle bound. Production reads with [`read_bounded_string_within`].
type DotGitRead = dyn for<'p, 'r> Fn(&'p Path, Root<'r>, usize) -> io::Result<String>;

/// Whether the system refused a read for lack of resources (`EMFILE`, `ENFILE`, `ENOMEM`), which
/// says nothing about the file read, so a registration scan that meets it is unavailable.
fn scan_unavailable(e: &io::Error) -> bool {
    resource_name(e).is_some()
}

/// The name of the resource error `e` is, when it is one ([`scan_unavailable`]).
fn resource_name(e: &io::Error) -> Option<&'static str> {
    match e.raw_os_error()? {
        libc::EMFILE => Some("EMFILE"),
        libc::ENFILE => Some("ENFILE"),
        libc::ENOMEM => Some("ENOMEM"),
        _ => None,
    }
}

/// The refusal of a whole registration scan whose read of the holder's `.git` at `dot_git`, in
/// the requested checkout, the system refused for lack of resources
/// ([`scan_unavailable`]). It names that path and the error's name, for the operator alone.
fn no_resources(dot_git: &Path, e: &io::Error) -> String {
    scan_short_of(&format!("{} cannot be read", dot_git.display()), e)
}

/// The refusal of a whole registration scan whose resolution of the requested checkout `path`
/// the system refused for lack of resources ([`scan_unavailable`]). It names that path and the
/// error's name, for the operator alone.
fn no_resources_resolving(path: &Path, e: &io::Error) -> String {
    scan_short_of(
        &format!(
            "the requested checkout {} cannot be resolved",
            path.display()
        ),
        e,
    )
}

/// The refusal of a whole registration scan whose open of the requested checkout `path`, resolved,
/// the system refused for lack of resources ([`scan_unavailable`]). It names that path and the
/// error's name, for the operator alone.
fn no_resources_opening(path: &Path, e: &io::Error) -> String {
    scan_short_of(
        &format!(
            "the requested checkout {} cannot be opened as a folder",
            path.display()
        ),
        e,
    )
}

/// The refusal of a whole registration scan whose open of the folder `above` the requested
/// checkout `path` the system refused for lack of resources ([`scan_unavailable`]). It names both
/// folders and the error's name, for the operator alone.
fn no_resources_opening_parent(path: &Path, above: &Path, e: &io::Error) -> String {
    scan_short_of(
        &format!(
            "the folder {} above the requested checkout {} cannot be opened",
            above.display(),
            path.display()
        ),
        e,
    )
}

/// The refusal of a whole registration scan whose last check of the retained checkout, at its
/// canonical `path`, the system refused for lack of resources ([`scan_unavailable`]). It names
/// that path and the error's name, for the operator alone.
fn no_resources_verifying(path: &Path, e: &io::Error) -> String {
    scan_short_of(
        &format!(
            "the retained checkout {} cannot be verified at that place",
            path.display()
        ),
        e,
    )
}

/// `what` failed for lack of the system resource `e` names, so no registration is proven.
fn scan_short_of(what: &str, e: &io::Error) -> String {
    format!(
        "{what}, the system lacking the resources ({}), so the registration scan is unavailable \
         and no registration is proven",
        resource_name(e).unwrap_or("a resource error")
    )
}

/// The main checkout's held admin folder `admin` has a `commondir`, read from its handle
/// ([`read_admin_file`]), that names the common folder, compared in memory. The reason names the
/// file, never its text.
fn check_commondir(admin: &Admin, common: &Authorized) -> Result<(), String> {
    let admins = &admin.paths;
    let file = admin.shown.join("commondir");
    let text = match read_admin_file(&admin.folder, "commondir") {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err(last_seen(format!("{} is missing", file.display())));
        }
        Err(e) => {
            return Err(last_seen(format!(
                "{} cannot be read ({e})",
                file.display()
            )));
        }
    };
    if pointed(admins, &text).iter().any(|path| common.names(path)) {
        return Ok(());
    }
    Err(last_seen(format!(
        "{} names a folder other than the config's git_common_dir",
        file.display()
    )))
}

/// Whether anything stands at the checkout's gate marker path, looked at from the checkout
/// ([`kind_inside`]): a folder on the way linked out of the checkout is refused, never followed.
fn gate_mark(checkout: Root<'_>) -> Result<bool, String> {
    let marker = checkout.dir.join(GATE_CHECKOUT);
    kind_inside(&marker, checkout)
        .map(|kind| kind.is_some())
        .map_err(|e| format!("{} cannot be read ({e})", marker.display()))
}

/// The `[build]` table of the checkout's `.hylla/cargo-build.toml`, with that file's path
/// relative to the checkout, once the chain that brings it to cargo is proven. Every reason names
/// a file by its path inside the checkout. Every file in the chain is looked at or read from the
/// checkout ([`kind_inside`], [`read_bounded`]).
fn build_table(checkout: Root<'_>) -> Result<(PathBuf, toml::Table), String> {
    let root = checkout.dir;
    let legacy = root.join(CARGO_CONFIG_LEGACY);
    match kind_inside(&legacy, checkout) {
        Ok(Some(_)) => {
            return Err(format!(
                "{CARGO_CONFIG_LEGACY} exists, and cargo reads it in place of {CARGO_CONFIG}"
            ));
        }
        Ok(None) => {}
        Err(e) => return Err(format!("{CARGO_CONFIG_LEGACY} cannot be read ({e})")),
    }
    let config = read_table(&root.join(CARGO_CONFIG), checkout)?;
    check_include(Path::new(CARGO_CONFIG), &config)?;
    check_checkout_keys(Path::new(CARGO_CONFIG), &config)?;
    if let Some(build) = config.get("build") {
        let Some(build) = build.as_table() else {
            return Err(format!("{CARGO_CONFIG} has a build that is not a table"));
        };
        for key in ["jobs", "target-dir"] {
            if build.contains_key(key) {
                return Err(format!(
                    "{CARGO_CONFIG} sets build.{key} itself, which cargo ranks over {CARGO_BUILD}"
                ));
            }
        }
    }
    let path = PathBuf::from(CARGO_BUILD);
    let included = read_table(&root.join(CARGO_BUILD), checkout)?;
    let mut build = toml::Table::new();
    for (key, value) in included {
        let Some(table) = value.as_table().filter(|_| key == "build") else {
            let shown = match named(&key, &CARGO_TOP_KEYS) {
                Some(key) => format!("`{key}`"),
                None => "a top-level key cargo does not define".to_string(),
            };
            return Err(format!(
                "{} has {shown}; only [build] target-dir and jobs are read there",
                path.display()
            ));
        };
        if let Some(other) = table
            .keys()
            .find(|k| !matches!(k.as_str(), "target-dir" | "jobs"))
        {
            let shown = match named(other, &CARGO_BUILD_KEYS) {
                Some(key) => format!("build.{key}"),
                None => "a [build] key cargo does not define".to_string(),
            };
            return Err(format!(
                "{} has {shown}; only target-dir and jobs are read there",
                path.display()
            ));
        }
        build = table.clone();
    }
    Ok((path, build))
}

/// The checkout's config includes [`BUILD_INCLUDE`] and nothing else.
fn check_include(config_path: &Path, config: &toml::Table) -> Result<(), String> {
    let shown = config_path.display();
    let Some(include) = config.get("include") else {
        return Err(format!("{shown} includes no {BUILD_INCLUDE}"));
    };
    let entries: Vec<&toml::Value> = match include {
        toml::Value::Array(entries) => entries.iter().collect(),
        one => vec![one],
    };
    let [entry] = entries.as_slice() else {
        return Err(format!(
            "{shown} includes {} files; only {BUILD_INCLUDE} alone proves the chain",
            entries.len()
        ));
    };
    let path = match entry {
        toml::Value::String(path) => Some(path.as_str()),
        toml::Value::Table(table)
            if table
                .keys()
                .all(|k| matches!(k.as_str(), "path" | "optional")) =>
        {
            table.get("path").and_then(toml::Value::as_str)
        }
        _ => None,
    };
    if path != Some(BUILD_INCLUDE) {
        return Err(format!(
            "{shown} has an include entry that is not {BUILD_INCLUDE} alone"
        ));
    }
    Ok(())
}

/// The checkout's config holds only [`CHECKOUT_KEYS`], and its aliases are exactly
/// [`REVIEWED_ALIAS`] or none.
fn check_checkout_keys(config_path: &Path, config: &toml::Table) -> Result<(), String> {
    let shown = config_path.display();
    if let Some(key) = config.keys().find(|k| !CHECKOUT_KEYS.contains(&k.as_str())) {
        let key = match named(key, &CARGO_TOP_KEYS) {
            Some(key) => format!("`{key}`"),
            None => "a top-level key cargo does not define".to_string(),
        };
        return Err(format!(
            "{shown} has {key}; only include, [build] and the reviewed alias are read there"
        ));
    }
    let Some(alias) = config.get("alias") else {
        return Ok(());
    };
    let (name, value) = REVIEWED_ALIAS;
    let reviewed = alias.as_table().is_some_and(|table| {
        table.len() == 1 && table.get(name).and_then(toml::Value::as_str) == Some(value)
    });
    if !reviewed {
        let which = match alias.as_table() {
            None => "an [alias] that is not a table".to_string(),
            Some(table) if table.is_empty() => "an empty [alias] table".to_string(),
            Some(table) => match table.keys().find(|k| k.as_str() != name) {
                Some(other) => match named(other, &ALIASABLE) {
                    Some(other) => format!("[alias] entry `{other}`"),
                    None => "an [alias] entry other than the reviewed one".to_string(),
                },
                None => format!("[alias] entry `{name}` set to another value"),
            },
        };
        return Err(format!(
            "{shown} has {which}; only {name} = {value:?} is reviewed, and an alias can \
             replace an admitted subcommand with one that sets its own jobs"
        ));
    }
    Ok(())
}

/// `key` as the reader's own constant when `known` holds it, so a reason that names a key never
/// copies a word from a config file.
fn named(key: &str, known: &[&'static str]) -> Option<&'static str> {
    known.iter().copied().find(|k| *k == key)
}

/// Every cargo config file from the run's working directory `cwd` up to, not including, the
/// checkout `root`, whose own is proven apart: none aliases a subcommand in [`ALIASABLE`], sets
/// [`JOBS_ENV`] in `[env]`, or includes another file. Nothing above `root` is looked at, since a
/// folder there may be the operator's home, and each file is looked for from `root`
/// ([`kind_inside`]), so a folder on the way linked out of it is refused, never followed.
fn check_outer_configs(checkout: Root<'_>, cwd: &Path) -> Result<(), String> {
    let root = checkout.dir;
    if !cwd.starts_with(root) {
        return Err("the run would start outside the checkout".to_string());
    }
    for folder in cwd.ancestors().take_while(|dir| *dir != root) {
        for name in ["config", "config.toml"] {
            let path = folder.join(".cargo").join(name);
            let shown = checkout.shown(&path);
            let present = match kind_inside(&path, checkout) {
                Ok(kind) => kind.is_some(),
                Err(e) if e.kind() == ErrorKind::NotADirectory => false,
                Err(e) => return Err(format!("{shown} cannot be read ({e})")),
            };
            if present {
                check_outer(Path::new(&shown), &read_table(&path, checkout)?)?;
            }
        }
    }
    Ok(())
}

/// The run's owned `CARGO_HOME` holds no config file at all.
fn check_owned_cargo_home(home: &RunHome) -> Result<(), String> {
    for name in ["config", "config.toml"] {
        let path = home.cargo_home().join(name);
        if exists(&path).map_err(|e| format!("{} cannot be read ({e})", path.display()))? {
            return Err(format!(
                "{} exists; the run's owned CARGO_HOME holds no config",
                path.display()
            ));
        }
    }
    Ok(())
}

/// The Cargo home a run under `run_env = "operator"` really uses ([`JobEnv::cargo_home`]) proves
/// no cap of its own: its `config` and `config.toml`, the only files cargo reads there for config,
/// set no `build.jobs` and pass the rules for a config above the checkout ([`check_outer`]). Its
/// `build.jobs` and `build.target-dir` would rank below the checkout's own, but a jobs setting
/// there is refused all the same: the cap comes only from the checkout's config. Each file is read
/// from the Cargo home folder with the bounded, non-blocking reader ([`read_bounded`]), so a file
/// there that is a link out of it, has a second name or is over the read cap is refused. A Cargo
/// home that does not exist holds no config. A file that cannot be read goes to `unreadable`,
/// since its path is the operator's; a reason the requester hears names the file only as the
/// service's Cargo home file, never its path or a value in it. Its `credentials.toml` is never
/// read. Nothing here holds against a writer with the service user's rights, who can change the
/// file between this read and the run.
fn check_operator_cargo_home(job: &JobEnv, unreadable: &mut Vec<String>) -> Result<(), String> {
    // MARK(run-service-runs-are-not-sealed-under-run-env-operator-2026-11-21): the operator's own home, Cargo home and network; nothing is sealed.
    let dir = job.cargo_home()?;
    match fs::symlink_metadata(&dir) {
        Ok(_) => {}
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(());
        }
        Err(e) => {
            let why = format!("the Cargo home {} cannot be read ({e})", dir.display());
            return Err(outside(unreadable, why));
        }
    }
    let root = Root::cargo_home(&dir);
    for name in ["config", "config.toml"] {
        let path = dir.join(name);
        let shown = format!("the service's Cargo home {name}");
        let text = match read_bounded_string(&path, root) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => {
                let why = format!("{} cannot be read ({e})", path.display());
                return Err(outside(unreadable, why));
            }
        };
        let table = text
            .parse::<toml::Table>()
            .map_err(|e| unparsed(&shown, &text, e.span().map(|span| span.start)))?;
        match table.get("build") {
            None => {}
            Some(toml::Value::Table(build)) if !build.contains_key("jobs") => {}
            Some(toml::Value::Table(_)) => {
                return Err(format!(
                    "{shown} sets build.jobs; the jobs cap comes only from the checkout's cargo \
                     config"
                ));
            }
            Some(_) => return Err(format!("{shown} has a build that is not a table")),
        }
        check_outer(Path::new(&shown), &table)?;
    }
    Ok(())
}

/// Whether anything stands at `path`; a dangling link counts. The caller names the path. Only for
/// the run's owned folders under the operator's `state_dir`: a checkout's paths go through
/// [`kind_inside`].
fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(false),
        Err(e) => Err(e),
    }
}

fn check_outer(path: &Path, config: &toml::Table) -> Result<(), String> {
    let shown = path.display();
    if config.contains_key("include") {
        return Err(format!(
            "{shown} includes other files, which the reader does not follow"
        ));
    }
    if let Some(alias) = config.get("alias") {
        let Some(alias) = alias.as_table() else {
            return Err(format!("{shown} has an alias that is not a table"));
        };
        if let Some(name) = ALIASABLE.iter().find(|name| alias.contains_key(**name)) {
            return Err(format!(
                "{shown} sets alias.{name}, which would replace the admitted `cargo {name}`"
            ));
        }
    }
    if let Some(env) = config.get("env") {
        let Some(env) = env.as_table() else {
            return Err(format!("{shown} has an env that is not a table"));
        };
        if env.contains_key(JOBS_ENV) {
            return Err(format!(
                "{shown} sets env.{JOBS_ENV}, which every cargo a run starts would take"
            ));
        }
    }
    Ok(())
}

/// The checkout's toolchain files are the main checkout's, byte for byte. A main checkout file
/// that cannot be read goes to `unreadable`, since its path lies outside the checkout. The main
/// checkout's files are read by its path; the checkout's from `checkout`.
fn check_toolchain(
    main: &Path,
    checkout: Root<'_>,
    unreadable: &mut Vec<String>,
) -> Result<(), String> {
    for name in TOOLCHAIN_FILES {
        let reviewed = read_optional(&main.join(name), Root::main_checkout(main))
            .map_err(|why| outside(unreadable, why))?;
        let found = read_optional(&checkout.dir.join(name), checkout)?;
        if reviewed != found {
            return Err(format!(
                "the checkout's {name} is not the main checkout's {name}, so rustup may pick \
                 another cargo"
            ));
        }
    }
    Ok(())
}

fn read_optional(path: &Path, root: Root<'_>) -> Result<Option<Vec<u8>>, String> {
    match read_bounded(path, root) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{} cannot be read ({e})", root.shown(path))),
    }
}

fn read_table(path: &Path, root: Root<'_>) -> Result<toml::Table, String> {
    let shown = root.shown(path);
    let text = read_bounded_string(path, root).map_err(|e| match e.kind() {
        ErrorKind::NotFound => format!("{shown} is missing"),
        _ => format!("{shown} cannot be read ({e})"),
    })?;
    text.parse::<toml::Table>()
        .map_err(|e| unparsed(&shown, &text, e.span().map(|span| span.start)))
}

/// Why the file shown as `shown`, whose text is `text`, does not parse: its name, and the line
/// and column where the parser stopped when it says. Never the parser's own message, which quotes
/// the source line.
fn unparsed(shown: &str, text: &str, at: Option<usize>) -> String {
    let Some(at) = at else {
        return format!("{shown} cannot be parsed: it is not valid TOML");
    };
    let before = &text.as_bytes()[..at.min(text.len())];
    let line = before.iter().filter(|b| **b == b'\n').count() + 1;
    let line_start = before
        .iter()
        .rposition(|b| *b == b'\n')
        .map_or(0, |i| i + 1);
    let column = before.len() - line_start + 1;
    format!("{shown} cannot be parsed: it is not valid TOML at line {line}, column {column}")
}

/// The folder a file is read from, and the words a refusal names it by.
#[derive(Debug, Clone, Copy)]
struct Root<'a> {
    dir: &'a Path,
    name: &'static str,
    /// `dir` is the canonical path selected once per read, and must still resolve to itself: a
    /// folder there swapped for a link since is no longer the folder selected.
    pinned: bool,
    /// A reason names a file under this folder by its path inside it: the checkout's reasons
    /// reach the requester. Every other folder's reach only the operator's audit log, whole.
    relative: bool,
    /// The handle the read opened on `dir` once ([`hold`]). When set, every walk starts from a
    /// duplicate of it and `dir` is never looked up again, so the folder read is the one opened,
    /// even after its path has been given to another folder.
    held: Option<&'a File>,
}

impl<'a> Root<'a> {
    fn checkout(dir: &'a Path) -> Self {
        Self {
            dir,
            name: "the checkout",
            relative: true,
            pinned: false,
            held: None,
        }
    }

    /// The folder above a holder's checkout, held only so the last check can look at the
    /// checkout's name in it ([`hold`]).
    fn checkout_parent(dir: &'a Path) -> Self {
        Self {
            dir,
            name: "the folder above a holder's checkout",
            relative: false,
            pinned: false,
            held: None,
        }
    }

    fn main_checkout(dir: &'a Path) -> Self {
        Self {
            dir,
            name: "the main checkout",
            relative: false,
            pinned: false,
            held: None,
        }
    }

    /// The common git folder, at the canonical path [`worktrees`] selected for this read.
    fn common(dir: &'a Path) -> Self {
        Self {
            dir,
            name: "the repository's common git folder",
            relative: false,
            pinned: true,
            held: None,
        }
    }

    fn worktree(dir: &'a Path) -> Self {
        Self {
            dir,
            name: "the worktree",
            relative: false,
            pinned: false,
            held: None,
        }
    }

    /// The Cargo home a run under `run_env = "operator"` uses: only its config files are read
    /// there ([`check_operator_cargo_home`]).
    fn cargo_home(dir: &'a Path) -> Self {
        Self {
            dir,
            name: "the run's Cargo home",
            relative: false,
            pinned: false,
            held: None,
        }
    }

    /// One of the build volumes the operator assigns: only a checkout's own build folder, and
    /// the Tauri folders beside it, are looked up there.
    fn build_volume(dir: &'a Path) -> Self {
        Self {
            dir,
            name: "the build volume",
            relative: false,
            pinned: false,
            held: None,
        }
    }

    /// This root, walked from `held` when it is set: the handle the read keeps on this folder.
    fn held_by(self, held: Option<&'a File>) -> Self {
        Self { held, ..self }
    }

    /// `path` as a reason names it: inside the checkout, its path there.
    fn shown(&self, path: &Path) -> String {
        match path.strip_prefix(self.dir) {
            Ok(inside) if self.relative => inside.display().to_string(),
            _ => path.display().to_string(),
        }
    }
}

/// Symbolic links one read follows at most, as the system's own `MAXSYMLINKS`.
const LINKS_MAX: usize = 32;

/// Folder handles one walk ([`Walk`]) holds open at once, its root's handle aside. A walk keeps a
/// handle on each folder it has walked into below its root, and a relative link adds its target's
/// names to that stack, so a link into a deeply nested tree inside the root would otherwise hold
/// one handle per level. A path inside a checkout or the common folder is rarely deeper than tens
/// of folders, so this bound sits well above real paths and keeps one walk's handles a small,
/// fixed number. Past it the walk is refused before it opens the next folder ([`walk_too_deep`]).
/// This bound is separate from [`ADMIN_ENTRIES_MAX`], which counts the admin folder handles one
/// registration scan holds.
const WALK_HANDLES_MAX: usize = 64;

/// Why a walk that would hold more than its folder handle bound is refused. The text is fixed and
/// names no path.
const WALK_TOO_DEEP: &str = "it lies under more nested folders than one read holds open, so the \
                             file it names is not proven";

/// The read budget a refusal names, carried as the marker of its [`io::Error`] so callers tell a
/// budget refusal apart from a missing or unreadable file ([`read_limit`]). Each shows a fixed
/// text that names no path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadLimit {
    /// More nested folders than one walk holds open ([`WALK_TOO_DEEP`]).
    Walk,
    /// More than [`LINKS_MAX`] symbolic links followed.
    Links,
    /// More than [`READ_MAX`] bytes.
    Bytes,
}

impl std::fmt::Display for ReadLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Walk => f.write_str(WALK_TOO_DEEP),
            Self::Links => write!(
                f,
                "it passes more than {LINKS_MAX} symbolic links, so the file it names is not \
                 proven"
            ),
            Self::Bytes => write!(f, "longer than {READ_MAX} bytes"),
        }
    }
}

impl std::error::Error for ReadLimit {}

/// The read budget that refused `e`, when a budget did.
fn read_limit(e: &io::Error) -> Option<ReadLimit> {
    e.get_ref()
        .and_then(|inner| inner.downcast_ref::<ReadLimit>())
        .copied()
}

/// The refusal of a walk whose next folder would pass its folder handle bound.
fn walk_too_deep() -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, ReadLimit::Walk)
}

/// Admin folders one registration scan considers at most ([`registrations`]). A scan holds one
/// handle per admin folder until its final check, so a writer with the service user's rights could
/// otherwise make the scan open folders until the process runs out of descriptors and every request
/// is refused. Above this bound the whole scan is refused before any admin folder is opened, so the
/// handles alive at once stay at this bound plus the few the scan holds besides (the main
/// checkout's, the common folder's, `worktrees`, one per configured holder's checkout ([`hold`]),
/// and one walk's handles, at most [`WALK_HANDLES_MAX`] folders besides its root and the file it
/// opens). Real use keeps tens of lanes, well under it. The bound is kept small so the scan's
/// handles stay a small share of the descriptors a process is given and leave room for the
/// service's others. The process's own limit is not read here: a process started with a limit below
/// this bound plus those few still meets the system's refusal first.
const ADMIN_ENTRIES_MAX: usize = 128;

/// Entries of every kind one registration scan inspects at most in the `worktrees` folder:
/// folders, files and anything else ([`folders_in`]). [`ADMIN_ENTRIES_MAX`] bounds the handles a
/// scan holds, not its work; without this bound a writer with the service user's rights could fill
/// `worktrees` with ordinary files, which hold no handle but are each read and looked at. git keeps
/// one folder per worktree there, so a normal layout holds no more entries than admin folders; this
/// bound is eight times [`ADMIN_ENTRIES_MAX`], headroom for stray files beside a full set of admin
/// folders. Past it the listing stops at the first entry over the bound and the scan is refused
/// whole.
const ENTRIES_MAX: usize = 1024;

/// The bounds one registration scan keeps: while it lists the `worktrees` folder, and while it
/// reads each holder's `.git`.
#[derive(Clone, Copy, Debug)]
struct ScanLimits {
    /// Entries of every kind inspected at most.
    entries: usize,
    /// Admin folders kept at most.
    admins: usize,
    /// Folder handles one walk to a holder's `.git` holds at once, as [`WALK_HANDLES_MAX`].
    walk: usize,
}

/// The bounds a production scan keeps.
const SCAN_LIMITS: ScanLimits = ScanLimits {
    entries: ENTRIES_MAX,
    admins: ADMIN_ENTRIES_MAX,
    walk: WALK_HANDLES_MAX,
};

/// The bytes of the regular file at `path`, at most [`READ_MAX`] of them, once the file lies
/// inside `root` and has no other name.
///
/// The path is walked from an open handle on the canonical `root`, one name at a time, and the
/// system follows no link on the way ([`Walk`]). A link is resolved from its own text. In a tree
/// that stays still while it is read, a link that leads out of `root` is refused before anything
/// outside is opened or looked up, and the refusal is the same whether its target exists or not.
/// The last name must be a regular file by `fstatat` before it is opened. The opened handle is
/// checked again: a regular file, one name only, and a path the system holds inside `root`
/// ([`confine`]). At most one byte past the cap is read, so
/// a file that grows while it is read is still refused, never read without end.
///
/// Limits: the guarantee above holds only for a tree that stays still. The root handle is opened by
/// path, so a folder above `root` swapped for a link in that moment opens an outside folder before
/// the handle check refuses it. A folder the walk already holds, renamed out of `root` by a writer
/// with the service user's rights, lets the next names be looked up, and a last file there be
/// opened, before [`confine`] refuses it; nothing is read from it. The files inside `root` are
/// mutable inputs too: such a writer may change one between two reads.
fn read_bounded(path: &Path, root: Root<'_>) -> io::Result<Vec<u8>> {
    read_bounded_within(path, root, WALK_HANDLES_MAX)
}

/// [`read_bounded`] by a walk that holds at most `handles` folder handles at once below its root
/// ([`WALK_HANDLES_MAX`] in production); a deeper path is refused with [`walk_too_deep`].
fn read_bounded_within(path: &Path, root: Root<'_>, handles: usize) -> io::Result<Vec<u8>> {
    let dir = resolved(root)?;
    let file = open_inside(path, root, &dir, handles)?;
    // The handle's own type and link count come first: a file with a second name has a path the
    // system may report as either name, so checking the path first would let that choice decide
    // which refusal is given.
    one_regular_name(&file)?;
    confine(&file, root, &dir)?;
    read_open(file)
}

/// The flags every file is opened with: never through a link at its last name, without blocking
/// on a FIFO and without becoming a controlling terminal.
const FILE_FLAGS: libc::c_int =
    libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK | libc::O_NOCTTY;

/// Refuses the opened `file` unless its handle shows a regular file with one name only.
fn one_regular_name(file: &File) -> io::Result<()> {
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(not_regular());
    }
    // The handle's path is one of the file's names; a second name may lie outside `root`.
    if meta.nlink() != 1 {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "it has more than one link, so the folder it lies in is not proven",
        ));
    }
    Ok(())
}

/// The bytes of the opened `file`, at most [`READ_MAX`] of them, once its handle shows a regular
/// file with one name only. At most one byte past the cap is read, so a file that grows while it
/// is read is still refused, never read without end.
fn read_open(file: File) -> io::Result<Vec<u8>> {
    one_regular_name(&file)?;
    let mut bytes = Vec::new();
    file.take(READ_MAX + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > READ_MAX {
        return Err(io::Error::new(ErrorKind::InvalidData, ReadLimit::Bytes));
    }
    Ok(bytes)
}

/// [`read_bounded`], as UTF-8 text.
fn read_bounded_string(path: &Path, root: Root<'_>) -> io::Result<String> {
    utf8(read_bounded(path, root)?)
}

/// [`read_bounded_within`], as UTF-8 text.
fn read_bounded_string_within(path: &Path, root: Root<'_>, handles: usize) -> io::Result<String> {
    utf8(read_bounded_within(path, root, handles)?)
}

/// `bytes` as UTF-8 text; the error quotes none of them.
fn utf8(bytes: Vec<u8>) -> io::Result<String> {
    String::from_utf8(bytes)
        .map_err(|_| io::Error::new(ErrorKind::InvalidData, "stream did not contain valid UTF-8"))
}

/// Why a link at an admin folder's `gitdir` or `commondir` is refused. The text is fixed, so it
/// names neither the link's target nor anything there; it reaches only the operator's audit log.
const LINKED_METADATA: &str =
    "it is a link, and git writes its registration files as regular files, so it is refused unread";

/// The refusal of a link at an admin folder's registration file ([`LINKED_METADATA`]).
fn linked_metadata() -> io::Error {
    io::Error::new(ErrorKind::PermissionDenied, LINKED_METADATA)
}

/// The text of the registration file `name` (`gitdir` or `commondir`) directly in the admin
/// folder `folder` holds, never looked up by path.
///
/// It is looked at from the handle without following a link and must be a regular file there; a
/// link is refused with [`LINKED_METADATA`], since git never writes one, whether its target lies
/// inside the common folder or not. It is then opened from the same handle with [`FILE_FLAGS`] and
/// read by [`read_open`]: a regular file, one name only, at most [`READ_MAX`] bytes. A missing
/// file is [`ErrorKind::NotFound`].
fn read_admin_file(folder: &File, name: &str) -> io::Result<String> {
    let c_name = CString::new(name)
        .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "a name holds a NUL byte"))?;
    match kind_at(folder.as_raw_fd(), &c_name)? {
        libc::S_IFREG => {}
        libc::S_IFLNK => {
            return Err(linked_metadata());
        }
        _ => return Err(not_regular()),
    }
    // A link put there after the look is refused by `O_NOFOLLOW`, and worded as the link it is.
    let file = File::from(
        open_at(folder.as_raw_fd(), &c_name, FILE_FLAGS).map_err(|e| {
            if e.raw_os_error() == Some(libc::ELOOP) {
                linked_metadata()
            } else {
                e
            }
        })?,
    );
    utf8(read_open(file)?)
}

/// Opens the regular file at `path` by a walk that never leaves `dir`, the canonical `root`
/// ([`Walk`]). The last name must be a regular file before it is opened, without blocking and
/// without becoming a controlling terminal.
///
/// A missing name inside `root` is [`ErrorKind::NotFound`]. A path or link that leads out of
/// `root` gets one fixed refusal, the same whether its target exists, can be read, or not. The walk
/// holds at most `handles` folder handles at once below `dir`.
fn open_inside(path: &Path, root: Root<'_>, dir: &Path, handles: usize) -> io::Result<File> {
    let mut walk = Walk::within(path, root, dir, handles)?;
    let Some((name, kind)) = walk.resolve()? else {
        // The path names `root` itself or a folder in it.
        return Err(not_regular());
    };
    if kind != libc::S_IFREG {
        return Err(not_regular());
    }
    Ok(File::from(open_at(walk.at(), &name, FILE_FLAGS)?))
}

/// What stands at a path's last name, as [`kind_inside`] reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Folder,
    /// A symbolic link whose target, followed name by name, stays inside the root. Its target may
    /// be missing: a dangling link still stands at the name.
    Link,
    /// A FIFO, socket, device or other special file.
    Other,
}

/// What stands at `path` inside `root`, looked at and never opened: `None` when the name is missing
/// inside `root`.
///
/// The walk to the last name is [`Walk`]'s, as for a read: no link on the way is followed by the
/// system, and one that leads out of `root` gets the fixed [`leaves_root`] refusal before anything
/// outside is looked up, the same whether anything lies there. The last name itself is looked at
/// without following it, so anything there counts as present, a dangling link too. A link there is
/// still walked name by name to prove its target stays inside `root`, and one that leads out is
/// refused alike. Inside `root`, a missing name or a non-folder along the target still counts as
/// present, but a target the walk cannot look at, or one that passes more than [`LINKS_MAX`] links,
/// is an error. The limits are [`read_bounded`]'s: a held folder renamed out of `root` lets the
/// next names be looked up there.
fn kind_inside(path: &Path, root: Root<'_>) -> io::Result<Option<Kind>> {
    look_inside(path, root, |walk, last| {
        Ok(match last {
            None => Kind::Folder,
            Some((_, libc::S_IFREG)) => Kind::File,
            Some((_, libc::S_IFDIR)) => Kind::Folder,
            Some((name, libc::S_IFLNK)) => {
                walk.follow(name)?;
                match walk.resolve() {
                    Ok(_) => {}
                    Err(e)
                        if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
                    Err(e) => return Err(e),
                }
                Kind::Link
            }
            Some(_) => Kind::Other,
        })
    })
}

/// Walks `path` inside `root` to its last name ([`Walk::walk_to_last`]) and hands `at_last` the walk
/// with that name and the type of what stands there, looked at without following it; `None` in
/// place of both when the path ends at a folder the walk already holds. A missing name inside
/// `root`, on the way or at the end, is `Ok(None)`.
fn look_inside<T>(
    path: &Path,
    root: Root<'_>,
    at_last: impl FnOnce(&mut Walk<'_>, Option<(&CStr, libc::mode_t)>) -> io::Result<T>,
) -> io::Result<Option<T>> {
    let dir = resolved(root)?;
    let missing = |e: &io::Error| e.kind() == ErrorKind::NotFound;
    let mut walk = Walk::start(path, root, &dir)?;
    let name = match walk.walk_to_last() {
        Ok(Some(name)) => name,
        Ok(None) => return at_last(&mut walk, None).map(Some),
        Err(e) if missing(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    let kind = match kind_at(walk.at(), &name) {
        Ok(kind) => kind,
        Err(e) if missing(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    at_last(&mut walk, Some((&name, kind))).map(Some)
}

/// `root`'s folder, canonical: the one folder a walk starts from. A held root's `dir` is the
/// canonical path its handle was opened and checked at ([`hold`]), and it is not looked up again.
fn resolved(root: Root<'_>) -> io::Result<PathBuf> {
    if root.held.is_some() {
        return Ok(root.dir.to_path_buf());
    }
    let dir = root.dir.canonicalize().map_err(|e| unresolved(root, e))?;
    if root.pinned && dir != root.dir {
        return Err(leaves_root(root));
    }
    Ok(dir)
}

/// Why `root` cannot be resolved. A resource error ([`scan_unavailable`]) keeps its errno, so
/// the scan reports it unavailable rather than blaming the holder whose checkout was resolved.
fn unresolved(root: Root<'_>, e: io::Error) -> io::Error {
    if scan_unavailable(&e) {
        e
    } else {
        io::Error::other(format!("{} cannot be resolved ({e})", root.name))
    }
}

/// An open handle on `dir`, the canonical `root`, once the path the system holds for it
/// ([`opened_path`]) is `dir` itself: a folder above `root` swapped for a link after `dir` was
/// resolved would otherwise move every look from the handle outside.
fn open_root(root: Root<'_>, dir: &Path) -> io::Result<File> {
    let base = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY)
        .open(dir)?;
    if opened_path(&base)? != dir {
        return Err(leaves_root(root));
    }
    Ok(base)
}

/// What stands at one name directly in a held folder, as [`child_inside`] reports it.
#[derive(Debug)]
enum Child {
    /// A folder, opened, its handle standing at the folder's own path.
    Folder(File),
    Regular,
    /// A link, FIFO, socket, device or other special file.
    Other,
}

/// What stands at `name` directly in the folder `at` holds, whose path is `at_path`, looked at
/// without following a link. A folder is opened from `at` with `O_NOFOLLOW` and kept only when
/// the path the system holds for its handle is `at_path/name`, the same check as a root's
/// ([`open_root`]). A missing name is [`ErrorKind::NotFound`].
fn child_inside(
    at: &File,
    at_path: &Path,
    root: Root<'_>,
    name: impl AsRef<OsStr>,
) -> io::Result<Child> {
    let name = name.as_ref();
    let c_name = CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "a name holds a NUL byte"))?;
    match kind_at(at.as_raw_fd(), &c_name)? {
        libc::S_IFDIR => {
            let flags = FILE_FLAGS | libc::O_DIRECTORY;
            let folder = File::from(open_at(at.as_raw_fd(), &c_name, flags)?);
            if opened_path(&folder)? != at_path.join(name) {
                return Err(leaves_root(root));
            }
            Ok(Child::Folder(folder))
        }
        libc::S_IFREG => Ok(Child::Regular),
        _ => Ok(Child::Other),
    }
}

/// Why [`folders_in`] gives no list.
#[derive(Debug)]
enum Unlisted {
    /// The folder or one of its entries could not be read.
    Read(io::Error),
    /// The folder holds more entries of any kind than the bound.
    Entries,
    /// The folder holds more folders than the bound.
    Folders,
}

/// The names of the folders directly in the folder `folder` holds, `.` and `..` left out, read
/// in one pass from that handle through fdopendir(3) and readdir(3). Each entry is looked at from
/// the same handle as it is read, without following a link, so a link there is no folder. A name
/// gone since it was read is skipped.
///
/// Every entry read counts toward `limits.entries`, whatever its kind; each folder counts toward
/// `limits.admins` too. The pass stops at the first entry that exceeds either bound and gives no
/// list, so it reads at most one entry past `limits.entries`, `.` and `..` aside, and never
/// keeps more than `limits.admins` names. The duplicate shares the handle's read position, so
/// the listing starts where the handle stands: each handle here is fresh and listed once.
fn folders_in(folder: &File, limits: ScanLimits) -> Result<Vec<OsString>, Unlisted> {
    // fdopendir takes over the descriptor it gets, so it gets a duplicate and `folder` stays
    // owned here.
    let fd = folder.try_clone().map_err(Unlisted::Read)?.into_raw_fd();
    // SAFETY: `fd` is an open descriptor that nothing else owns.
    let stream = unsafe { libc::fdopendir(fd) };
    if stream.is_null() {
        let e = io::Error::last_os_error();
        // SAFETY: fdopendir failed, so `fd` is still owned here and closed once.
        unsafe { libc::close(fd) };
        return Err(Unlisted::Read(e));
    }
    let stream = Stream(stream);
    let mut seen = 0usize;
    let mut folders = Vec::new();
    loop {
        // readdir gives null both at the end and on an error; only errno tells them apart.
        // SAFETY: __error gives this thread's errno location.
        unsafe { *libc::__error() = 0 };
        // SAFETY: `stream.0` stays an open stream until `stream` drops.
        let entry = unsafe { libc::readdir(stream.0) };
        if entry.is_null() {
            let e = io::Error::last_os_error();
            return match e.raw_os_error() {
                Some(0) => Ok(folders),
                _ => Err(Unlisted::Read(e)),
            };
        }
        // SAFETY: readdir returned an entry whose `d_name` is NUL-terminated and stays valid
        // until the next readdir on this stream, which comes after its last use below.
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name.to_bytes() == b"." || name.to_bytes() == b".." {
            continue;
        }
        seen += 1;
        if seen > limits.entries {
            return Err(Unlisted::Entries);
        }
        match kind_at(folder.as_raw_fd(), name) {
            Ok(libc::S_IFDIR) => {
                if folders.len() == limits.admins {
                    return Err(Unlisted::Folders);
                }
                folders.push(OsString::from_vec(name.to_bytes().to_vec()));
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(Unlisted::Read(e)),
        }
    }
}

/// A directory stream fdopendir(3) opened, closed when it drops.
struct Stream(*mut libc::DIR);

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: the stream is open and is closed only here, once; closedir closes its
        // descriptor too.
        unsafe { libc::closedir(self.0) };
    }
}

/// A walk of a path, one name at a time, from an open handle on `dir`, the canonical `root`. It
/// never leaves `root`, and the system follows no link on the way.
///
/// The path must lie lexically under `root`, spelled as given or canonical. Each name is opened
/// with `O_NOFOLLOW` through `openat` and looked at first without following it. A folder is
/// opened and walked into. A link is read and its target replaces it in the walk: an absolute
/// target must lie under `root`, spelled as given or canonical, and restarts from `dir`; a relative
/// one goes on from the link's own folder. A `..` steps back one folder, and a `..` at `dir`
/// itself is refused. So every name the walk touches lies inside `root`.
///
/// The walk holds its root's handle and at most `handles` folder handles below it at once. A folder
/// that would pass that bound is refused before it is opened ([`walk_too_deep`]); the handles held
/// are closed when the walk drops, refused or not.
struct Walk<'a> {
    root: Root<'a>,
    dir: &'a Path,
    base: File,
    /// The folders walked into below `dir`, the current one last.
    folders: Vec<OwnedFd>,
    /// The names still to walk, the next one last.
    pending: Vec<OsString>,
    /// The links followed so far.
    follows: usize,
    /// Folder handles held in `folders` at most.
    handles: usize,
}

impl<'a> Walk<'a> {
    /// A walk of `path` from an open handle on `dir`; a path not under `root` is refused before
    /// anything is opened. It holds at most [`WALK_HANDLES_MAX`] folder handles below `dir`.
    fn start(path: &Path, root: Root<'a>, dir: &'a Path) -> io::Result<Self> {
        Self::within(path, root, dir, WALK_HANDLES_MAX)
    }

    /// [`Walk::start`], holding at most `handles` folder handles below `dir` at once.
    fn within(path: &Path, root: Root<'a>, dir: &'a Path, handles: usize) -> io::Result<Self> {
        let rel = under(path, root, dir).ok_or_else(|| leaves_root(root))?;
        // A held root's walk starts from a duplicate of the handle the read keeps, so its path is
        // never reopened; any other root is opened by its path here.
        let base = match root.held {
            Some(held) => held.try_clone()?,
            None => open_root(root, dir)?,
        };
        Ok(Self {
            root,
            dir,
            base,
            folders: Vec::new(),
            pending: steps(rel).rev().collect(),
            follows: 0,
            handles,
        })
    }

    /// The folder the walk stands in.
    fn at(&self) -> RawFd {
        self.folders
            .last()
            .map_or_else(|| self.base.as_raw_fd(), AsRawFd::as_raw_fd)
    }

    /// Walks until one name is left and the walk stands in its folder, and gives that name, not yet
    /// looked at. `None` when the path ends at a folder the walk already holds: `root` itself, or a
    /// folder reached by a last `..`.
    fn walk_to_last(&mut self) -> io::Result<Option<CString>> {
        loop {
            let Some(name) = self.pending.pop() else {
                return Ok(None);
            };
            if name == ".." {
                if self.folders.pop().is_none() {
                    return Err(leaves_root(self.root));
                }
                continue;
            }
            let name = CString::new(name.into_vec())
                .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "a name holds a NUL byte"))?;
            if self.pending.is_empty() {
                return Ok(Some(name));
            }
            let kind = kind_at(self.at(), &name)?;
            if kind == libc::S_IFLNK {
                self.follow(&name)?;
                continue;
            }
            if kind != libc::S_IFDIR {
                return Err(io::Error::from_raw_os_error(libc::ENOTDIR));
            }
            // Checked before the open, so a refused walk never holds more than its bound.
            if self.folders.len() >= self.handles {
                return Err(walk_too_deep());
            }
            let flags = libc::O_RDONLY
                | libc::O_NOFOLLOW
                | libc::O_CLOEXEC
                | libc::O_NONBLOCK
                | libc::O_NOCTTY
                | libc::O_DIRECTORY;
            let fd = open_at(self.at(), &name, flags)?;
            self.folders.push(fd);
        }
    }

    /// Walks to the last name and follows every link there, and gives that name with the type of
    /// what stands at it, never a link. `None` as for [`Walk::walk_to_last`].
    fn resolve(&mut self) -> io::Result<Option<(CString, libc::mode_t)>> {
        loop {
            let Some(name) = self.walk_to_last()? else {
                return Ok(None);
            };
            let kind = kind_at(self.at(), &name)?;
            if kind == libc::S_IFLNK {
                self.follow(&name)?;
                continue;
            }
            return Ok(Some((name, kind)));
        }
    }

    /// Puts the target of the link `name`, in the folder the walk stands in, in its place.
    fn follow(&mut self, name: &CStr) -> io::Result<()> {
        self.follows += 1;
        if self.follows > LINKS_MAX {
            return Err(io::Error::new(ErrorKind::InvalidInput, ReadLimit::Links));
        }
        let target = link_at(self.at(), name)?;
        // The system resolves an empty link target to no file at all.
        if target.as_os_str().is_empty() {
            return Err(io::Error::from_raw_os_error(libc::ENOENT));
        }
        if target.is_absolute() {
            let rel = under(&target, self.root, self.dir).ok_or_else(|| leaves_root(self.root))?;
            self.pending.extend(steps(rel).rev());
            self.folders.clear();
        } else {
            self.pending.extend(steps(&target).rev());
        }
        Ok(())
    }
}

/// `path` relative to `root`, when it lies lexically under `root` spelled as given or as the
/// canonical `dir`. Components are compared byte for byte, never as string prefixes, and nothing is
/// looked up. A spelling that differs only in case or Unicode form is refused as outside, even on a
/// volume that would find the same folder: this fails closed.
fn under<'p>(path: &'p Path, root: Root<'_>, dir: &Path) -> Option<&'p Path> {
    [dir, root.dir]
        .into_iter()
        .find_map(|spelling| path.strip_prefix(spelling).ok())
}

/// The names of the relative path `rel`, with `..` kept as itself and `.` dropped.
fn steps(rel: &Path) -> impl DoubleEndedIterator<Item = OsString> + '_ {
    rel.components().filter_map(|part| match part {
        Component::Normal(name) => Some(name.to_os_string()),
        Component::ParentDir => Some(OsString::from("..")),
        Component::CurDir | Component::RootDir | Component::Prefix(_) => None,
    })
}

/// The refusal for a path that leads out of `root`. It names only the rule, never the path the
/// file would resolve to, and is the same whatever lies there.
fn leaves_root(root: Root<'_>) -> io::Error {
    io::Error::new(
        ErrorKind::PermissionDenied,
        format!(
            "it resolves outside {}, the only folder it is read from",
            root.name
        ),
    )
}

fn not_regular() -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, "not a regular file")
}

/// The file type bits of `name` in the folder `at`, not following a link.
fn kind_at(at: RawFd, name: &CStr) -> io::Result<libc::mode_t> {
    Ok(stat_at(at, name)?.st_mode & libc::S_IFMT)
}

/// The status of `name` in the folder `at`, not following a link.
fn stat_at(at: RawFd, name: &CStr) -> io::Result<libc::stat> {
    let mut stat = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `name` is NUL-terminated, `stat` has room for one `struct stat`, and `at` stays
    // open for the call.
    let rc = unsafe {
        libc::fstatat(
            at,
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if rc == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fstatat returned 0, so it filled `stat`.
    Ok(unsafe { stat.assume_init() })
}

/// The target text of the link `name` in the folder `at`. Nothing the target names is looked up.
fn link_at(at: RawFd, name: &CStr) -> io::Result<PathBuf> {
    let mut buf = vec![0u8; libc::PATH_MAX as usize + 1];
    // SAFETY: `name` is NUL-terminated, `buf` holds `buf.len()` bytes, and `at` stays open for
    // the call.
    let n = unsafe { libc::readlinkat(at, name.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
    let n = usize::try_from(n).map_err(|_| io::Error::last_os_error())?;
    if n >= buf.len() {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "a link's target is longer than a path may be",
        ));
    }
    buf.truncate(n);
    Ok(PathBuf::from(OsString::from_vec(buf)))
}

/// Opens `name` in the folder `at` with `flags`, as an owned descriptor.
fn open_at(at: RawFd, name: &CStr, flags: libc::c_int) -> io::Result<OwnedFd> {
    // SAFETY: `name` is NUL-terminated and `at` stays open for the call. No flag creates a file,
    // so openat reads no mode argument.
    let fd = unsafe { libc::openat(at, name.as_ptr(), flags) };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat returned a new descriptor that nothing else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Refuses `file` unless the path the system holds for the open handle lies inside `dir`, the
/// canonical `root`, or, for a held root, inside the path the system holds now for the held
/// handle, wherever that folder has been moved. [`open_inside`] already confines the walk; this
/// check on the handle stays as a second, independent proof. The refusal names only the rule,
/// never the path the file resolved to or its bytes.
fn confine(file: &File, root: Root<'_>, dir: &Path) -> io::Result<()> {
    let base = match root.held {
        Some(held) => opened_path(held)?,
        None => dir.to_path_buf(),
    };
    if opened_path(file)?.starts_with(&base) {
        return Ok(());
    }
    Err(leaves_root(root))
}

/// The path the system holds for the open `file`, through fcntl(2)'s `F_GETPATH`.
fn opened_path(file: &File) -> io::Result<PathBuf> {
    let mut buf = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: `buf` holds PATH_MAX bytes, the most F_GETPATH writes, and `file` keeps the
    // descriptor open for the call.
    let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, buf.as_mut_ptr()) };
    if rc == -1 {
        return Err(io::Error::last_os_error());
    }
    let Some(end) = buf.iter().position(|b| *b == 0) else {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "the opened file's path is not terminated",
        ));
    };
    buf.truncate(end);
    Ok(PathBuf::from(OsString::from_vec(buf)))
}

/// The build folder `build` names, read against the checkout as cargo reads a path in a config
/// file under `root`.
fn target_dir(root: &Path, from: &Path, build: &toml::Table) -> Result<PathBuf, String> {
    match build.get("target-dir") {
        None => Err(format!("{} has no [build] target-dir", from.display())),
        Some(toml::Value::String(dir)) if !dir.is_empty() => Ok(root.join(dir)),
        Some(_) => Err(format!(
            "{} has a build.target-dir that is no folder path",
            from.display()
        )),
    }
}

/// The checkout's build folder as the check sees it, and whether it is an existing folder.
///
/// Only a `folder` that is `own`, the build folder the worktree hook claims for this checkout on
/// the build volume, compared in memory name by name, is looked up, and only from the build volume
/// ([`look_inside`]): the config file the requester writes sets `folder`, so a lookup of any other
/// path would tell the requester what lies there. Such a folder comes back as written and not a
/// folder, which the check refuses as not this worktree's own.
///
/// `own` is looked at and never followed. A folder there comes back as `own`, spelled as the
/// check spells it. A link there comes back as the path its own text names, read against `own`'s
/// folder, never looked up and not a folder: the answer depends only on that text, so a link
/// tells no one what lies at its target, and the check refuses it as not this worktree's own (or,
/// for a link naming `own` itself, as no existing folder). Anything else, or nothing, there is
/// `own`, not a folder. An entry for the operator names `own`, the service's own path, never
/// `folder`, a value the config file sets.
fn folder_state(
    folder: PathBuf,
    own: Option<&Path>,
    disk: &Path,
    unreadable: &mut Vec<String>,
) -> (PathBuf, bool) {
    let Some(own) = own.filter(|own| folder.as_path() == *own) else {
        return (folder, false);
    };
    let found = look_inside(own, Root::build_volume(disk), |walk, last| {
        Ok(match last {
            None | Some((_, libc::S_IFDIR)) => (own.to_path_buf(), true),
            Some((name, libc::S_IFLNK)) => {
                let target = link_at(walk.at(), name)?;
                let named = own
                    .parent()
                    .map_or_else(|| target.clone(), |up| up.join(&target));
                (named, false)
            }
            Some(_) => (own.to_path_buf(), false),
        })
    });
    match found {
        Ok(Some(state)) => state,
        Ok(None) => (own.to_path_buf(), false),
        Err(e) if e.kind() == ErrorKind::NotADirectory => (own.to_path_buf(), false),
        Err(e) => {
            unreadable.push(format!(
                "this worktree's own build folder {} cannot be read ({e})",
                own.display()
            ));
            (own.to_path_buf(), false)
        }
    }
}

/// Each Tauri crate of [`TAURI_MANIFESTS`] as [`Facts::tauri_crates`] holds it, read from the
/// checkout `root` through `checkout` and from the build volume `disk`.
///
/// Every name on the way to the manifest is looked at and never followed ([`kind_inside`]): a
/// link there could lead the run's build script, which writes into the crate's folder, into
/// another tree. The folder beside `own`, this worktree's own build folder, is looked at the same
/// way ([`look_inside`]): a link there could lead the build anywhere. A reason names only the
/// checkout's own paths, never the volume's.
fn tauri_crates(
    checkout: Root<'_>,
    root: &Path,
    own: Option<&Path>,
    disk: &Path,
) -> Vec<(&'static str, Result<(), String>)> {
    TAURI_MANIFESTS
        .iter()
        .map(|(manifest, suffix)| {
            let state = tauri_manifest_state(checkout, root, manifest).and_then(|()| {
                let own = own.ok_or_else(|| "the checkout has no folder name".to_string())?;
                tauri_sibling_state(&sibling_target_dir(own.into(), suffix), disk, manifest)
            });
            (*manifest, state)
        })
        .collect()
}

/// `Ok` when each folder on the way to `manifest` is a real folder and the manifest a real file.
fn tauri_manifest_state(checkout: Root<'_>, root: &Path, manifest: &str) -> Result<(), String> {
    let names: Vec<&str> = manifest.split('/').collect();
    for at in 1..=names.len() {
        let shown = names[..at].join("/");
        let last = at == names.len();
        let found = match kind_inside(&root.join(&shown), checkout) {
            Ok(found) => found,
            Err(_) => return Err(format!("{shown} in the checkout cannot be read")),
        };
        match (found, last) {
            (Some(Kind::Folder), false) | (Some(Kind::File), true) => {}
            (Some(Kind::Link), _) => return Err(format!("{shown} in the checkout is a link")),
            (None, _) => return Err(format!("{shown} in the checkout is missing")),
            (Some(_), false) => return Err(format!("{shown} in the checkout is not a folder")),
            (Some(_), true) => return Err(format!("{shown} in the checkout is not a file")),
        }
    }
    Ok(())
}

/// `Ok` when `sibling` on the build volume `disk` is absent, so cargo makes it, or a real folder.
fn tauri_sibling_state(sibling: &Path, disk: &Path, manifest: &str) -> Result<(), String> {
    let unfit =
        || format!("the build folder beside this worktree's own for {manifest} is not a folder");
    let found = look_inside(sibling, Root::build_volume(disk), |_, last| {
        Ok(matches!(last, None | Some((_, libc::S_IFDIR))))
    });
    match found {
        Ok(None) | Ok(Some(true)) => Ok(()),
        Ok(Some(false)) => Err(unfit()),
        Err(_) => Err(format!(
            "the build folder beside this worktree's own for {manifest} cannot be read"
        )),
    }
}

fn jobs_cap(from: PathBuf, build: &toml::Table) -> Result<JobsCap, String> {
    let Some(jobs) = build.get("jobs") else {
        return Err(format!("{} has no [build] jobs", from.display()));
    };
    match toml_jobs(jobs) {
        Ok(jobs) => Ok(JobsCap { jobs, from }),
        Err(why) => Err(format!("{}: {why}", from.display())),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use tempfile::TempDir;

    use super::*;
    use crate::heavy_queue::config::tests::GOOD;
    use crate::heavy_queue::request::{
        self, APP_DIR, Admitted, Denied, JOBS_ENV, KNIP_BIN, MOBILE_DIR, PLAYWRIGHT_BIN,
        UNREADABLE_FACTS, VITEST_BINS, VITEST_NO_ONLY, VITEST_WORKERS_ENV,
    };

    /// The one denial a job gets that passes every other check.
    fn unqualified() -> String {
        format!("the job is not qualified to run: {NO_OFFLINE_INPUTS}")
    }

    /// The checkout config as the repository tracks it: the one include, and a `[build]` table
    /// that sets nothing.
    const TRACKED: &str = concat!(
        "include = [{ path = \"../.hylla/cargo-build.toml\", optional = true }]\n\n",
        "[alias]\nxtask = \"run --quiet --package xtask --\"\n\n[build]\n",
    );

    /// An owned main checkout, its build volume, the service's state folder and the lanes made
    /// in it.
    struct Tree {
        _tmp: TempDir,
        root: PathBuf,
        main: PathBuf,
        disk: PathBuf,
        /// The common git folder's `worktrees`, where every lane's admin folder goes.
        admin_root: PathBuf,
        config: Config,
        env: Vec<(String, String)>,
    }

    /// A main checkout whose `.git` is the repository's own git folder.
    fn tree() -> Tree {
        let t = tree_with(|root| root.join("main").join(".git"));
        fs::create_dir_all(&t.admin_root).unwrap();
        t
    }

    /// This repository's layout: the owned root holds a bare repository, the main checkout at
    /// `main/` is one of its linked worktrees, and the lanes sit at `lanes/wt-<name>`.
    fn bare_tree() -> Tree {
        let mut t = tree_with(Path::to_path_buf);
        fs::create_dir_all(&t.main).unwrap();
        fs::write(
            t.root.join("HEAD"),
            "ref: refs/heads/main
",
        )
        .unwrap();
        fs::write(
            t.root.join("config"),
            "[core]
	bare = true
",
        )
        .unwrap();
        t.link(&t.main, &t.admin_root.join("main"));
        t.config.git_common_dir = Some(t.root.clone());
        t
    }

    fn tree_with(common: impl FnOnce(&Path) -> PathBuf) -> Tree {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let main = root.join("main");
        let disk = root.join("disk");
        let admin_root = common(&root).join("worktrees");
        fs::create_dir_all(&disk).unwrap();
        let home = root.join("home");
        fs::create_dir_all(&home).unwrap();
        let mut config = Config::parse(GOOD).unwrap();
        config.disk = disk.clone();
        config.state_dir = root.join("state");
        Tree {
            _tmp: tmp,
            root,
            main,
            disk,
            admin_root,
            config,
            env: vec![
                ("HOME".into(), home.display().to_string()),
                ("LANG".into(), "C".into()),
            ],
        }
    }

    impl Tree {
        fn admin(&self, name: &str) -> PathBuf {
            self.admin_root.join(format!("wt-{name}"))
        }

        /// Makes `tree` a linked worktree with admin folder `admin`, as git writes it with
        /// absolute paths.
        fn link(&self, tree: &Path, admin: &Path) {
            fs::create_dir_all(admin).unwrap();
            fs::write(
                admin.join("gitdir"),
                format!("{}\n", tree.join(".git").display()),
            )
            .unwrap();
            fs::write(admin.join("commondir"), "../..\n").unwrap();
            fs::write(tree.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
        }

        fn lane_path(&self, name: &str) -> PathBuf {
            self.root.join("lanes").join(format!("wt-{name}"))
        }

        /// The worktree `wt-<name>`, the lane of holder `name`, as the worktree hook leaves it: the
        /// metadata both ways with absolute paths, the tracked config, a cargo-build.toml capped
        /// at 6 and its build folder on the volume.
        fn lane(&mut self, name: &str) -> PathBuf {
            let lane = self.lane_path(name);
            let admin = self.admin(name);
            fs::create_dir_all(lane.join(".cargo")).unwrap();
            fs::create_dir_all(lane.join(".hylla")).unwrap();
            self.link(&lane, &admin);
            fs::write(lane.join(CARGO_CONFIG), TRACKED).unwrap();
            let folder = self.folder(name);
            fs::create_dir_all(&folder).unwrap();
            self.cargo_build(
                &lane,
                &format!("[build]\ntarget-dir = \"{}\"\njobs = 6\n", folder.display()),
            );
            lane
        }

        fn folder(&self, name: &str) -> PathBuf {
            self.disk.join(format!("hylla-build-wt-{name}"))
        }

        fn cargo_build(&self, lane: &Path, text: &str) {
            fs::write(lane.join(CARGO_BUILD), text).unwrap();
        }

        fn reader(&self) -> GitFactsReader {
            GitFactsReader::new(self.main.clone()).with_env(self.env.clone())
        }

        fn read(&self, holder: &str, lane: &Path) -> Facts {
            self.reader().read(&self.config, &request_for(holder, lane))
        }

        fn check(&self, holder: &str, lane: &Path) -> Result<Admitted, Denied> {
            let request = request_for(holder, lane);
            request::check(
                &self.config,
                &request,
                &self.reader().read(&self.config, &request),
            )
        }

        /// What the requester hears of the denial.
        fn denied(&self, holder: &str, lane: &Path) -> String {
            match self.check(holder, lane) {
                Ok(admitted) => panic!("admitted {admitted:?}"),
                Err(denied) => denied.reason,
            }
        }

        /// The operator's detail of a denial for inputs the reader could not read, once it is
        /// shown that the requester hears only the fixed reason, which names no path of the tree.
        fn denied_unread(&self, holder: &str, lane: &Path) -> String {
            match self.check(holder, lane) {
                Ok(admitted) => panic!("admitted {admitted:?}"),
                Err(Denied { reason, detail }) => {
                    assert_eq!(reason, UNREADABLE_FACTS);
                    assert!(
                        !reason.contains(&self.root.display().to_string()),
                        "{reason}"
                    );
                    detail.expect("the operator keeps what could not be read")
                }
            }
        }

        /// Whether the request passes every check but the one no repository job passes yet.
        fn only_unqualified(&self, holder: &str, lane: &Path) -> bool {
            self.denied(holder, lane) == unqualified()
        }

        /// What the check would admit were the job's dependencies verified offline inputs.
        fn admitted_if_qualified(&self, holder: &str, lane: &Path) -> Admitted {
            let request = request_for(holder, lane);
            let mut facts = self.reader().read(&self.config, &request);
            assert_eq!(facts.dependency_inputs, Err(NO_OFFLINE_INPUTS.to_string()));
            facts.dependency_inputs = Ok(());
            request::check(&self.config, &request, &facts).unwrap()
        }
    }

    /// Holder `name`'s request for `lane`. Holder `name`'s lane is `wt-<name>`, and the service
    /// sets a request's holder to that folder name.
    fn request_for(name: &str, lane: &Path) -> Request {
        Request {
            holder: format!("wt-{name}"),
            key: "k1".into(),
            checkout: lane.to_path_buf(),
            argv: ["cargo", "check", "--locked", "-p", "xtask"]
                .map(String::from)
                .to_vec(),
            env: BTreeMap::new(),
        }
    }

    /// Takes every permission from `dir` until the guard drops, so the temporary folder can go.
    /// Assumes a non-root run: root ignores these permission bits.
    struct Unreadable(PathBuf);

    impl Unreadable {
        fn new(dir: &Path) -> Self {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o000)).unwrap();
            Self(dir.to_path_buf())
        }
    }

    impl Drop for Unreadable {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
    }

    #[test]
    fn a_lane_the_hook_made_reads_every_fact_and_is_admitted_with_its_numeric_cap() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        let facts = t.read("ada", &ada);
        assert_eq!(facts.main_checkout, t.main);
        assert_eq!(facts.checkout.as_deref(), Some(ada.as_path()));
        // Only the requested lane is a root of the read, so no other lane is listed.
        assert_eq!(facts.worktrees, [ada.clone(), t.main.clone()]);
        assert!(!facts.worktrees.contains(&bo));
        assert!(!facts.gate_marked);
        assert_eq!(facts.build_folder, Some(t.folder("ada")));
        assert!(facts.build_folder_is_dir);
        let cap = JobsCap {
            jobs: 6,
            from: PathBuf::from(CARGO_BUILD),
        };
        assert_eq!(facts.config_jobs, Ok(cap.clone()));
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert_eq!(facts.service_env, [("LANG".to_string(), "C".to_string())]);
        assert_eq!(t.denied("ada", &ada), unqualified());
        let admitted = t.admitted_if_qualified("ada", &ada);
        assert_eq!(admitted.jobs, cap);
        assert_eq!(admitted.cwd, ada);
        let job = facts.job.unwrap();
        assert_eq!(job.cwd, ada, "the config is read where the run starts");
        assert_eq!(admitted.home, job.home);
        let mut env = admitted.env;
        assert_eq!(
            env.remove(request::SCRATCH_ROOT_ENV),
            Some(t.config.disk.display().to_string()),
            "the run's scratch root is its build volume"
        );
        assert_eq!(env, job.env, "the run gets the env it was checked with");
    }

    #[test]
    fn a_lower_cap_is_read_as_its_number() {
        let mut t = tree();
        let ada = t.lane("ada");
        let folder = t.folder("ada");
        for jobs in [1, 3] {
            t.cargo_build(
                &ada,
                &format!(
                    "[build]\ntarget-dir = \"{}\"\njobs = {jobs}\n",
                    folder.display()
                ),
            );
            assert_eq!(t.read("ada", &ada).config_jobs.unwrap().jobs, jobs);
        }
    }

    #[test]
    fn relative_worktree_metadata_is_followed() {
        let mut t = tree();
        let ada = t.lane("ada");
        fs::write(
            t.admin("ada").join("gitdir"),
            "../../../../lanes/wt-ada/.git\n",
        )
        .unwrap();
        fs::write(
            ada.join(".git"),
            "gitdir: ../../main/.git/worktrees/wt-ada\n",
        )
        .unwrap();
        assert_eq!(t.read("ada", &ada).worktrees, [ada.clone(), t.main.clone()]);
        assert!(t.only_unqualified("ada", &ada));
    }

    #[test]
    fn a_removed_or_foreign_worktree_is_not_listed() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        // bo's folder goes; its metadata stays, as before a prune.
        fs::remove_dir_all(&bo).unwrap();
        let facts = t.read("ada", &ada);
        assert_eq!(facts.worktrees, [ada.clone(), t.main.clone()]);
        // cy copies ada's .git file, and an admin entry names cy, so the two disagree.
        let cy = t.lane("cy");
        fs::write(
            cy.join(".git"),
            format!("gitdir: {}\n", t.admin("ada").display()),
        )
        .unwrap();
        let facts = t.read("cy", &cy);
        assert!(!facts.worktrees.contains(&cy), "{:?}", facts.worktrees);
        assert!(t.denied("cy", &cy).contains("worktree list"));
        // A folder no admin entry names is no worktree either, and is never looked up.
        fs::remove_dir_all(t.admin("cy")).unwrap();
        fs::write(
            cy.join(".git"),
            format!("gitdir: {}\n", t.admin("cy").display()),
        )
        .unwrap();
        assert!(
            t.denied("cy", &cy)
                .contains("not a canonical worktree path")
        );
    }

    #[test]
    fn a_main_checkout_that_cannot_be_read_denies_every_request() {
        let mut t = tree();
        let ada = t.lane("ada");
        let worktrees = t.main.join(".git").join("worktrees");
        {
            let _guard = Unreadable::new(&worktrees);
            let facts = t.read("ada", &ada);
            assert!(
                facts
                    .unreadable
                    .iter()
                    .any(|u| u.contains("cannot be read")),
                "{:?}",
                facts.unreadable
            );
            // The lane is not told its path is wrong: the service could not read git's records.
            assert!(facts.identity_unreadable);
            assert!(facts.bound.is_err());
            let denied = request::lane_of(&t.config, &ada, &facts).unwrap_err();
            assert_eq!(denied.reason, UNREADABLE_FACTS);
            let why = t.denied_unread("ada", &ada);
            assert!(why.contains("cannot be read"), "{why}");
        }
        fs::rename(t.main.join(".git"), t.root.join("git")).unwrap();
        fs::write(t.main.join(".git"), "gitdir: elsewhere\n").unwrap();
        let why = t.denied_unread("ada", &ada);
        assert!(why.contains("no main checkout"), "{why}");
        fs::remove_dir_all(&t.main).unwrap();
        let why = t.denied_unread("ada", &ada);
        assert!(why.contains("cannot be resolved"), "{why}");
    }

    #[test]
    fn the_gate_checkout_is_never_a_queue_job() {
        let mut t = tree();
        let ada = t.lane("ada");
        fs::write(ada.join(GATE_CHECKOUT), "").unwrap();
        assert!(t.read("ada", &ada).gate_marked);
        assert!(t.denied("ada", &ada).contains("gate's checkout"));
        fs::remove_file(ada.join(GATE_CHECKOUT)).unwrap();
        fs::create_dir(ada.join(GATE_CHECKOUT)).unwrap();
        assert!(
            t.read("ada", &ada).gate_marked,
            "a folder there marks it too"
        );
        fs::remove_dir(ada.join(GATE_CHECKOUT)).unwrap();
        let _guard = Unreadable::new(&ada.join(".hylla"));
        let facts = t.read("ada", &ada);
        assert!(facts.gate_marked, "a marker that cannot be read marks it");
        assert!(!facts.unreadable.is_empty());
        assert!(
            facts.identity_unreadable,
            "the mark decides whether it is a lane"
        );
    }

    #[test]
    fn a_cargo_build_toml_that_proves_no_cap_is_denied_with_why() {
        let mut t = tree();
        let ada = t.lane("ada");
        let folder = t.folder("ada");
        let target = format!("target-dir = \"{}\"\n", folder.display());
        for (text, why) in [
            ("[build\n".to_string(), "cannot be parsed"),
            (format!("[build]\n{target}"), "has no [build] jobs"),
            (format!("[build]\n{target}jobs = 0\n"), "0 is no cap"),
            (format!("[build]\n{target}jobs = 7\n"), "above the cap"),
            (format!("[build]\n{target}jobs = -1\n"), "counts back"),
            (format!("[build]\n{target}jobs = \"6\"\n"), "is a string"),
            (
                format!("[build]\n{target}jobs = \"default\"\n"),
                "is a string",
            ),
            (
                format!("[build]\n{target}jobs = 6\nrustflags = []\n"),
                "build.rustflags",
            ),
            (
                format!("include = [\"more.toml\"]\n[build]\n{target}jobs = 6\n"),
                "has `include`",
            ),
        ] {
            t.cargo_build(&ada, &text);
            let facts = t.read("ada", &ada);
            let err = facts.config_jobs.clone().unwrap_err();
            assert!(err.contains(why), "{text}: {err}");
            let denied = t.denied("ada", &ada);
            assert!(
                denied.contains("no capped build folder"),
                "{text}: {denied}"
            );
            assert!(denied.contains(why), "{text}: {denied}");
        }
        fs::remove_file(ada.join(CARGO_BUILD)).unwrap();
        let facts = t.read("ada", &ada);
        assert_eq!(facts.build_folder, None);
        let denied = t.denied("ada", &ada);
        assert!(denied.contains("names no build folder"), "{denied}");
        assert!(denied.contains("is missing"), "{denied}");
    }

    #[test]
    fn a_checkout_config_that_breaks_the_chain_proves_no_cap() {
        let mut t = tree();
        let ada = t.lane("ada");
        let include = "include = [{ path = \"../.hylla/cargo-build.toml\", optional = true }]\n";
        for (text, why) in [
            ("[build]\n".to_string(), "includes no"),
            (
                format!("{include}[build]\njobs = 12\n"),
                "sets build.jobs itself",
            ),
            (
                format!("{include}[build]\ntarget-dir = \"/tmp/t\"\n"),
                "sets build.target-dir itself",
            ),
            (
                "include = [\"../.hylla/cargo-build.toml\", \"../.hylla/more.toml\"]\n".to_string(),
                "includes 2 files",
            ),
            (
                "include = [\"../other.toml\"]\n".to_string(),
                "not ../.hylla",
            ),
            (
                "include = [{ path = \"../.hylla/cargo-build.toml\", when = 1 }]\n".to_string(),
                "not ../.hylla",
            ),
            ("include = [\n".to_string(), "cannot be parsed"),
        ] {
            fs::write(ada.join(CARGO_CONFIG), &text).unwrap();
            let err = t.read("ada", &ada).config_jobs.unwrap_err();
            assert!(err.contains(why), "{text}: {err}");
            assert!(t.denied("ada", &ada).contains(why), "{text}");
        }
        fs::write(
            ada.join(CARGO_CONFIG),
            "include = \"../.hylla/cargo-build.toml\"\n",
        )
        .unwrap();
        assert!(
            t.only_unqualified("ada", &ada),
            "the one include as a plain string"
        );
        fs::write(ada.join(CARGO_CONFIG), TRACKED).unwrap();
        fs::write(ada.join(CARGO_CONFIG_LEGACY), "").unwrap();
        let err = t.read("ada", &ada).config_jobs.unwrap_err();
        assert!(err.contains("in place of"), "{err}");
        fs::remove_file(ada.join(CARGO_CONFIG_LEGACY)).unwrap();
        fs::remove_file(ada.join(CARGO_CONFIG)).unwrap();
        let err = t.read("ada", &ada).config_jobs.unwrap_err();
        assert!(err.contains("is missing"), "{err}");
    }

    #[test]
    fn a_build_folder_that_is_missing_or_elsewhere_is_denied() {
        let mut t = tree();
        let ada = t.lane("ada");
        fs::remove_dir(t.folder("ada")).unwrap();
        let facts = t.read("ada", &ada);
        assert_eq!(facts.build_folder, Some(t.folder("ada")));
        assert!(!facts.build_folder_is_dir);
        let shown = t.folder("ada").display().to_string();
        let denied = t.check("ada", &ada).unwrap_err();
        assert!(
            denied.reason.contains("not an existing folder"),
            "{denied:?}"
        );
        assert!(!denied.reason.contains(&shown), "{denied:?}");
        assert!(denied.detail.is_some_and(|d| d.contains(&shown)));
        // A link at the folder's place leads to another lane's folder, the one a leak would name.
        let bo_folder = t.folder("bo");
        fs::create_dir_all(&bo_folder).unwrap();
        std::os::unix::fs::symlink(&bo_folder, t.folder("ada")).unwrap();
        assert_eq!(t.read("ada", &ada).build_folder, Some(bo_folder.clone()));
        let denied = t.check("ada", &ada).unwrap_err();
        assert!(
            denied
                .reason
                .contains("not this worktree's own build folder"),
            "{denied:?}"
        );
        let target = bo_folder.display().to_string();
        assert!(!denied.reason.contains(&target), "{denied:?}");
        assert!(!denied.reason.contains("wt-bo"), "{denied:?}");
        assert!(
            denied
                .detail
                .as_deref()
                .is_some_and(|d| !d.contains(&target)),
            "the detail names the expected folder, not the link's target: {denied:?}"
        );
    }

    #[test]
    fn a_jobs_key_in_the_service_env_is_denied() {
        let mut t = tree();
        let ada = t.lane("ada");
        t.env.push((JOBS_ENV.into(), "4".into()));
        let why = t.denied("ada", &ada);
        assert!(why.contains("in the service's env"), "{why}");
    }

    #[test]
    fn a_checkout_config_with_env_another_key_or_an_unreviewed_alias_proves_no_cap() {
        let mut t = tree();
        let ada = t.lane("ada");
        let include = "include = [{ path = \"../.hylla/cargo-build.toml\", optional = true }]\n";
        for (text, why) in [
            (
                format!("{include}[env]\nCARGO_BUILD_JOBS = \"12\"\n"),
                "has `env`",
            ),
            (
                format!("{include}[target.x]\nrunner = \"r\"\n"),
                "has `target`",
            ),
            (
                format!("{include}[alias]\nclippy = \"build -j 64\"\n"),
                "[alias]",
            ),
            (
                format!("{include}[alias]\nfmt = \"build -j 64\"\n"),
                "[alias] entry `fmt`",
            ),
            (
                format!("{include}[alias]\nnextest = [\"build\", \"--jobs\", \"64\"]\n"),
                "[alias]",
            ),
            (
                format!("{include}[alias]\nxtask = \"run -j 12 --package xtask --\"\n"),
                "[alias]",
            ),
            (
                format!(
                    "{include}[alias]\nxtask = \"run --quiet --package xtask --\"\nb = \"build\"\n"
                ),
                "[alias]",
            ),
            (format!("{include}alias = 1\n"), "[alias]"),
        ] {
            fs::write(ada.join(CARGO_CONFIG), &text).unwrap();
            let err = t.read("ada", &ada).config_jobs.unwrap_err();
            assert!(err.contains(why), "{text}: {err}");
            assert!(t.denied("ada", &ada).contains(why), "{text}");
        }
        fs::write(ada.join(CARGO_CONFIG), format!("{include}[build]\n")).unwrap();
        assert!(t.only_unqualified("ada", &ada), "no alias at all");
        fs::write(ada.join(CARGO_CONFIG), TRACKED).unwrap();
        assert!(t.only_unqualified("ada", &ada), "the reviewed alias");
    }

    #[test]
    fn a_config_value_never_reaches_a_denial_or_its_detail() {
        const MARK: &str = "CFGMARK-91c2";
        let mut t = tree();
        let ada = t.lane("ada");
        let include = "include = [{ path = \"../.hylla/cargo-build.toml\", optional = true }]\n";
        let folder = t.folder("ada");
        let build = format!("[build]\ntarget-dir = \"{}\"\njobs = 6\n", folder.display());
        // Where a marked case is refused: the reader's config chain, with the words its reason
        // holds, or the build folder check, with the words of that denial.
        enum Refused {
            Config(&'static str),
            Folder(&'static str),
        }
        let checkout_cases = [
            (
                format!("include = [{{ path = \"../{MARK}.toml\", optional = true }}]\n"),
                Refused::Config("has an include entry that is not"),
            ),
            (
                format!("include = \"{MARK}\"\n"),
                Refused::Config("has an include entry that is not"),
            ),
            (
                format!("{include}[alias]\n{MARK} = \"build\"\n"),
                Refused::Config("an [alias] entry other than the reviewed one"),
            ),
            (
                format!("{include}[alias]\nxtask = \"run {MARK}\"\n"),
                Refused::Config("[alias] entry `xtask` set to another value"),
            ),
            (
                format!("{include}{MARK} = 1\n"),
                Refused::Config("a top-level key cargo does not define"),
            ),
            (
                format!("{include}x = \"{MARK}\n"),
                Refused::Config("cannot be parsed"),
            ),
        ];
        let build_cases = [
            (
                format!("{MARK} = 1\n{build}"),
                Refused::Config("a top-level key cargo does not define"),
            ),
            (
                format!("{build}{MARK} = 1\n"),
                Refused::Config("a [build] key cargo does not define"),
            ),
            (
                format!("[build]\ntarget-dir = \"{MARK}\"\njobs = 6\n"),
                Refused::Folder("not this worktree's own build folder"),
            ),
            (
                format!("[build]\ntarget-dir = [\"{MARK}\"]\njobs = 6\n"),
                Refused::Config("has a build.target-dir that is no folder path"),
            ),
            (
                format!(
                    "[build]\ntarget-dir = \"{}\"\njobs = \"{MARK}\"\n",
                    folder.display()
                ),
                Refused::Config("jobs is a string"),
            ),
        ];
        let cases = checkout_cases
            .iter()
            .map(|(text, refused)| (text, refused, true))
            .chain(
                build_cases
                    .iter()
                    .map(|(text, refused)| (text, refused, false)),
            );
        for (text, refused, in_checkout) in cases {
            let (config, cargo_build) = if in_checkout {
                (text.as_str(), build.as_str())
            } else {
                (TRACKED, text.as_str())
            };
            fs::write(ada.join(CARGO_CONFIG), config).unwrap();
            t.cargo_build(&ada, cargo_build);
            let config_jobs = t.read("ada", &ada).config_jobs;
            let denied = t.check("ada", &ada).unwrap_err();
            // Each case reaches its own refusal, so the checks below see a config value's path
            // through the reader, never the unqualified job that every repository job gets.
            match refused {
                Refused::Config(why) => {
                    let err = config_jobs.as_ref().unwrap_err();
                    assert!(err.contains(why), "{text}: {err}");
                    assert!(denied.reason.contains(why), "{text}: {denied:?}");
                }
                Refused::Folder(why) => {
                    assert!(config_jobs.is_ok(), "{text}: {config_jobs:?}");
                    assert!(denied.reason.contains(why), "{text}: {denied:?}");
                }
            }
            assert_ne!(denied.reason, unqualified(), "{text}");
            if let Err(why) = &config_jobs {
                assert!(!why.contains(MARK), "{text}: {why}");
            }
            assert!(!denied.reason.contains(MARK), "{text}: {denied:?}");
            assert!(
                denied.detail.as_deref().is_none_or(|d| !d.contains(MARK)),
                "{text}: {denied:?}"
            );
        }
        // The reader takes only jobs and target-dir from the checkout config's [build], and
        // refuses those two there, so another key there reaches no refusal: the cap comes from
        // cargo-build.toml alone, the facts hold nothing of the key, and the one denial is the
        // unqualified job's.
        fs::write(
            ada.join(CARGO_CONFIG),
            format!("{include}[build]\n{MARK} = 1\n"),
        )
        .unwrap();
        t.cargo_build(&ada, &build);
        let facts = t.read("ada", &ada);
        assert_eq!(facts.config_jobs.as_ref().map(|cap| cap.jobs), Ok(6));
        assert!(!format!("{facts:?}").contains(MARK), "{facts:?}");
        assert!(t.only_unqualified("ada", &ada));
        // The control: the tracked files pass every check but the unqualified job.
        fs::write(ada.join(CARGO_CONFIG), TRACKED).unwrap();
        t.cargo_build(&ada, &build);
        assert!(t.only_unqualified("ada", &ada));
    }

    #[test]
    fn a_config_inside_the_checkout_above_the_working_directory_proves_no_cap() {
        let mut t = tree();
        let ada = t.lane("ada");
        let cwd = ada.join("app").join("src");
        fs::create_dir_all(&cwd).unwrap();
        for dir in [cwd.clone(), ada.join("app")] {
            let folder = dir.join(".cargo");
            fs::create_dir_all(&folder).unwrap();
            for name in ["config.toml", "config"] {
                let path = folder.join(name);
                for (text, why) in [
                    ("[alias]\nclippy = \"build -j 64\"\n", "sets alias.clippy"),
                    ("[alias]\nfmt = \"build -j 64\"\n", "sets alias.fmt"),
                    (
                        "[alias]\nnextest = [\"test\", \"-j\", \"64\"]\n",
                        "sets alias.nextest",
                    ),
                    (
                        "[alias]\nxtask = \"run -j 64 --package xtask --\"\n",
                        "sets alias.xtask",
                    ),
                    (
                        "[env]\nCARGO_BUILD_JOBS = \"12\"\n",
                        "sets env.CARGO_BUILD_JOBS",
                    ),
                    ("include = [\"more.toml\"]\n", "includes other files"),
                    ("[alias\n", "cannot be parsed"),
                ] {
                    fs::write(&path, text).unwrap();
                    let err = check_outer_configs(Root::checkout(&ada), &cwd).unwrap_err();
                    assert!(err.contains(why), "{}: {text}: {err}", path.display());
                    assert_named_inside(&err, &ada, &path);
                }
                // Keys that cannot change the run's jobs or subcommand pass.
                fs::write(
                    &path,
                    "[alias]\nb = \"build\"\n[env]\nRUST_LOG = \"x\"\n[build]\njobs = 64\n",
                )
                .unwrap();
                assert_eq!(
                    check_outer_configs(Root::checkout(&ada), &cwd),
                    Ok(()),
                    "{}",
                    path.display()
                );
                fs::remove_file(&path).unwrap();
            }
        }
        assert!(t.only_unqualified("ada", &ada));
    }

    #[test]
    fn a_config_above_the_checkout_is_never_looked_at() {
        let mut t = tree();
        let ada = t.lane("ada");
        let poison = "include = [\"more.toml\"]\n[alias]\nclippy = \"build -j 64\"\n\
                      [env]\nCARGO_BUILD_JOBS = \"64\"\n";
        let mut guards = Vec::new();
        for dir in [t.root.join("lanes"), t.root.clone()] {
            let folder = dir.join(".cargo");
            fs::create_dir_all(&folder).unwrap();
            for name in ["config.toml", "config"] {
                fs::write(folder.join(name), poison).unwrap();
            }
            // Even a look for a file there would now fail and show in the facts.
            guards.push(Unreadable::new(&folder));
        }
        let facts = t.read("ada", &ada);
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert_eq!(facts.config_jobs.unwrap().jobs, 6);
        assert!(t.only_unqualified("ada", &ada));
        assert_eq!(check_outer_configs(Root::checkout(&ada), &ada), Ok(()));
        // The fixture's reader does not look there either.
        let request = request_for("ada", &ada);
        let reader = t.reader().fixture_job_only();
        let facts = reader.read(&t.config, &request);
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert!(request::check(&t.config, &request, &facts).is_ok());
    }

    #[test]
    fn the_operators_home_and_cargo_home_are_never_read_and_never_reach_the_run() {
        // The lanes sit below the operator's home, as every checkout here does, and its Cargo
        // home holds a config that would change the run.
        let mut t = tree();
        let ada = t.lane("ada");
        let home = t.root.clone();
        let cargo = home.join(".cargo");
        fs::create_dir_all(&cargo).unwrap();
        let poison = "include = [\"more.toml\"]\n[alias]\nclippy = \"build -j 64\"\n\
                      [env]\nCARGO_BUILD_JOBS = \"64\"\n";
        for name in ["config.toml", "config"] {
            fs::write(cargo.join(name), poison).unwrap();
        }
        t.env.retain(|(k, _)| k != "HOME");
        t.env.push(("HOME".into(), home.display().to_string()));
        t.env
            .push(("CARGO_HOME".into(), cargo.display().to_string()));
        t.env
            .push(("TMPDIR".into(), home.join("tmp").display().to_string()));
        // Any look into the poisoned Cargo home would now fail and show in the facts.
        let _guard = Unreadable::new(&cargo);
        let facts = t.read("ada", &ada);
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert_eq!(facts.config_jobs.clone().unwrap().jobs, 6);
        assert!(
            !facts
                .service_env
                .iter()
                .any(|(k, _)| k == "HOME" || k == "CARGO_HOME" || k == "TMPDIR"),
            "{:?}",
            facts.service_env
        );
        let job = facts.job.clone().unwrap();
        assert!(job.home.root.starts_with(&t.config.state_dir), "{job:?}");
        assert_eq!(job.env["HOME"], job.home.home().display().to_string());
        assert_eq!(
            job.env["CARGO_HOME"],
            job.home.cargo_home().display().to_string()
        );
        assert_eq!(job.env["TMPDIR"], job.home.tmp().display().to_string());
        assert_eq!(job.env["CARGO_NET_OFFLINE"], "true");
        let shown = cargo.display().to_string();
        assert!(!job.env.values().any(|v| v.starts_with(&shown)), "{job:?}");
        assert!(t.only_unqualified("ada", &ada));
    }

    #[test]
    fn every_repository_job_is_unqualified_with_no_verified_offline_inputs() {
        let mut t = tree();
        assert_eq!(t.config.run_env, RunEnv::Sealed, "sealed is the default");
        let ada = t.lane("ada");
        let facts = t.read("ada", &ada);
        assert_eq!(facts.dependency_inputs, Err(NO_OFFLINE_INPUTS.to_string()));
        assert_eq!(t.denied("ada", &ada), unqualified());
    }

    impl Tree {
        /// Sets `run_env = "operator"` and a made-up service environment whose `HOME`,
        /// `CARGO_HOME`, `RUSTUP_HOME` and `TMPDIR` lie in the tree, never the test process's own.
        /// Gives the Cargo home, made empty.
        fn operator(&mut self) -> PathBuf {
            self.config.run_env = RunEnv::Operator;
            let home = self.root.join("home");
            let cargo = self.root.join("cargo-home");
            let rustup = self.root.join("rustup");
            let tmp = self.root.join("tmp");
            fs::create_dir_all(&cargo).unwrap();
            self.env = vec![
                ("HOME".into(), home.display().to_string()),
                ("CARGO_HOME".into(), cargo.display().to_string()),
                ("RUSTUP_HOME".into(), rustup.display().to_string()),
                ("RUSTUP_TOOLCHAIN".into(), "nightly".into()),
                ("CARGO_NET_OFFLINE".into(), "true".into()),
                ("TMPDIR".into(), tmp.display().to_string()),
                ("LANG".into(), "C".into()),
                ("SECRET".into(), "s".into()),
            ];
            cargo
        }
    }

    #[test]
    fn an_operator_repository_job_qualifies_with_the_services_home_and_cargo_home() {
        let mut t = tree();
        let ada = t.lane("ada");
        let cargo = t.operator();
        let facts = t.read("ada", &ada);
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert_eq!(facts.dependency_inputs, Ok(()));
        let keys: Vec<&str> = facts.service_env.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            keys,
            ["HOME", "CARGO_HOME", "RUSTUP_HOME", "TMPDIR", "LANG"]
        );
        let admitted = t.check("ada", &ada).unwrap();
        let env = &admitted.env;
        let keys: Vec<&str> = env.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "CARGO_HOME",
                "CASCADE_SCRATCH_ROOT",
                "HOME",
                "LANG",
                "PATH",
                "RUSTUP_HOME",
                "TMPDIR"
            ]
        );
        assert_eq!(env["HOME"], t.root.join("home").display().to_string());
        assert_eq!(env["CARGO_HOME"], cargo.display().to_string());
        assert_eq!(env["PATH"], t.config.path);
        let owned = t.config.state_dir.display().to_string();
        assert!(
            !env.values().any(|v| v.starts_with(&owned)),
            "no owned folder reaches the env: {env:?}"
        );
        assert_eq!(
            admitted.home,
            RunHome::of(&t.config.state_dir, "wt-ada", "k1"),
            "the owned folders are still named"
        );
        assert_eq!(admitted.cwd, ada);
        let mut env = admitted.env;
        assert_eq!(
            env.remove(request::SCRATCH_ROOT_ENV),
            Some(t.config.disk.display().to_string())
        );
        assert_eq!(env, facts.job.unwrap().env);
    }

    #[test]
    fn an_operator_request_cannot_add_home_or_cargo_home() {
        let mut t = tree();
        let ada = t.lane("ada");
        t.operator();
        for key in ["HOME", "CARGO_HOME", "CARGO_NET_OFFLINE", "SECRET"] {
            let mut req = request_for("ada", &ada);
            req.env.insert(key.into(), "/elsewhere".into());
            let facts = t.reader().read(&t.config, &req);
            let why = request::check(&t.config, &req, &facts).unwrap_err().reason;
            assert!(why.contains("is not allowed; only"), "{key}: {why}");
        }
    }

    #[test]
    fn the_dispatch_recheck_reads_an_operator_run_as_its_submit_did() {
        let mut t = tree();
        let ada = t.lane("ada");
        t.operator();
        let submit = t.check("ada", &ada).unwrap();
        let dispatch = t.check("ada", &ada).unwrap();
        assert_eq!(submit, dispatch);
        // A service whose Cargo home moved between the two reads admits another run, so the
        // whole-Admitted comparison at dispatch sees the change.
        let moved = t.root.join("cargo-moved");
        fs::create_dir_all(&moved).unwrap();
        for (k, v) in &mut t.env {
            if k == "CARGO_HOME" {
                *v = moved.display().to_string();
            }
        }
        let dispatch = t.check("ada", &ada).unwrap();
        assert_ne!(submit, dispatch);
        assert_eq!(dispatch.env["CARGO_HOME"], moved.display().to_string());
    }

    #[test]
    fn a_jobs_setting_or_an_unproven_key_in_the_operators_cargo_home_is_refused() {
        let mut t = tree();
        let ada = t.lane("ada");
        let cargo = t.operator();
        for name in ["config.toml", "config"] {
            for (text, why) in [
                ("[build]\njobs = 4\n", "sets build.jobs"),
                ("[build]\njobs = \"default\"\n", "sets build.jobs"),
                ("build = 3\n", "has a build that is not a table"),
                ("[alias]\nnextest = \"b\"\n", "sets alias.nextest"),
                ("[env]\nCARGO_BUILD_JOBS = \"8\"\n", "CARGO_BUILD_JOBS"),
                ("include = [\"more.toml\"]\n", "includes other files"),
                ("[build\n", "cannot be parsed"),
            ] {
                fs::write(cargo.join(name), text).unwrap();
                let denied = t.check("ada", &ada).unwrap_err();
                assert!(denied.reason.contains(why), "{name} {text:?}: {denied:?}");
                let label = format!("the service's Cargo home {name}");
                assert!(denied.reason.contains(&label), "{denied:?}");
                let shown = t.root.display().to_string();
                assert!(!denied.reason.contains(&shown), "{denied:?}");
                fs::remove_file(cargo.join(name)).unwrap();
            }
        }
    }

    #[test]
    fn an_operator_cargo_home_config_that_sets_no_jobs_or_none_at_all_is_admitted() {
        let mut t = tree();
        let ada = t.lane("ada");
        let cargo = t.operator();
        fs::write(
            cargo.join("config.toml"),
            "[net]\ngit-fetch-with-cli = true\n[build]\ntarget-dir = \"/elsewhere\"\n",
        )
        .unwrap();
        assert!(t.check("ada", &ada).is_ok());
        fs::remove_dir_all(&cargo).unwrap();
        assert!(
            t.check("ada", &ada).is_ok(),
            "a missing Cargo home holds no config"
        );
    }

    #[test]
    fn an_operator_run_with_no_cargo_home_set_reads_cargo_in_home() {
        let mut t = tree();
        let ada = t.lane("ada");
        t.operator();
        t.env.retain(|(k, _)| k != "CARGO_HOME");
        let in_home = t.root.join("home").join(".cargo");
        fs::create_dir_all(&in_home).unwrap();
        fs::write(in_home.join("config.toml"), "[build]\njobs = 4\n").unwrap();
        let facts = t.read("ada", &ada);
        assert!(!facts.job.unwrap().env.contains_key("CARGO_HOME"));
        let why = t.denied("ada", &ada);
        assert!(why.contains("sets build.jobs"), "{why}");
        fs::remove_file(in_home.join("config.toml")).unwrap();
        assert!(t.check("ada", &ada).is_ok());
    }

    #[test]
    fn an_operator_run_with_no_known_cargo_home_is_denied() {
        let mut t = tree();
        let ada = t.lane("ada");
        t.operator();
        t.env.retain(|(k, _)| k != "CARGO_HOME" && k != "HOME");
        let why = t.denied("ada", &ada);
        assert!(why.contains("neither CARGO_HOME nor HOME"), "{why}");
    }

    #[test]
    fn an_operator_cargo_home_config_linked_outside_it_tells_only_the_operator() {
        let mut t = tree();
        let ada = t.lane("ada");
        let cargo = t.operator();
        let outside = t.root.join("elsewhere.toml");
        fs::write(&outside, "[build]\njobs = 64\n").unwrap();
        std::os::unix::fs::symlink(&outside, cargo.join("config.toml")).unwrap();
        let detail = t.denied_unread("ada", &ada);
        assert!(
            detail.contains(&cargo.join("config.toml").display().to_string()),
            "{detail}"
        );
    }

    #[test]
    fn a_run_whose_owned_folders_already_exist_proves_no_cap() {
        let mut t = tree();
        let ada = t.lane("ada");
        let home = RunHome::of(&t.config.state_dir, "wt-ada", "k1");
        fs::create_dir_all(&home.root).unwrap();
        let facts = t.read("ada", &ada);
        assert_eq!(facts.job.clone().unwrap_err(), OUTSIDE_UNPROVEN);
        assert!(facts.config_jobs.is_err());
        // A run input that cannot be proven leaves the lane its own runs.
        assert!(!facts.identity_unreadable);
        assert_eq!(
            request::lane_of(&t.config, &ada, &facts).as_deref(),
            Ok("wt-ada")
        );
        // The run's home lies in the service's state folder: only the operator's detail names it.
        let detail = t.denied_unread("ada", &ada);
        assert!(detail.contains("made fresh"), "{detail}");
        assert!(
            detail.contains(&home.root.display().to_string()),
            "{detail}"
        );
        fs::remove_dir(&home.root).unwrap();
        assert!(t.only_unqualified("ada", &ada));
    }

    #[test]
    fn a_config_in_the_runs_owned_cargo_home_proves_no_cap() {
        let mut t = tree();
        let ada = t.lane("ada");
        let home = RunHome::of(&t.config.state_dir, "wt-ada", "k1");
        fs::create_dir_all(home.cargo_home()).unwrap();
        for name in ["config.toml", "config"] {
            let path = home.cargo_home().join(name);
            fs::write(&path, "").unwrap();
            let why = check_owned_cargo_home(&home).unwrap_err();
            assert!(why.contains("holds no config"), "{why}");
            assert!(why.contains(&path.display().to_string()), "{why}");
            fs::remove_file(&path).unwrap();
            std::os::unix::fs::symlink(t.root.join("gone"), &path).unwrap();
            let why = check_owned_cargo_home(&home).unwrap_err();
            assert!(
                why.contains("holds no config"),
                "a dangling link counts: {why}"
            );
            fs::remove_file(&path).unwrap();
        }
        assert_eq!(check_owned_cargo_home(&home), Ok(()));
        assert_eq!(check_outer_configs(Root::checkout(&ada), &ada), Ok(()));
    }

    #[test]
    fn the_ancestor_walk_starts_at_the_runs_working_directory() {
        let mut t = tree();
        let ada = t.lane("ada");
        let inner = ada.join("app").join("src");
        fs::create_dir_all(inner.join(".cargo")).unwrap();
        let path = inner.join(".cargo").join("config.toml");
        fs::write(&path, "[alias]\nnextest = \"build -j 64\"\n").unwrap();
        let why = check_outer_configs(Root::checkout(&ada), &inner).unwrap_err();
        assert!(why.contains("sets alias.nextest"), "{why}");
        assert_named_inside(&why, &ada, &path);
        // The checkout's own config is proven apart, never as an outer one.
        assert_eq!(check_outer_configs(Root::checkout(&ada), &ada), Ok(()));
        fs::create_dir_all(ada.join("app").join(".cargo")).unwrap();
        let between = ada.join("app").join(".cargo").join("config");
        fs::write(&between, "[env]\nCARGO_BUILD_JOBS = \"9\"\n").unwrap();
        fs::remove_file(&path).unwrap();
        let why = check_outer_configs(Root::checkout(&ada), &inner).unwrap_err();
        assert_named_inside(&why, &ada, &between);
        fs::remove_file(&between).unwrap();
        // The walk stops at the checkout: a file above it is never looked at.
        let above = t.root.join("lanes").join(".cargo");
        fs::create_dir_all(&above).unwrap();
        fs::write(
            above.join("config.toml"),
            "[alias]\nnextest = \"build -j 64\"\n",
        )
        .unwrap();
        let _guard = Unreadable::new(&above);
        assert_eq!(check_outer_configs(Root::checkout(&ada), &inner), Ok(()));
        // A working directory outside the checkout is refused, not walked.
        let why = check_outer_configs(Root::checkout(&ada), &t.root).unwrap_err();
        assert!(why.contains("outside the checkout"), "{why}");
        // Through the reader, every cargo run starts in the checkout itself, so this test drives
        // the walk directly for a working directory below it.
        assert_eq!(t.read("ada", &ada).job.unwrap().cwd, ada);
    }

    #[test]
    fn the_fixture_job_only_reader_qualifies_what_a_repository_reader_refuses() {
        let mut t = tree();
        let ada = t.lane("ada");
        assert_eq!(t.denied("ada", &ada), unqualified());
        let request = request_for("ada", &ada);
        let reader = t.reader().fixture_job_only();
        let facts = reader.read(&t.config, &request);
        assert_eq!(facts.dependency_inputs, Ok(()));
        let admitted = request::check(&t.config, &request, &facts).unwrap();
        assert_eq!(admitted.jobs.jobs, 6);
        let mut env = admitted.env;
        assert_eq!(
            env.remove(request::SCRATCH_ROOT_ENV),
            Some(t.config.disk.display().to_string())
        );
        assert_eq!(env, facts.job.unwrap().env);
        // Every other fact still holds it: a gate checkout is refused all the same.
        fs::write(ada.join(GATE_CHECKOUT), "").unwrap();
        let facts = reader.read(&t.config, &request);
        assert!(request::check(&t.config, &request, &facts).is_err());
    }

    #[test]
    fn a_bare_repository_with_main_as_a_linked_worktree_lists_main_and_the_lane() {
        let mut t = bare_tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        assert_eq!(t.admin("ada"), t.root.join("worktrees").join("wt-ada"));
        let facts = t.read("ada", &ada);
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert_eq!(facts.main_checkout, t.main);
        assert_eq!(facts.worktrees, [ada.clone(), t.main.clone()]);
        assert!(t.only_unqualified("ada", &ada));
        assert!(t.only_unqualified("bo", &bo));

        // Relative pointers, as git writes them with worktree.useRelativePaths.
        let main_admin = t.admin_root.join("main");
        fs::write(main_admin.join("gitdir"), "../../main/.git\n").unwrap();
        fs::write(t.main.join(".git"), "gitdir: ../worktrees/main\n").unwrap();
        let ada_admin = t.admin("ada");
        fs::write(ada_admin.join("gitdir"), "../../lanes/wt-ada/.git\n").unwrap();
        fs::write(ada.join(".git"), "gitdir: ../../worktrees/wt-ada\n").unwrap();
        assert_eq!(t.read("ada", &ada).worktrees, [ada.clone(), t.main.clone()]);
        assert!(t.only_unqualified("ada", &ada));

        // A main checkout whose admin folder names another tree is no main checkout.
        let bo_admin = format!("gitdir: {}\n", t.admin("bo").display());
        fs::write(t.main.join(".git"), bo_admin).unwrap();
        let why = t.denied_unread("ada", &ada);
        assert!(why.contains("no main checkout"), "{why}");

        // Nor is one whose admin folder has no commondir.
        fs::write(t.main.join(".git"), "gitdir: ../worktrees/main\n").unwrap();
        fs::remove_file(t.admin_root.join("main").join("commondir")).unwrap();
        let why = t.denied_unread("ada", &ada);
        assert!(why.contains("commondir is missing"), "{why}");

        // Nor one whose commondir names a repository that does not hold its admin folder.
        fs::create_dir_all(t.root.join("other")).unwrap();
        fs::write(t.admin_root.join("main").join("commondir"), "../../other\n").unwrap();
        let why = t.denied_unread("ada", &ada);
        assert!(why.contains("no main checkout"), "{why}");
        fs::write(t.admin_root.join("main").join("commondir"), "../..\n").unwrap();
        assert!(t.only_unqualified("ada", &ada));

        // A main checkout the bare repository does not list is no main checkout.
        fs::remove_dir_all(t.admin_root.join("main")).unwrap();
        let why = t.denied_unread("ada", &ada);
        assert!(why.contains("no main checkout"), "{why}");
    }

    #[test]
    fn a_toolchain_file_unlike_the_main_checkouts_proves_no_cap() {
        let mut t = tree();
        let ada = t.lane("ada");
        let pinned = "[toolchain]\nchannel = \"1.99.0\"\n";
        for name in TOOLCHAIN_FILES {
            fs::write(ada.join(name), pinned).unwrap();
            let err = t.read("ada", &ada).config_jobs.unwrap_err();
            assert!(err.contains("not the main checkout's"), "{name}: {err}");
            fs::write(t.main.join(name), pinned).unwrap();
            assert!(t.only_unqualified("ada", &ada), "{name}: the same bytes");
            fs::write(ada.join(name), "[toolchain]\nchannel = \"custom\"\n").unwrap();
            assert!(
                t.denied("ada", &ada).contains("not the main checkout's"),
                "{name}"
            );
            fs::remove_file(ada.join(name)).unwrap();
            assert!(
                t.denied("ada", &ada).contains("not the main checkout's"),
                "{name}"
            );
            fs::remove_file(t.main.join(name)).unwrap();
            assert!(t.only_unqualified("ada", &ada), "{name}: absent in both");
        }
        // The main checkout lies outside the checkout: a file of it that cannot be read is named
        // only in the operator's detail.
        let main_file = t.main.join("rust-toolchain.toml");
        fs::write(&main_file, pinned).unwrap();
        {
            let _guard = Unreadable::new(&main_file);
            let detail = t.denied_unread("ada", &ada);
            assert!(
                detail.contains(&main_file.display().to_string()),
                "{detail}"
            );
        }
        fs::remove_file(&main_file).unwrap();
        assert!(t.only_unqualified("ada", &ada));
    }

    #[test]
    fn a_checkout_no_root_names_reads_no_cap() {
        let mut t = tree();
        let ada = t.lane("ada");
        let gone = t.lane_path("gone");
        let facts = t.read("ada", &gone);
        assert_eq!(facts.checkout, None);
        assert!(facts.config_jobs.is_err());
        assert!(t.read("ada", &ada).config_jobs.is_ok());
    }

    /// `reason` names `path` by its path inside the checkout `lane`, and names no folder above it.
    fn assert_named_inside(reason: &str, lane: &Path, path: &Path) {
        let inside = path.strip_prefix(lane).unwrap().display().to_string();
        assert!(reason.contains(&inside), "{reason}");
        assert!(!reason.contains(&lane.display().to_string()), "{reason}");
    }

    /// The checkout's cargo config, read through the reader, refused with `why` and denied.
    fn assert_config_refused(t: &Tree, lane: &Path, facts: &Facts, why: &str) {
        let err = facts.config_jobs.clone().unwrap_err();
        assert!(err.contains(why), "{err}");
        assert_named_inside(&err, lane, &lane.join(CARGO_CONFIG));
        let denied = t.denied("ada", lane);
        assert!(denied.contains(why), "{denied}");
    }

    #[test]
    fn a_folder_in_place_of_the_checkout_config_is_refused_as_not_a_regular_file() {
        let mut t = tree();
        let ada = t.lane("ada");
        let path = ada.join(CARGO_CONFIG);
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let err = read_bounded(&path, Root::checkout(&ada)).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidInput, "{err}");
        assert!(err.to_string().contains("not a regular file"), "{err}");
        let facts = t.read("ada", &ada);
        assert_config_refused(&t, &ada, &facts, "not a regular file");
    }

    #[test]
    fn a_file_of_exactly_the_read_cap_is_read_whole() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("cap");
        fs::write(&path, vec![b'#'; READ_MAX as usize]).unwrap();
        assert_eq!(
            read_bounded(&path, Root::checkout(tmp.path()))
                .unwrap()
                .len() as u64,
            READ_MAX
        );
    }

    #[test]
    fn a_file_one_byte_over_the_read_cap_is_refused() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("over");
        fs::write(&path, vec![b'#'; READ_MAX as usize + 1]).unwrap();
        let err = read_bounded(&path, Root::checkout(tmp.path())).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidData, "{err}");
        assert!(err.to_string().contains("longer than"), "{err}");
    }

    #[test]
    fn a_checkout_config_over_the_read_cap_is_refused() {
        let mut t = tree();
        let ada = t.lane("ada");
        let path = ada.join(CARGO_CONFIG);
        let mut text = TRACKED.to_string();
        text.push_str(&"#".repeat(READ_MAX as usize + 1 - text.len()));
        fs::write(&path, &text).unwrap();
        let facts = t.read("ada", &ada);
        assert_config_refused(&t, &ada, &facts, "longer than");
        text.pop();
        fs::write(&path, &text).unwrap();
        assert!(
            t.only_unqualified("ada", &ada),
            "a file of exactly the cap is read"
        );
    }

    /// A string only a test's synthetic file holds, so a reason that quotes the file shows it.
    const MARKER: &str = "hq_marker_5f1e";

    #[test]
    fn a_checkout_config_linked_to_a_file_outside_the_checkout_is_refused_with_none_of_its_text() {
        let mut t = tree();
        let ada = t.lane("ada");
        let outside = t.root.join("outside.toml");
        let path = ada.join(CARGO_CONFIG);
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        // One file that would parse and be quoted by its key, one that would not parse.
        for text in [format!("{MARKER} = 1\n"), format!("{MARKER} = = 1\n")] {
            fs::write(&outside, &text).unwrap();
            let facts = t.read("ada", &ada);
            assert_config_refused(&t, &ada, &facts, "resolves outside the checkout");
            let denied = t.denied("ada", &ada);
            assert!(!denied.contains(MARKER), "{text}: {denied}");
            assert!(
                !denied.contains(&outside.display().to_string()),
                "{text}: {denied}"
            );
        }
    }

    #[test]
    fn a_checkout_config_linked_to_a_file_inside_the_checkout_is_read() {
        let mut t = tree();
        let ada = t.lane("ada");
        let inside = ada.join(".hylla").join("config-copy.toml");
        fs::write(&inside, TRACKED).unwrap();
        let path = ada.join(CARGO_CONFIG);
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&inside, &path).unwrap();
        assert!(t.only_unqualified("ada", &ada), "{}", t.denied("ada", &ada));
    }

    #[test]
    fn a_checkout_config_hard_linked_outside_the_checkout_is_refused_with_none_of_its_text() {
        let mut t = tree();
        let ada = t.lane("ada");
        let outside = t.root.join("outside.toml");
        fs::write(&outside, format!("{MARKER} = 1\n")).unwrap();
        let path = ada.join(CARGO_CONFIG);
        fs::remove_file(&path).unwrap();
        fs::hard_link(&outside, &path).unwrap();
        let facts = t.read("ada", &ada);
        assert_config_refused(&t, &ada, &facts, "more than one link");
        assert!(!t.denied("ada", &ada).contains(MARKER));
    }

    #[test]
    fn a_checkout_config_linked_to_a_folder_outside_the_checkout_is_refused_as_outside() {
        let mut t = tree();
        let ada = t.lane("ada");
        let outside = t.root.join("outside-folder");
        fs::create_dir(&outside).unwrap();
        let path = ada.join(CARGO_CONFIG);
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        // The refusal is the same as for an outside regular file, so it shows no file type.
        let facts = t.read("ada", &ada);
        assert_config_refused(&t, &ada, &facts, "resolves outside the checkout");
    }

    #[test]
    fn a_checkout_git_does_not_name_gets_no_cap_and_none_of_its_config_text() {
        let mut t = tree();
        t.lane("ada");
        let stray = t.root.join("stray");
        fs::create_dir_all(stray.join(".cargo")).unwrap();
        fs::write(stray.join(CARGO_CONFIG), format!("{MARKER} = 1\n")).unwrap();
        let facts = t.read("ada", &stray);
        let err = facts.config_jobs.clone().unwrap_err();
        assert!(err.contains("is no worktree git names"), "{err}");
        assert!(!err.contains(MARKER), "{err}");
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert!(!t.denied("ada", &stray).contains(MARKER));
    }

    #[test]
    fn a_config_that_does_not_parse_is_named_by_file_and_line_never_quoted() {
        let mut t = tree();
        let ada = t.lane("ada");
        let config = ada.join(CARGO_CONFIG);
        let build = ada.join(CARGO_BUILD);
        // TRACKED is six lines, so the bad line is the seventh.
        for (path, text, line) in [
            (&config, format!("{TRACKED}{MARKER} = = 1\n"), "line 7,"),
            (&build, format!("[build]\n{MARKER} = = 1\n"), "line 2,"),
        ] {
            fs::write(path, &text).unwrap();
            let err = t.read("ada", &ada).config_jobs.unwrap_err();
            assert!(err.contains("cannot be parsed"), "{err}");
            assert_named_inside(&err, &ada, path);
            assert!(err.contains(line), "{err}");
            assert!(!err.contains(MARKER), "{err}");
            let denied = t.denied("ada", &ada);
            assert_named_inside(&denied, &ada, path);
            assert!(!denied.contains(MARKER), "{denied}");
            fs::write(&config, TRACKED).unwrap();
            t.cargo_build(
                &ada,
                &format!(
                    "[build]\ntarget-dir = \"{}\"\njobs = 6\n",
                    t.folder("ada").display()
                ),
            );
        }
        assert!(t.only_unqualified("ada", &ada));
    }

    #[test]
    fn a_parse_position_is_counted_in_lines_and_byte_columns() {
        let path = "/c/x.toml";
        assert_eq!(
            unparsed(path, "a\nbc", Some(3)),
            "/c/x.toml cannot be parsed: it is not valid TOML at line 2, column 2"
        );
        assert_eq!(
            unparsed(path, "ab", Some(0)),
            "/c/x.toml cannot be parsed: it is not valid TOML at line 1, column 1"
        );
        assert_eq!(
            unparsed(path, "ab", None),
            "/c/x.toml cannot be parsed: it is not valid TOML"
        );
    }

    #[test]
    fn a_worktree_gitdir_linked_outside_the_common_git_folder_is_refused_to_the_operator_alone() {
        let mut t = tree();
        let ada = t.lane("ada");
        let gitdir = t.admin("ada").join("gitdir");
        // The outside file names the lane as the real one does, so only the link itself is refused.
        let outside = t.root.join("outside-gitdir");
        fs::write(&outside, format!("{}\n", ada.join(".git").display())).unwrap();
        fs::remove_file(&gitdir).unwrap();
        std::os::unix::fs::symlink(&outside, &gitdir).unwrap();
        let facts = t.read("ada", &ada);
        let why = facts.unreadable.join("; ");
        assert!(why.contains(LINKED_METADATA), "{why}");
        assert!(why.contains(&gitdir.display().to_string()), "{why}");
        let detail = t.denied_unread("ada", &ada);
        assert!(!detail.contains("outside-gitdir"), "{detail}");
    }

    #[test]
    fn a_worktree_gitdir_linked_inside_the_common_git_folder_is_refused_to_the_operator_alone() {
        let mut t = tree();
        let ada = t.lane("ada");
        let gitdir = t.admin("ada").join("gitdir");
        // The linked file lies in the common git folder and names the lane as the real one does,
        // so only the link itself is refused.
        let inside = t.main.join(".git").join("copied-gitdir");
        fs::write(&inside, format!("{}\n", ada.join(".git").display())).unwrap();
        fs::remove_file(&gitdir).unwrap();
        std::os::unix::fs::symlink(&inside, &gitdir).unwrap();
        let facts = t.read("ada", &ada);
        assert!(!facts.worktrees.contains(&ada), "{:?}", facts.worktrees);
        let why = facts.unreadable.join("; ");
        assert!(why.contains(LINKED_METADATA), "{why}");
        assert!(why.contains(&gitdir.display().to_string()), "{why}");
        let detail = t.denied_unread("ada", &ada);
        assert!(!detail.contains("copied-gitdir"), "{detail}");
        let told = t.denied("ada", &ada);
        assert!(!told.contains(&gitdir.display().to_string()), "{told}");
        fs::remove_file(&gitdir).unwrap();
        fs::rename(&inside, &gitdir).unwrap();
        assert!(t.only_unqualified("ada", &ada));
    }

    #[test]
    fn a_worktree_gitdir_over_the_read_cap_or_with_a_second_name_is_refused_to_the_operator() {
        let mut t = tree();
        let ada = t.lane("ada");
        let gitdir = t.admin("ada").join("gitdir");
        let real = fs::read(&gitdir).unwrap();
        let mut over = real.clone();
        over.resize(READ_MAX as usize + 1, b'\n');
        fs::write(&gitdir, &over).unwrap();
        let facts = t.read("ada", &ada);
        assert!(!facts.worktrees.contains(&ada), "{:?}", facts.worktrees);
        let why = facts.unreadable.join("; ");
        assert!(why.contains("longer than"), "{why}");
        assert!(why.contains(&gitdir.display().to_string()), "{why}");
        fs::write(&gitdir, &real).unwrap();
        assert!(t.only_unqualified("ada", &ada));
        // A second name, even inside the common git folder, proves no folder the file lies in.
        let second = t.main.join(".git").join("second-gitdir");
        fs::hard_link(&gitdir, &second).unwrap();
        let facts = t.read("ada", &ada);
        assert!(!facts.worktrees.contains(&ada), "{:?}", facts.worktrees);
        let why = facts.unreadable.join("; ");
        assert!(why.contains("more than one link"), "{why}");
        assert!(why.contains(&gitdir.display().to_string()), "{why}");
        assert!(!why.contains("second-gitdir"), "{why}");
        fs::remove_file(&second).unwrap();
        assert!(t.only_unqualified("ada", &ada));
    }

    #[test]
    fn a_bare_layouts_commondir_linked_outside_the_common_git_folder_is_refused_to_the_operator() {
        let mut t = bare_tree();
        let ada = t.lane("ada");
        let commondir = t.admin_root.join("main").join("commondir");
        // The outside file says what the real one says, so only the link itself is refused.
        let elsewhere = TempDir::new().unwrap();
        let outside = elsewhere.path().join("commondir");
        fs::write(&outside, "../..\n").unwrap();
        fs::remove_file(&commondir).unwrap();
        std::os::unix::fs::symlink(&outside, &commondir).unwrap();
        // The operator's detail names the file; the requester's reason names no path.
        let detail = t.denied_unread("ada", &ada);
        assert!(detail.contains(LINKED_METADATA), "{detail}");
        assert!(
            detail.contains(&commondir.display().to_string()),
            "{detail}"
        );
        let told = t.denied("ada", &ada);
        assert!(!told.contains(&commondir.display().to_string()), "{told}");
        fs::remove_file(&commondir).unwrap();
        fs::write(&commondir, "../..\n").unwrap();
        assert!(t.only_unqualified("ada", &ada));
    }

    #[test]
    fn a_bare_layouts_main_dot_git_left_unproven_refuses_every_requester_until_restored() {
        let mut t = bare_tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        assert!(t.only_unqualified("ada", &ada));
        // A second name leaves main's `.git` unproven, a refusal that would concern a holder alone;
        // in the bare layout main's registration is every holder's evidence.
        let dot_git = t.main.join(".git");
        let second = t.main.join("second-dot-git");
        fs::hard_link(&dot_git, &second).unwrap();
        let unproven = format!(
            "{} cannot be read (it has more than one link",
            dot_git.display()
        );
        let no_main = format!("so {} is no main checkout", t.main.display());
        for (holder, lane) in [("ada", &ada), ("bo", &bo)] {
            let detail = t.denied_unread(holder, lane);
            assert!(detail.contains(&unproven), "{holder}: {detail}");
            assert!(
                detail.contains("no registration is proven"),
                "{holder}: {detail}"
            );
            assert!(detail.contains(&no_main), "{holder}: {detail}");
            assert!(!detail.contains("second-dot-git"), "{holder}: {detail}");
        }
        // Restored, the refusal clears.
        fs::remove_file(&second).unwrap();
        assert!(t.only_unqualified("ada", &ada));
        assert!(t.only_unqualified("bo", &bo));
    }

    #[test]
    fn an_outside_tree_and_admin_folder_that_name_each_other_are_not_counted_whatever_lies_there() {
        let mut t = tree();
        let ada = t.lane("ada");
        let before = t.read("ada", &ada);
        // An admin folder in the common git folder and a tree no holder is bound to name each
        // other, as git writes a real registration.
        let elsewhere = TempDir::new().unwrap();
        let outside = elsewhere.path().canonicalize().unwrap().join("tree");
        fs::create_dir_all(&outside).unwrap();
        t.link(&outside, &t.admin("eve"));
        let consistent = t.read("ada", &ada);
        assert_eq!(consistent.worktrees, [ada.clone(), t.main.clone()]);
        assert_eq!(consistent, before, "metadata nominates no root of its own");
        // The facts read alike whether the tree is locked, gone or present.
        {
            let _guard = Unreadable::new(&outside);
            assert_eq!(t.read("ada", &ada), before);
        }
        fs::remove_dir_all(&outside).unwrap();
        assert_eq!(t.read("ada", &ada), before);
        assert!(t.only_unqualified("ada", &ada));
    }

    /// A link that stays at `worktrees` through the read. A link swapped in after the folder is
    /// opened is the case of [`a_listing_names_the_folders_its_handle_holds_after_a_link_takes_its_path`].
    #[test]
    fn a_common_worktrees_folder_linked_outside_registers_no_holder_and_tells_only_the_operator() {
        let mut t = tree();
        let ada = t.lane("ada");
        assert!(t.only_unqualified("ada", &ada));
        // The outside folder holds ada's admin entry as git wrote it, consistent both ways when
        // read through the link.
        let outside = t.root.join("outside-worktrees");
        fs::rename(&t.admin_root, &outside).unwrap();
        std::os::unix::fs::symlink(&outside, &t.admin_root).unwrap();
        let facts = t.read("ada", &ada);
        assert!(!facts.worktrees.contains(&ada), "{:?}", facts.worktrees);
        let why = facts.unreadable.join("; ");
        assert!(why.contains("is not a folder"), "{why}");
        let detail = t.denied_unread("ada", &ada);
        assert!(
            detail.contains(&t.admin_root.display().to_string()),
            "{detail}"
        );
        assert!(!detail.contains("outside-worktrees"), "{detail}");
        let told = t.denied("ada", &ada);
        assert!(!told.contains("worktrees"), "{told}");
        fs::remove_file(&t.admin_root).unwrap();
        fs::rename(&outside, &t.admin_root).unwrap();
        assert!(t.only_unqualified("ada", &ada));
    }

    /// A link that stays at the main checkout's `.git` through the read; the held handle a swap
    /// after the open would leave in use is the case of
    /// [`a_listing_names_the_folders_its_handle_holds_after_a_link_takes_its_path`].
    #[test]
    fn a_main_git_folder_linked_outside_is_refused_as_the_common_folder() {
        let mut t = tree();
        let ada = t.lane("ada");
        assert!(t.only_unqualified("ada", &ada));
        // The outside folder is the whole git folder, ada's admin entry in it.
        let outside = t.root.join("outside-git");
        let dot_git = t.main.join(".git");
        fs::rename(&dot_git, &outside).unwrap();
        std::os::unix::fs::symlink(&outside, &dot_git).unwrap();
        let facts = t.read("ada", &ada);
        assert!(facts.worktrees.is_empty(), "{:?}", facts.worktrees);
        let detail = t.denied_unread("ada", &ada);
        assert!(detail.contains("neither a folder nor a file"), "{detail}");
        assert!(detail.contains("no main checkout"), "{detail}");
        assert!(!detail.contains("outside-git"), "{detail}");
        // A git_common_dir naming the outside folder makes it no common folder either.
        t.config.git_common_dir = Some(outside.clone());
        let detail = t.denied_unread("ada", &ada);
        assert!(detail.contains("neither a folder nor a file"), "{detail}");
        t.config.git_common_dir = None;
        fs::remove_file(&dot_git).unwrap();
        fs::rename(&outside, &dot_git).unwrap();
        assert!(t.only_unqualified("ada", &ada));
    }

    #[test]
    fn a_listing_names_the_folders_its_handle_holds_after_a_link_takes_its_path() {
        let tmp = TempDir::new().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let common = base.join("common");
        fs::create_dir_all(common.join("worktrees").join("wt-ada")).unwrap();
        fs::create_dir_all(base.join("outside").join("wt-eve")).unwrap();
        let root = Root::common(&common);
        let handle = open_root(root, &common).unwrap();
        let Child::Folder(listed) = child_inside(&handle, &common, root, "worktrees").unwrap()
        else {
            panic!("worktrees is a folder");
        };
        // In a fixed order, no race: the folder moves away and a link to the outside folder
        // takes its path before the listing runs.
        fs::rename(common.join("worktrees"), base.join("moved")).unwrap();
        std::os::unix::fs::symlink(base.join("outside"), common.join("worktrees")).unwrap();
        assert_eq!(
            folders_in(&listed, SCAN_LIMITS).unwrap(),
            [OsString::from("wt-ada")]
        );
        // Selected again, the link at that name is no folder.
        assert!(matches!(
            child_inside(&handle, &common, root, "worktrees").unwrap(),
            Child::Other
        ));
    }

    /// The `worktrees` handle of `common`, opened as [`worktrees`] opens it and not yet listed.
    fn listed_worktrees(common: &Authorized) -> File {
        let root = Root::common(&common.canonical);
        let handle = open_root(root, &common.canonical).unwrap();
        let Child::Folder(listed) =
            child_inside(&handle, &common.canonical, root, "worktrees").unwrap()
        else {
            panic!("worktrees is a folder");
        };
        listed
    }

    /// The admin folder names of `common`'s `worktrees` at this moment, listed from a fresh
    /// handle so that a handle kept for a later scan stays unlisted.
    fn listed_names(common: &Authorized) -> Vec<OsString> {
        folders_in(&listed_worktrees(common), SCAN_LIMITS).unwrap()
    }

    /// Where a fresh `worktrees` handle of `common` stands, as a scan's refusals name it.
    fn listed_at(common: &Authorized) -> PathBuf {
        opened_path(&listed_worktrees(common)).unwrap()
    }

    /// Production's entry bound with the admin folder bound `admins`.
    fn admins(admins: usize) -> ScanLimits {
        ScanLimits {
            entries: ENTRIES_MAX,
            admins,
            walk: WALK_HANDLES_MAX,
        }
    }

    /// [`registrations`] at the production bounds.
    fn scan<'a>(
        listed: &File,
        common: &Authorized,
        checkouts: &[&'a Authorized],
    ) -> Result<Vec<(Admin, &'a Authorized)>, String> {
        registrations(listed, common, checkouts, SCAN_LIMITS).map(|scan| scan.entries)
    }

    /// The checkouts a scan of `common`'s `worktrees` within `limits` registers, sorted, or its
    /// refusal.
    fn registered_within(
        common: &Authorized,
        checkouts: &[Authorized],
        limits: ScanLimits,
    ) -> Result<Vec<PathBuf>, String> {
        scanned_within(common, checkouts, limits).map(|(held, _)| held)
    }

    /// The checkouts a scan registers, and those it leaves unproven with their diagnostics.
    type Scanned = (Vec<PathBuf>, Vec<(PathBuf, String)>);

    /// The checkouts a scan of `common`'s `worktrees` within `limits` registers, and those it
    /// leaves unproven with their diagnostics, each sorted, or its refusal.
    fn scanned_within(
        common: &Authorized,
        checkouts: &[Authorized],
        limits: ScanLimits,
    ) -> Result<Scanned, String> {
        scanned_with(common, checkouts, limits, &read_bounded_string_within)
    }

    /// [`scanned_within`], reading each holder's `.git` with `read_dot_git`.
    fn scanned_with(
        common: &Authorized,
        checkouts: &[Authorized],
        limits: ScanLimits,
        read_dot_git: &DotGitRead,
    ) -> Result<Scanned, String> {
        let checkouts: Vec<&Authorized> = checkouts.iter().collect();
        let listed = listed_worktrees(common);
        let scan = registrations_with(&listed, common, &checkouts, limits, read_dot_git)?;
        let mut held: Vec<PathBuf> = scan
            .entries
            .into_iter()
            .map(|(_, tree)| tree.canonical.clone())
            .collect();
        held.sort();
        let mut unproven: Vec<(PathBuf, String)> = scan
            .unproven
            .into_iter()
            .map(|(tree, why)| (tree.canonical.clone(), why))
            .collect();
        unproven.sort();
        Ok((held, unproven))
    }

    #[test]
    fn a_scan_with_as_many_admin_folders_as_its_bound_registers_as_usual() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        // A third admin folder whose checkout no holder names: listed and read, registering none.
        t.lane("cy");
        let common = Authorized::of(&t.main.join(".git")).unwrap();
        let checkouts = [Authorized::of(&ada).unwrap(), Authorized::of(&bo).unwrap()];
        assert_eq!(listed_names(&common).len(), 3);
        assert_eq!(
            registered_within(&common, &checkouts, admins(3)),
            Ok(vec![ada, bo])
        );
    }

    #[test]
    fn a_scan_with_more_admin_folders_than_its_bound_is_refused_whole() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        t.lane("cy");
        t.lane("di");
        let common = Authorized::of(&t.main.join(".git")).unwrap();
        let checkouts = [Authorized::of(&ada).unwrap(), Authorized::of(&bo).unwrap()];
        assert_eq!(listed_names(&common).len(), 4);
        // No partial set: the whole scan is refused.
        assert_eq!(
            registered_within(&common, &checkouts, admins(3)),
            Err(too_many_admins(&common, 3))
        );
        let why = too_many_admins(&common, 3);
        assert!(
            why.contains(&common.canonical.join("worktrees").display().to_string()),
            "{why}"
        );
        // The production bound covers the same list.
        assert_eq!(
            registered_within(&common, &checkouts, SCAN_LIMITS),
            Ok(vec![ada, bo])
        );
    }

    /// In the bare layout the main checkout's own admin folder is listed like a lane's, so it
    /// counts toward the bound.
    #[test]
    fn a_bare_layouts_main_admin_folder_counts_toward_the_scan_bound() {
        let mut t = bare_tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        let common = Authorized::of(&t.root).unwrap();
        let checkouts = [
            Authorized::of(&t.main).unwrap(),
            Authorized::of(&ada).unwrap(),
            Authorized::of(&bo).unwrap(),
        ];
        assert_eq!(listed_names(&common).len(), 3);
        let mut all = vec![t.main.clone(), ada.clone(), bo.clone()];
        all.sort();
        assert_eq!(registered_within(&common, &checkouts, admins(3)), Ok(all));
        t.lane("cy");
        assert_eq!(listed_names(&common).len(), 4);
        assert_eq!(
            registered_within(&common, &checkouts, admins(3)),
            Err(too_many_admins(&common, 3))
        );
    }

    /// Ordinary files `file-<i>` for each `i` in `range`, written straight into `t`'s
    /// `worktrees` beside its admin folders.
    fn stray_files(t: &Tree, range: std::ops::Range<usize>) {
        for i in range {
            fs::write(t.admin_root.join(format!("file-{i}")), "").unwrap();
        }
    }

    /// A mixed `worktrees` of three admin folders and five files is exactly at an entry bound of
    /// eight and a folder bound of three. That the listing stops at the first entry over a bound is
    /// shown by reading [`folders_in`]; these tests observe outcomes only.
    #[test]
    fn a_scan_at_its_entry_and_folder_bounds_registers_and_one_more_file_is_refused_whole() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        t.lane("cy");
        stray_files(&t, 0..5);
        let common = Authorized::of(&t.main.join(".git")).unwrap();
        let checkouts = [Authorized::of(&ada).unwrap(), Authorized::of(&bo).unwrap()];
        let limits = ScanLimits {
            entries: 8,
            admins: 3,
            walk: WALK_HANDLES_MAX,
        };
        assert_eq!(listed_names(&common).len(), 3);
        assert_eq!(
            registered_within(&common, &checkouts, limits),
            Ok(vec![ada.clone(), bo.clone()])
        );
        // One more file, the folders unchanged: nine entries, refused whole with no partial set.
        stray_files(&t, 5..6);
        let why = too_many_entries(&listed_at(&common), 8);
        assert_eq!(
            registered_within(&common, &checkouts, limits),
            Err(why.clone())
        );
        assert!(
            why.contains(&common.canonical.join("worktrees").display().to_string()),
            "{why}"
        );
        assert!(why.contains("more than 8 entries"), "{why}");
        assert!(why.ends_with("(its path as last observed)"), "{why}");
        // The production bounds cover the same layout.
        assert_eq!(
            registered_within(&common, &checkouts, SCAN_LIMITS),
            Ok(vec![ada, bo])
        );
    }

    #[test]
    fn files_in_worktrees_do_not_count_toward_the_folder_bound() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        t.lane("cy");
        stray_files(&t, 0..10);
        let common = Authorized::of(&t.main.join(".git")).unwrap();
        let checkouts = [Authorized::of(&ada).unwrap(), Authorized::of(&bo).unwrap()];
        let limits = ScanLimits {
            entries: 16,
            admins: 3,
            walk: WALK_HANDLES_MAX,
        };
        assert_eq!(
            registered_within(&common, &checkouts, limits),
            Ok(vec![ada, bo])
        );
    }

    #[test]
    fn one_more_folder_within_the_entry_bound_is_refused_as_too_many_admin_folders() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        t.lane("cy");
        stray_files(&t, 0..4);
        let common = Authorized::of(&t.main.join(".git")).unwrap();
        let checkouts = [Authorized::of(&ada).unwrap(), Authorized::of(&bo).unwrap()];
        let limits = ScanLimits {
            entries: 8,
            admins: 3,
            walk: WALK_HANDLES_MAX,
        };
        assert_eq!(
            registered_within(&common, &checkouts, limits),
            Ok(vec![ada, bo])
        );
        // A fourth folder makes eight entries, at the entry bound, and one folder over its bound.
        t.lane("di");
        assert_eq!(
            registered_within(&common, &checkouts, limits),
            Err(too_many_admins(&common, 3))
        );
    }

    /// In the bare layout the main checkout's own admin folder counts as a folder at both bounds.
    #[test]
    fn a_bare_layout_registers_at_its_entry_and_folder_bounds() {
        let mut t = bare_tree();
        let ada = t.lane("ada");
        stray_files(&t, 0..3);
        let common = Authorized::of(&t.root).unwrap();
        let checkouts = [
            Authorized::of(&t.main).unwrap(),
            Authorized::of(&ada).unwrap(),
        ];
        let limits = ScanLimits {
            entries: 5,
            admins: 2,
            walk: WALK_HANDLES_MAX,
        };
        let mut both = vec![t.main.clone(), ada.clone()];
        both.sort();
        assert_eq!(registered_within(&common, &checkouts, limits), Ok(both));
        // One more file is one entry over its bound.
        stray_files(&t, 3..4);
        assert_eq!(
            registered_within(&common, &checkouts, limits),
            Err(too_many_entries(&listed_at(&common), 5))
        );
        // Back at five entries, a third folder is one over the folder bound.
        fs::remove_file(t.admin_root.join("file-3")).unwrap();
        fs::remove_file(t.admin_root.join("file-2")).unwrap();
        t.lane("bo");
        assert_eq!(
            registered_within(&common, &checkouts, limits),
            Err(too_many_admins(&common, 2))
        );
    }

    /// Handle continuity only: the listed folder stays inside the common folder here, so this
    /// shows which folder's files are read, not that the folder is still authorized.
    #[test]
    fn handle_continuity_admin_files_come_from_the_listed_folder_after_another_takes_its_path() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bob = t.lane("bob");
        // bob's admin entry goes, so only ada's is listed.
        fs::remove_dir_all(t.admin("bob")).unwrap();
        let common = Authorized::of(&t.main.join(".git")).unwrap();
        let checkouts = [Authorized::of(&ada).unwrap(), Authorized::of(&bob).unwrap()];
        let checkouts: Vec<&Authorized> = checkouts.iter().collect();
        let root = Root::common(&common.canonical);
        let handle = open_root(root, &common.canonical).unwrap();
        let Child::Folder(listed) =
            child_inside(&handle, &common.canonical, root, "worktrees").unwrap()
        else {
            panic!("worktrees is a folder");
        };
        assert_eq!(listed_names(&common), [OsString::from("wt-ada")]);
        // In a fixed order, no race: the listed folder moves away, and a real folder at its path
        // holds an entry of the same name that registers bob both ways instead.
        fs::rename(&t.admin_root, t.main.join(".git").join("moved")).unwrap();
        let swapped = t.admin("ada");
        fs::create_dir_all(&swapped).unwrap();
        fs::write(
            swapped.join("gitdir"),
            format!("{}\n", bob.join(".git").display()),
        )
        .unwrap();
        fs::write(swapped.join("commondir"), "../..\n").unwrap();
        fs::write(bob.join(".git"), format!("gitdir: {}\n", swapped.display())).unwrap();
        let held: Vec<PathBuf> = scan(&listed, &common, &checkouts)
            .unwrap()
            .into_iter()
            .map(|(_, tree)| tree.canonical.clone())
            .collect();
        assert_eq!(
            held,
            std::slice::from_ref(&ada),
            "the listed folder's own gitdir names ada"
        );
        // Read afresh by path, the new folder alone registers bob, so the result above came from
        // the folder that was listed.
        assert_eq!(t.read("bob", &bob).worktrees, [bob.clone(), t.main.clone()]);
    }

    #[test]
    fn a_listed_worktrees_folder_renamed_inside_the_common_folder_still_registers() {
        let mut t = tree();
        let ada = t.lane("ada");
        let common = Authorized::of(&t.main.join(".git")).unwrap();
        let checkouts = [Authorized::of(&ada).unwrap()];
        let checkouts: Vec<&Authorized> = checkouts.iter().collect();
        let listed = listed_worktrees(&common);
        assert_eq!(listed_names(&common), [OsString::from("wt-ada")]);
        // In a fixed order, no race: the listed folder takes another name inside the common
        // folder, which keeps it authorized.
        fs::rename(&t.admin_root, common.canonical.join("worktrees-moved")).unwrap();
        let held: Vec<PathBuf> = scan(&listed, &common, &checkouts)
            .unwrap()
            .into_iter()
            .map(|(_, tree)| tree.canonical.clone())
            .collect();
        assert_eq!(held, [ada]);
    }

    #[test]
    fn a_listed_worktrees_folder_moved_out_of_the_common_folder_is_refused_and_its_replacement_unused()
     {
        let mut t = tree();
        let ada = t.lane("ada");
        let bob = t.lane("bob");
        // bob's admin entry goes, so only ada's is listed.
        fs::remove_dir_all(t.admin("bob")).unwrap();
        let common = Authorized::of(&t.main.join(".git")).unwrap();
        let checkouts = [Authorized::of(&ada).unwrap(), Authorized::of(&bob).unwrap()];
        let checkouts: Vec<&Authorized> = checkouts.iter().collect();
        let listed = listed_worktrees(&common);
        assert_eq!(listed_names(&common), [OsString::from("wt-ada")]);
        // In a fixed order, no race: the listed folder moves out of the common folder to a folder
        // of the same tempdir, and a replacement at its old path registers bob both ways.
        let outside = t.root.join("outside-worktrees");
        fs::rename(&t.admin_root, &outside).unwrap();
        t.link(&bob, &t.admin("ada"));
        // Read afresh by path, the replacement alone registers bob.
        assert_eq!(t.read("bob", &bob).worktrees, [bob.clone(), t.main.clone()]);
        let Err(why) = scan(&listed, &common, &checkouts) else {
            panic!("a folder moved out of the common folder registers no checkout");
        };
        // Refused whole: neither the moved folder's ada nor the replacement's bob is registered.
        assert_eq!(why, left_common(&common));
        assert!(
            why.contains(&common.canonical.display().to_string()),
            "{why}"
        );
        assert!(!why.contains("outside-worktrees"), "{why}");
    }

    /// No folder owned by another user can be made without root, so the owner rule is covered by
    /// its pure helper and by the check given another uid as the service's, never by chown.
    #[test]
    fn a_held_folder_counts_only_when_the_services_user_owns_it() {
        assert!(owned_by(501, 501));
        assert!(!owned_by(0, 501));
        assert!(!owned_by(501, 0));
        let t = tree();
        let common = Authorized::of(&t.main.join(".git")).unwrap();
        let listed = listed_worktrees(&common);
        let me = owner_of(&listed).unwrap();
        assert_eq!(me, effective_uid(), "the test user owns its tempdir");
        assert_eq!(
            still_authorized(&listed, Vec::<&File>::new(), &common, me),
            Ok(())
        );
        assert_eq!(
            still_authorized(&listed, Vec::<&File>::new(), &common, me.wrapping_add(1)),
            Err(not_owned(&common))
        );
    }

    /// Handle continuity only, as in
    /// [`handle_continuity_admin_files_come_from_the_listed_folder_after_another_takes_its_path`]:
    /// the listed folder stays inside the common folder.
    #[test]
    fn a_bare_layouts_commondir_is_read_from_the_listed_main_admin_folder_after_another_takes_its_path()
     {
        let mut t = bare_tree();
        let ada = t.lane("ada");
        let common = Authorized::of(&t.root).unwrap();
        let main = Authorized::of(&t.main).unwrap();
        let checkouts = [&main];
        let root = Root::common(&common.canonical);
        let handle = open_root(root, &common.canonical).unwrap();
        let Child::Folder(listed) =
            child_inside(&handle, &common.canonical, root, "worktrees").unwrap()
        else {
            panic!("worktrees is a folder");
        };
        let names = listed_names(&common);
        assert!(names.contains(&OsString::from("main")), "{names:?}");
        // In a fixed order, no race: the listed folder moves away, and a real folder at its path
        // holds a main admin entry that registers the main checkout but names another repository.
        fs::rename(&t.admin_root, t.root.join("moved")).unwrap();
        fs::create_dir_all(t.root.join("other")).unwrap();
        let swapped = t.admin_root.join("main");
        fs::create_dir_all(&swapped).unwrap();
        fs::write(
            swapped.join("gitdir"),
            format!("{}\n", t.main.join(".git").display()),
        )
        .unwrap();
        fs::write(swapped.join("commondir"), "../../other\n").unwrap();
        let entries = scan(&listed, &common, &checkouts).unwrap();
        let (admin, _) = entries
            .iter()
            .find(|(_, tree)| tree.canonical == main.canonical)
            .expect("the listed folder registers the main checkout");
        assert_eq!(
            check_commondir(admin, &common),
            Ok(()),
            "the listed folder's own commondir names the common folder"
        );
        // Read afresh by path, the new folder's commondir names another repository, so the result
        // above came from the folder that was listed.
        let why = t.denied_unread("ada", &ada);
        assert!(why.contains("no main checkout"), "{why}");
    }

    #[test]
    fn a_registered_lane_in_no_config_is_bound() {
        let mut t = tree();
        let ada = t.lane("ada");
        let facts = t.read("ada", &ada);
        assert_eq!(facts.bound, Ok(ada.clone()));
        assert_eq!(facts.checkout, Some(ada.clone()));
        assert!(facts.worktrees.contains(&ada), "{:?}", facts.worktrees);
        assert_eq!(
            request::lane_of(&t.config, &ada, &facts).as_deref(),
            Ok("wt-ada")
        );
        assert!(t.only_unqualified("ada", &ada));
        // The holder a stored request names must be the lane's own folder name.
        let mut other = request_for("bo", &ada);
        other.holder = "wt-bo".into();
        let denied = request::check(&t.config, &other, &facts).unwrap_err();
        assert!(
            denied.reason.contains("is not the worktree of holder"),
            "{denied:?}"
        );
    }

    #[test]
    fn two_admin_folders_with_one_folder_name_refuse_the_lane() {
        let mut t = tree();
        let ada = t.lane("ada");
        let twin = t.root.join("elsewhere").join("wt-ada");
        fs::create_dir_all(&twin).unwrap();
        t.link(&twin, &t.admin_root.join("wt-ada-twin"));
        for path in [&ada, &twin] {
            let facts = t.read("ada", path);
            let why = facts.bound.clone().unwrap_err();
            assert!(why.contains("another worktree registered here"), "{why}");
            assert_eq!(facts.checkout, None, "{path:?}");
            assert_eq!(facts.job, Err(NO_WORKTREE.to_string()));
            let denied = t.check("ada", path).unwrap_err();
            assert!(
                denied.reason.contains("is not a canonical worktree path"),
                "{denied:?}"
            );
        }
        // Two admin folders that name one path are one worktree's, so they refuse nothing.
        fs::remove_dir_all(t.admin_root.join("wt-ada-twin")).unwrap();
        t.link(&ada, &t.admin_root.join("wt-ada-again"));
        assert!(t.only_unqualified("ada", &ada));
    }

    #[test]
    fn an_unregistered_path_is_never_resolved_or_opened() {
        let mut t = tree();
        t.lane("ada");
        let unknown = t.lane_path("gone");
        fs::create_dir_all(&unknown).unwrap();
        let resolve =
            |path: &Path| -> io::Result<Authorized> { panic!("resolved {}", path.display()) };
        let open = |path: &Path| -> io::Result<File> { panic!("opened {}", path.display()) };
        let hooks = Hooks {
            resolve: &resolve,
            open: &open,
            open_parent: &open,
            ..Hooks::PRODUCTION
        };
        let facts = t
            .reader()
            .read_hooked(&t.config, &request_for("gone", &unknown), &hooks);
        assert_eq!(
            facts.bound,
            Err("is named by no worktree admin folder of this repository".to_string())
        );
        assert_eq!(facts.checkout, None);
        assert_eq!(facts.job, Err(NO_WORKTREE.to_string()));
    }

    #[test]
    fn a_lane_path_linked_to_another_lane_is_refused_as_unbound() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        assert!(t.only_unqualified("ada", &ada));
        // Bo's `.hylla` linked out makes bo's own request unreadable, so any read of bo's run
        // inputs for ada's request would show.
        link_out(&bo, ".hylla", &t.root.join("outside").join("hylla"));
        assert!(!t.read("bo", &bo).unreadable.is_empty());
        // A writer with the service user's rights replaces ada's lane with a link to bo's.
        fs::remove_dir_all(&ada).unwrap();
        std::os::unix::fs::symlink(&bo, &ada).unwrap();
        let facts = t.read("ada", &ada);
        assert_eq!(facts.checkout, None);
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert!(!facts.gate_marked);
        assert_eq!(facts.build_folder, None);
        assert!(!facts.build_folder_is_dir);
        assert_eq!(facts.config_jobs, Err(NO_WORKTREE.to_string()));
        assert_eq!(facts.job, Err(NO_WORKTREE.to_string()));
        assert_eq!(
            facts.bound,
            Err(format!("resolves elsewhere, to {}", bo.display()))
        );
        assert!(!facts.worktrees.contains(&ada));
        let linked = t.check("ada", &ada).unwrap_err();
        let unknown = t.lane_path("gone");
        let none = t.check("ada", &unknown).unwrap_err();
        assert_ne!(linked.reason, UNREADABLE_FACTS);
        // The reason echoes the path the request wrote, so each is compared with that path
        // taken out.
        assert_eq!(
            linked.reason.replace(&ada.display().to_string(), "PATH"),
            none.reason.replace(&unknown.display().to_string(), "PATH")
        );
        assert!(
            linked
                .reason
                .contains("is not a canonical worktree path of this repository"),
            "{linked:?}"
        );
        let detail = linked.detail.expect("the operator hears the cause");
        assert!(detail.contains("resolves elsewhere"), "{detail}");
        // Bo's own lane is untouched: bo's request still reads its own lane.
        assert!(!t.read("bo", &bo).unreadable.is_empty());
    }

    #[test]
    fn a_bare_main_registered_in_another_repository_is_denied() {
        let mut t = bare_tree();
        let ada = t.lane("ada");
        assert!(t.only_unqualified("ada", &ada));
        // Another repository registers the main checkout, consistently both ways, and its
        // commondir names that repository: it is not the operator's common git folder.
        let elsewhere = TempDir::new().unwrap();
        let other = elsewhere.path().canonicalize().unwrap();
        fs::write(other.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        t.link(&t.main, &other.join("worktrees").join("main"));
        let why = t.denied_unread("ada", &ada);
        assert!(why.contains("no main checkout"), "{why}");
        assert!(!why.contains(&other.display().to_string()), "{why}");
        // Without the operator's common git folder a bare layout registers nothing.
        t.link(&t.main, &t.admin_root.join("main"));
        assert!(t.only_unqualified("ada", &ada));
        let common = t.config.git_common_dir.take();
        let why = t.denied_unread("ada", &ada);
        assert!(why.contains("git_common_dir"), "{why}");
        assert!(why.contains("no main checkout"), "{why}");
        // A setting that names a folder other than a normal layout's own git folder denies too.
        let mut n = tree();
        let bo = n.lane("bo");
        n.config.git_common_dir = common;
        let why = n.denied_unread("bo", &bo);
        assert!(why.contains("git_common_dir"), "{why}");
    }

    #[test]
    fn a_pointer_to_an_outside_path_reads_alike_whether_that_path_exists() {
        let elsewhere = TempDir::new().unwrap();
        let base = elsewhere.path().canonicalize().unwrap();
        let present = base.join("present");
        let absent = base.join("absent");
        // The present folder holds what each pointer would find there: a tree whose .git names
        // the admin folder, an admin folder naming the lane, and a repository.
        fs::create_dir_all(present.join("worktrees").join("wt-ada")).unwrap();
        fs::create_dir_all(present.join("worktrees").join("main")).unwrap();
        let mut t = tree();
        let ada = t.lane("ada");
        let gitdir = t.admin("ada").join("gitdir");
        let dot_git = ada.join(".git");
        let real_gitdir = fs::read_to_string(&gitdir).unwrap();
        let real_dot_git = fs::read_to_string(&dot_git).unwrap();
        let mut seen = Vec::new();
        for target in [&present, &absent] {
            fs::write(
                present.join(".git"),
                format!("gitdir: {}\n", t.admin("ada").display()),
            )
            .unwrap();
            fs::write(
                present.join("worktrees").join("wt-ada").join("gitdir"),
                format!("{}\n", dot_git.display()),
            )
            .unwrap();
            fs::write(&gitdir, format!("{}\n", target.join(".git").display())).unwrap();
            let by_gitdir = (t.read("ada", &ada), t.denied("ada", &ada));
            fs::write(&gitdir, &real_gitdir).unwrap();
            let admin = target.join("worktrees").join("wt-ada");
            fs::write(&dot_git, format!("gitdir: {}\n", admin.display())).unwrap();
            let by_dot_git = (t.read("ada", &ada), t.denied("ada", &ada));
            fs::write(&dot_git, &real_dot_git).unwrap();
            assert!(!by_gitdir.0.worktrees.contains(&ada));
            assert!(!by_dot_git.0.worktrees.contains(&ada));
            seen.push((by_gitdir, by_dot_git));
        }
        assert_eq!(seen[0], seen[1]);
        assert!(t.only_unqualified("ada", &ada));

        let mut b = bare_tree();
        let ada = b.lane("ada");
        let main_git = b.main.join(".git");
        let commondir = b.admin_root.join("main").join("commondir");
        let mut seen = Vec::new();
        for target in [&present, &absent] {
            let admin = target.join("worktrees").join("main");
            fs::write(&main_git, format!("gitdir: {}\n", admin.display())).unwrap();
            let by_main = b.denied_unread("ada", &ada);
            b.link(&b.main, &b.admin_root.join("main"));
            fs::write(&commondir, format!("{}\n", target.display())).unwrap();
            let by_commondir = b.denied_unread("ada", &ada);
            fs::write(&commondir, "../..\n").unwrap();
            assert!(!by_main.contains(&base.display().to_string()), "{by_main}");
            assert!(
                !by_commondir.contains(&base.display().to_string()),
                "{by_commondir}"
            );
            seen.push((by_main, by_commondir));
        }
        assert_eq!(seen[0], seen[1]);
        assert!(b.only_unqualified("ada", &ada));
    }

    #[test]
    fn a_request_checkout_no_configured_root_names_is_refused_alike_whatever_lies_there() {
        let mut t = tree();
        let ada = t.lane("ada");
        let fixed = |facts: &Facts| {
            assert_eq!(facts.checkout, None);
            assert_eq!(facts.config_jobs, Err(NO_WORKTREE.to_string()));
            assert_eq!(facts.job, Err(NO_WORKTREE.to_string()));
            assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        };
        // A link to the holder's checkout resolves to it, yet the request is not the holder's.
        let alias = t.root.join("ada-alias");
        std::os::unix::fs::symlink(&ada, &alias).unwrap();
        fixed(&t.read("ada", &alias));
        assert!(
            t.denied("ada", &alias)
                .contains("is not a canonical worktree path of this repository")
        );
        // Under a folder that refuses every lookup, a path there, present or gone, gets the same
        // fixed facts.
        let locked = t.root.join("locked");
        fs::create_dir(&locked).unwrap();
        let hidden = locked.join("ada-alias");
        std::os::unix::fs::symlink(&ada, &hidden).unwrap();
        fs::create_dir(locked.join("stray")).unwrap();
        let _guard = Unreadable::new(&locked);
        for path in [hidden, locked.join("stray"), locked.join("gone")] {
            fixed(&t.read("ada", &path));
            assert!(
                t.denied("ada", &path)
                    .contains("is not a canonical worktree path of this repository")
            );
        }
        // A spelling with `..` is never resolved, so it is no lane's path.
        let dotted = ada.join(".").join("..").join("wt-ada");
        assert_eq!(t.read("ada", &dotted).checkout, None);
        assert!(
            t.denied("ada", &dotted)
                .contains("is not a canonical worktree path of this repository")
        );
    }

    #[test]
    fn a_holder_whose_git_file_names_another_holders_admin_folder_is_not_counted() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        fs::write(
            bo.join(".git"),
            format!("gitdir: {}\n", t.admin("ada").display()),
        )
        .unwrap();
        let facts = t.read("bo", &bo);
        assert_eq!(facts.worktrees, [t.main.clone()]);
        assert_eq!(facts.config_jobs, Err(NO_WORKTREE.to_string()));
        assert!(t.denied("bo", &bo).contains("worktree list"));
        assert!(t.only_unqualified("ada", &ada));
    }

    /// An owned folder holding `root`, the folder files are read from, and room outside it.
    fn rooted() -> (TempDir, PathBuf, PathBuf) {
        let tmp = TempDir::new().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let root = base.join("root");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("real.toml"), MARKER).unwrap();
        (tmp, base, root)
    }

    fn refusal(path: &Path, root: &Path) -> String {
        let err = read_bounded(path, Root::checkout(root)).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::PermissionDenied, "{err}");
        err.to_string()
    }

    const OUTSIDE: &str = "it resolves outside the checkout, the only folder it is read from";

    #[test]
    fn a_link_out_of_the_root_is_refused_alike_whatever_lies_outside() {
        let (_tmp, base, root) = rooted();
        let present = base.join("present.toml");
        fs::write(&present, MARKER).unwrap();
        let locked = base.join("locked");
        fs::create_dir(&locked).unwrap();
        fs::write(locked.join("x.toml"), MARKER).unwrap();
        let _guard = Unreadable::new(&locked);
        let targets = [
            base.join("absent.toml"),
            present,
            locked.join("x.toml"),
            base.join("absent").join("deeper.toml"),
        ];
        for (i, target) in targets.iter().enumerate() {
            let link = root.join(format!("link-{i}"));
            std::os::unix::fs::symlink(target, &link).unwrap();
            assert_eq!(refusal(&link, &root), OUTSIDE, "{}", target.display());
        }
        // A path that is not under the root at all gets the same refusal, before any open.
        assert_eq!(refusal(&base.join("absent.toml"), &root), OUTSIDE);
        assert_eq!(refusal(&base.join("present.toml"), &root), OUTSIDE);
        assert_eq!(
            refusal(&root.join("..").join("present.toml"), &root),
            OUTSIDE
        );
        // A missing name inside the root is missing.
        let err = read_bounded(&root.join("gone.toml"), Root::checkout(&root)).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::NotFound, "{err}");
    }

    #[test]
    fn a_link_to_an_outside_fifo_is_refused() {
        let (_tmp, base, root) = rooted();
        let locked = base.join("locked");
        fs::create_dir(&locked).unwrap();
        let fifo = locked.join("fifo");
        let name = CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: `name` is NUL-terminated.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let link = root.join("fifo-link");
        std::os::unix::fs::symlink(&fifo, &link).unwrap();
        // The FIFO's folder refuses every lookup, so a read that followed the link out of the root
        // would fail with the system's permission error instead of the fixed refusal. This checks
        // the refusal only, not that no open was tried.
        let _guard = Unreadable::new(&locked);
        assert_eq!(refusal(&link, &root), OUTSIDE);
        // A FIFO inside the root is refused by its type.
        let inner = root.join("fifo");
        let name = CString::new(inner.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: `name` is NUL-terminated.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let err = read_bounded(&inner, Root::checkout(&root)).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidInput, "{err}");
        assert!(err.to_string().contains("not a regular file"), "{err}");
    }

    #[test]
    fn a_relative_link_is_read_only_while_its_dots_stay_inside_the_root() {
        let (_tmp, base, root) = rooted();
        fs::write(base.join("outside.toml"), MARKER).unwrap();
        let escape = root.join("sub").join("escape");
        std::os::unix::fs::symlink("../../outside.toml", &escape).unwrap();
        assert_eq!(refusal(&escape, &root), OUTSIDE);
        let deep = root.join("sub").join("deep");
        std::os::unix::fs::symlink("../sub/../../root/real.toml", &deep).unwrap();
        assert_eq!(
            refusal(&deep, &root),
            OUTSIDE,
            "a pop above the root is refused"
        );
        for (name, target) in [("up", "../real.toml"), ("round", "../sub/./../real.toml")] {
            let link = root.join("sub").join(name);
            std::os::unix::fs::symlink(target, &link).unwrap();
            assert_eq!(
                read_bounded(&link, Root::checkout(&root)).unwrap(),
                MARKER.as_bytes()
            );
        }
    }

    #[test]
    fn an_absolute_link_inside_the_root_is_read_in_either_spelling_of_the_root() {
        let tmp = TempDir::new().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        fs::create_dir_all(base.join("real").join("root")).unwrap();
        std::os::unix::fs::symlink("real", base.join("alias")).unwrap();
        // The root has two spellings whatever the temporary folder is: through the alias link, and
        // canonical.
        let given = base.join("alias").join("root");
        let canonical = given.canonicalize().unwrap();
        assert_ne!(given, canonical);
        fs::write(canonical.join("real.toml"), MARKER).unwrap();
        for (name, spelling) in [("canonical", &canonical), ("given", &given)] {
            std::os::unix::fs::symlink(spelling.join("real.toml"), canonical.join(name)).unwrap();
            for root in [&given, &canonical] {
                let link = root.join(name);
                if name == "given" && root == &canonical {
                    // A spelling the caller did not hand over is not resolved: it fails closed.
                    assert_eq!(refusal(&link, root), OUTSIDE);
                    continue;
                }
                assert_eq!(
                    read_bounded(&link, Root::checkout(root)).unwrap(),
                    MARKER.as_bytes(),
                    "{name} read under {}",
                    root.display()
                );
            }
        }
    }

    #[test]
    fn a_folder_on_the_way_linked_out_of_the_root_is_refused() {
        let (_tmp, base, root) = rooted();
        let elsewhere = base.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join("x.toml"), MARKER).unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.join("via")).unwrap();
        std::os::unix::fs::symlink("../elsewhere", root.join("via-rel")).unwrap();
        for via in ["via", "via-rel"] {
            assert_eq!(refusal(&root.join(via).join("x.toml"), &root), OUTSIDE);
            assert_eq!(refusal(&root.join(via).join("gone.toml"), &root), OUTSIDE);
        }
        // A folder on the way linked inside the root is walked.
        std::os::unix::fs::symlink("sub/..", root.join("here")).unwrap();
        assert_eq!(
            read_bounded(&root.join("here").join("real.toml"), Root::checkout(&root)).unwrap(),
            MARKER.as_bytes()
        );
    }

    #[test]
    fn a_link_loop_is_refused_with_the_fixed_loop_text() {
        let (_tmp, _base, root) = rooted();
        std::os::unix::fs::symlink("b", root.join("a")).unwrap();
        std::os::unix::fs::symlink("a", root.join("b")).unwrap();
        std::os::unix::fs::symlink("self", root.join("self")).unwrap();
        for name in ["a", "self"] {
            let err = read_bounded(&root.join(name), Root::checkout(&root)).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidInput, "{err}");
            assert_eq!(
                err.to_string(),
                format!(
                    "it passes more than {LINKS_MAX} symbolic links, so the file it names is not \
                     proven"
                )
            );
        }
    }

    /// The folder handle bound the walk tests inject.
    const WALK_TEST_HANDLES: usize = 3;

    /// Folders `n` nested `depth` deep under `dir`, made if missing; the deepest one.
    fn nested_folders(dir: &Path, depth: usize) -> PathBuf {
        let mut deepest = dir.to_path_buf();
        for _ in 0..depth {
            deepest.push("n");
        }
        fs::create_dir_all(&deepest).unwrap();
        deepest
    }

    /// [`MARKER`] in `f.toml` at the bottom of [`nested_folders`]; the file's path.
    fn nested_marker(root: &Path, depth: usize) -> PathBuf {
        let file = nested_folders(root, depth).join("f.toml");
        fs::write(&file, MARKER).unwrap();
        file
    }

    #[test]
    fn a_walk_at_its_handle_bound_reads_and_one_folder_deeper_is_refused_before_its_open() {
        let (_tmp, _base, root) = rooted();
        let bound = WALK_TEST_HANDLES;
        let at_bound = nested_marker(&root, bound);
        assert_eq!(
            read_bounded_within(&at_bound, Root::checkout(&root), bound).unwrap(),
            MARKER.as_bytes()
        );
        let deeper = nested_marker(&root, bound + 1);
        {
            // The folder past the bound is locked, so an open of it would fail with the system's
            // permission error: the fixed refusal shows the walk stopped before that open.
            let _guard = Unreadable::new(deeper.parent().unwrap());
            let err = read_bounded_within(&deeper, Root::checkout(&root), bound).unwrap_err();
            assert_eq!(read_limit(&err), Some(ReadLimit::Walk), "{err}");
            assert_eq!(err.kind(), ErrorKind::InvalidInput, "{err}");
            assert_eq!(err.to_string(), WALK_TOO_DEEP);
        }
        // Ordinary reads after the refusal succeed: the refused walk left nothing behind.
        assert_eq!(
            read_bounded_within(&at_bound, Root::checkout(&root), bound).unwrap(),
            MARKER.as_bytes()
        );
        assert_eq!(
            read_bounded(&root.join("real.toml"), Root::checkout(&root)).unwrap(),
            MARKER.as_bytes()
        );
        // The production bound reads the deeper file.
        assert_eq!(
            read_bounded(&deeper, Root::checkout(&root)).unwrap(),
            MARKER.as_bytes()
        );
    }

    #[test]
    fn a_relative_link_that_deepens_the_walk_past_its_handle_bound_is_refused() {
        let (_tmp, _base, root) = rooted();
        let bound = WALK_TEST_HANDLES;
        nested_marker(&root, bound);
        nested_marker(&root, bound + 1);
        // The walk holds two folder handles at `n/n`; each relative link adds its target below
        // them.
        let two = nested_folders(&root, 2);
        std::os::unix::fs::symlink("n", two.join("one")).unwrap();
        std::os::unix::fs::symlink("n/n", two.join("two")).unwrap();
        // A chain of two relative links, neither past the bound alone from `n/n`.
        std::os::unix::fs::symlink("one/n", two.join("hop")).unwrap();
        let within = two.join("one").join("f.toml");
        assert_eq!(
            read_bounded_within(&within, Root::checkout(&root), bound).unwrap(),
            MARKER.as_bytes()
        );
        for link in ["two", "hop"] {
            let path = two.join(link).join("f.toml");
            let err = read_bounded_within(&path, Root::checkout(&root), bound).unwrap_err();
            assert_eq!(read_limit(&err), Some(ReadLimit::Walk), "{link}: {err}");
            assert_eq!(err.to_string(), WALK_TOO_DEEP, "{link}");
            assert_eq!(
                read_bounded(&path, Root::checkout(&root)).unwrap(),
                MARKER.as_bytes(),
                "{link} at the production bound"
            );
        }
    }

    /// The `.git` pointer `pointer` of the checkout `lane`, moved into folders nested `depth`
    /// deep inside it, with `lane`'s `.git` made a relative link to it.
    fn deep_dot_git(lane: &Path, pointer: &[u8], depth: usize) {
        let dot_git = lane.join(".git");
        fs::remove_file(&dot_git).unwrap();
        fs::write(nested_folders(lane, depth).join("git"), pointer).unwrap();
        let target: PathBuf = std::iter::repeat_n("n", depth).chain(["git"]).collect();
        std::os::unix::fs::symlink(target, &dot_git).unwrap();
    }

    #[test]
    fn a_holders_dot_git_past_the_walk_bound_leaves_that_holder_unproven_and_the_other_registered()
    {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        let common = Authorized::of(&t.main.join(".git")).unwrap();
        let checkouts = [Authorized::of(&ada).unwrap(), Authorized::of(&bo).unwrap()];
        let bound = WALK_TEST_HANDLES;
        let limits = ScanLimits {
            entries: ENTRIES_MAX,
            admins: ADMIN_ENTRIES_MAX,
            walk: bound,
        };
        let both = vec![ada.clone(), bo.clone()];
        let dot_git = bo.join(".git");
        let pointer = fs::read(&dot_git).unwrap();
        // At the bound, the linked `.git` registers as a plain one does.
        deep_dot_git(&bo, &pointer, bound);
        assert_eq!(
            scanned_within(&common, &checkouts, limits),
            Ok((both.clone(), Vec::new()))
        );
        // One folder deeper, bo alone is unproven, with a diagnostic that names bo's `.git` and
        // the bound; ada stays registered and the scan is not refused.
        deep_dot_git(&bo, &pointer, bound + 1);
        let why = too_deep_dot_git(&dot_git, bound);
        assert_eq!(
            scanned_within(&common, &checkouts, limits),
            Ok((vec![ada.clone()], vec![(bo.clone(), why.clone())]))
        );
        assert!(why.contains(&dot_git.display().to_string()), "{why}");
        assert!(
            why.contains(&format!("more than {bound} nested folders")),
            "{why}"
        );
        // The production bound registers both.
        assert_eq!(
            scanned_within(&common, &checkouts, SCAN_LIMITS),
            Ok((both.clone(), Vec::new()))
        );
        // A missing `.git` is not registered, with no diagnostic.
        fs::remove_file(&dot_git).unwrap();
        assert_eq!(
            scanned_within(&common, &checkouts, limits),
            Ok((vec![ada.clone()], Vec::new()))
        );
        // Restored, bo registers again.
        fs::write(&dot_git, &pointer).unwrap();
        assert_eq!(
            scanned_within(&common, &checkouts, limits),
            Ok((both, Vec::new()))
        );
    }

    /// A read of `.git` that fails at `at` with `error()` and reads every other path as production
    /// does, so a test meets the system's errors without making them.
    fn failing_at(
        at: PathBuf,
        error: impl Fn() -> io::Error,
    ) -> impl Fn(&Path, Root<'_>, usize) -> io::Result<String> {
        move |path: &Path, root: Root<'_>, handles: usize| {
            if path == at.as_path() {
                Err(error())
            } else {
                read_bounded_string_within(path, root, handles)
            }
        }
    }

    #[test]
    fn a_holders_dot_git_read_short_of_system_resources_makes_the_whole_scan_unavailable() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        let common = Authorized::of(&t.main.join(".git")).unwrap();
        let checkouts = [Authorized::of(&ada).unwrap(), Authorized::of(&bo).unwrap()];
        let dot_git = bo.join(".git");
        let shown = dot_git.display().to_string();
        for (errno, name) in [
            (libc::EMFILE, "EMFILE"),
            (libc::ENFILE, "ENFILE"),
            (libc::ENOMEM, "ENOMEM"),
        ] {
            let e = io::Error::from_raw_os_error(errno);
            assert!(scan_unavailable(&e), "{name}");
            let read = failing_at(dot_git.clone(), move || io::Error::from_raw_os_error(errno));
            // Not bo unproven with ada registered alone: the whole scan is refused.
            let why = scanned_with(&common, &checkouts, SCAN_LIMITS, &read).unwrap_err();
            assert_eq!(why, no_resources(&dot_git, &e), "{name}");
            assert!(why.contains(&shown), "{name}: {why}");
            assert!(why.contains(name), "{name}: {why}");
            assert!(
                why.contains("the registration scan is unavailable"),
                "{name}: {why}"
            );
        }
        // Without an injected error, both register.
        assert_eq!(
            scanned_within(&common, &checkouts, SCAN_LIMITS),
            Ok((vec![ada, bo], Vec::new()))
        );
    }

    /// Resolves as [`Authorized::of`] does, save at `at`, whose resolution the system refuses with
    /// `errno`.
    fn resolving_failing_at(at: PathBuf, errno: i32) -> impl Fn(&Path) -> io::Result<Authorized> {
        move |path: &Path| {
            if path == at {
                Err(io::Error::from_raw_os_error(errno))
            } else {
                Authorized::of(path)
            }
        }
    }

    #[test]
    fn a_holder_resolution_short_of_resources_refuses_the_scan_other_errors_unbind_that_holder() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        let decide = |holder: &str, lane: &Path, resolve: &Resolve| {
            let request = request_for(holder, lane);
            let facts = t.reader().read_hooked(
                &t.config,
                &request,
                &Hooks {
                    resolve,
                    ..Hooks::PRODUCTION
                },
            );
            let decision = request::check(&t.config, &request, &facts);
            (facts, decision)
        };
        for (errno, name) in [
            (libc::EMFILE, "EMFILE"),
            (libc::ENFILE, "ENFILE"),
            (libc::ENOMEM, "ENOMEM"),
        ] {
            let e = io::Error::from_raw_os_error(errno);
            assert!(scan_unavailable(&e), "{name}");
            let expected = no_resources_resolving(&bo, &e);
            let resolve: &Resolve = &resolving_failing_at(bo.clone(), errno);
            // Ada's request resolves only her own lane, so bo's failure never reaches it.
            let (facts, decision) = decide("ada", &ada, resolve);
            assert!(
                facts.unreadable.is_empty(),
                "{name}: {:?}",
                facts.unreadable
            );
            assert_eq!(decision.unwrap_err().reason, unqualified(), "{name}");
            {
                let (holder, lane) = ("bo", bo.as_path());
                let (facts, decision) = decide(holder, lane, resolve);
                // Not bo unbound: the whole scan is refused.
                assert_eq!(
                    facts.unreadable,
                    std::slice::from_ref(&expected),
                    "{name} {holder}"
                );
                assert!(
                    facts.worktrees.is_empty(),
                    "{name} {holder}: {:?}",
                    facts.worktrees
                );
                assert_eq!(facts.holder_unproven, None, "{name} {holder}");
                let denied = decision.unwrap_err();
                assert_eq!(denied.reason, UNREADABLE_FACTS, "{name} {holder}");
                assert!(
                    !denied
                        .reason
                        .contains("is not a canonical worktree path of this repository"),
                    "{name} {holder}: {denied:?}"
                );
                let detail = denied.detail.expect("the operator hears the cause");
                assert_eq!(detail, expected, "{name} {holder}");
                assert!(detail.contains(name), "{name} {holder}: {detail}");
                assert!(
                    detail.contains(&bo.display().to_string()),
                    "{name} {holder}: {detail}"
                );
                assert!(
                    detail.contains("the registration scan is unavailable"),
                    "{name} {holder}: {detail}"
                );
            }
        }
        // Any other resolution error is bo's own: bo is unbound, ada keeps her usual outcome.
        for (errno, name) in [(libc::ENOENT, "ENOENT"), (libc::EACCES, "EACCES")] {
            let e = io::Error::from_raw_os_error(errno);
            assert!(!scan_unavailable(&e), "{name}");
            let resolve: &Resolve = &resolving_failing_at(bo.clone(), errno);
            let (facts, decision) = decide("bo", &bo, resolve);
            assert!(
                facts.unreadable.is_empty(),
                "{name}: {:?}",
                facts.unreadable
            );
            assert_eq!(
                facts.bound,
                Err(format!("cannot be resolved ({e})")),
                "{name}"
            );
            assert_eq!(facts.checkout, None, "{name}");
            assert!(!facts.worktrees.contains(&bo), "{name}");
            let denied = decision.unwrap_err();
            assert!(
                denied
                    .reason
                    .contains("is not a canonical worktree path of this repository"),
                "{name}: {denied:?}"
            );
            let detail = denied.detail.expect("the operator hears the cause");
            assert!(detail.contains("cannot be resolved ("), "{name}: {detail}");
            assert!(!detail.contains("registration scan"), "{name}: {detail}");
            let (facts, decision) = decide("ada", &ada, resolve);
            assert!(
                facts.unreadable.is_empty(),
                "{name}: {:?}",
                facts.unreadable
            );
            assert!(
                facts.worktrees.contains(&ada),
                "{name}: {:?}",
                facts.worktrees
            );
            assert!(
                !facts.worktrees.contains(&bo),
                "{name}: {:?}",
                facts.worktrees
            );
            assert_eq!(decision.unwrap_err().reason, unqualified(), "{name}");
        }
        // With the injection removed, both reach their usual outcome and both register.
        for (holder, lane) in [("ada", &ada), ("bo", &bo)] {
            let facts = t.read(holder, lane);
            assert!(
                facts.unreadable.is_empty(),
                "{holder}: {:?}",
                facts.unreadable
            );
            assert!(
                facts.worktrees.contains(lane),
                "{holder}: {:?}",
                facts.worktrees
            );
            assert!(t.only_unqualified(holder, lane), "{holder}");
        }
    }

    #[test]
    fn only_the_requested_lane_is_held_once_per_read_and_both_keep_their_usual_outcome() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        let opened = std::cell::RefCell::new(Vec::new());
        let open = |path: &Path| {
            opened.borrow_mut().push(path.to_path_buf());
            open_holder_root(path)
        };
        for (holder, lane, other) in [("ada", &ada, &bo), ("bo", &bo, &ada)] {
            opened.borrow_mut().clear();
            let request = request_for(holder, lane);
            let facts = t.reader().read_hooked(
                &t.config,
                &request,
                &Hooks {
                    open: &open,
                    ..Hooks::PRODUCTION
                },
            );
            assert_eq!(*opened.borrow(), std::slice::from_ref(lane), "{holder}");
            assert!(
                facts.unreadable.is_empty(),
                "{holder}: {:?}",
                facts.unreadable
            );
            assert!(facts.worktrees.contains(lane), "{holder}");
            assert!(!facts.worktrees.contains(other), "{holder}");
            assert_eq!(facts.bound, Ok(lane.clone()), "{holder}");
            assert_eq!(
                facts.config_jobs.as_ref().map(|cap| cap.jobs),
                Ok(6),
                "{holder}"
            );
            let denied = request::check(&t.config, &request, &facts).unwrap_err();
            assert_eq!(denied.reason, unqualified(), "{holder}");
        }
    }

    #[test]
    fn a_holders_dot_git_and_run_inputs_are_read_from_its_held_handle_never_its_path() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        // A copy of ada's lane whose own cargo-build.toml caps at 4 and which alone holds a gate
        // marker; ada's own `.git` goes, so only a read from the handle finds her registration.
        let decoy = t.root.join("decoy");
        fs::create_dir_all(decoy.join(".cargo")).unwrap();
        fs::create_dir_all(decoy.join(".hylla")).unwrap();
        fs::copy(ada.join(".git"), decoy.join(".git")).unwrap();
        fs::write(decoy.join(CARGO_CONFIG), TRACKED).unwrap();
        t.cargo_build(
            &decoy,
            &format!(
                "[build]\ntarget-dir = \"{}\"\njobs = 4\n",
                t.folder("ada").display()
            ),
        );
        fs::write(decoy.join(GATE_CHECKOUT), "").unwrap();
        fs::remove_file(ada.join(".git")).unwrap();
        let open = |path: &Path| {
            if path == ada {
                open_holder_root(&decoy)
            } else {
                open_holder_root(path)
            }
        };
        let request = request_for("ada", &ada);
        let facts = t.reader().read_hooked(
            &t.config,
            &request,
            &Hooks {
                open: &open,
                ..Hooks::PRODUCTION
            },
        );
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        // The handle holds the decoy, which stands at another path, so the last check unbinds ada
        // once her run inputs were read from it.
        let why = facts
            .bound
            .clone()
            .expect_err("the decoy is not at ada's configured path");
        assert!(why.contains(&decoy.display().to_string()), "{why}");
        assert!(facts.worktrees.contains(&ada), "{:?}", facts.worktrees);
        assert!(!facts.worktrees.contains(&bo), "{:?}", facts.worktrees);
        assert!(facts.gate_marked);
        assert_eq!(facts.config_jobs.as_ref().map(|cap| cap.jobs), Ok(4));
        // Control: held on its own folder, the lane has no `.git` and is not registered.
        let by_own = t
            .reader()
            .read_hooked(&t.config, &request, &Hooks::PRODUCTION);
        assert!(!by_own.worktrees.contains(&ada), "{:?}", by_own.worktrees);
        assert!(!by_own.gate_marked);
    }

    #[test]
    fn a_held_root_is_read_from_the_folder_its_handle_opened_after_its_path_is_given_to_another() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let root = base.join("lane");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("config.toml"), "first").unwrap();
        fs::write(root.join("only-first"), "").unwrap();
        // Ordered: the handle is opened, the folder renamed, a replacement made at its path.
        let held = open_holder_root(&root).unwrap();
        fs::rename(&root, base.join("moved")).unwrap();
        fs::create_dir(&root).unwrap();
        fs::write(root.join("config.toml"), "second").unwrap();
        let path = root.join("config.toml");
        let marker = root.join("only-first");
        let from_held = Root::checkout(&root).held_by(Some(&held));
        assert_eq!(read_bounded(&path, from_held).unwrap(), b"first");
        assert_eq!(kind_inside(&marker, from_held).unwrap(), Some(Kind::File));
        // The same reads by path find the replacement.
        let by_path = Root::checkout(&root);
        assert_eq!(read_bounded(&path, by_path).unwrap(), b"second");
        assert_eq!(kind_inside(&marker, by_path).unwrap(), None);
    }

    /// Moves ada's held lane to `moved` and makes a replacement at her configured path `lane`
    /// that alone holds a gate marker and a cap of 4, so a fact read from it would show.
    fn replace_lane(t: &Tree, lane: &Path, moved: &Path) {
        fs::rename(lane, moved).unwrap();
        fs::create_dir_all(lane.join(".cargo")).unwrap();
        fs::create_dir_all(lane.join(".hylla")).unwrap();
        fs::copy(moved.join(".git"), lane.join(".git")).unwrap();
        fs::write(lane.join(CARGO_CONFIG), TRACKED).unwrap();
        t.cargo_build(
            lane,
            &format!(
                "[build]\ntarget-dir = \"{}\"\njobs = 4\n",
                t.folder("ada").display()
            ),
        );
        fs::write(lane.join(GATE_CHECKOUT), "").unwrap();
    }

    #[test]
    fn a_requesters_checkout_moved_after_its_open_is_refused_and_its_replacement_not_adopted() {
        // Ordered: ada's folder is opened, then, in the moved cases, moved and replaced at her
        // path, either before her run inputs are read (just after her open) or after them (at the
        // last check). `None` is the control: the same hooks move nothing, and ada reaches her
        // usual outcome. Ada reads first, bo second.
        for moving in [None, Some(false), Some(true)] {
            let mut t = tree();
            let ada = t.lane("ada");
            let bo = t.lane("bo");
            let moved = t.root.join("moved-ada");
            let open = |path: &Path| -> io::Result<File> {
                let file = open_holder_root(path)?;
                if moving == Some(false) && path == ada && !moved.exists() {
                    replace_lane(&t, &ada, &moved);
                }
                Ok(file)
            };
            let place = |held: &File| -> io::Result<(PathBuf, Identity)> {
                if moving == Some(true) && !moved.exists() && opened_path(held)? == ada {
                    replace_lane(&t, &ada, &moved);
                }
                held_place(held)
            };
            let decide = |holder: &str, lane: &Path| {
                let request = request_for(holder, lane);
                let facts = t.reader().read_hooked(
                    &t.config,
                    &request,
                    &Hooks {
                        open: &open,
                        place: &place,
                        ..Hooks::PRODUCTION
                    },
                );
                let decision = request::check(&t.config, &request, &facts);
                (request, facts, decision)
            };
            let (request, facts, decision) = decide("ada", &ada);
            let Some(after_reads) = moving else {
                assert!(!moved.exists());
                assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
                assert_eq!(facts.bound, Ok(ada.clone()));
                assert!(facts.job.is_ok(), "{:?}", facts.job.as_ref().err());
                assert_eq!(decision.unwrap_err().reason, unqualified());
                let (_, facts, decision) = decide("bo", &bo);
                assert_eq!(facts.bound, Ok(bo.clone()));
                assert_eq!(decision.unwrap_err().reason, unqualified());
                continue;
            };
            assert!(moved.exists(), "{after_reads}");
            assert!(
                facts.unreadable.is_empty(),
                "{after_reads}: {:?}",
                facts.unreadable
            );
            // Nothing comes from the replacement: no gate marker, and the held folder's cap.
            assert!(!facts.gate_marked, "{after_reads}");
            assert_eq!(
                facts.config_jobs.as_ref().map(|cap| cap.jobs),
                Ok(6),
                "{after_reads}"
            );
            assert_eq!(facts.job, Err(UNVERIFIED.to_string()), "{after_reads}");
            let denied = decision.unwrap_err();
            assert_eq!(
                denied.reason,
                format!(
                    "checkout {} is not a canonical worktree path of this repository",
                    request::echo_path(&request.checkout)
                ),
                "{after_reads}"
            );
            // The new place reaches the operator alone.
            let shown_moved = moved.display().to_string();
            assert!(!denied.reason.contains(&shown_moved), "{}", denied.reason);
            let detail = denied.detail.expect("the operator hears the cause");
            assert!(
                detail.starts_with("the checkout could no longer be verified"),
                "{after_reads}: {detail}"
            );
            assert!(detail.contains("has moved"), "{after_reads}: {detail}");
            assert!(detail.contains(&shown_moved), "{after_reads}: {detail}");
            // Bo, whose folder never moved, is untouched.
            let (_, facts, decision) = decide("bo", &bo);
            assert!(
                facts.unreadable.is_empty(),
                "{after_reads}: {:?}",
                facts.unreadable
            );
            assert_eq!(facts.bound, Ok(bo.clone()), "{after_reads}");
            assert_eq!(decision.unwrap_err().reason, unqualified(), "{after_reads}");
        }
    }

    /// Takes a handle's place as [`held_place`] does, save for the handle on `at`, whose place the
    /// system refuses with `errno`.
    fn placing_failing_at(
        at: PathBuf,
        errno: i32,
    ) -> impl Fn(&File) -> io::Result<(PathBuf, Identity)> {
        move |held: &File| -> io::Result<(PathBuf, Identity)> {
            if opened_path(held)? == at {
                Err(io::Error::from_raw_os_error(errno))
            } else {
                held_place(held)
            }
        }
    }

    #[test]
    fn a_last_check_short_of_resources_is_unavailable_and_other_failures_unbind_the_requester() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        let decide = |holder: &str, lane: &Path, place: &Place<'_>| {
            let request = request_for(holder, lane);
            let facts = t.reader().read_hooked(
                &t.config,
                &request,
                &Hooks {
                    place,
                    ..Hooks::PRODUCTION
                },
            );
            let decision = request::check(&t.config, &request, &facts);
            (facts, decision)
        };
        let e = io::Error::from_raw_os_error(libc::ENOMEM);
        let short: &Place<'_> = &placing_failing_at(ada.clone(), libc::ENOMEM);
        let (facts, decision) = decide("ada", &ada, short);
        assert_eq!(facts.unreadable, vec![no_resources_verifying(&ada, &e)]);
        // Unverified job facts are never usable, even beside the refusal `unreadable` gives.
        assert_eq!(facts.job, Err(UNVERIFIED.to_string()));
        let denied = decision.unwrap_err();
        assert_eq!(denied.reason, UNREADABLE_FACTS);
        let detail = denied.detail.expect("the operator hears the cause");
        assert!(detail.contains("ENOMEM"), "{detail}");
        // Only the requester's own handle is checked, so bo is untouched.
        let (facts, decision) = decide("bo", &bo, short);
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert_eq!(decision.unwrap_err().reason, unqualified());
        // Any other failure, or another identity, unbinds ada alone.
        let failing: &Place<'_> = &placing_failing_at(ada.clone(), libc::EBADF);
        let other_identity = |held: &File| -> io::Result<(PathBuf, Identity)> {
            let (path, (dev, ino)) = held_place(held)?;
            Ok((
                path.clone(),
                if path == ada {
                    (dev, ino + 1)
                } else {
                    (dev, ino)
                },
            ))
        };
        for (place, why) in [
            (failing, "gives no path or identity"),
            (&other_identity as &Place<'_>, "device and inode"),
        ] {
            let (facts, decision) = decide("ada", &ada, place);
            assert!(facts.unreadable.is_empty(), "{why}: {:?}", facts.unreadable);
            let bound = facts.bound.clone().expect_err(why);
            assert!(bound.contains(why), "{bound}");
            let denied = decision.unwrap_err();
            assert!(
                denied
                    .reason
                    .contains("is not a canonical worktree path of this repository"),
                "{why}: {denied:?}"
            );
            let (facts, decision) = decide("bo", &bo, place);
            assert_eq!(facts.bound, Ok(bo.clone()), "{why}");
            assert_eq!(decision.unwrap_err().reason, unqualified(), "{why}");
        }
    }

    /// What stands at ada's configured name when the last check looks: her lane as she left it,
    /// or her lane moved away and, at its name, nothing, a new folder, or a link to the moved lane.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum AtName {
        Unchanged,
        Missing,
        NewFolder,
        LinkToMoved,
    }

    #[test]
    fn the_last_check_refuses_a_requester_whose_name_no_longer_names_its_held_folder() {
        // Ordered: ada's folder and the folder above it are opened, her run inputs are read from
        // her handle, and then, at the last check, her configured name is changed. The handle's
        // place is taken either as the system reports it, or as her configured path, which is
        // what `F_GETPATH` would give were it still to report the old path for a removed folder.
        // The look at her name in the held parent does not depend on `F_GETPATH`, so every
        // change is refused under both. `Unchanged` is the control: ada reaches her usual
        // outcome. Ada reads first, bo second, in a fresh tree for each case.
        for at_name in [
            AtName::Unchanged,
            AtName::Missing,
            AtName::NewFolder,
            AtName::LinkToMoved,
        ] {
            for old_path in [false, true] {
                let case = format!("{at_name:?}, old path {old_path}");
                let mut t = tree();
                let ada = t.lane("ada");
                let bo = t.lane("bo");
                let moved = t.root.join("moved-ada");
                let place = |held: &File| -> io::Result<(PathBuf, Identity)> {
                    let (path, id) = held_place(held)?;
                    if path != ada || at_name == AtName::Unchanged {
                        return Ok((path, id));
                    }
                    fs::rename(&ada, &moved)?;
                    match at_name {
                        AtName::NewFolder => fs::create_dir(&ada)?,
                        AtName::LinkToMoved => std::os::unix::fs::symlink(&moved, &ada)?,
                        AtName::Unchanged | AtName::Missing => {}
                    }
                    let (now, id) = held_place(held)?;
                    Ok((if old_path { ada.clone() } else { now }, id))
                };
                let decide = |holder: &str, lane: &Path| {
                    let request = request_for(holder, lane);
                    let facts = t.reader().read_hooked(
                        &t.config,
                        &request,
                        &Hooks {
                            place: &place,
                            ..Hooks::PRODUCTION
                        },
                    );
                    let decision = request::check(&t.config, &request, &facts);
                    (request, facts, decision)
                };
                let (request, facts, decision) = decide("ada", &ada);
                assert!(
                    facts.unreadable.is_empty(),
                    "{case}: {:?}",
                    facts.unreadable
                );
                if at_name == AtName::Unchanged {
                    assert_eq!(facts.bound, Ok(ada.clone()), "{case}");
                    assert!(facts.job.is_ok(), "{case}: {:?}", facts.job.as_ref().err());
                    assert_eq!(decision.unwrap_err().reason, unqualified(), "{case}");
                } else {
                    assert!(facts.bound.is_err(), "{case}");
                    assert_eq!(facts.job, Err(UNVERIFIED.to_string()), "{case}");
                    assert_eq!(
                        decision.unwrap_err().reason,
                        format!(
                            "checkout {} is not a canonical worktree path of this repository",
                            request::echo_path(&request.checkout)
                        ),
                        "{case}"
                    );
                }
                // Bo, whose name was never touched, is untouched.
                let (_, facts, decision) = decide("bo", &bo);
                assert!(
                    facts.unreadable.is_empty(),
                    "{case}: {:?}",
                    facts.unreadable
                );
                assert_eq!(facts.bound, Ok(bo.clone()), "{case}");
                assert_eq!(decision.unwrap_err().reason, unqualified(), "{case}");
            }
        }
    }

    #[test]
    fn an_injected_name_identity_unbinds_the_requester_and_a_resource_error_is_unavailable() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        let ada_name = ada.file_name().unwrap().to_os_string();
        let decide = |holder: &str, lane: &Path, entry: &Entry<'_>| {
            let request = request_for(holder, lane);
            let facts = t.reader().read_hooked(
                &t.config,
                &request,
                &Hooks {
                    entry,
                    ..Hooks::PRODUCTION
                },
            );
            let decision = request::check(&t.config, &request, &facts);
            (request, facts, decision)
        };
        let other_identity =
            |parent: &File, name: &OsStr| -> io::Result<(libc::mode_t, Identity)> {
                let (kind, (dev, ino)) = entry_at(parent, name)?;
                Ok((
                    kind,
                    if name == ada_name {
                        (dev, ino + 1)
                    } else {
                        (dev, ino)
                    },
                ))
            };
        let short = |parent: &File, name: &OsStr| -> io::Result<(libc::mode_t, Identity)> {
            if name == ada_name {
                Err(io::Error::from_raw_os_error(libc::ENOMEM))
            } else {
                entry_at(parent, name)
            }
        };
        // Control: the production look gives ada her usual outcome.
        let (_, facts, decision) = decide("ada", &ada, &entry_at);
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert_eq!(facts.bound, Ok(ada.clone()));
        assert_eq!(decision.unwrap_err().reason, unqualified());
        // Another identity at her name unbinds her, with no usable job.
        let (request, facts, decision) = decide("ada", &ada, &other_identity);
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert!(facts.bound.is_err());
        assert_eq!(facts.job, Err(UNVERIFIED.to_string()));
        assert_eq!(
            decision.unwrap_err().reason,
            format!(
                "checkout {} is not a canonical worktree path of this repository",
                request::echo_path(&request.checkout)
            )
        );
        // A lack of resources at the look makes the scan unavailable, with no usable job.
        let e = io::Error::from_raw_os_error(libc::ENOMEM);
        let (_, facts, decision) = decide("ada", &ada, &short);
        assert_eq!(facts.unreadable, vec![no_resources_verifying(&ada, &e)]);
        assert_eq!(facts.job, Err(UNVERIFIED.to_string()));
        assert_eq!(decision.unwrap_err().reason, UNREADABLE_FACTS);
        // Only the requester's own name is looked at, so bo is untouched under each.
        for entry in [&other_identity as &Entry<'_>, &short] {
            let (_, facts, decision) = decide("bo", &bo, entry);
            assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
            assert_eq!(facts.bound, Ok(bo.clone()));
            assert_eq!(decision.unwrap_err().reason, unqualified());
        }
    }

    #[test]
    fn a_parent_open_short_of_resources_refuses_the_scan_other_errors_unbind_that_holder() {
        // Ada and bo share the folder above their lanes, so the injected open fails by the
        // checkout it is asked for, ada's, and opens bo's as production does.
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        let above = ada.parent().unwrap().to_path_buf();
        let decide = |holder: &str, lane: &Path, open_parent: &OpenParent<'_>| {
            let request = request_for(holder, lane);
            let facts = t.reader().read_hooked(
                &t.config,
                &request,
                &Hooks {
                    open_parent,
                    ..Hooks::PRODUCTION
                },
            );
            let decision = request::check(&t.config, &request, &facts);
            (facts, decision)
        };
        let failing_at_ada = |errno: i32| {
            let ada = ada.clone();
            move |checkout: &Path| {
                if checkout == ada {
                    Err(io::Error::from_raw_os_error(errno))
                } else {
                    open_checkout_parent(checkout)
                }
            }
        };
        // A lack of resources makes ada's scan unavailable; bo's request opens only bo's lane.
        let e = io::Error::from_raw_os_error(libc::ENOMEM);
        let expected = no_resources_opening_parent(&ada, &above, &e);
        let short = failing_at_ada(libc::ENOMEM);
        let (facts, decision) = decide("ada", &ada, &short);
        assert_eq!(facts.unreadable, std::slice::from_ref(&expected));
        assert_eq!(decision.unwrap_err().reason, UNREADABLE_FACTS);
        let (facts, decision) = decide("bo", &bo, &short);
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert_eq!(decision.unwrap_err().reason, unqualified());
        // Any other failure unbinds ada alone, naming the folder above her lane.
        let denied = failing_at_ada(libc::EACCES);
        let (facts, decision) = decide("ada", &ada, &denied);
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        let why = facts.bound.unwrap_err();
        assert!(why.contains("the folder above it"), "{why}");
        assert!(!facts.worktrees.contains(&ada), "{:?}", facts.worktrees);
        assert!(
            decision
                .unwrap_err()
                .reason
                .contains("is not a canonical worktree path of this repository"),
        );
        let (facts, decision) = decide("bo", &bo, &denied);
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert_eq!(facts.bound, Ok(bo.clone()));
        assert_eq!(decision.unwrap_err().reason, unqualified());
    }

    /// Opens as [`open_holder_root`] does, save at `at`, whose open the system refuses with
    /// `errno`.
    fn opening_failing_at(at: PathBuf, errno: i32) -> impl Fn(&Path) -> io::Result<File> {
        move |path: &Path| {
            if path == at {
                Err(io::Error::from_raw_os_error(errno))
            } else {
                open_holder_root(path)
            }
        }
    }

    #[test]
    fn a_holder_open_short_of_resources_refuses_the_scan_other_errors_unbind_that_holder() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        let decide = |holder: &str, lane: &Path, open: &OpenRoot<'_>| {
            let request = request_for(holder, lane);
            let facts = t.reader().read_hooked(
                &t.config,
                &request,
                &Hooks {
                    open,
                    ..Hooks::PRODUCTION
                },
            );
            let decision = request::check(&t.config, &request, &facts);
            (facts, decision)
        };
        let e = io::Error::from_raw_os_error(libc::EMFILE);
        let expected = no_resources_opening(&bo, &e);
        let open: &OpenRoot<'_> = &opening_failing_at(bo.clone(), libc::EMFILE);
        // Only bo's own request opens bo's lane.
        {
            let (holder, lane) = ("bo", bo.as_path());
            let (facts, decision) = decide(holder, lane, open);
            assert_eq!(
                facts.unreadable,
                std::slice::from_ref(&expected),
                "{holder}"
            );
            assert!(
                facts.worktrees.is_empty(),
                "{holder}: {:?}",
                facts.worktrees
            );
            let denied = decision.unwrap_err();
            assert_eq!(denied.reason, UNREADABLE_FACTS, "{holder}");
            let detail = denied.detail.expect("the operator hears the cause");
            assert!(detail.contains("EMFILE"), "{holder}: {detail}");
            assert!(
                detail.contains("the registration scan is unavailable"),
                "{holder}: {detail}"
            );
        }
        let (facts, decision) = decide("ada", &ada, open);
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert_eq!(decision.unwrap_err().reason, unqualified());
        let e = io::Error::from_raw_os_error(libc::ENOENT);
        let open: &OpenRoot<'_> = &opening_failing_at(bo.clone(), libc::ENOENT);
        let (facts, decision) = decide("bo", &bo, open);
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert_eq!(
            facts.bound,
            Err(format!("cannot be opened as a folder ({e})"))
        );
        assert_eq!(facts.checkout, None);
        assert!(!facts.worktrees.contains(&bo));
        let denied = decision.unwrap_err();
        assert!(
            denied
                .reason
                .contains("is not a canonical worktree path of this repository"),
            "{denied:?}"
        );
        let (facts, decision) = decide("ada", &ada, open);
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert!(facts.worktrees.contains(&ada), "{:?}", facts.worktrees);
        assert!(!facts.worktrees.contains(&bo), "{:?}", facts.worktrees);
        assert_eq!(decision.unwrap_err().reason, unqualified());
    }

    #[test]
    fn a_resource_error_resolving_a_root_keeps_its_errno_and_any_other_is_wrapped() {
        let root = Root::checkout(Path::new("/nowhere"));
        for errno in [libc::EMFILE, libc::ENFILE, libc::ENOMEM] {
            let e = unresolved(root, io::Error::from_raw_os_error(errno));
            assert_eq!(e.raw_os_error(), Some(errno));
            assert!(scan_unavailable(&e));
        }
        let e = unresolved(root, io::Error::from_raw_os_error(libc::EACCES));
        assert_eq!(e.raw_os_error(), None);
        assert!(!scan_unavailable(&e));
        assert!(
            e.to_string()
                .starts_with("the checkout cannot be resolved ("),
            "{e}"
        );
    }

    #[test]
    fn an_injected_holder_local_dot_git_error_leaves_that_holder_unproven_and_the_other_registered()
    {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        let common = Authorized::of(&t.main.join(".git")).unwrap();
        let checkouts = [Authorized::of(&ada).unwrap(), Authorized::of(&bo).unwrap()];
        let dot_git = bo.join(".git");
        type MakeError = fn() -> io::Error;
        let errors: [(&str, MakeError); 2] = [
            ("the walk bound", walk_too_deep),
            ("EACCES", || io::Error::from_raw_os_error(libc::EACCES)),
        ];
        for (name, error) in errors {
            let e = error();
            assert!(!scan_unavailable(&e), "{name}");
            let read = failing_at(dot_git.clone(), error);
            assert_eq!(
                scanned_with(&common, &checkouts, SCAN_LIMITS, &read),
                Ok((
                    vec![ada.clone()],
                    vec![(bo.clone(), unproven_dot_git(&dot_git, &e, WALK_HANDLES_MAX))]
                )),
                "{name}"
            );
        }
        assert_eq!(
            scanned_within(&common, &checkouts, SCAN_LIMITS),
            Ok((vec![ada, bo], Vec::new()))
        );
    }

    /// Makes `lane`'s `.git`, which must be missing, the head of a chain of relative links inside
    /// it, one more than [`LINKS_MAX`] in all, that ends at a file holding `pointer`.
    fn chained_dot_git(lane: &Path, pointer: &[u8]) {
        let dot_git = lane.join(".git");
        fs::write(lane.join("pointer"), pointer).unwrap();
        let mut next = "pointer".to_string();
        for i in 0..LINKS_MAX {
            let name = format!("chain-{i}");
            std::os::unix::fs::symlink(&next, lane.join(&name)).unwrap();
            next = name;
        }
        std::os::unix::fs::symlink(&next, &dot_git).unwrap();
    }

    #[test]
    fn a_holders_dot_git_over_a_read_budget_refuses_that_holder_alone_with_an_operator_detail() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        let dot_git = bo.join(".git");
        let pointer = fs::read(&dot_git).unwrap();
        // With bo's `.git` fine, both pass every check but the one no repository job passes.
        let ada_fine = t.check("ada", &ada).unwrap_err();
        assert_eq!(ada_fine.reason, unqualified());
        assert!(t.only_unqualified("bo", &bo));
        let ada_fine_facts = t.read("ada", &ada);
        // A missing pointer: bo is not registered, and its denial has no detail.
        fs::remove_file(&dot_git).unwrap();
        let ada_facts = t.read("ada", &ada);
        assert_eq!(ada_facts.holder_unproven, None);
        // Ada's read never reads bo's `.git`, so her facts are the same either way.
        assert_eq!(ada_facts, ada_fine_facts);
        assert_eq!(t.check("ada", &ada).unwrap_err(), ada_fine);
        let missing = t.check("bo", &bo).unwrap_err();
        let not_listed = format!(
            "checkout {} is not in the worktree list",
            request::echo_path(&bo)
        );
        assert_eq!(missing.reason, not_listed);
        assert_eq!(missing.detail, None);
        let shown = dot_git.display().to_string();
        // Each read budget bo's `.git` passes: the link count by a real chain, the byte cap by a
        // file one byte over it.
        let link_text = format!("more than {LINKS_MAX} symbolic links");
        let byte_text = format!("longer than {READ_MAX} bytes");
        for (chain, text) in [(true, &link_text), (false, &byte_text)] {
            if chain {
                chained_dot_git(&bo, &pointer);
            } else {
                fs::remove_file(&dot_git).unwrap();
                fs::write(&dot_git, vec![b'#'; READ_MAX as usize + 1]).unwrap();
            }
            // Ada's facts, reason and detail are what they are with bo's pointer missing, and her
            // denial is what it is with bo's `.git` fine.
            assert_eq!(t.read("ada", &ada), ada_facts, "{text}");
            assert_eq!(t.check("ada", &ada).unwrap_err(), ada_fine, "{text}");
            // Bo's request is refused with the missing registration's reason, and only its
            // detail names the budget and bo's `.git`.
            let facts = t.read("bo", &bo);
            assert!(
                facts.unreadable.is_empty(),
                "{text}: {:?}",
                facts.unreadable
            );
            let denied = t.check("bo", &bo).unwrap_err();
            assert_eq!(denied.reason, not_listed, "{text}");
            let detail = denied
                .detail
                .expect("the operator hears which budget fired");
            assert!(detail.contains(&shown), "{text}: {detail}");
            assert!(detail.contains(text.as_str()), "{text}: {detail}");
            assert!(detail.len() <= request::UNREADABLE_ENTRY_MAX, "{detail}");
            for other in [&link_text, &byte_text].into_iter().filter(|o| *o != text) {
                assert!(!detail.contains(other.as_str()), "{text}: {detail}");
            }
        }
        // Restored, bo registers again and ada is unchanged.
        fs::remove_file(&dot_git).unwrap();
        fs::write(&dot_git, &pointer).unwrap();
        assert!(t.only_unqualified("bo", &bo));
        assert_eq!(t.read("bo", &bo).holder_unproven, None);
        assert_eq!(t.read("ada", &ada), ada_fine_facts);
        assert_eq!(t.check("ada", &ada).unwrap_err(), ada_fine);
    }

    /// Every pairing of a marker or config file outside the checkout being there or not with its
    /// folder being locked or not: a lookup that reached outside would tell them apart.
    const OUTSIDE_CASES: [(bool, bool); 4] =
        [(false, false), (true, false), (false, true), (true, true)];

    /// Replaces the checkout's folder `name` with a link to `outside`, holding the same files.
    fn link_out(lane: &Path, name: &str, outside: &Path) {
        fs::create_dir_all(outside.parent().unwrap()).unwrap();
        fs::rename(lane.join(name), outside).unwrap();
        std::os::unix::fs::symlink(outside, lane.join(name)).unwrap();
    }

    #[test]
    fn a_hylla_folder_linked_outside_reads_alike_whatever_lies_outside() {
        let mut t = tree();
        let ada = t.lane("ada");
        let locked = t.root.join("locked");
        let outside = locked.join("hylla");
        link_out(&ada, ".hylla", &outside);
        let marker = outside.join("gate-checkout");
        let mut seen = Vec::new();
        for (present, lock) in OUTSIDE_CASES {
            if present {
                fs::write(&marker, "").unwrap();
            }
            let guard = lock.then(|| Unreadable::new(&locked));
            let facts = t.read("ada", &ada);
            let denied = t.check("ada", &ada).unwrap_err();
            drop(guard);
            if present {
                fs::remove_file(&marker).unwrap();
            }
            assert!(facts.gate_marked);
            assert_eq!(
                facts.unreadable,
                [format!(
                    "{} cannot be read ({OUTSIDE})",
                    ada.join(GATE_CHECKOUT).display()
                )],
                "present {present}, locked {lock}"
            );
            assert_eq!(denied.reason, UNREADABLE_FACTS);
            seen.push((facts, denied));
        }
        assert!(seen.windows(2).all(|w| w[0] == w[1]), "{seen:?}");
    }

    #[test]
    fn a_cargo_folder_linked_outside_reads_alike_whatever_lies_outside() {
        let mut t = tree();
        let ada = t.lane("ada");
        let locked = t.root.join("locked");
        let outside = locked.join("cargo");
        link_out(&ada, ".cargo", &outside);
        let legacy = outside.join("config");
        let mut seen = Vec::new();
        for (present, lock) in OUTSIDE_CASES {
            if present {
                fs::write(&legacy, "").unwrap();
            }
            let guard = lock.then(|| Unreadable::new(&locked));
            let facts = t.read("ada", &ada);
            let denied = t.check("ada", &ada).unwrap_err();
            drop(guard);
            if present {
                fs::remove_file(&legacy).unwrap();
            }
            assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
            assert_eq!(
                facts.config_jobs,
                Err(format!("{CARGO_CONFIG_LEGACY} cannot be read ({OUTSIDE})")),
                "present {present}, locked {lock}"
            );
            seen.push((facts, denied));
        }
        assert!(seen.windows(2).all(|w| w[0] == w[1]), "{seen:?}");
        // A config file between the working directory and the checkout, looked for through a
        // folder linked out of the checkout, reads alike too.
        let cwd = ada.join("app").join("src");
        fs::create_dir_all(&cwd).unwrap();
        let between = locked.join("app-cargo");
        fs::create_dir_all(&between).unwrap();
        std::os::unix::fs::symlink(&between, ada.join("app").join(".cargo")).unwrap();
        for (present, lock) in OUTSIDE_CASES {
            if present {
                fs::write(between.join("config"), "[env]\nCARGO_BUILD_JOBS = \"9\"\n").unwrap();
            }
            let guard = lock.then(|| Unreadable::new(&locked));
            let why = check_outer_configs(Root::checkout(&ada), &cwd);
            drop(guard);
            if present {
                fs::remove_file(between.join("config")).unwrap();
            }
            assert_eq!(
                why,
                Err(format!("app/.cargo/config cannot be read ({OUTSIDE})")),
                "present {present}, locked {lock}"
            );
        }
    }

    #[test]
    fn a_target_dir_other_than_the_own_build_folder_is_refused_alike_wherever_it_points() {
        let mut t = tree();
        let ada = t.lane("ada");
        let locked = t.root.join("locked");
        fs::create_dir_all(locked.join("there")).unwrap();
        let _guard = Unreadable::new(&locked);
        // Readable folders that exist but are not ada's own: one elsewhere in scratch, and an
        // unassigned build folder on the build volume.
        let open = t.root.join("open");
        fs::create_dir_all(&open).unwrap();
        let unassigned = t.disk.join("hylla-build-wt-zed");
        fs::create_dir_all(&unassigned).unwrap();
        let targets = [
            locked.join("there"),
            locked.join("gone"),
            t.root.join("gone"),
            t.disk.join("hylla-build-wt-bo"),
            open,
            unassigned,
        ];
        let mut seen = Vec::new();
        for target in &targets {
            t.cargo_build(
                &ada,
                &format!("[build]\ntarget-dir = \"{}\"\njobs = 6\n", target.display()),
            );
            let mut facts = t.read("ada", &ada);
            assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
            assert_eq!(facts.build_folder.as_deref(), Some(target.as_path()));
            assert!(!facts.build_folder_is_dir);
            let denied = t.check("ada", &ada).unwrap_err();
            assert!(
                denied
                    .reason
                    .contains("not this worktree's own build folder"),
                "{denied:?}"
            );
            facts.build_folder = None;
            seen.push((facts, denied));
        }
        assert!(seen.windows(2).all(|w| w[0] == w[1]), "{seen:?}");
    }

    #[test]
    fn a_lane_whose_own_folder_is_on_the_second_build_volume_is_read_and_admitted_there() {
        let mut t = tree();
        let gate = t.root.join("gate");
        fs::create_dir_all(&gate).unwrap();
        t.config.build_volumes = Some(vec![t.disk.clone(), gate.clone()]);
        let ada = t.lane("ada");
        fs::remove_dir(t.folder("ada")).unwrap();
        let own = gate.join("hylla-build-wt-ada");
        fs::create_dir_all(&own).unwrap();
        t.cargo_build(
            &ada,
            &format!("[build]\ntarget-dir = \"{}\"\njobs = 6\n", own.display()),
        );
        let facts = t.read("ada", &ada);
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert_eq!(facts.build_folder.as_deref(), Some(own.as_path()));
        assert!(facts.build_folder_is_dir);
        assert_eq!(t.admitted_if_qualified("ada", &ada).build_volume, gate);
        // A link there is looked at from the second volume and never followed, as on `disk`.
        fs::remove_dir(&own).unwrap();
        std::os::unix::fs::symlink(t.root.join("elsewhere"), &own).unwrap();
        let facts = t.read("ada", &ada);
        assert!(!facts.build_folder_is_dir);
        let denied = t.check("ada", &ada).unwrap_err();
        assert!(
            denied
                .reason
                .contains("not this worktree's own build folder"),
            "{denied:?}"
        );
    }

    #[test]
    fn a_link_at_the_own_build_folder_is_refused_alike_whatever_it_names() {
        let mut t = tree();
        let ada = t.lane("ada");
        let own = t.folder("ada");
        fs::remove_dir(&own).unwrap();
        let locked = t.disk.join("locked");
        fs::create_dir_all(locked.join("there")).unwrap();
        fs::write(locked.join("file"), "").unwrap();
        let texts = [
            locked.join("there"),
            locked.join("gone"),
            locked.join("file"),
            PathBuf::from("locked/there"),
        ];
        let mut seen = Vec::new();
        for text in &texts {
            std::os::unix::fs::symlink(text, &own).unwrap();
            let guard = Unreadable::new(&locked);
            let mut facts = t.read("ada", &ada);
            let denied = t.check("ada", &ada).unwrap_err();
            drop(guard);
            fs::remove_file(&own).unwrap();
            assert!(
                facts.unreadable.is_empty(),
                "{text:?}: {:?}",
                facts.unreadable
            );
            assert_eq!(facts.build_folder, Some(t.disk.join(text)), "{text:?}");
            assert!(!facts.build_folder_is_dir, "{text:?}");
            assert!(
                denied
                    .reason
                    .contains("not this worktree's own build folder"),
                "{denied:?}"
            );
            facts.build_folder = None;
            seen.push((facts, denied));
        }
        assert!(seen.windows(2).all(|w| w[0] == w[1]), "{seen:?}");
    }

    #[test]
    fn a_look_inside_the_root_names_what_stands_there_and_never_leaves_it() {
        let (_tmp, base, root) = rooted();
        let checkout = Root::checkout(&root);
        let kind = |name: &str| kind_inside(&root.join(name), checkout);
        assert_eq!(kind("real.toml").unwrap(), Some(Kind::File));
        assert_eq!(kind("sub").unwrap(), Some(Kind::Folder));
        assert_eq!(kind("gone").unwrap(), None);
        assert_eq!(kind("gone/deeper").unwrap(), None);
        std::os::unix::fs::symlink("gone", root.join("dangling")).unwrap();
        assert_eq!(
            kind("dangling").unwrap(),
            Some(Kind::Link),
            "a dangling link counts"
        );
        std::os::unix::fs::symlink("sub", root.join("inside")).unwrap();
        assert_eq!(kind("inside").unwrap(), Some(Kind::Link));
        assert_eq!(kind("inside/gone").unwrap(), None);
        let locked = base.join("locked");
        fs::create_dir_all(locked.join("there")).unwrap();
        std::os::unix::fs::symlink(locked.join("there"), root.join("to-there")).unwrap();
        std::os::unix::fs::symlink(locked.join("gone"), root.join("to-gone")).unwrap();
        std::os::unix::fs::symlink(&locked, root.join("via")).unwrap();
        let _guard = Unreadable::new(&locked);
        for name in ["to-there", "to-gone", "via/there", "via/gone", "../locked"] {
            let err = kind(name).unwrap_err();
            assert_eq!(err.to_string(), OUTSIDE, "{name}");
        }
    }

    /// ada's lane with both Tauri crates' manifests, each a real file in real folders.
    fn tauri_lane(t: &mut Tree) -> PathBuf {
        let ada = t.lane("ada");
        for (manifest, _) in TAURI_MANIFESTS {
            let path = ada.join(manifest);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "[package]\n").unwrap();
        }
        ada
    }

    const APP: &str = "app/src-tauri/Cargo.toml";
    const MOBILE: &str = "mobile/src-tauri/Cargo.toml";

    fn tauri_state(facts: &Facts, manifest: &str) -> Result<(), String> {
        facts
            .tauri_crates
            .iter()
            .find(|(m, _)| *m == manifest)
            .map(|(_, state)| state.clone())
            .unwrap_or_else(|| panic!("{manifest} was not read: {:?}", facts.tauri_crates))
    }

    #[test]
    fn a_lanes_tauri_crates_are_fit_when_real_and_their_sibling_is_absent_or_a_folder() {
        let mut t = tree();
        let ada = tauri_lane(&mut t);
        let facts = t.read("ada", &ada);
        assert_eq!(facts.tauri_crates.len(), TAURI_MANIFESTS.len());
        assert!(
            facts.tauri_crates.iter().all(|(_, state)| state.is_ok()),
            "{:?}",
            facts.tauri_crates
        );
        let sibling = t.disk.join("hylla-build-wt-ada-tauri");
        fs::create_dir(&sibling).unwrap();
        assert_eq!(tauri_state(&t.read("ada", &ada), APP), Ok(()));
        // The run the reader found fit builds in that sibling.
        let request = Request {
            argv: ["cargo", "build", "--locked", "--manifest-path", APP]
                .map(String::from)
                .to_vec(),
            ..request_for("ada", &ada)
        };
        let mut facts = t.reader().read(&t.config, &request);
        facts.dependency_inputs = Ok(());
        let admitted = request::check(&t.config, &request, &facts).unwrap();
        assert_eq!(
            admitted.env[request::TARGET_DIR_ENV],
            sibling.display().to_string()
        );
        assert_eq!(admitted.cwd, ada);
    }

    #[test]
    fn a_link_at_a_tauri_crates_manifest_or_its_folders_makes_that_crate_unfit() {
        for at in ["app", "app/src-tauri", APP] {
            let mut t = tree();
            let ada = tauri_lane(&mut t);
            // What stood there moves inside the lane, and a link to it takes its place.
            let moved = ada.join("moved");
            fs::rename(ada.join(at), &moved).unwrap();
            std::os::unix::fs::symlink(&moved, ada.join(at)).unwrap();
            let facts = t.read("ada", &ada);
            assert_eq!(
                tauri_state(&facts, APP),
                Err(format!("{at} in the checkout is a link")),
                "{at}"
            );
            assert_eq!(tauri_state(&facts, MOBILE), Ok(()), "{at}");
            assert!(facts.unreadable.is_empty(), "{at}: {:?}", facts.unreadable);
        }
    }

    #[test]
    fn a_missing_manifest_or_a_folder_in_its_place_makes_that_crate_unfit() {
        let mut t = tree();
        let ada = tauri_lane(&mut t);
        fs::remove_file(ada.join(APP)).unwrap();
        assert_eq!(
            tauri_state(&t.read("ada", &ada), APP),
            Err(format!("{APP} in the checkout is missing"))
        );
        fs::create_dir(ada.join(APP)).unwrap();
        assert_eq!(
            tauri_state(&t.read("ada", &ada), APP),
            Err(format!("{APP} in the checkout is not a file"))
        );
    }

    #[test]
    fn a_tauri_sibling_that_is_a_link_or_a_file_makes_that_crate_unfit() {
        let mut t = tree();
        let ada = tauri_lane(&mut t);
        let sibling = t.disk.join("hylla-build-wt-ada-tauri");
        let elsewhere = t.disk.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        let unfit = Err(format!(
            "the build folder beside this worktree's own for {APP} is not a folder"
        ));
        for target in [elsewhere.clone(), t.folder("ada"), PathBuf::from("gone")] {
            std::os::unix::fs::symlink(&target, &sibling).unwrap();
            let facts = t.read("ada", &ada);
            fs::remove_file(&sibling).unwrap();
            assert_eq!(tauri_state(&facts, APP), unfit, "{target:?}");
            assert_eq!(tauri_state(&facts, MOBILE), Ok(()), "{target:?}");
            assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        }
        fs::write(&sibling, "").unwrap();
        assert_eq!(tauri_state(&t.read("ada", &ada), APP), unfit);
    }

    /// ada's lane with its own `playwright` program as pnpm writes it: an executable regular file.
    fn playwright_lane(t: &mut Tree) -> PathBuf {
        let ada = t.lane("ada");
        let bin = ada.join(PLAYWRIGHT_BIN);
        fs::create_dir_all(bin.parent().unwrap()).unwrap();
        fs::write(&bin, "#!/bin/sh\n").unwrap();
        set_mode(&bin, 0o755);
        ada
    }

    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn playwright_request(lane: &Path) -> Request {
        Request {
            argv: ["playwright", "test", "--grep", "drag"]
                .map(String::from)
                .to_vec(),
            ..request_for("ada", lane)
        }
    }

    fn read_playwright(t: &Tree, lane: &Path) -> Result<PathBuf, String> {
        let found = t
            .reader()
            .read(&t.config, &playwright_request(lane))
            .playwright?;
        assert_eq!(found.bin, PLAYWRIGHT_BIN);
        Ok(found.path)
    }

    /// The fixed refusal of a playwright program a link leads out of the checkout to.
    fn playwright_outside() -> Result<PathBuf, String> {
        Err(format!(
            "{PLAYWRIGHT_BIN} in the checkout cannot be run (it resolves outside the checkout, the \
             only folder it is read from)"
        ))
    }

    #[test]
    fn a_lanes_own_playwright_is_read_and_admitted_in_app_with_the_services_workers() {
        let mut t = tree();
        let ada = playwright_lane(&mut t);
        let request = playwright_request(&ada);
        let mut facts = t.reader().read(&t.config, &request);
        assert_eq!(
            facts.playwright,
            Ok(AppProgram {
                bin: PLAYWRIGHT_BIN,
                path: ada.join(PLAYWRIGHT_BIN)
            })
        );
        assert_eq!(facts.job.as_ref().unwrap().cwd, ada.join(APP_DIR));
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        let denied = request::check(&t.config, &request, &facts).unwrap_err();
        assert_eq!(denied.reason, unqualified());
        facts.dependency_inputs = Ok(());
        let admitted = request::check(&t.config, &request, &facts).unwrap();
        assert_eq!(admitted.program, ada.join(PLAYWRIGHT_BIN));
        assert_eq!(admitted.cwd, ada.join(APP_DIR));
        assert_eq!(admitted.env[request::PLAYWRIGHT_WORKERS_ENV], "4");
    }

    #[test]
    fn a_playwright_link_that_stays_inside_the_checkout_runs_its_target() {
        let mut t = tree();
        let ada = playwright_lane(&mut t);
        let bin = ada.join(PLAYWRIGHT_BIN);
        let cli = ada.join("app/node_modules/@playwright/test/cli.js");
        fs::create_dir_all(cli.parent().unwrap()).unwrap();
        fs::rename(&bin, &cli).unwrap();
        std::os::unix::fs::symlink("../@playwright/test/cli.js", &bin).unwrap();
        assert_eq!(read_playwright(&t, &ada), Ok(cli));
    }

    #[test]
    fn a_playwright_link_out_of_the_checkout_is_refused_alike_whatever_lies_outside() {
        let mut t = tree();
        let ada = playwright_lane(&mut t);
        let bin = ada.join(PLAYWRIGHT_BIN);
        fs::remove_file(&bin).unwrap();
        let outside = t.root.join("outside-playwright");
        std::os::unix::fs::symlink(&outside, &bin).unwrap();
        assert_eq!(read_playwright(&t, &ada), playwright_outside(), "absent");
        fs::write(&outside, "#!/bin/sh\n").unwrap();
        set_mode(&outside, 0o755);
        assert_eq!(read_playwright(&t, &ada), playwright_outside(), "present");
        fs::remove_file(&bin).unwrap();
        std::os::unix::fs::symlink("../../../../../outside-playwright", &bin).unwrap();
        assert_eq!(read_playwright(&t, &ada), playwright_outside(), "relative");

        // The requester hears the refusal, and no path outside the checkout.
        let request = playwright_request(&ada);
        let mut facts = t.reader().read(&t.config, &request);
        facts.dependency_inputs = Ok(());
        let denied = request::check(&t.config, &request, &facts).unwrap_err();
        assert!(
            denied.reason.starts_with("playwright cannot start: "),
            "{denied:?}"
        );
        assert!(
            !denied.reason.contains(&t.root.display().to_string()),
            "{denied:?}"
        );
    }

    #[test]
    fn a_node_modules_folder_linked_out_of_the_checkout_reads_no_playwright() {
        let mut t = tree();
        let ada = playwright_lane(&mut t);
        let modules = ada.join("app/node_modules");
        let outside = t.root.join("outside-modules");
        fs::rename(&modules, &outside).unwrap();
        std::os::unix::fs::symlink(&outside, &modules).unwrap();
        assert_eq!(read_playwright(&t, &ada), playwright_outside());
    }

    #[test]
    fn an_app_folder_that_is_a_link_or_missing_reads_no_playwright() {
        let mut t = tree();
        let ada = playwright_lane(&mut t);
        fs::rename(ada.join(APP_DIR), ada.join("moved")).unwrap();
        std::os::unix::fs::symlink("moved", ada.join(APP_DIR)).unwrap();
        assert_eq!(
            read_playwright(&t, &ada),
            Err(format!("{APP_DIR} in the checkout is a link"))
        );
        fs::remove_file(ada.join(APP_DIR)).unwrap();
        assert_eq!(
            read_playwright(&t, &ada),
            Err(format!("{APP_DIR} in the checkout is missing"))
        );
    }

    #[test]
    fn a_playwright_not_executable_hard_linked_missing_or_a_folder_is_refused() {
        let mut t = tree();
        let ada = playwright_lane(&mut t);
        let bin = ada.join(PLAYWRIGHT_BIN);
        set_mode(&bin, 0o644);
        assert_eq!(
            read_playwright(&t, &ada),
            Err(format!(
                "{PLAYWRIGHT_BIN} in the checkout is not executable"
            ))
        );
        set_mode(&bin, 0o755);
        let second = t.root.join("second-name");
        fs::hard_link(&bin, &second).unwrap();
        let why = read_playwright(&t, &ada).unwrap_err();
        assert!(why.contains("more than one link"), "{why}");
        fs::remove_file(&second).unwrap();
        fs::remove_file(&bin).unwrap();
        assert_eq!(
            read_playwright(&t, &ada),
            Err(format!("{PLAYWRIGHT_BIN} in the checkout is missing"))
        );
        fs::create_dir(&bin).unwrap();
        let why = read_playwright(&t, &ada).unwrap_err();
        assert!(why.contains("not a regular file"), "{why}");
    }

    #[test]
    fn only_a_playwright_or_knip_request_looks_for_the_program() {
        let mut t = tree();
        let ada = playwright_lane(&mut t);
        knip_in(&ada);
        let facts = t.read("ada", &ada);
        assert_eq!(facts.playwright, Err(APP_PROGRAM_UNREAD.to_string()));
        assert_eq!(
            facts.job.unwrap().cwd,
            ada,
            "a cargo run starts in the checkout"
        );
    }

    /// Puts an executable `knip` program, as pnpm writes it, into `lane`'s `app`.
    fn knip_in(lane: &Path) {
        let bin = lane.join(KNIP_BIN);
        fs::create_dir_all(bin.parent().unwrap()).unwrap();
        fs::write(&bin, "#!/bin/sh\n").unwrap();
        set_mode(&bin, 0o755);
    }

    fn knip_request(lane: &Path, argv: &[&str]) -> Request {
        Request {
            argv: argv.iter().map(|a| a.to_string()).collect(),
            ..request_for("ada", lane)
        }
    }

    fn read_knip(t: &Tree, lane: &Path) -> Result<AppProgram, String> {
        t.reader()
            .read(&t.config, &knip_request(lane, &["knip"]))
            .playwright
    }

    #[test]
    fn a_lanes_own_knip_is_read_and_admitted_bare_in_app() {
        let mut t = tree();
        let ada = t.lane("ada");
        knip_in(&ada);
        let request = knip_request(&ada, &["knip"]);
        let mut facts = t.reader().read(&t.config, &request);
        assert_eq!(
            facts.playwright,
            Ok(AppProgram {
                bin: KNIP_BIN,
                path: ada.join(KNIP_BIN)
            })
        );
        assert_eq!(facts.job.as_ref().unwrap().cwd, ada.join(APP_DIR));
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        facts.dependency_inputs = Ok(());
        let admitted = request::check(&t.config, &request, &facts).unwrap();
        assert_eq!(admitted.program, ada.join(KNIP_BIN));
        assert!(admitted.args.is_empty(), "{:?}", admitted.args);
        assert_eq!(admitted.cwd, ada.join(APP_DIR));
        assert!(!admitted.env.contains_key(request::PLAYWRIGHT_WORKERS_ENV));
        assert!(!admitted.program.starts_with(&t.config.node_bin));
    }

    #[test]
    fn a_knip_request_reads_knip_alone_and_a_lane_without_it_is_refused() {
        let mut t = tree();
        // The lane holds playwright but no knip: a knip request never runs playwright.
        let ada = playwright_lane(&mut t);
        assert_eq!(
            read_knip(&t, &ada),
            Err(format!("{KNIP_BIN} in the checkout is missing"))
        );
        knip_in(&ada);
        assert_eq!(read_knip(&t, &ada).map(|found| found.bin), Ok(KNIP_BIN));
        set_mode(&ada.join(KNIP_BIN), 0o644);
        assert_eq!(
            read_knip(&t, &ada),
            Err(format!("{KNIP_BIN} in the checkout is not executable"))
        );
    }

    #[test]
    fn a_knip_link_out_of_the_checkout_is_refused_and_one_inside_runs_its_target() {
        let mut t = tree();
        let ada = t.lane("ada");
        knip_in(&ada);
        let bin = ada.join(KNIP_BIN);
        let cli = ada.join("app/node_modules/knip/bin/knip.js");
        fs::create_dir_all(cli.parent().unwrap()).unwrap();
        fs::rename(&bin, &cli).unwrap();
        std::os::unix::fs::symlink("../knip/bin/knip.js", &bin).unwrap();
        assert_eq!(read_knip(&t, &ada).map(|found| found.path), Ok(cli));

        fs::remove_file(&bin).unwrap();
        let outside = t.root.join("outside-knip");
        fs::write(&outside, "#!/bin/sh\n").unwrap();
        set_mode(&outside, 0o755);
        std::os::unix::fs::symlink(&outside, &bin).unwrap();
        let outside_refusal = Err(format!(
            "{KNIP_BIN} in the checkout cannot be run (it resolves outside the checkout, the only \
             folder it is read from)"
        ));
        assert_eq!(read_knip(&t, &ada), outside_refusal);

        // The requester hears the refusal, and no path outside the checkout.
        let request = knip_request(&ada, &["knip"]);
        let mut facts = t.reader().read(&t.config, &request);
        facts.dependency_inputs = Ok(());
        let denied = request::check(&t.config, &request, &facts).unwrap_err();
        assert!(
            denied.reason.starts_with("knip cannot start: "),
            "{denied:?}"
        );
        assert!(
            !denied.reason.contains(&t.root.display().to_string()),
            "{denied:?}"
        );
    }

    #[test]
    fn knip_with_an_argument_is_refused_though_the_lanes_program_is_read() {
        let mut t = tree();
        let ada = t.lane("ada");
        knip_in(&ada);
        for argv in [
            &["knip", "--fix"][..],
            &["knip", "--config", "x.json"],
            &["knip", "src"],
        ] {
            let request = knip_request(&ada, argv);
            let mut facts = t.reader().read(&t.config, &request);
            assert!(facts.playwright.is_ok(), "{argv:?}: {:?}", facts.playwright);
            facts.dependency_inputs = Ok(());
            let denied = request::check(&t.config, &request, &facts).unwrap_err();
            assert!(
                denied.reason.contains("no arguments"),
                "{argv:?}: {denied:?}"
            );
        }
    }

    /// Puts an executable `vitest` program, as pnpm writes it, into `lane`'s `dir`, and gives
    /// its [`VITEST_BINS`] file.
    fn vitest_in(lane: &Path, dir: &str) -> &'static str {
        let (_, bin) = *VITEST_BINS.iter().find(|(d, _)| *d == dir).unwrap();
        let path = lane.join(bin);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "#!/bin/sh\n").unwrap();
        set_mode(&path, 0o755);
        bin
    }

    fn vitest_request(lane: &Path, dir: &str) -> Request {
        knip_request(
            lane,
            &["vitest", dir, "run", "src/a.test.ts", "--shard", "1/2"],
        )
    }

    fn read_vitest(t: &Tree, lane: &Path, dir: &str) -> Result<AppProgram, String> {
        t.reader()
            .read(&t.config, &vitest_request(lane, dir))
            .playwright
    }

    #[test]
    fn a_lanes_own_vitest_is_read_and_admitted_in_its_folder_with_the_services_workers() {
        for dir in [APP_DIR, MOBILE_DIR] {
            let mut t = tree();
            let ada = t.lane("ada");
            let bin = vitest_in(&ada, dir);
            let request = vitest_request(&ada, dir);
            let mut facts = t.reader().read(&t.config, &request);
            assert_eq!(
                facts.playwright,
                Ok(AppProgram {
                    bin,
                    path: ada.join(bin)
                })
            );
            assert_eq!(facts.job.as_ref().unwrap().cwd, ada.join(dir));
            assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
            let denied = request::check(&t.config, &request, &facts).unwrap_err();
            assert_eq!(denied.reason, unqualified());
            facts.dependency_inputs = Ok(());
            let admitted = request::check(&t.config, &request, &facts).unwrap();
            assert_eq!(admitted.program, ada.join(bin));
            assert_eq!(admitted.cwd, ada.join(dir));
            assert_eq!(admitted.args.first().map(String::as_str), Some("run"));
            assert_eq!(
                admitted.args.last().map(String::as_str),
                Some(VITEST_NO_ONLY)
            );
            assert_eq!(admitted.env[VITEST_WORKERS_ENV], "4");
            assert!(!admitted.env.contains_key(request::PLAYWRIGHT_WORKERS_ENV));
            assert!(!admitted.program.starts_with(&t.config.node_bin));
        }
    }

    #[test]
    fn a_vitest_request_reads_its_own_folders_program_alone() {
        let mut t = tree();
        let ada = t.lane("ada");
        let app_bin = vitest_in(&ada, APP_DIR);
        // A mobile run never starts app's vitest: with no mobile folder, or none of its own.
        assert_eq!(
            read_vitest(&t, &ada, MOBILE_DIR),
            Err(format!("{MOBILE_DIR} in the checkout is missing"))
        );
        fs::create_dir(ada.join(MOBILE_DIR)).unwrap();
        let (_, mobile_bin) = VITEST_BINS[1];
        assert_eq!(
            read_vitest(&t, &ada, MOBILE_DIR),
            Err(format!("{mobile_bin} in the checkout is missing"))
        );
        assert_eq!(
            read_vitest(&t, &ada, APP_DIR).map(|found| found.bin),
            Ok(app_bin)
        );
        vitest_in(&ada, MOBILE_DIR);
        assert_eq!(
            read_vitest(&t, &ada, MOBILE_DIR).map(|found| found.bin),
            Ok(mobile_bin)
        );
        set_mode(&ada.join(mobile_bin), 0o644);
        assert_eq!(
            read_vitest(&t, &ada, MOBILE_DIR),
            Err(format!("{mobile_bin} in the checkout is not executable"))
        );
        // A mobile folder that is a link reads nothing, even one that stays inside the checkout.
        fs::rename(ada.join(MOBILE_DIR), ada.join("moved")).unwrap();
        std::os::unix::fs::symlink("moved", ada.join(MOBILE_DIR)).unwrap();
        assert_eq!(
            read_vitest(&t, &ada, MOBILE_DIR),
            Err(format!("{MOBILE_DIR} in the checkout is a link"))
        );
    }

    #[test]
    fn a_vitest_link_out_of_the_checkout_is_refused_and_names_no_outside_path() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bin = vitest_in(&ada, MOBILE_DIR);
        let path = ada.join(bin);
        fs::remove_file(&path).unwrap();
        let outside = t.root.join("outside-vitest");
        fs::write(&outside, "#!/bin/sh\n").unwrap();
        set_mode(&outside, 0o755);
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        assert_eq!(
            read_vitest(&t, &ada, MOBILE_DIR),
            Err(format!(
                "{bin} in the checkout cannot be run (it resolves outside the checkout, the only \
                 folder it is read from)"
            ))
        );
        let request = vitest_request(&ada, MOBILE_DIR);
        let mut facts = t.reader().read(&t.config, &request);
        facts.dependency_inputs = Ok(());
        let denied = request::check(&t.config, &request, &facts).unwrap_err();
        assert!(
            denied.reason.starts_with("vitest cannot start: "),
            "{denied:?}"
        );
        assert!(
            !denied.reason.contains(&t.root.display().to_string()),
            "{denied:?}"
        );
    }

    #[test]
    fn a_vitest_request_without_its_exact_folder_reads_no_program_and_is_refused() {
        let mut t = tree();
        let ada = t.lane("ada");
        vitest_in(&ada, APP_DIR);
        for argv in [
            &["vitest"][..],
            &["vitest", "run"],
            &["vitest", "app/", "run"],
        ] {
            let request = knip_request(&ada, argv);
            let mut facts = t.reader().read(&t.config, &request);
            assert_eq!(
                facts.playwright,
                Err(APP_PROGRAM_UNREAD.to_string()),
                "{argv:?}"
            );
            assert_eq!(facts.job.as_ref().unwrap().cwd, ada, "{argv:?}");
            facts.dependency_inputs = Ok(());
            let denied = request::check(&t.config, &request, &facts).unwrap_err();
            assert!(
                denied.reason.starts_with("vitest folder "),
                "{argv:?}: {denied:?}"
            );
        }
    }
}
