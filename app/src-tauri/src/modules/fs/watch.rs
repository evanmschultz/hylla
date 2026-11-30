use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use notify::{Config, ErrorKind, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tauri::{AppHandle, Emitter, Runtime, State, WebviewWindow};

use crate::modules::fs::to_canon;
use crate::modules::workspace::{resolve_path, WorkspaceEnv, WorkspaceRegistry};

// Quiet-gap before a batch flushes; MAX_WINDOW caps latency under a long stream.
const DEBOUNCE: Duration = Duration::from_millis(150);
const MAX_WINDOW: Duration = Duration::from_millis(1000);
const MAX_LEASE_BATCH: usize = 256;
const MAX_LEASES: usize = 4096;
const MAX_LEASES_PER_OWNER: usize = 1024;
const MAX_LEASE_IDENTITIES: usize = 8192;
const MAX_LEASE_IDENTITIES_PER_WINDOW: usize = 2048;
const MAX_UNKNOWN_CANCELLATIONS: usize = 1024;
const MAX_UNKNOWN_CANCELLATIONS_PER_WINDOW: usize = 256;
const MAX_UNKNOWN_CANCELLATIONS_PER_OWNER: usize = 64;
const MAX_OWNER_BYTES: usize = 128;
const MAX_PATH_BYTES: usize = 16 * 1024;
const MAX_LEGACY_REGISTRATIONS: usize = 4096;
const MAX_LEGACY_REGISTRATIONS_PER_OWNER: usize = 1024;

// Matched on the final path component. Never watched even when expanded: large
// or generated trees where live updates cost more than they're worth.
const SKIP_DIRS: &[&str] = &[
    // VCS
    ".git",
    ".hg",
    ".svn",
    ".jj",
    // JS / web
    "node_modules",
    "bower_components",
    ".pnpm-store",
    ".yarn",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".astro",
    ".vite",
    ".turbo",
    ".parcel-cache",
    ".angular",
    ".vercel",
    ".netlify",
    ".output",
    ".cache",
    // Rust
    "target",
    // Python
    "__pycache__",
    ".venv",
    "venv",
    ".tox",
    ".nox",
    ".mypy_cache",
    ".pytest_cache",
    ".ruff_cache",
    ".ipynb_checkpoints",
    ".eggs",
    // JVM / Gradle
    ".gradle",
    // .NET
    "obj",
    // Go / PHP
    "vendor",
    // Elixir
    "_build",
    "deps",
    // Dart / Flutter
    ".dart_tool",
    // Haskell
    "dist-newstyle",
    ".stack-work",
    // Swift / Zig
    ".build",
    "zig-cache",
    "zig-out",
    // CMake (CLion)
    "cmake-build-debug",
    "cmake-build-release",
    // IDE / coverage / infra
    ".idea",
    "coverage",
    ".nyc_output",
    ".terraform",
];

fn is_skipped(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| SKIP_DIRS.contains(&n))
}

#[derive(Default)]
pub struct FsWatchState {
    inner: Mutex<Option<WatchInner>>,
}

impl FsWatchState {
    // A section under this lock changes the maps only after the step that can fail, so a panic
    // leaves them as they were and a poisoned lock still guards that state. One section is
    // narrower: `remove_legacy_paths` panics when the maps were already inconsistent, after it may
    // have removed an OS watch. The lock taken next guards that same state; it repairs nothing.
    fn lock_inner(&self) -> MutexGuard<'_, Option<WatchInner>> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct WatchInner {
    watcher: RecommendedWatcher,
    // Explorer (expanded dirs) and editor (dirs of open files) can request the
    // same dir; unwatch only when the last requester releases it.
    owners: HashMap<PathBuf, WatchOwners>,
    leases: LeaseState,
    legacy: LegacyState,
}

#[derive(Default)]
struct WatchOwners {
    named: HashSet<String>,
    anonymous: usize,
    leases: HashSet<String>,
}

trait WatchBackend {
    fn add_watch(&mut self, path: &Path) -> notify::Result<()>;
    fn remove_watch(&mut self, path: &Path) -> notify::Result<()>;
}

impl WatchBackend for RecommendedWatcher {
    fn add_watch(&mut self, path: &Path) -> notify::Result<()> {
        self.watch(path, RecursiveMode::NonRecursive)
    }

    fn remove_watch(&mut self, path: &Path) -> notify::Result<()> {
        self.unwatch(path)
    }
}

fn remove_watch_or_absent<W: WatchBackend>(watcher: &mut W, path: &Path) -> notify::Result<()> {
    match watcher.remove_watch(path) {
        Err(error) if matches!(error.kind, ErrorKind::WatchNotFound) => Ok(()),
        result => result,
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct LeaseAuthority {
    window: String,
    workspace: String,
    owner: String,
}

#[derive(Clone, Debug)]
struct LeaseRecord {
    authority: LeaseAuthority,
    request_id: String,
    lease_id: String,
    requested_path: String,
    canonical: PathBuf,
}

#[derive(Clone, Debug)]
struct ReleasedLease {
    authority: LeaseAuthority,
    request_id: String,
    lease_id: String,
    canonical: Option<PathBuf>,
}

#[derive(Default)]
struct LeaseState {
    by_lease: HashMap<String, LeaseRecord>,
    by_request: HashMap<(LeaseAuthority, String), String>,
    released_by_lease: HashMap<(LeaseAuthority, String), ReleasedLease>,
    released_by_request: HashMap<(LeaseAuthority, String), String>,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct LegacyAuthority {
    window: String,
    workspace: String,
    owner: Option<String>,
}

#[derive(Clone, Debug)]
struct LegacyRegistration {
    canonical: PathBuf,
    count: usize,
}

#[derive(Default)]
struct LegacyState {
    registrations: HashMap<(LegacyAuthority, String), LegacyRegistration>,
}

#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchLeaseAcquire {
    request_id: String,
    lease_id: String,
    path: String,
}

#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchLeaseRelease {
    lease_id: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WatchLeaseStatus {
    Accepted,
    PolicyIgnored,
    Retryable,
    Terminal,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchLeaseOutcome {
    request_id: Option<String>,
    lease_id: Option<String>,
    status: WatchLeaseStatus,
    canonical: Option<String>,
    message: Option<String>,
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchLeaseResponse {
    outcomes: Vec<WatchLeaseOutcome>,
}

#[derive(Clone, serde::Serialize)]
struct ChangedPayload {
    paths: Vec<String>,
}

fn ensure_started<R: Runtime>(state: &FsWatchState, app: &AppHandle<R>) -> Result<(), String> {
    let mut guard = state.lock_inner();
    if guard.is_some() {
        return Ok(());
    }

    let (tx, rx) = mpsc::channel::<notify::Result<Event>>();
    let watcher = RecommendedWatcher::new(
        move |res| {
            let _ = tx.send(res);
        },
        Config::default(),
    )
    .map_err(|e| e.to_string())?;

    let app = app.clone();
    std::thread::Builder::new()
        .name("hylla-fs-watch".into())
        .spawn(move || drain_loop(rx, app))
        .map_err(|e| e.to_string())?;

    *guard = Some(WatchInner {
        watcher,
        owners: HashMap::new(),
        leases: LeaseState::default(),
        legacy: LegacyState::default(),
    });
    Ok(())
}

fn drain_loop<R: Runtime>(rx: mpsc::Receiver<notify::Result<Event>>, app: AppHandle<R>) {
    loop {
        let first = match rx.recv() {
            Ok(ev) => ev,
            Err(_) => return,
        };

        let mut paths: HashSet<String> = HashSet::new();
        collect(&mut paths, first);

        let deadline = Instant::now() + MAX_WINDOW;
        loop {
            let timeout = DEBOUNCE.min(deadline.saturating_duration_since(Instant::now()));
            match rx.recv_timeout(timeout) {
                Ok(ev) => collect(&mut paths, ev),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if Instant::now() >= deadline {
                break;
            }
        }

        if paths.is_empty() {
            continue;
        }
        let _ = app.emit(
            "fs:changed",
            ChangedPayload {
                paths: paths.into_iter().collect(),
            },
        );
    }
}

fn collect(set: &mut HashSet<String>, ev: notify::Result<Event>) {
    let Ok(ev) = ev else { return };
    if matches!(ev.kind, EventKind::Access(_)) {
        return;
    }
    for p in ev.paths {
        set.insert(to_canon(&p));
    }
}

fn path_owner_count(owners: &WatchOwners) -> usize {
    owners
        .named
        .len()
        .checked_add(owners.anonymous)
        .and_then(|count| count.checked_add(owners.leases.len()))
        .unwrap_or(usize::MAX)
}

fn legacy_named_key(authority: &LegacyAuthority) -> Option<String> {
    authority.owner.as_ref().map(|owner| {
        format!(
            "{}:{}:{}:{}:{}",
            authority.window.len(),
            authority.window,
            authority.workspace.len(),
            authority.workspace,
            owner
        )
    })
}

fn workspace_identity(workspace: &WorkspaceEnv) -> String {
    match workspace {
        WorkspaceEnv::Local => "local".to_owned(),
        WorkspaceEnv::Wsl { distro } => format!("wsl:{}:{distro}", distro.len()),
    }
}

fn legacy_authority_count(legacy: &LegacyState, authority: &LegacyAuthority) -> usize {
    legacy
        .registrations
        .iter()
        .filter(|((candidate, _), _)| candidate == authority)
        .try_fold(0usize, |count, (_, registration)| {
            count.checked_add(registration.count)
        })
        .unwrap_or(usize::MAX)
}

fn legacy_registration_count(legacy: &LegacyState) -> usize {
    legacy
        .registrations
        .values()
        .try_fold(0usize, |count, registration| {
            count.checked_add(registration.count)
        })
        .unwrap_or(usize::MAX)
}

fn add_legacy_paths<W: WatchBackend>(
    watcher: &mut W,
    owners: &mut HashMap<PathBuf, WatchOwners>,
    legacy: &mut LegacyState,
    authority: &LegacyAuthority,
    paths: Vec<(String, PathBuf)>,
) -> Result<(), String> {
    let mut failures = Vec::new();
    for (raw, canonical) in paths {
        let key = (authority.clone(), raw);
        if let Some(registration) = legacy.registrations.get(&key) {
            if authority.owner.is_none() {
                let registration_canonical = registration.canonical.clone();
                let next_registration_count = registration
                    .count
                    .checked_add(1)
                    .ok_or_else(|| "legacy watch registration count overflow".to_owned());
                let Some(path_owners) = owners.get(&registration_canonical) else {
                    failures.push(format!(
                        "{} (legacy watch authority is internally inconsistent)",
                        canonical.display()
                    ));
                    continue;
                };
                let next_anonymous_count = path_owners
                    .anonymous
                    .checked_add(1)
                    .ok_or_else(|| "filesystem watch owner count overflow".to_owned());
                let process_count = legacy_registration_count(legacy);
                let authority_count = legacy_authority_count(legacy, authority);
                let preflight = next_registration_count
                    .and_then(|next| {
                        if process_count >= MAX_LEGACY_REGISTRATIONS {
                            Err(format!(
                                "process legacy registration cap of {MAX_LEGACY_REGISTRATIONS} reached"
                            ))
                        } else if authority_count >= MAX_LEGACY_REGISTRATIONS_PER_OWNER {
                            Err(format!(
                                "legacy owner registration cap of {MAX_LEGACY_REGISTRATIONS_PER_OWNER} reached"
                            ))
                        } else {
                            Ok(next)
                        }
                    })
                    .and_then(|next| next_anonymous_count.map(|anonymous| (next, anonymous)));
                let (next_registration_count, next_anonymous_count) = match preflight {
                    Ok(counts) => counts,
                    Err(error) => {
                        failures.push(format!("{} ({error})", canonical.display()));
                        continue;
                    }
                };
                legacy
                    .registrations
                    .get_mut(&key)
                    .expect("legacy registration disappeared")
                    .count = next_registration_count;
                owners
                    .get_mut(&registration_canonical)
                    .expect("legacy watch authority is inconsistent")
                    .anonymous = next_anonymous_count;
            }
            continue;
        }
        if legacy_registration_count(legacy) >= MAX_LEGACY_REGISTRATIONS {
            failures.push(format!(
                "{} (process legacy registration cap of {MAX_LEGACY_REGISTRATIONS} reached)",
                canonical.display()
            ));
            continue;
        }
        if legacy_authority_count(legacy, authority) >= MAX_LEGACY_REGISTRATIONS_PER_OWNER {
            failures.push(format!(
                "{} (legacy owner registration cap of {MAX_LEGACY_REGISTRATIONS_PER_OWNER} reached)",
                canonical.display()
            ));
            continue;
        }

        let named_key = legacy_named_key(authority);
        let named_already_owns_path = named_key.as_ref().is_some_and(|named_key| {
            owners
                .get(&canonical)
                .is_some_and(|path_owners| path_owners.named.contains(named_key))
        });
        let first_owner = owners
            .get(&canonical)
            .is_none_or(|path_owners| path_owner_count(path_owners) == 0);
        if first_owner {
            if let Err(error) = watcher.add_watch(&canonical) {
                failures.push(format!("{} ({error})", canonical.display()));
                continue;
            }
        }

        let path_owners = owners.entry(canonical.clone()).or_default();
        if let Some(named_key) = named_key {
            if !named_already_owns_path {
                path_owners.named.insert(named_key);
            }
        } else {
            path_owners.anonymous = path_owners
                .anonymous
                .checked_add(1)
                .ok_or_else(|| "filesystem watch owner count overflow".to_owned())?;
        }
        legacy.registrations.insert(
            key,
            LegacyRegistration {
                canonical,
                count: 1,
            },
        );
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "failed to add filesystem watches: {}",
            failures.join("; ")
        ))
    }
}

fn remove_legacy_paths<W: WatchBackend>(
    watcher: &mut W,
    owners: &mut HashMap<PathBuf, WatchOwners>,
    legacy: &mut LegacyState,
    authority: &LegacyAuthority,
    raw_paths: Vec<String>,
) -> Result<(), String> {
    let mut failures = Vec::new();
    for raw in raw_paths {
        let key = (authority.clone(), raw);
        let Some(registration) = legacy.registrations.get(&key).cloned() else {
            continue;
        };
        let named_key = legacy_named_key(authority);
        let remove_named_owner = named_key.as_ref().is_some_and(|_| {
            !legacy.registrations.iter().any(|(candidate, other)| {
                candidate != &key
                    && candidate.0 == *authority
                    && other.canonical == registration.canonical
            })
        });
        let path_owners = owners
            .get(&registration.canonical)
            .expect("legacy watch authority is inconsistent");
        let removes_one_owner = authority.owner.is_none() || remove_named_owner;
        let last_owner = removes_one_owner && path_owner_count(path_owners) == 1;
        if last_owner {
            if let Err(error) = remove_watch_or_absent(watcher, &registration.canonical) {
                failures.push(format!("{} ({error})", registration.canonical.display()));
                continue;
            }
        }

        let remove_path = {
            let path_owners = owners
                .get_mut(&registration.canonical)
                .expect("legacy watch authority disappeared");
            if authority.owner.is_none() {
                path_owners.anonymous = path_owners
                    .anonymous
                    .checked_sub(1)
                    .expect("legacy anonymous watch count underflow");
            } else if remove_named_owner {
                path_owners
                    .named
                    .remove(named_key.as_ref().expect("named owner key is missing"));
            }
            path_owner_count(path_owners) == 0
        };
        if authority.owner.is_none() && registration.count > 1 {
            legacy
                .registrations
                .get_mut(&key)
                .expect("legacy registration disappeared")
                .count -= 1;
        } else {
            legacy.registrations.remove(&key);
        }
        if remove_path {
            owners.remove(&registration.canonical);
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "failed to remove filesystem watches: {}",
            failures.join("; ")
        ))
    }
}

fn is_uuid(value: &str) -> bool {
    if value.len() != 36 {
        return false;
    }
    value.bytes().enumerate().all(|(index, byte)| {
        if matches!(index, 8 | 13 | 18 | 23) {
            byte == b'-'
        } else {
            byte.is_ascii_hexdigit()
        }
    })
}

fn validate_owner(owner: Option<&str>) -> Result<&str, String> {
    let owner = owner.ok_or_else(|| "named watch mode requires an owner".to_owned())?;
    if owner.is_empty() || owner.len() > MAX_OWNER_BYTES {
        return Err(format!(
            "owner must contain 1 to {MAX_OWNER_BYTES} ASCII bytes"
        ));
    }
    if !owner
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'_' | b'-' | b'.'))
    {
        return Err("owner contains unsupported characters".to_owned());
    }
    Ok(owner)
}

fn terminal_acquire(request: &WatchLeaseAcquire, message: impl Into<String>) -> WatchLeaseOutcome {
    WatchLeaseOutcome {
        request_id: Some(request.request_id.clone()),
        lease_id: Some(request.lease_id.clone()),
        status: WatchLeaseStatus::Terminal,
        canonical: None,
        message: Some(message.into()),
    }
}

fn release_outcome(
    lease_id: &str,
    status: WatchLeaseStatus,
    canonical: Option<&Path>,
    message: Option<String>,
) -> WatchLeaseOutcome {
    WatchLeaseOutcome {
        request_id: None,
        lease_id: Some(lease_id.to_owned()),
        status,
        canonical: canonical.map(to_canon),
        message,
    }
}

enum PreparedLeasePath {
    Canonical(PathBuf),
    PolicyIgnored(String),
    Retryable(String),
    Terminal(String),
}

fn prepare_lease_path(
    registry: &WorkspaceRegistry,
    workspace: &WorkspaceEnv,
    raw: &str,
) -> PreparedLeasePath {
    if raw.is_empty() || raw.len() > MAX_PATH_BYTES {
        return PreparedLeasePath::Terminal(format!(
            "path must contain 1 to {MAX_PATH_BYTES} bytes"
        ));
    }
    let resolved = resolve_path(raw, workspace);
    let canonical = match std::fs::canonicalize(&resolved) {
        Ok(canonical) => canonical,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return PreparedLeasePath::Retryable(format!(
                "path is not currently available: {}",
                resolved.display()
            ));
        }
        Err(error) => {
            return PreparedLeasePath::Terminal(format!(
                "failed to canonicalize {}: {error}",
                resolved.display()
            ));
        }
    };
    if !canonical.is_dir() {
        return PreparedLeasePath::PolicyIgnored("only directories may be watched".to_owned());
    }
    if is_skipped(&canonical) {
        return PreparedLeasePath::PolicyIgnored(
            "directory is excluded by watch policy".to_owned(),
        );
    }
    if !registry.is_authorized(&canonical) {
        return PreparedLeasePath::PolicyIgnored(
            "directory is outside the authorized workspace".to_owned(),
        );
    }
    PreparedLeasePath::Canonical(canonical)
}

fn validate_acquire_request(request: &WatchLeaseAcquire) -> Result<(), String> {
    if !is_uuid(&request.request_id) {
        return Err("requestId must be a UUID".to_owned());
    }
    if !is_uuid(&request.lease_id) {
        return Err("leaseId must be a UUID".to_owned());
    }
    if request.path.is_empty() || request.path.len() > MAX_PATH_BYTES {
        return Err(format!("path must contain 1 to {MAX_PATH_BYTES} bytes"));
    }
    Ok(())
}

fn count_authority_leases(leases: &LeaseState, authority: &LeaseAuthority) -> usize {
    leases
        .by_lease
        .values()
        .filter(|record| &record.authority == authority)
        .count()
}

fn count_authority_identities(leases: &LeaseState, authority: &LeaseAuthority) -> usize {
    count_authority_leases(leases, authority).saturating_add(
        leases
            .released_by_lease
            .keys()
            .filter(|(candidate, _)| candidate == authority)
            .count(),
    )
}

fn count_window_identities(leases: &LeaseState, window: &str) -> usize {
    leases
        .by_lease
        .values()
        .filter(|record| record.authority.window == window)
        .count()
        .saturating_add(
            leases
                .released_by_lease
                .keys()
                .filter(|(authority, _)| authority.window == window)
                .count(),
        )
}

fn total_lease_identities(leases: &LeaseState) -> usize {
    leases
        .by_lease
        .len()
        .saturating_add(leases.released_by_lease.len())
}

fn count_unknown_cancellations(
    leases: &LeaseState,
    authority: Option<&LeaseAuthority>,
    window: Option<&str>,
) -> usize {
    leases
        .released_by_lease
        .values()
        .filter(|released| {
            released.request_id.is_empty()
                && authority.is_none_or(|candidate| &released.authority == candidate)
                && window.is_none_or(|candidate| released.authority.window == candidate)
        })
        .count()
}

fn acquire_leases<W, F>(
    watcher: &mut W,
    owners: &mut HashMap<PathBuf, WatchOwners>,
    leases: &mut LeaseState,
    authority: &LeaseAuthority,
    requests: Vec<WatchLeaseAcquire>,
    mut prepare: F,
) -> Vec<WatchLeaseOutcome>
where
    W: WatchBackend,
    F: FnMut(&str) -> PreparedLeasePath,
{
    if requests.len() > MAX_LEASE_BATCH {
        return requests
            .iter()
            .map(|request| {
                terminal_acquire(
                    request,
                    format!("lease batch exceeds the {MAX_LEASE_BATCH} item cap"),
                )
            })
            .collect();
    }

    let mut outcomes = Vec::with_capacity(requests.len());
    for request in requests {
        if let Err(message) = validate_acquire_request(&request) {
            outcomes.push(terminal_acquire(&request, message));
            continue;
        }

        let request_key = (authority.clone(), request.request_id.clone());
        if let Some(existing_lease_id) = leases.by_request.get(&request_key) {
            let existing = leases
                .by_lease
                .get(existing_lease_id)
                .expect("active lease request index is inconsistent");
            if existing.lease_id == request.lease_id && existing.requested_path == request.path {
                outcomes.push(WatchLeaseOutcome {
                    request_id: Some(request.request_id),
                    lease_id: Some(existing.lease_id.clone()),
                    status: WatchLeaseStatus::Accepted,
                    canonical: Some(to_canon(&existing.canonical)),
                    message: None,
                });
            } else {
                outcomes.push(terminal_acquire(
                    &request,
                    "requestId was already used with different lease data",
                ));
            }
            continue;
        }
        if leases.released_by_request.contains_key(&request_key) {
            outcomes.push(terminal_acquire(
                &request,
                "requestId belongs to a lease that was already released",
            ));
            continue;
        }
        if let Some(existing) = leases.by_lease.get(&request.lease_id) {
            let message = if existing.authority == *authority {
                "leaseId was already used by another request"
            } else {
                "leaseId belongs to another owner, window, or workspace"
            };
            outcomes.push(terminal_acquire(&request, message));
            continue;
        }
        if leases
            .released_by_lease
            .contains_key(&(authority.clone(), request.lease_id.clone()))
        {
            outcomes.push(terminal_acquire(
                &request,
                "leaseId belongs to a lease that was already released",
            ));
            continue;
        }
        if leases.by_lease.len() >= MAX_LEASES {
            outcomes.push(terminal_acquire(
                &request,
                format!("process lease cap of {MAX_LEASES} reached"),
            ));
            continue;
        }
        if count_authority_leases(leases, authority) >= MAX_LEASES_PER_OWNER {
            outcomes.push(terminal_acquire(
                &request,
                format!("owner lease cap of {MAX_LEASES_PER_OWNER} reached"),
            ));
            continue;
        }
        if total_lease_identities(leases) >= MAX_LEASE_IDENTITIES {
            outcomes.push(terminal_acquire(
                &request,
                format!("process lease identity cap of {MAX_LEASE_IDENTITIES} reached"),
            ));
            continue;
        }
        if count_authority_identities(leases, authority) >= MAX_LEASES_PER_OWNER {
            outcomes.push(terminal_acquire(
                &request,
                format!("owner lease identity cap of {MAX_LEASES_PER_OWNER} reached"),
            ));
            continue;
        }
        if count_window_identities(leases, &authority.window) >= MAX_LEASE_IDENTITIES_PER_WINDOW {
            outcomes.push(terminal_acquire(
                &request,
                format!("window lease identity cap of {MAX_LEASE_IDENTITIES_PER_WINDOW} reached"),
            ));
            continue;
        }

        let canonical = match prepare(&request.path) {
            PreparedLeasePath::Canonical(canonical) => canonical,
            PreparedLeasePath::PolicyIgnored(message) => {
                outcomes.push(WatchLeaseOutcome {
                    request_id: Some(request.request_id),
                    lease_id: Some(request.lease_id),
                    status: WatchLeaseStatus::PolicyIgnored,
                    canonical: None,
                    message: Some(message),
                });
                continue;
            }
            PreparedLeasePath::Retryable(message) => {
                outcomes.push(WatchLeaseOutcome {
                    request_id: Some(request.request_id),
                    lease_id: Some(request.lease_id),
                    status: WatchLeaseStatus::Retryable,
                    canonical: None,
                    message: Some(message),
                });
                continue;
            }
            PreparedLeasePath::Terminal(message) => {
                outcomes.push(terminal_acquire(&request, message));
                continue;
            }
        };

        let first_owner = owners
            .get(&canonical)
            .is_none_or(|path_owners| path_owner_count(path_owners) == 0);
        if first_owner {
            if let Err(error) = watcher.add_watch(&canonical) {
                owners.remove(&canonical);
                outcomes.push(WatchLeaseOutcome {
                    request_id: Some(request.request_id),
                    lease_id: Some(request.lease_id),
                    status: WatchLeaseStatus::Retryable,
                    canonical: Some(to_canon(&canonical)),
                    message: Some(format!("failed to add filesystem watch: {error}")),
                });
                continue;
            }
        }
        owners
            .entry(canonical.clone())
            .or_default()
            .leases
            .insert(request.lease_id.clone());
        let record = LeaseRecord {
            authority: authority.clone(),
            request_id: request.request_id.clone(),
            lease_id: request.lease_id.clone(),
            requested_path: request.path,
            canonical: canonical.clone(),
        };
        leases
            .by_request
            .insert(request_key, request.lease_id.clone());
        leases.by_lease.insert(request.lease_id.clone(), record);
        outcomes.push(WatchLeaseOutcome {
            request_id: Some(request.request_id),
            lease_id: Some(request.lease_id),
            status: WatchLeaseStatus::Accepted,
            canonical: Some(to_canon(&canonical)),
            message: None,
        });
    }
    outcomes
}

fn remember_released(leases: &mut LeaseState, record: &LeaseRecord) {
    let released = ReleasedLease {
        authority: record.authority.clone(),
        request_id: record.request_id.clone(),
        lease_id: record.lease_id.clone(),
        canonical: Some(record.canonical.clone()),
    };
    leases.released_by_request.insert(
        (released.authority.clone(), released.request_id.clone()),
        released.lease_id.clone(),
    );
    leases.released_by_lease.insert(
        (released.authority.clone(), released.lease_id.clone()),
        released,
    );
}

fn remember_cancelled(leases: &mut LeaseState, authority: &LeaseAuthority, lease_id: &str) {
    leases.released_by_lease.insert(
        (authority.clone(), lease_id.to_owned()),
        ReleasedLease {
            authority: authority.clone(),
            request_id: String::new(),
            lease_id: lease_id.to_owned(),
            canonical: None,
        },
    );
}

fn release_leases<W: WatchBackend>(
    watcher: &mut W,
    owners: &mut HashMap<PathBuf, WatchOwners>,
    leases: &mut LeaseState,
    authority: &LeaseAuthority,
    releases: Vec<WatchLeaseRelease>,
) -> Vec<WatchLeaseOutcome> {
    if releases.len() > MAX_LEASE_BATCH {
        return releases
            .iter()
            .map(|release| {
                release_outcome(
                    &release.lease_id,
                    WatchLeaseStatus::Terminal,
                    None,
                    Some(format!(
                        "lease batch exceeds the {MAX_LEASE_BATCH} item cap"
                    )),
                )
            })
            .collect();
    }

    let mut outcomes = Vec::with_capacity(releases.len());
    for release in releases {
        if !is_uuid(&release.lease_id) {
            outcomes.push(release_outcome(
                &release.lease_id,
                WatchLeaseStatus::Terminal,
                None,
                Some("leaseId must be a UUID".to_owned()),
            ));
            continue;
        }
        if let Some(released) = leases
            .released_by_lease
            .get(&(authority.clone(), release.lease_id.clone()))
        {
            outcomes.push(release_outcome(
                &release.lease_id,
                WatchLeaseStatus::Accepted,
                released.canonical.as_deref(),
                None,
            ));
            continue;
        }
        let Some(record) = leases.by_lease.get(&release.lease_id).cloned() else {
            if total_lease_identities(leases) >= MAX_LEASE_IDENTITIES
                || count_authority_identities(leases, authority) >= MAX_LEASES_PER_OWNER
                || count_window_identities(leases, &authority.window)
                    >= MAX_LEASE_IDENTITIES_PER_WINDOW
                || count_unknown_cancellations(leases, None, None) >= MAX_UNKNOWN_CANCELLATIONS
                || count_unknown_cancellations(leases, Some(authority), None)
                    >= MAX_UNKNOWN_CANCELLATIONS_PER_OWNER
                || count_unknown_cancellations(leases, None, Some(&authority.window))
                    >= MAX_UNKNOWN_CANCELLATIONS_PER_WINDOW
            {
                outcomes.push(release_outcome(
                    &release.lease_id,
                    WatchLeaseStatus::Terminal,
                    None,
                    Some("lease cancellation identity cap reached".to_owned()),
                ));
                continue;
            }
            remember_cancelled(leases, authority, &release.lease_id);
            outcomes.push(release_outcome(
                &release.lease_id,
                WatchLeaseStatus::Accepted,
                None,
                Some("lease cancelled before acquisition".to_owned()),
            ));
            continue;
        };
        if record.authority != *authority {
            outcomes.push(release_outcome(
                &release.lease_id,
                WatchLeaseStatus::Terminal,
                None,
                Some("leaseId belongs to another owner, window, or workspace".to_owned()),
            ));
            continue;
        }

        let Some(path_owners) = owners.get(&record.canonical) else {
            outcomes.push(release_outcome(
                &release.lease_id,
                WatchLeaseStatus::Terminal,
                Some(&record.canonical),
                Some("lease authority is internally inconsistent".to_owned()),
            ));
            continue;
        };
        if !path_owners.leases.contains(&release.lease_id) {
            outcomes.push(release_outcome(
                &release.lease_id,
                WatchLeaseStatus::Terminal,
                Some(&record.canonical),
                Some("lease authority is internally inconsistent".to_owned()),
            ));
            continue;
        }
        let last_owner = path_owner_count(path_owners) == 1;
        if last_owner {
            if let Err(error) = remove_watch_or_absent(watcher, &record.canonical) {
                outcomes.push(release_outcome(
                    &release.lease_id,
                    WatchLeaseStatus::Retryable,
                    Some(&record.canonical),
                    Some(format!("failed to remove filesystem watch: {error}")),
                ));
                continue;
            }
        }

        let remove_path = {
            let path_owners = owners
                .get_mut(&record.canonical)
                .expect("lease owner entry disappeared");
            path_owners.leases.remove(&release.lease_id);
            path_owner_count(path_owners) == 0
        };
        if remove_path {
            owners.remove(&record.canonical);
        }
        leases.by_lease.remove(&release.lease_id);
        leases
            .by_request
            .remove(&(record.authority.clone(), record.request_id.clone()));
        remember_released(leases, &record);
        outcomes.push(release_outcome(
            &release.lease_id,
            WatchLeaseStatus::Accepted,
            Some(&record.canonical),
            None,
        ));
    }
    outcomes
}

fn close_lease_authority<W: WatchBackend>(
    watcher: &mut W,
    owners: &mut HashMap<PathBuf, WatchOwners>,
    leases: &mut LeaseState,
    authority: &LeaseAuthority,
) -> Vec<WatchLeaseOutcome> {
    let mut active_lease_ids = leases
        .by_lease
        .values()
        .filter(|record| &record.authority == authority)
        .map(|record| record.lease_id.clone())
        .collect::<Vec<_>>();
    active_lease_ids.sort();

    let mut outcomes = Vec::with_capacity(active_lease_ids.len());
    for chunk in active_lease_ids.chunks(MAX_LEASE_BATCH) {
        outcomes.extend(release_leases(
            watcher,
            owners,
            leases,
            authority,
            chunk
                .iter()
                .map(|lease_id| WatchLeaseRelease {
                    lease_id: lease_id.clone(),
                })
                .collect(),
        ));
    }

    if outcomes
        .iter()
        .all(|outcome| outcome.status == WatchLeaseStatus::Accepted)
    {
        leases
            .by_lease
            .retain(|_, record| &record.authority != authority);
        leases
            .by_request
            .retain(|(candidate, _), _| candidate != authority);
        leases
            .released_by_lease
            .retain(|(candidate, _), _| candidate != authority);
        leases
            .released_by_request
            .retain(|(candidate, _), _| candidate != authority);
    }
    outcomes
}

// Canonical keys keep add/remove symmetric regardless of how the path was spelled.
fn prepare_add(
    registry: &WorkspaceRegistry,
    workspace: &WorkspaceEnv,
    paths: Vec<String>,
) -> Vec<(String, PathBuf)> {
    paths
        .into_iter()
        .filter_map(|raw| {
            let resolved = resolve_path(&raw, workspace);
            let canonical = std::fs::canonicalize(&resolved).ok()?;
            if !canonical.is_dir() || is_skipped(&canonical) || !registry.is_authorized(&canonical)
            {
                return None;
            }
            Some((raw, canonical))
        })
        .collect()
}

fn mixes_legacy_and_lease<T>(paths: &Option<Vec<String>>, lease_items: &Option<Vec<T>>) -> bool {
    lease_items.is_some() && paths.as_ref().is_some_and(|paths| !paths.is_empty())
}

fn mixes_close_owner<T>(
    close_owner: bool,
    paths: &Option<Vec<String>>,
    lease_items: &Option<Vec<T>>,
) -> bool {
    close_owner && (paths.is_some() || lease_items.is_some())
}

#[tauri::command]
// Tauri injects four framework parameters in addition to the wire arguments.
#[allow(clippy::too_many_arguments)]
pub fn fs_watch_add(
    paths: Option<Vec<String>>,
    owner: Option<String>,
    lease_requests: Option<Vec<WatchLeaseAcquire>>,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, FsWatchState>,
    registry: State<'_, WorkspaceRegistry>,
) -> Result<WatchLeaseResponse, String> {
    watch_add(
        window.label(),
        paths,
        owner,
        lease_requests,
        workspace,
        &app,
        state.inner(),
        registry.inner(),
    )
}

/// `label` scopes every lease and registration: a desktop window's label, or
/// a remote connection's, so neither can release or reuse the other's.
#[allow(clippy::too_many_arguments)]
pub(crate) fn watch_add<R: Runtime>(
    label: &str,
    paths: Option<Vec<String>>,
    owner: Option<String>,
    lease_requests: Option<Vec<WatchLeaseAcquire>>,
    workspace: Option<WorkspaceEnv>,
    app: &AppHandle<R>,
    state: &FsWatchState,
    registry: &WorkspaceRegistry,
) -> Result<WatchLeaseResponse, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    if mixes_legacy_and_lease(&paths, &lease_requests) {
        return Err("paths and leaseRequests are mutually exclusive".to_owned());
    }
    if let Some(requests) = lease_requests {
        let authority = match validate_owner(owner.as_deref()) {
            Ok(owner) => LeaseAuthority {
                window: label.to_owned(),
                workspace: workspace_identity(&workspace),
                owner: owner.to_owned(),
            },
            Err(message) => {
                return Ok(WatchLeaseResponse {
                    outcomes: requests
                        .iter()
                        .map(|request| terminal_acquire(request, message.clone()))
                        .collect(),
                });
            }
        };
        if requests.is_empty() {
            return Ok(WatchLeaseResponse::default());
        }
        if let Err(error) = ensure_started(state, app) {
            return Ok(WatchLeaseResponse {
                outcomes: requests
                    .into_iter()
                    .map(|request| WatchLeaseOutcome {
                        request_id: Some(request.request_id),
                        lease_id: Some(request.lease_id),
                        status: WatchLeaseStatus::Retryable,
                        canonical: None,
                        message: Some(format!("failed to initialize filesystem watcher: {error}")),
                    })
                    .collect(),
            });
        }
        let mut guard = state.lock_inner();
        let inner = guard
            .as_mut()
            .expect("filesystem watcher was not initialized");
        let outcomes = acquire_leases(
            &mut inner.watcher,
            &mut inner.owners,
            &mut inner.leases,
            &authority,
            requests,
            |path| prepare_lease_path(registry, &workspace, path),
        );
        return Ok(WatchLeaseResponse { outcomes });
    }

    let paths = paths.unwrap_or_default();
    if paths.len() > MAX_LEASE_BATCH {
        return Err(format!(
            "legacy watch batch exceeds the {MAX_LEASE_BATCH} item cap"
        ));
    }
    if paths
        .iter()
        .any(|path| path.is_empty() || path.len() > MAX_PATH_BYTES)
    {
        return Err(format!(
            "legacy watch paths must contain 1 to {MAX_PATH_BYTES} bytes"
        ));
    }
    if owner.is_some() {
        validate_owner(owner.as_deref())?;
    }
    let authority = LegacyAuthority {
        window: label.to_owned(),
        workspace: workspace_identity(&workspace),
        owner: owner.clone(),
    };
    let prepared = prepare_add(registry, &workspace, paths);
    if prepared.is_empty() {
        return Ok(WatchLeaseResponse::default());
    }
    ensure_started(state, app)?;
    let mut guard = state.lock_inner();
    if let Some(inner) = guard.as_mut() {
        add_legacy_paths(
            &mut inner.watcher,
            &mut inner.owners,
            &mut inner.legacy,
            &authority,
            prepared,
        )?;
    }
    Ok(WatchLeaseResponse::default())
}

#[tauri::command]
// Tauri injects three framework parameters in addition to the wire arguments.
#[allow(clippy::too_many_arguments)]
pub fn fs_watch_remove(
    paths: Option<Vec<String>>,
    owner: Option<String>,
    lease_releases: Option<Vec<WatchLeaseRelease>>,
    close_owner: Option<bool>,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, FsWatchState>,
) -> Result<WatchLeaseResponse, String> {
    watch_remove(
        window.label(),
        paths,
        owner,
        lease_releases,
        close_owner,
        workspace,
        &app,
        state.inner(),
    )
}

/// Releases only what `label` holds; see [`watch_add`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn watch_remove<R: Runtime>(
    label: &str,
    paths: Option<Vec<String>>,
    owner: Option<String>,
    lease_releases: Option<Vec<WatchLeaseRelease>>,
    close_owner: Option<bool>,
    workspace: Option<WorkspaceEnv>,
    app: &AppHandle<R>,
    state: &FsWatchState,
) -> Result<WatchLeaseResponse, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    let close_owner = close_owner.unwrap_or(false);
    if mixes_close_owner(close_owner, &paths, &lease_releases) {
        return Err("closeOwner, paths, and leaseReleases are mutually exclusive".to_owned());
    }
    if close_owner {
        // Terminal owner lifecycle: the client must drain its request queue
        // before closing and must never reuse this workspace-scoped owner id.
        let owner = validate_owner(owner.as_deref())?;
        let authority = LeaseAuthority {
            window: label.to_owned(),
            workspace: workspace_identity(&workspace),
            owner: owner.to_owned(),
        };
        let mut guard = state.lock_inner();
        let Some(inner) = guard.as_mut() else {
            return Ok(WatchLeaseResponse::default());
        };
        let outcomes = close_lease_authority(
            &mut inner.watcher,
            &mut inner.owners,
            &mut inner.leases,
            &authority,
        );
        return Ok(WatchLeaseResponse { outcomes });
    }
    if mixes_legacy_and_lease(&paths, &lease_releases) {
        return Err("paths and leaseReleases are mutually exclusive".to_owned());
    }
    if let Some(releases) = lease_releases {
        let authority = match validate_owner(owner.as_deref()) {
            Ok(owner) => LeaseAuthority {
                window: label.to_owned(),
                workspace: workspace_identity(&workspace),
                owner: owner.to_owned(),
            },
            Err(message) => {
                return Ok(WatchLeaseResponse {
                    outcomes: releases
                        .iter()
                        .map(|release| {
                            release_outcome(
                                &release.lease_id,
                                WatchLeaseStatus::Terminal,
                                None,
                                Some(message.clone()),
                            )
                        })
                        .collect(),
                });
            }
        };
        if releases.is_empty() {
            return Ok(WatchLeaseResponse::default());
        }
        if let Err(error) = ensure_started(state, app) {
            return Ok(WatchLeaseResponse {
                outcomes: releases
                    .iter()
                    .map(|release| {
                        release_outcome(
                            &release.lease_id,
                            WatchLeaseStatus::Retryable,
                            None,
                            Some(format!("failed to initialize filesystem watcher: {error}")),
                        )
                    })
                    .collect(),
            });
        }
        let mut guard = state.lock_inner();
        let inner = guard
            .as_mut()
            .expect("filesystem watcher was not initialized");
        let outcomes = release_leases(
            &mut inner.watcher,
            &mut inner.owners,
            &mut inner.leases,
            &authority,
            releases,
        );
        return Ok(WatchLeaseResponse { outcomes });
    }

    let paths = paths.unwrap_or_default();
    if paths.len() > MAX_LEASE_BATCH {
        return Err(format!(
            "legacy watch batch exceeds the {MAX_LEASE_BATCH} item cap"
        ));
    }
    if paths
        .iter()
        .any(|path| path.is_empty() || path.len() > MAX_PATH_BYTES)
    {
        return Err(format!(
            "legacy watch paths must contain 1 to {MAX_PATH_BYTES} bytes"
        ));
    }
    if owner.is_some() {
        validate_owner(owner.as_deref())?;
    }
    let authority = LegacyAuthority {
        window: label.to_owned(),
        workspace: workspace_identity(&workspace),
        owner,
    };
    let mut guard = state.lock_inner();
    if let Some(inner) = guard.as_mut() {
        remove_legacy_paths(
            &mut inner.watcher,
            &mut inner.owners,
            &mut inner.legacy,
            &authority,
            paths,
        )?;
    }
    Ok(WatchLeaseResponse::default())
}

/// Everything `label` holds, leases and legacy registrations alike: an
/// authority whose holder is gone must not pin OS watches for the process.
/// What cannot be unwatched stays held and is named in the error.
pub(crate) fn release_authority(state: &FsWatchState, label: &str) -> Result<(), String> {
    let mut guard = state.lock_inner();
    let Some(inner) = guard.as_mut() else {
        return Ok(());
    };
    let lease_authorities: HashSet<LeaseAuthority> = inner
        .leases
        .by_lease
        .values()
        .map(|record| &record.authority)
        .chain(
            inner
                .leases
                .released_by_lease
                .keys()
                .map(|(authority, _)| authority),
        )
        .filter(|authority| authority.window == label)
        .cloned()
        .collect();
    let mut failures = Vec::new();
    for authority in lease_authorities {
        failures.extend(
            close_lease_authority(
                &mut inner.watcher,
                &mut inner.owners,
                &mut inner.leases,
                &authority,
            )
            .into_iter()
            .filter(|outcome| outcome.status != WatchLeaseStatus::Accepted)
            .map(|outcome| outcome.message.unwrap_or_default()),
        );
    }
    let registrations: Vec<(LegacyAuthority, String, usize)> = inner
        .legacy
        .registrations
        .iter()
        .filter(|((authority, _), _)| authority.window == label)
        .map(|((authority, raw), registration)| {
            (authority.clone(), raw.clone(), registration.count)
        })
        .collect();
    for (authority, raw, count) in registrations {
        if let Err(error) = remove_legacy_paths(
            &mut inner.watcher,
            &mut inner.owners,
            &mut inner.legacy,
            &authority,
            vec![raw; count],
        ) {
            failures.push(error);
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "watches held by {label} were not all released: {}",
            failures.join("; ")
        ))
    }
}

/// `(authority label, lease id)` of every active lease, sorted.
#[cfg(test)]
pub(crate) fn held(state: &FsWatchState) -> Vec<(String, String)> {
    let guard = state.lock_inner();
    let mut held: Vec<_> = guard
        .as_ref()
        .map(|inner| {
            inner
                .leases
                .by_lease
                .values()
                .map(|record| (record.authority.window.clone(), record.lease_id.clone()))
                .collect()
        })
        .unwrap_or_default();
    held.sort();
    held
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stands in for the platform's file watcher, a thing outside Hylla, at
    /// the `WatchBackend` boundary, so a failed add or remove can be made to
    /// happen; `the_platform_watcher_answers_what_the_fake_stands_in_for`
    /// holds it to the real watcher.
    #[derive(Default)]
    struct FakeWatcher {
        watched: HashSet<PathBuf>,
        fail_add: HashSet<PathBuf>,
        fail_remove: HashSet<PathBuf>,
        absent_remove: HashSet<PathBuf>,
        add_calls: Vec<PathBuf>,
        remove_calls: Vec<PathBuf>,
    }

    impl WatchBackend for FakeWatcher {
        fn add_watch(&mut self, path: &Path) -> notify::Result<()> {
            self.add_calls.push(path.to_path_buf());
            if self.fail_add.contains(path) {
                return Err(notify::Error::generic("injected add failure"));
            }
            self.watched.insert(path.to_path_buf());
            Ok(())
        }

        fn remove_watch(&mut self, path: &Path) -> notify::Result<()> {
            self.remove_calls.push(path.to_path_buf());
            if self.fail_remove.contains(path) {
                return Err(notify::Error::generic("injected remove failure"));
            }
            if self.absent_remove.contains(path) {
                return Err(notify::Error::watch_not_found());
            }
            self.watched.remove(path);
            Ok(())
        }
    }

    /// The platform watcher answers what `FakeWatcher` stands in for: a missing
    /// path is refused on add, a held path is let go, and a path no longer held
    /// is `WatchNotFound`, which `remove_watch_or_absent` takes as already gone.
    #[test]
    fn the_platform_watcher_answers_what_the_fake_stands_in_for() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().canonicalize().expect("canonical tempdir");
        let mut watcher = RecommendedWatcher::new(|_: notify::Result<Event>| {}, Config::default())
            .expect("a platform watcher");

        let missing = watcher.add_watch(&path.join("absent")).is_err();
        let added = watcher.add_watch(&path).is_ok();
        let removed = remove_watch_or_absent(&mut watcher, &path).is_ok();
        let again = watcher
            .remove_watch(&path)
            .map_err(|e| matches!(e.kind, ErrorKind::WatchNotFound));
        let absent = remove_watch_or_absent(&mut watcher, &path).is_ok();

        assert_eq!(
            (missing, added, removed, again, absent),
            (true, true, true, Err(true), true)
        );
    }

    fn authority(window: &str, owner: &str) -> LeaseAuthority {
        authority_in(window, "local", owner)
    }

    fn authority_in(window: &str, workspace: &str, owner: &str) -> LeaseAuthority {
        LeaseAuthority {
            window: window.to_owned(),
            workspace: workspace.to_owned(),
            owner: owner.to_owned(),
        }
    }

    fn acquire(request: &str, lease: &str, path: &str) -> WatchLeaseAcquire {
        WatchLeaseAcquire {
            request_id: request.to_owned(),
            lease_id: lease.to_owned(),
            path: path.to_owned(),
        }
    }

    fn release(lease: &str) -> WatchLeaseRelease {
        WatchLeaseRelease {
            lease_id: lease.to_owned(),
        }
    }

    const REQUEST_A: &str = "00000000-0000-4000-8000-000000000001";
    const REQUEST_B: &str = "00000000-0000-4000-8000-000000000002";
    const REQUEST_C: &str = "00000000-0000-4000-8000-000000000003";
    const LEASE_A: &str = "10000000-0000-4000-8000-000000000001";
    const LEASE_B: &str = "10000000-0000-4000-8000-000000000002";
    const LEASE_C: &str = "10000000-0000-4000-8000-000000000003";

    #[test]
    fn skip_filter_matches_basename() {
        assert!(is_skipped(Path::new("/a/b/node_modules")));
        assert!(is_skipped(Path::new("/x/target")));
        assert!(is_skipped(Path::new("/p/obj")));
        assert!(!is_skipped(Path::new("/a/src")));
        assert!(!is_skipped(Path::new("/a/node_modules/pkg")));
    }

    #[test]
    fn collect_ignores_access_and_dedups() {
        let mut set = HashSet::new();
        collect(
            &mut set,
            Ok(Event {
                kind: EventKind::Access(notify::event::AccessKind::Read),
                paths: vec![PathBuf::from("/a/x")],
                attrs: Default::default(),
            }),
        );
        assert!(set.is_empty());

        let modify = || {
            Ok(Event {
                kind: EventKind::Modify(notify::event::ModifyKind::Any),
                paths: vec![PathBuf::from("/a/x")],
                attrs: Default::default(),
            })
        };
        collect(&mut set, modify());
        collect(&mut set, modify());
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn legacy_alias_release_is_symmetric_and_unwatch_failure_retries() {
        let canonical = PathBuf::from("/canonical/workspace");
        let authority = LegacyAuthority {
            window: "main".to_owned(),
            workspace: "local".to_owned(),
            owner: Some("explorer:one".to_owned()),
        };
        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::new();
        let mut legacy = LegacyState::default();
        add_legacy_paths(
            &mut watcher,
            &mut owners,
            &mut legacy,
            &authority,
            vec![("/vanishing-alias".to_owned(), canonical.clone())],
        )
        .unwrap();
        assert_eq!(watcher.add_calls, vec![canonical.clone()]);

        watcher.fail_remove.insert(canonical.clone());
        let error = remove_legacy_paths(
            &mut watcher,
            &mut owners,
            &mut legacy,
            &authority,
            vec!["/vanishing-alias".to_owned()],
        )
        .unwrap_err();
        assert!(error.contains("injected remove failure"));
        assert_eq!(legacy.registrations.len(), 1);
        assert!(owners.contains_key(&canonical));

        watcher.fail_remove.clear();
        remove_legacy_paths(
            &mut watcher,
            &mut owners,
            &mut legacy,
            &authority,
            vec!["/vanishing-alias".to_owned()],
        )
        .unwrap();
        assert!(legacy.registrations.is_empty());
        assert!(!owners.contains_key(&canonical));
        assert_eq!(
            watcher.remove_calls,
            vec![canonical.clone(), canonical.clone()]
        );
    }

    #[test]
    fn legacy_named_aliases_and_anonymous_counts_release_independently() {
        let canonical = PathBuf::from("/canonical/workspace");
        let named = LegacyAuthority {
            window: "main".to_owned(),
            workspace: "local".to_owned(),
            owner: Some("explorer:one".to_owned()),
        };
        let anonymous = LegacyAuthority {
            window: "main".to_owned(),
            workspace: "local".to_owned(),
            owner: None,
        };
        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::new();
        let mut legacy = LegacyState::default();
        add_legacy_paths(
            &mut watcher,
            &mut owners,
            &mut legacy,
            &named,
            vec![
                ("/alias-a".to_owned(), canonical.clone()),
                ("/alias-b".to_owned(), canonical.clone()),
            ],
        )
        .unwrap();
        add_legacy_paths(
            &mut watcher,
            &mut owners,
            &mut legacy,
            &anonymous,
            vec![("/editor".to_owned(), canonical.clone())],
        )
        .unwrap();
        add_legacy_paths(
            &mut watcher,
            &mut owners,
            &mut legacy,
            &anonymous,
            vec![("/editor".to_owned(), canonical.clone())],
        )
        .unwrap();
        assert_eq!(watcher.add_calls, vec![canonical.clone()]);

        remove_legacy_paths(
            &mut watcher,
            &mut owners,
            &mut legacy,
            &named,
            vec!["/alias-a".to_owned(), "/alias-b".to_owned()],
        )
        .unwrap();
        remove_legacy_paths(
            &mut watcher,
            &mut owners,
            &mut legacy,
            &anonymous,
            vec!["/editor".to_owned()],
        )
        .unwrap();
        assert!(watcher.remove_calls.is_empty());
        remove_legacy_paths(
            &mut watcher,
            &mut owners,
            &mut legacy,
            &anonymous,
            vec!["/editor".to_owned()],
        )
        .unwrap();
        assert_eq!(watcher.remove_calls, vec![canonical]);
    }

    #[test]
    fn legacy_authority_isolated_by_workspace_identity() {
        let local_path = PathBuf::from("/local/workspace");
        let wsl_path = PathBuf::from("/wsl/Ubuntu/workspace");
        let local = LegacyAuthority {
            window: "main".to_owned(),
            workspace: "local".to_owned(),
            owner: Some("explorer:one".to_owned()),
        };
        let wsl = LegacyAuthority {
            window: "main".to_owned(),
            workspace: "wsl:6:Ubuntu".to_owned(),
            owner: Some("explorer:one".to_owned()),
        };
        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::new();
        let mut legacy = LegacyState::default();
        add_legacy_paths(
            &mut watcher,
            &mut owners,
            &mut legacy,
            &local,
            vec![("/workspace".to_owned(), local_path.clone())],
        )
        .unwrap();
        add_legacy_paths(
            &mut watcher,
            &mut owners,
            &mut legacy,
            &wsl,
            vec![("/workspace".to_owned(), wsl_path.clone())],
        )
        .unwrap();
        assert_eq!(
            watcher.add_calls,
            vec![local_path.clone(), wsl_path.clone()]
        );

        remove_legacy_paths(
            &mut watcher,
            &mut owners,
            &mut legacy,
            &wsl,
            vec!["/workspace".to_owned()],
        )
        .unwrap();
        assert!(owners.contains_key(&local_path));
        assert!(!owners.contains_key(&wsl_path));
        assert_eq!(watcher.remove_calls, vec![wsl_path]);
    }

    #[test]
    fn legacy_anonymous_retry_checks_ownership_caps_before_mutation() {
        let canonical = PathBuf::from("/canonical/workspace");
        let second = PathBuf::from("/canonical/second");
        let authority = LegacyAuthority {
            window: "main".to_owned(),
            workspace: "local".to_owned(),
            owner: None,
        };
        let key = (authority.clone(), "/workspace".to_owned());
        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::from([(
            canonical.clone(),
            WatchOwners {
                anonymous: MAX_LEGACY_REGISTRATIONS_PER_OWNER,
                ..WatchOwners::default()
            },
        )]);
        let mut legacy = LegacyState {
            registrations: HashMap::from([(
                key.clone(),
                LegacyRegistration {
                    canonical: canonical.clone(),
                    count: MAX_LEGACY_REGISTRATIONS_PER_OWNER,
                },
            )]),
        };

        let error = add_legacy_paths(
            &mut watcher,
            &mut owners,
            &mut legacy,
            &authority,
            vec![
                ("/workspace".to_owned(), canonical.clone()),
                ("/second".to_owned(), second.clone()),
            ],
        )
        .unwrap_err();
        assert!(error.contains("legacy owner registration cap"));
        assert!(error.contains(&canonical.display().to_string()));
        assert!(error.contains(&second.display().to_string()));
        assert_eq!(
            legacy.registrations.get(&key).unwrap().count,
            MAX_LEGACY_REGISTRATIONS_PER_OWNER
        );
        assert_eq!(
            owners.get(&canonical).unwrap().anonymous,
            MAX_LEGACY_REGISTRATIONS_PER_OWNER
        );
        assert!(!owners.contains_key(&second));
        assert!(watcher.add_calls.is_empty());
    }

    #[test]
    fn legacy_anonymous_retry_checked_overflow_is_fail_visible_and_atomic() {
        let canonical = PathBuf::from("/canonical/workspace");
        let authority = LegacyAuthority {
            window: "main".to_owned(),
            workspace: "local".to_owned(),
            owner: None,
        };
        let key = (authority.clone(), "/workspace".to_owned());
        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::from([(
            canonical.clone(),
            WatchOwners {
                anonymous: 1,
                ..WatchOwners::default()
            },
        )]);
        let mut legacy = LegacyState {
            registrations: HashMap::from([(
                key.clone(),
                LegacyRegistration {
                    canonical: canonical.clone(),
                    count: usize::MAX,
                },
            )]),
        };

        let error = add_legacy_paths(
            &mut watcher,
            &mut owners,
            &mut legacy,
            &authority,
            vec![("/workspace".to_owned(), canonical.clone())],
        )
        .unwrap_err();
        assert!(error.contains("registration count overflow"));
        assert_eq!(legacy.registrations.get(&key).unwrap().count, usize::MAX);
        assert_eq!(owners.get(&canonical).unwrap().anonymous, 1);
        assert!(watcher.add_calls.is_empty());
    }

    #[test]
    fn legacy_anonymous_retry_enforces_process_ownership_cap() {
        let canonical = PathBuf::from("/canonical/workspace");
        let other_canonical = PathBuf::from("/canonical/other");
        let authority = LegacyAuthority {
            window: "main".to_owned(),
            workspace: "local".to_owned(),
            owner: None,
        };
        let other_authority = LegacyAuthority {
            window: "other".to_owned(),
            workspace: "local".to_owned(),
            owner: None,
        };
        let key = (authority.clone(), "/workspace".to_owned());
        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::from([
            (
                canonical.clone(),
                WatchOwners {
                    anonymous: 1,
                    ..WatchOwners::default()
                },
            ),
            (
                other_canonical.clone(),
                WatchOwners {
                    anonymous: MAX_LEGACY_REGISTRATIONS - 1,
                    ..WatchOwners::default()
                },
            ),
        ]);
        let mut legacy = LegacyState {
            registrations: HashMap::from([
                (
                    key.clone(),
                    LegacyRegistration {
                        canonical: canonical.clone(),
                        count: 1,
                    },
                ),
                (
                    (other_authority, "/other".to_owned()),
                    LegacyRegistration {
                        canonical: other_canonical,
                        count: MAX_LEGACY_REGISTRATIONS - 1,
                    },
                ),
            ]),
        };

        let error = add_legacy_paths(
            &mut watcher,
            &mut owners,
            &mut legacy,
            &authority,
            vec![("/workspace".to_owned(), canonical.clone())],
        )
        .unwrap_err();
        assert!(error.contains("process legacy registration cap"));
        assert_eq!(legacy.registrations.get(&key).unwrap().count, 1);
        assert_eq!(owners.get(&canonical).unwrap().anonymous, 1);
        assert!(watcher.add_calls.is_empty());
    }

    #[test]
    fn lease_acquire_is_exact_partial_and_lost_response_idempotent() {
        let canonical = PathBuf::from("/canonical/root");
        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::new();
        let mut leases = LeaseState::default();
        let authority = authority("main", "explorer:one");
        let requests = vec![
            acquire(REQUEST_A, LEASE_A, "/alias"),
            acquire(REQUEST_B, LEASE_B, "/ignored"),
            acquire(REQUEST_C, LEASE_C, "/retry"),
        ];

        let outcomes = acquire_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            requests.clone(),
            |path| match path {
                "/alias" => PreparedLeasePath::Canonical(canonical.clone()),
                "/ignored" => PreparedLeasePath::PolicyIgnored("policy".to_owned()),
                _ => PreparedLeasePath::Retryable("later".to_owned()),
            },
        );
        assert_eq!(
            outcomes
                .iter()
                .map(|outcome| outcome.status.clone())
                .collect::<Vec<_>>(),
            vec![
                WatchLeaseStatus::Accepted,
                WatchLeaseStatus::PolicyIgnored,
                WatchLeaseStatus::Retryable,
            ]
        );
        assert_eq!(watcher.add_calls, vec![canonical.clone()]);

        let retry = acquire_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            vec![requests[0].clone()],
            |_| panic!("idempotent retry must not resolve the path again"),
        );
        assert_eq!(retry[0].status, WatchLeaseStatus::Accepted);
        assert_eq!(retry[0].canonical, Some(to_canon(&canonical)));
        assert_eq!(watcher.add_calls, vec![canonical]);
        assert_eq!(leases.by_lease.len(), 1);
    }

    #[test]
    fn lease_release_uses_canonical_token_after_alias_disappears() {
        let canonical = PathBuf::from("/canonical/root");
        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::new();
        let mut leases = LeaseState::default();
        let authority = authority("main", "explorer:one");
        let acquired = acquire_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            vec![acquire(REQUEST_A, LEASE_A, "/vanishing-alias")],
            |_| PreparedLeasePath::Canonical(canonical.clone()),
        );
        assert_eq!(acquired[0].status, WatchLeaseStatus::Accepted);

        let released = release_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            vec![release(LEASE_A)],
        );
        assert_eq!(released[0].status, WatchLeaseStatus::Accepted);
        assert_eq!(released[0].canonical, Some(to_canon(&canonical)));
        assert_eq!(watcher.remove_calls, vec![canonical.clone()]);
        assert!(!owners.contains_key(&canonical));
        assert!(leases.by_lease.is_empty());

        let lost_response_retry = release_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            vec![release(LEASE_A)],
        );
        assert_eq!(lost_response_retry[0].status, WatchLeaseStatus::Accepted);
        assert_eq!(lost_response_retry[0].canonical, Some(to_canon(&canonical)));
        assert_eq!(watcher.remove_calls, vec![canonical]);
    }

    #[test]
    fn lease_release_rejects_wrong_owner_and_window() {
        let canonical = PathBuf::from("/canonical/root");
        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::new();
        let mut leases = LeaseState::default();
        let owner = authority("main", "explorer:one");
        acquire_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &owner,
            vec![acquire(REQUEST_A, LEASE_A, "/alias")],
            |_| PreparedLeasePath::Canonical(canonical.clone()),
        );

        for intruder in [
            authority("main", "explorer:two"),
            authority("settings", "explorer:one"),
        ] {
            let outcome = release_leases(
                &mut watcher,
                &mut owners,
                &mut leases,
                &intruder,
                vec![release(LEASE_A)],
            );
            assert_eq!(outcome[0].status, WatchLeaseStatus::Terminal);
            assert_eq!(outcome[0].canonical, None);
        }
        assert!(leases.by_lease.contains_key(LEASE_A));
        assert!(owners.get(&canonical).unwrap().leases.contains(LEASE_A));
        assert!(watcher.remove_calls.is_empty());
    }

    #[test]
    fn lease_authority_isolated_by_workspace_identity() {
        let local_path = PathBuf::from("/local/root");
        let wsl_path = PathBuf::from("/wsl/root");
        let local = authority_in("main", "local", "explorer:one");
        let wsl = authority_in("main", "wsl:6:Ubuntu", "explorer:one");
        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::new();
        let mut leases = LeaseState::default();

        let local_acquire = acquire_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &local,
            vec![acquire(REQUEST_A, LEASE_A, "/root")],
            |_| PreparedLeasePath::Canonical(local_path.clone()),
        );
        assert_eq!(local_acquire[0].status, WatchLeaseStatus::Accepted);

        let cross_workspace_release = release_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &wsl,
            vec![release(LEASE_A)],
        );
        assert_eq!(
            cross_workspace_release[0].status,
            WatchLeaseStatus::Terminal
        );
        assert_eq!(cross_workspace_release[0].canonical, None);
        assert!(leases.by_lease.contains_key(LEASE_A));
        assert!(owners.get(&local_path).unwrap().leases.contains(LEASE_A));

        let same_request_in_wsl = acquire_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &wsl,
            vec![acquire(REQUEST_A, LEASE_B, "/root")],
            |_| PreparedLeasePath::Canonical(wsl_path.clone()),
        );
        assert_eq!(same_request_in_wsl[0].status, WatchLeaseStatus::Accepted);
        assert!(owners.get(&wsl_path).unwrap().leases.contains(LEASE_B));

        let closed_local = close_lease_authority(&mut watcher, &mut owners, &mut leases, &local);
        assert_eq!(closed_local[0].status, WatchLeaseStatus::Accepted);
        assert!(!leases.by_lease.contains_key(LEASE_A));
        assert!(leases.by_lease.contains_key(LEASE_B));
        assert!(!owners.contains_key(&local_path));
        assert!(owners.get(&wsl_path).unwrap().leases.contains(LEASE_B));
    }

    #[test]
    fn last_owner_unwatch_failure_is_retryable_and_retains_authority() {
        let canonical = PathBuf::from("/canonical/root");
        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::new();
        let mut leases = LeaseState::default();
        let authority = authority("main", "explorer:one");
        acquire_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            vec![acquire(REQUEST_A, LEASE_A, "/alias")],
            |_| PreparedLeasePath::Canonical(canonical.clone()),
        );
        watcher.fail_remove.insert(canonical.clone());

        let failed = release_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            vec![release(LEASE_A)],
        );
        assert_eq!(failed[0].status, WatchLeaseStatus::Retryable);
        assert!(leases.by_lease.contains_key(LEASE_A));
        assert!(owners.get(&canonical).unwrap().leases.contains(LEASE_A));

        watcher.fail_remove.clear();
        let retried = release_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            vec![release(LEASE_A)],
        );
        assert_eq!(retried[0].status, WatchLeaseStatus::Accepted);
        assert!(!owners.contains_key(&canonical));
    }

    #[test]
    fn watch_not_found_relinquishes_release_and_close_owner_authority() {
        let released_path = PathBuf::from("/canonical/released");
        let closed_path = PathBuf::from("/canonical/closed");
        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::new();
        let mut leases = LeaseState::default();
        let authority = authority("main", "explorer:one");
        acquire_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            vec![
                acquire(REQUEST_A, LEASE_A, "/released"),
                acquire(REQUEST_B, LEASE_B, "/closed"),
            ],
            |path| {
                if path == "/released" {
                    PreparedLeasePath::Canonical(released_path.clone())
                } else {
                    PreparedLeasePath::Canonical(closed_path.clone())
                }
            },
        );
        watcher
            .absent_remove
            .extend([released_path.clone(), closed_path.clone()]);

        let released = release_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            vec![release(LEASE_A)],
        );
        assert_eq!(released[0].status, WatchLeaseStatus::Accepted);
        assert!(!leases.by_lease.contains_key(LEASE_A));
        assert!(!owners.contains_key(&released_path));

        let closed = close_lease_authority(&mut watcher, &mut owners, &mut leases, &authority);
        assert_eq!(closed[0].status, WatchLeaseStatus::Accepted);
        assert!(!owners.contains_key(&closed_path));
        assert!(leases.by_lease.is_empty());
        assert!(leases.by_request.is_empty());
        assert!(leases.released_by_lease.is_empty());
        assert!(leases.released_by_request.is_empty());
    }

    #[test]
    fn close_owner_retries_failed_unwatch_before_clearing_exact_authority() {
        let canonical = PathBuf::from("/canonical/root");
        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::new();
        let mut leases = LeaseState::default();
        let authority = authority("main", "explorer:unique-1");
        acquire_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            vec![acquire(REQUEST_A, LEASE_A, "/alias")],
            |_| PreparedLeasePath::Canonical(canonical.clone()),
        );
        remember_cancelled(&mut leases, &authority, LEASE_B);
        watcher.fail_remove.insert(canonical.clone());

        let failed = close_lease_authority(&mut watcher, &mut owners, &mut leases, &authority);
        assert_eq!(failed[0].status, WatchLeaseStatus::Retryable);
        assert!(leases.by_lease.contains_key(LEASE_A));
        assert!(leases
            .by_request
            .contains_key(&(authority.clone(), REQUEST_A.to_owned())));
        assert!(leases
            .released_by_lease
            .contains_key(&(authority.clone(), LEASE_B.to_owned())));

        watcher.fail_remove.clear();
        let retried = close_lease_authority(&mut watcher, &mut owners, &mut leases, &authority);
        assert_eq!(retried[0].status, WatchLeaseStatus::Accepted);
        assert!(!owners.contains_key(&canonical));
        assert!(leases.by_lease.is_empty());
        assert!(leases.by_request.is_empty());
        assert!(leases.released_by_lease.is_empty());
        assert!(leases.released_by_request.is_empty());
    }

    #[test]
    fn close_owner_recovers_lifetime_identity_quota_for_next_unique_owner() {
        let canonical = PathBuf::from("/canonical/root");
        let first_authority = authority("main", "explorer:unique-1");
        let next_authority = authority("main", "explorer:unique-2");
        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::new();
        let mut leases = LeaseState::default();

        for index in 0..MAX_LEASES_PER_OWNER {
            let request_id = format!("30000000-0000-4000-8000-{index:012x}");
            let lease_id = format!("40000000-0000-4000-8000-{index:012x}");
            let acquired = acquire_leases(
                &mut watcher,
                &mut owners,
                &mut leases,
                &first_authority,
                vec![acquire(&request_id, &lease_id, "/alias")],
                |_| PreparedLeasePath::Canonical(canonical.clone()),
            );
            assert_eq!(acquired[0].status, WatchLeaseStatus::Accepted);
            let released = release_leases(
                &mut watcher,
                &mut owners,
                &mut leases,
                &first_authority,
                vec![release(&lease_id)],
            );
            assert_eq!(released[0].status, WatchLeaseStatus::Accepted);
        }
        let over_quota = acquire_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &first_authority,
            vec![acquire(REQUEST_A, LEASE_A, "/alias")],
            |_| PreparedLeasePath::Canonical(canonical.clone()),
        );
        assert_eq!(over_quota[0].status, WatchLeaseStatus::Terminal);

        let closed =
            close_lease_authority(&mut watcher, &mut owners, &mut leases, &first_authority);
        assert!(closed.is_empty());
        assert_eq!(count_window_identities(&leases, "main"), 0);

        let next = acquire_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &next_authority,
            vec![acquire(REQUEST_A, LEASE_A, "/alias")],
            |_| PreparedLeasePath::Canonical(canonical.clone()),
        );
        assert_eq!(next[0].status, WatchLeaseStatus::Accepted);
    }

    #[test]
    fn lease_aliases_share_one_os_watch_but_release_independently() {
        let canonical = PathBuf::from("/canonical/root");
        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::new();
        let mut leases = LeaseState::default();
        let authority = authority("main", "explorer:one");
        let outcomes = acquire_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            vec![
                acquire(REQUEST_A, LEASE_A, "/alias-a"),
                acquire(REQUEST_B, LEASE_B, "/alias-b"),
            ],
            |_| PreparedLeasePath::Canonical(canonical.clone()),
        );
        assert!(outcomes
            .iter()
            .all(|outcome| outcome.status == WatchLeaseStatus::Accepted));
        assert_eq!(watcher.add_calls, vec![canonical.clone()]);

        let first = release_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            vec![release(LEASE_A)],
        );
        assert_eq!(first[0].status, WatchLeaseStatus::Accepted);
        assert!(watcher.remove_calls.is_empty());
        let second = release_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            vec![release(LEASE_B)],
        );
        assert_eq!(second[0].status, WatchLeaseStatus::Accepted);
        assert_eq!(watcher.remove_calls, vec![canonical]);
    }

    #[test]
    fn lease_validation_is_bounded_and_owner_is_strict() {
        assert_eq!(
            validate_owner(Some("explorer:valid")).unwrap(),
            "explorer:valid"
        );
        assert!(validate_owner(None).is_err());
        assert!(validate_owner(Some("")).is_err());
        assert!(validate_owner(Some("bad owner")).is_err());
        assert!(validate_owner(Some(&"x".repeat(MAX_OWNER_BYTES + 1))).is_err());
        assert!(is_uuid(REQUEST_A));
        assert!(!is_uuid("not-a-uuid"));

        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::new();
        let mut leases = LeaseState::default();
        let authority = authority("main", "explorer:one");
        let requests = (0..=MAX_LEASE_BATCH)
            .map(|_| acquire(REQUEST_A, LEASE_A, "/alias"))
            .collect();
        let outcomes = acquire_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            requests,
            |_| panic!("oversized batches must not touch the watcher"),
        );
        assert_eq!(outcomes.len(), MAX_LEASE_BATCH + 1);
        assert!(outcomes
            .iter()
            .all(|outcome| outcome.status == WatchLeaseStatus::Terminal));
        assert!(watcher.add_calls.is_empty());
    }

    #[test]
    fn empty_lease_array_cannot_mask_nonempty_legacy_paths() {
        let paths = Some(vec!["/workspace".to_owned()]);
        let empty_paths = Some(Vec::new());
        let empty_acquires: Option<Vec<WatchLeaseAcquire>> = Some(Vec::new());
        let empty_releases: Option<Vec<WatchLeaseRelease>> = Some(Vec::new());
        assert!(mixes_legacy_and_lease(&paths, &empty_acquires));
        assert!(mixes_legacy_and_lease(&paths, &empty_releases));
        assert!(!mixes_legacy_and_lease(&empty_paths, &empty_acquires));
        let absent_acquires: Option<Vec<WatchLeaseAcquire>> = None;
        assert!(!mixes_legacy_and_lease(&paths, &absent_acquires));
        assert!(mixes_close_owner(true, &paths, &absent_acquires));
        assert!(mixes_close_owner(true, &empty_paths, &empty_acquires));
        assert!(!mixes_close_owner(false, &paths, &empty_acquires));
        let absent_paths = None;
        assert!(!mixes_close_owner(true, &absent_paths, &absent_acquires));
    }

    #[test]
    fn release_before_acquire_is_idempotent_and_cancels_delayed_acquire() {
        let canonical = PathBuf::from("/canonical/root");
        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::new();
        let mut leases = LeaseState::default();
        let authority = authority("main", "explorer:one");

        let first = release_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            vec![release(LEASE_A)],
        );
        assert_eq!(first[0].status, WatchLeaseStatus::Accepted);
        assert!(first[0]
            .message
            .as_deref()
            .is_some_and(|message| message.contains("cancelled")));
        let duplicate = release_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            vec![release(LEASE_A)],
        );
        assert_eq!(duplicate[0].status, WatchLeaseStatus::Accepted);

        let delayed = acquire_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &authority,
            vec![acquire(REQUEST_A, LEASE_A, "/alias")],
            |_| PreparedLeasePath::Canonical(canonical.clone()),
        );
        assert_eq!(delayed[0].status, WatchLeaseStatus::Terminal);
        assert!(watcher.add_calls.is_empty());
        assert!(leases.by_lease.is_empty());
    }

    #[test]
    fn exact_retirement_is_bounded_per_authority_without_eviction() {
        let canonical = PathBuf::from("/canonical/root");
        let mut watcher = FakeWatcher::default();
        let mut owners = HashMap::new();
        let mut leases = LeaseState::default();
        let first_authority = authority("main", "explorer:one");
        let first_lease = "20000000-0000-4000-8000-000000000000";

        for index in 0..MAX_UNKNOWN_CANCELLATIONS_PER_OWNER {
            let lease_id = format!("20000000-0000-4000-8000-{index:012x}");
            let outcome = release_leases(
                &mut watcher,
                &mut owners,
                &mut leases,
                &first_authority,
                vec![release(&lease_id)],
            );
            assert_eq!(outcome[0].status, WatchLeaseStatus::Accepted);
        }
        assert!(leases
            .released_by_lease
            .contains_key(&(first_authority.clone(), first_lease.to_owned())));
        assert_eq!(
            count_unknown_cancellations(&leases, Some(&first_authority), None),
            MAX_UNKNOWN_CANCELLATIONS_PER_OWNER
        );

        let over_cap = release_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &first_authority,
            vec![release("20000000-0000-4000-8000-ffffffffffff")],
        );
        assert_eq!(over_cap[0].status, WatchLeaseStatus::Terminal);
        let old_duplicate = release_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &first_authority,
            vec![release(first_lease)],
        );
        assert_eq!(old_duplicate[0].status, WatchLeaseStatus::Accepted);
        let delayed = acquire_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &first_authority,
            vec![acquire(REQUEST_A, first_lease, "/alias")],
            |_| PreparedLeasePath::Canonical(canonical.clone()),
        );
        assert_eq!(delayed[0].status, WatchLeaseStatus::Terminal);
        assert!(watcher.add_calls.is_empty());

        let other_authority = authority("main", "explorer:two");
        let unrelated = acquire_leases(
            &mut watcher,
            &mut owners,
            &mut leases,
            &other_authority,
            vec![acquire(REQUEST_B, LEASE_B, "/fresh")],
            |_| PreparedLeasePath::Canonical(canonical.clone()),
        );
        assert_eq!(unrelated[0].status, WatchLeaseStatus::Accepted);
        assert_eq!(watcher.add_calls, vec![canonical]);
    }

    fn statuses(response: Result<WatchLeaseResponse, String>) -> Vec<WatchLeaseStatus> {
        response
            .expect("a lease response")
            .outcomes
            .into_iter()
            .map(|outcome| outcome.status)
            .collect()
    }

    #[test]
    fn a_remote_authority_label_acquires_and_releases_its_own_lease() {
        const DESK: &str = "main";
        const REMOTE: &str = "remote-rpc-test";
        let app = tauri::test::mock_app();
        let dir = tempfile::tempdir().expect("a temp dir");
        let registry = WorkspaceRegistry::default();
        registry
            .authorize(dir.path())
            .expect("the temp dir authorizes");
        let state = FsWatchState::default();
        let root = dir.path().to_string_lossy().into_owned();
        let owner = || Some("explorer:one".to_owned());
        let add = |label: &str, request: &str, lease: &str| {
            watch_add(
                label,
                None,
                owner(),
                Some(vec![acquire(request, lease, &root)]),
                None,
                app.handle(),
                &state,
                &registry,
            )
        };
        let remove = |label: &str, lease: &str| {
            watch_remove(
                label,
                None,
                owner(),
                Some(vec![release(lease)]),
                None,
                None,
                app.handle(),
                &state,
            )
        };

        let desk = statuses(add(DESK, REQUEST_A, LEASE_A));
        let remote = statuses(add(REMOTE, REQUEST_B, LEASE_B));
        let cross = statuses(remove(REMOTE, LEASE_A));
        let own = statuses(remove(REMOTE, LEASE_B));
        let reacquired = statuses(add(REMOTE, REQUEST_C, LEASE_C));
        let both = held(&state);
        release_authority(&state, REMOTE).expect("the remote authority releases");
        let after = held(&state);
        let watched = state
            .inner
            .lock()
            .expect("fs watch state poisoned")
            .as_ref()
            .map(|inner| inner.owners.len());

        assert_eq!(
            (desk, remote, cross, own, reacquired, both, after, watched),
            (
                vec![WatchLeaseStatus::Accepted],
                vec![WatchLeaseStatus::Accepted],
                vec![WatchLeaseStatus::Terminal],
                vec![WatchLeaseStatus::Accepted],
                vec![WatchLeaseStatus::Accepted],
                vec![
                    (DESK.to_owned(), LEASE_A.to_owned()),
                    (REMOTE.to_owned(), LEASE_C.to_owned()),
                ],
                vec![(DESK.to_owned(), LEASE_A.to_owned())],
                Some(1),
            ),
        );
    }

    /// Panics where the platform watcher is called, as a fault inside notify would.
    struct PanickingWatcher;

    impl WatchBackend for PanickingWatcher {
        fn add_watch(&mut self, _path: &Path) -> notify::Result<()> {
            panic!("injected add panic");
        }

        fn remove_watch(&mut self, _path: &Path) -> notify::Result<()> {
            panic!("injected remove panic");
        }
    }

    /// Every owner entry has an owner, and each lease is held exactly where its
    /// record says.
    fn state_is_whole(state: &FsWatchState) -> bool {
        let guard = state.lock_inner();
        let Some(inner) = guard.as_ref() else {
            return true;
        };
        let owned = inner
            .owners
            .values()
            .all(|path_owners| path_owner_count(path_owners) > 0);
        let recorded = inner.leases.by_lease.values().all(|record| {
            inner
                .owners
                .get(&record.canonical)
                .is_some_and(|path_owners| path_owners.leases.contains(&record.lease_id))
        });
        let indexed = inner.owners.iter().all(|(canonical, path_owners)| {
            path_owners.leases.iter().all(|lease| {
                inner
                    .leases
                    .by_lease
                    .get(lease)
                    .is_some_and(|record| &record.canonical == canonical)
            })
        });
        owned && recorded && indexed
    }

    /// A panic inside a watch call poisons the state's lock. The state is whole
    /// right after it, and later adds and removes still work.
    /// Catches: an `expect` left on the state's lock, which fails every later
    /// call; and an owner entry made before its OS watch, which the panic leaves
    /// behind with no owner.
    #[test]
    fn a_panic_inside_a_watch_call_leaves_the_state_whole_and_usable() {
        let app = tauri::test::mock_app();
        let dir = tempfile::tempdir().expect("a temp dir");
        let held_dir = dir.path().join("held");
        let faulted_dir = dir.path().join("faulted");
        for path in [&held_dir, &faulted_dir] {
            std::fs::create_dir(path).expect("a dir to watch");
        }
        let registry = WorkspaceRegistry::default();
        registry
            .authorize(dir.path())
            .expect("the temp dir authorizes");
        let state = FsWatchState::default();
        let owner = || Some("explorer:one".to_owned());
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let add = |request: &str, lease: &str, path: &Path| {
            statuses(watch_add(
                "main",
                None,
                owner(),
                Some(vec![acquire(request, lease, &text(path))]),
                None,
                app.handle(),
                &state,
                &registry,
            ))
        };
        let remove = |lease: &str| {
            statuses(watch_remove(
                "main",
                None,
                owner(),
                Some(vec![release(lease)]),
                None,
                None,
                app.handle(),
                &state,
            ))
        };

        let first = add(REQUEST_A, LEASE_A, &held_dir);
        let faulted = faulted_dir.canonicalize().expect("a canonical dir");
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut guard = state.inner.lock().expect("a lock not yet poisoned");
            let inner = guard.as_mut().expect("the watcher started");
            acquire_leases(
                &mut PanickingWatcher,
                &mut inner.owners,
                &mut inner.leases,
                &authority("main", "explorer:one"),
                vec![acquire(REQUEST_B, LEASE_B, &text(&faulted))],
                |_| PreparedLeasePath::Canonical(faulted.clone()),
            );
        }));
        let poisoned = state.inner.is_poisoned();
        let whole_after_panic = state_is_whole(&state);

        let later = add(REQUEST_C, LEASE_C, &faulted_dir);
        let held_after_add = held(&state);
        let released = (remove(LEASE_A), remove(LEASE_C));
        let whole_at_end = state_is_whole(&state);
        let left = state
            .lock_inner()
            .as_ref()
            .map(|inner| (inner.owners.len(), inner.leases.by_lease.len()));

        assert_eq!(
            (
                first,
                panicked.is_err(),
                poisoned,
                whole_after_panic,
                later,
                held_after_add,
                released,
                whole_at_end,
                left,
            ),
            (
                vec![WatchLeaseStatus::Accepted],
                true,
                true,
                true,
                vec![WatchLeaseStatus::Accepted],
                vec![
                    ("main".to_owned(), LEASE_A.to_owned()),
                    ("main".to_owned(), LEASE_C.to_owned()),
                ],
                (
                    vec![WatchLeaseStatus::Accepted],
                    vec![WatchLeaseStatus::Accepted],
                ),
                true,
                Some((0, 0)),
            ),
        );
    }
}
