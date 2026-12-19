//! Language-server sessions kept per BRANCH across ingests.
//!
//! An entry is keyed by (artifact, branch, source root) and holds one session
//! per detected language, every server rooted at the entry's own workspace
//! copy of the checked-out branch's committed tree — never the live work tree. So
//! two branches run separate servers in parallel and neither reads the other's
//! files, and a server always reads exactly the bytes ingest reads. A later
//! ingest of the same key at the same commit, servers and bounds reuses the
//! warm entry; anything else closes it and opens fresh, because a server
//! indexed on another tree would answer about bytes the graph does not hold.
//!
//! How long a released entry stays warm and how many stay warm are the
//! caller's declaration ([`SessionPoolPolicy`]). The pool lives as long as its
//! owner holds it; dropping it, or a lease never released, kills every server
//! and lets go of every workspace copy, which stays on disk keyed to its
//! branch so the next ingest of it syncs rather than rebuilds.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::ArtifactRef;

use crate::lsp::detect::{DetectedServer, ProjectDirs};
use crate::lsp::session::{
    Followed, LanguageServerSessionError, LspSessions, MarkNext, SessionBounds, SessionCloseFailure,
};
use crate::source::SourceTree;

/// How long released sessions stay warm, as the caller declared it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionPoolPolicy {
    /// An unused entry closes this long after its release; zero closes it at
    /// release.
    pub idle_timeout: Duration,
    /// Most entries kept warm at once; past it the least recently released
    /// closes. Zero keeps none.
    pub max_idle: usize,
    /// Most of one ingest's language sessions queried at once. Each server
    /// indexes in its own memory, so how many may work together is the host's
    /// trade, not the ingest's.
    pub query_parallelism: NonZeroUsize,
    /// Most requests one server holds unanswered at once. A server answers
    /// queries on its own worker threads, so one at a time leaves it idle
    /// between the answer and the next question.
    pub query_in_flight: NonZeroUsize,
}

/// What one pooled entry serves: one artifact branch read from one source
/// root.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SessionKey {
    /// The artifact and the checkout's branch.
    pub artifact: ArtifactRef,
    /// The canonical root the branch is read from.
    pub source_root: Utf8PathBuf,
}

impl SessionKey {
    /// The directory this key's workspace copy and lasting builds live
    /// under: readable at a glance, and one per key by a hash of all three
    /// parts, so two repositories with one artifact id never share it.
    #[must_use]
    pub fn dir_name(&self) -> String {
        use sha2::{Digest, Sha256};
        let readable = |s: &str| -> String {
            s.chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                        c
                    } else {
                        '_'
                    }
                })
                .take(40)
                .collect()
        };
        let mut hash = Sha256::new();
        for part in [
            self.artifact.artifact_id.as_str(),
            self.artifact.branch.as_str(),
            self.source_root.as_str(),
        ] {
            hash.update(part.as_bytes());
            hash.update([0]);
        }
        let digest = hash.finalize();
        let short: String = digest[..6].iter().map(|b| format!("{b:02x}")).collect();
        format!(
            "{}@{}-{short}",
            readable(self.artifact.artifact_id.as_str()),
            readable(self.artifact.branch.as_str())
        )
    }
}

/// An entry's sessions own the workspace copy they are rooted at, so nothing
/// here holds a second handle to it.
struct Entry {
    sessions: LspSessions,
    commit: Option<String>,
    detected: Vec<DetectedServer>,
    bounds: SessionBounds,
    projects: ProjectDirs,
}

impl Entry {
    /// Whether these servers were started for exactly `detected`, `bounds`
    /// and `projects` on a committed tree, so a newer head of it can be
    /// followed rather than started over. A directory source has no commit,
    /// so nothing proves which bytes it holds and it is never reused.
    fn started_as(
        &self,
        source: &SourceTree,
        detected: &[DetectedServer],
        bounds: &SessionBounds,
        projects: &ProjectDirs,
    ) -> bool {
        self.commit.is_some()
            && source.commit().is_some()
            && self.detected == detected
            && self.bounds == *bounds
            && self.projects == *projects
    }

    async fn close(self) -> Vec<SessionCloseFailure> {
        self.sessions.close().await
    }
}

struct Idle {
    entry: Entry,
    release: u64,
}

#[derive(Default)]
struct PoolState {
    idle: HashMap<SessionKey, Idle>,
    busy: HashSet<SessionKey>,
    releases: u64,
    /// Project roots closed while an ingest held their servers: released,
    /// those close instead of staying warm. A new lease opens the root again.
    closed: HashSet<Utf8PathBuf>,
}

/// One set of servers a pool holds, as a surface shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarmServers {
    /// The artifact branch and source root they serve.
    pub key: SessionKey,
    /// The commit their copy holds; `None` while serving an ingest.
    pub commit: Option<String>,
    /// Each server's language and project.
    pub servers: Vec<String>,
    /// Each server's OS process id.
    pub pids: Vec<u32>,
    /// Whether an ingest holds them now; a warm set waits for the next.
    pub serving: bool,
}

/// What a watched pool asks before each server it starts, and tells once a
/// set of servers runs. An owner that can die without dropping the pool marks
/// and records its servers through this, so whoever comes after it can end
/// them, and only them.
pub trait ServerWatch: Send + Sync {
    /// The one environment variable the next server is started with, beside
    /// the environment it inherits: its name and a value made for that server
    /// alone. `None` starts it without one.
    fn mark(&self) -> Option<(&'static str, String)>;

    /// Told each set of servers the pool starts, once their processes run and
    /// before their handshake: each marked server's OS process id with the
    /// value of its mark.
    fn started(&self, servers: &[(u32, String)]);
}

/// Warm language-server sessions, one entry per [`SessionKey`]. Shared by
/// every ingest its owner runs, so reuse spans ingests for as long as the
/// owner holds it.
#[derive(Default)]
pub struct LspSessionPool {
    state: Mutex<PoolState>,
    watch: Option<Arc<dyn ServerWatch>>,
    #[cfg(test)]
    spawned: Mutex<Vec<(u32, Utf8PathBuf)>>,
    #[cfg(test)]
    starts: std::sync::atomic::AtomicUsize,
}

impl LspSessionPool {
    /// An empty pool.
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// An empty pool that starts every server with the mark `watch` gives it,
    /// and tells `watch` each set of servers it starts, from the start of their
    /// processes, before their handshake.
    #[must_use]
    pub fn watched(watch: Arc<dyn ServerWatch>) -> Arc<Self> {
        Arc::new(Self {
            watch: Some(watch),
            ..Self::default()
        })
    }

    fn lock(&self) -> MutexGuard<'_, PoolState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every set of servers this pool holds, warm or serving an ingest, in
    /// key order: what a surface shows of what is kept running.
    #[must_use]
    pub fn warm(&self) -> Vec<WarmServers> {
        let state = self.lock();
        let mut held: Vec<WarmServers> = state
            .idle
            .iter()
            .map(|(key, idle)| WarmServers {
                key: key.clone(),
                commit: idle.entry.commit.clone(),
                servers: idle
                    .entry
                    .sessions
                    .scopes()
                    .map(|s| s.label().to_owned())
                    .collect(),
                pids: idle.entry.sessions.server_pids(),
                serving: false,
            })
            .chain(state.busy.iter().map(|key| WarmServers {
                key: key.clone(),
                commit: None,
                servers: Vec::new(),
                pids: Vec::new(),
                serving: true,
            }))
            .collect();
        held.sort_by(|a, b| {
            (&a.key.artifact, &a.key.source_root).cmp(&(&b.key.artifact, &b.key.source_root))
        });
        held
    }

    /// Stops every server kept warm for the project at `source_root`: the
    /// project was closed, so nothing will ask them again.
    /// Servers still serving an ingest close when it releases them. Returns
    /// the sessions that did not shut down within their declared bounds;
    /// each was killed regardless.
    pub async fn close_root(&self, source_root: &Utf8Path) -> Vec<SessionCloseFailure> {
        let closing: Vec<Entry> = {
            let mut state = self.lock();
            state.closed.insert(source_root.to_owned());
            let keys: Vec<SessionKey> = state
                .idle
                .keys()
                .filter(|k| k.source_root == source_root)
                .cloned()
                .collect();
            keys.iter()
                .filter_map(|k| state.idle.remove(k).map(|idle| idle.entry))
                .collect()
        };
        let mut failures = Vec::new();
        for entry in closing {
            failures.extend(entry.close().await);
        }
        failures
    }

    /// Server start attempts, including failed starts and in-memory peers.
    #[cfg(test)]
    pub(crate) fn starts(&self) -> usize {
        self.starts.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Every server this pool started and the root it was opened at, in
    /// start order.
    #[cfg(test)]
    pub(crate) fn spawned(&self) -> Vec<(u32, Utf8PathBuf)> {
        self.spawned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Leases the ready sessions of `key`: the warm entry when it serves
    /// `source`'s commit with the same servers and bounds, otherwise a fresh
    /// workspace copy of `source` under `workspace_root` with one server per
    /// `detected` language, each handshake bounded by `bounds` and told the
    /// projects of `projects`. `policy` governs the entry once the lease is
    /// released.
    ///
    /// # Errors
    /// [`LanguageServerSessionError::SessionInUse`] while another lease holds
    /// `key`; the refusals of [`LspSessions::start`] and
    /// [`LspSessions::initialize`], after which nothing started survives.
    #[allow(clippy::too_many_arguments)]
    pub async fn acquire(
        self: &Arc<Self>,
        key: SessionKey,
        source: &SourceTree,
        workspace_root: &Utf8Path,
        detected: &[DetectedServer],
        bounds: SessionBounds,
        policy: SessionPoolPolicy,
        projects: &ProjectDirs,
    ) -> Result<SessionLease, LanguageServerSessionError> {
        self.acquire_traced(
            key,
            source,
            workspace_root,
            detected,
            bounds,
            policy,
            projects,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn acquire_traced(
        self: &Arc<Self>,
        key: SessionKey,
        source: &SourceTree,
        workspace_root: &Utf8Path,
        detected: &[DetectedServer],
        bounds: SessionBounds,
        policy: SessionPoolPolicy,
        projects: &ProjectDirs,
        trace: Option<Arc<dyn bage::lsp::RequestTraceSink>>,
    ) -> Result<SessionLease, LanguageServerSessionError> {
        let idle = {
            let mut state = self.lock();
            if !state.busy.insert(key.clone()) {
                return Err(LanguageServerSessionError::SessionInUse {
                    artifact_id: key.artifact.artifact_id.to_string(),
                    branch: key.artifact.branch.to_string(),
                    root: key.source_root.clone(),
                });
            }
            state.closed.remove(&key.source_root);
            state.idle.remove(&key)
        };
        let mut lease = SessionLease {
            pool: Arc::clone(self),
            key,
            entry: None,
            policy,
            reused: false,
            released: false,
        };
        if let Some(Idle { mut entry, .. }) = idle {
            entry.sessions.set_trace(trace.clone());
            if entry.started_as(source, detected, &bounds, projects) {
                if entry.commit == source.commit() {
                    lease.entry = Some(entry);
                    lease.reused = true;
                    return Ok(lease);
                }
                match entry.sessions.follow(source).await {
                    Ok(Followed::Told { files }) => {
                        tracing::info!(
                            artifact = %lease.key.artifact,
                            from = ?entry.commit,
                            to = ?source.commit(),
                            files,
                            "language servers kept warm: told the files the new head changed"
                        );
                        entry.commit = source.commit();
                        lease.entry = Some(entry);
                        lease.reused = true;
                        return Ok(lease);
                    }
                    Ok(Followed::Restart { because }) => tracing::info!(
                        artifact = %lease.key.artifact,
                        because,
                        "language servers restart for the new head"
                    ),
                    Err(e) => tracing::warn!(
                        artifact = %lease.key.artifact,
                        error = %e,
                        "language servers could not follow the new head; restarting them"
                    ),
                }
            }
            warn_close_failures(entry.close().await);
        }
        let marking = self.watch.as_deref().map(|watch| move || watch.mark());
        // The mark hook runs once per planned server, just before spawn.
        #[cfg(test)]
        let marking = Some(|| {
            self.starts
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            marking.as_ref().and_then(|next| next())
        });
        let mut sessions = LspSessions::start_traced(
            source,
            workspace_root,
            &lease.key.dir_name(),
            detected,
            &bounds,
            projects,
            trace,
            marking.as_ref().map(|next| next as MarkNext<'_>),
        )
        .await?;
        if let Some(watch) = &self.watch {
            watch.started(&sessions.marked_servers());
        }
        #[cfg(test)]
        self.spawned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(
                sessions
                    .server_pids()
                    .into_iter()
                    .map(|pid| (pid, sessions.root().to_owned())),
            );
        if let Err(e) = sessions.initialize().await {
            warn_close_failures(sessions.close().await);
            return Err(e);
        }
        lease.entry = Some(Entry {
            sessions,
            commit: source.commit(),
            detected: detected.to_vec(),
            bounds,
            projects: projects.clone(),
        });
        Ok(lease)
    }

    /// Closes `key`'s idle entry if it is still the one released as
    /// `release`; a later lease or eviction has otherwise moved on.
    async fn expire(&self, key: &SessionKey, release: u64) {
        let entry = {
            let mut state = self.lock();
            match state.idle.get(key) {
                Some(idle) if idle.release == release => state.idle.remove(key).map(|i| i.entry),
                _ => None,
            }
        };
        if let Some(entry) = entry {
            warn_close_failures(entry.close().await);
        }
    }
}

/// One ingest's hold on its branch's sessions. [`Self::release`] returns them
/// to the pool; a lease dropped instead kills its servers and removes their
/// workspace copy.
pub struct SessionLease {
    pool: Arc<LspSessionPool>,
    key: SessionKey,
    entry: Option<Entry>,
    policy: SessionPoolPolicy,
    reused: bool,
    released: bool,
}

impl SessionLease {
    fn entry(&self) -> &Entry {
        self.entry
            .as_ref()
            .expect("an acquired lease holds its entry until released")
    }

    /// The policy this lease was acquired under.
    #[must_use]
    pub fn policy(&self) -> SessionPoolPolicy {
        self.policy
    }

    /// Whether the sessions were warm from an earlier ingest.
    #[must_use]
    pub fn reused(&self) -> bool {
        self.reused
    }

    /// The absolute root every server of this lease is opened at.
    #[must_use]
    pub fn checkout_root(&self) -> &Utf8Path {
        self.entry().sessions.root()
    }

    /// OS process ids of the servers, in language order.
    #[must_use]
    pub fn server_pids(&self) -> Vec<u32> {
        self.entry().sessions.server_pids()
    }

    /// The ready sessions.
    pub fn sessions(&mut self) -> &mut LspSessions {
        &mut self
            .entry
            .as_mut()
            .expect("an acquired lease holds its entry until released")
            .sessions
    }

    /// Failed toolchain state must be reloaded after the dependency is installed.
    pub(crate) async fn discard(mut self) -> Vec<SessionCloseFailure> {
        self.policy.max_idle = 0;
        self.release().await
    }

    /// Returns the sessions to the pool under the lease's policy, closing
    /// whatever the policy does not keep warm. Returns the sessions that did
    /// not shut down within their declared bounds; each was killed regardless.
    pub async fn release(mut self) -> Vec<SessionCloseFailure> {
        self.released = true;
        let mut entry = self
            .entry
            .take()
            .expect("an acquired lease holds its entry until released");
        let policy = self.policy;
        let (closing, kept) = {
            let mut state = self.pool.lock();
            state.busy.remove(&self.key);
            if policy.idle_timeout.is_zero()
                || policy.max_idle == 0
                || state.closed.contains(&self.key.source_root)
            {
                (vec![entry], None)
            } else {
                entry.sessions.set_trace(None);
                state.releases += 1;
                let release = state.releases;
                state.idle.insert(self.key.clone(), Idle { entry, release });
                let mut closing = Vec::new();
                while state.idle.len() > policy.max_idle {
                    let Some(oldest) = state
                        .idle
                        .iter()
                        .min_by_key(|(_, idle)| idle.release)
                        .map(|(key, _)| key.clone())
                    else {
                        break;
                    };
                    closing.extend(state.idle.remove(&oldest).map(|idle| idle.entry));
                }
                (closing, Some(release))
            }
        };
        if let Some(release) = kept {
            let pool = Arc::downgrade(&self.pool);
            let key = self.key.clone();
            tokio::spawn(async move {
                tokio::time::sleep(policy.idle_timeout).await;
                if let Some(pool) = pool.upgrade() {
                    pool.expire(&key, release).await;
                }
            });
        }
        let mut failures = Vec::new();
        for entry in closing {
            failures.extend(entry.close().await);
        }
        failures
    }
}

impl Drop for SessionLease {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        drop(self.entry.take());
        self.pool.lock().busy.remove(&self.key);
    }
}

/// A server killed past its declared shutdown bounds is reaped either way, so
/// an untidy exit is reported rather than failing the ingest it served.
pub(crate) fn warn_close_failures(failures: Vec<SessionCloseFailure>) {
    for failure in failures {
        tracing::warn!(
            language = %failure.language,
            command = %failure.command,
            cause = %failure.cause,
            "language server session did not shut down within its declared bounds"
        );
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use camino::{Utf8Path, Utf8PathBuf};
    use hylla_model::ArtifactRef;
    use tempfile::TempDir;

    use super::*;
    use crate::lsp::detect::DetectedServer;
    use crate::source::SourceTree;

    /// The scripted server as the declared command: these tests prove what
    /// the pool keeps, reuses, restarts and reaps, which any process that
    /// answers the handshake shows.
    fn scripted() -> Vec<DetectedServer> {
        vec![DetectedServer {
            language: "rust".to_owned(),
            server: crate::testing::loading_server_candidate(&["0".to_owned()]),
        }]
    }

    fn bounds() -> SessionBounds {
        SessionBounds {
            initialize_timeout: Duration::from_secs(30),
            call_timeout: Duration::from_secs(10),
            rename_deadline: Duration::from_secs(10),
            rename_retry: Duration::from_millis(50),
            query_deadline: Duration::from_secs(10),
            query_retry: Duration::from_millis(50),
            ready_deadline: Duration::from_secs(10),
            ready_retry: Duration::from_millis(50),
            shutdown_timeout: Duration::from_secs(2),
            exit_deadline: Duration::from_secs(2),
            exit_poll: Duration::from_millis(20),
            process_id: Some(std::process::id()),
            initialization_options: None,
            experimental_capabilities: None,
            ready_failures: Vec::new(),
            ready_signals: Vec::new(),
            missing_executable_patterns: Vec::new(),
            diagnostic_failures: Vec::new(),
            hover_content_format: SessionBounds::default().hover_content_format,
            stderr_tail_bytes: 16 * 1024,
        }
    }

    fn keep(idle_timeout: Duration, max_idle: usize) -> SessionPoolPolicy {
        SessionPoolPolicy {
            idle_timeout,
            max_idle,
            query_parallelism: NonZeroUsize::MIN,
            query_in_flight: NonZeroUsize::MIN,
        }
    }

    fn alive(pid: u32) -> bool {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .expect("run kill -0")
            .success()
    }

    fn sig() -> gix::actor::SignatureRef<'static> {
        gix::actor::SignatureRef {
            name: "T".into(),
            email: "t@t.test".into(),
            time: "1700000000 +0000",
        }
    }

    fn tree_of(repo: &gix::Repository, body: &str) -> gix::ObjectId {
        let mut tree = gix::objs::Tree::empty();
        tree.entries.push(gix::objs::tree::Entry {
            mode: gix::objs::tree::EntryKind::Blob.into(),
            filename: "lib.rs".into(),
            oid: repo.write_blob(body.as_bytes()).expect("blob").detach(),
        });
        repo.write_object(&tree).expect("tree").detach()
    }

    /// A repo with `main` checked out and a `feature` branch whose `lib.rs`
    /// differs; the work tree holds `main`'s bytes only. The second `TempDir`
    /// is the base the workspace copies are minted under, returned so it
    /// outlives the sessions rooted in it.
    fn two_branch_repo() -> (TempDir, TempDir, Utf8PathBuf, Utf8PathBuf) {
        let dir = TempDir::new().expect("tempdir");
        let base_dir = TempDir::new().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(base_dir.path().canonicalize().expect("canonical"))
            .expect("utf8");
        let root = Utf8PathBuf::from_path_buf(dir.path().canonicalize().expect("canonical"))
            .expect("utf8");
        let repo = gix::init(root.as_std_path()).expect("gix init");
        std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").expect("HEAD");
        let main = tree_of(&repo, MAIN_BODY);
        let c1 = repo
            .commit_as(sig(), sig(), "HEAD", "main", main, None::<gix::ObjectId>)
            .expect("commit main")
            .detach();
        let feature = tree_of(&repo, FEATURE_BODY);
        repo.commit_as(sig(), sig(), "refs/heads/feature", "feature", feature, [c1])
            .expect("commit feature");
        std::fs::write(root.join("lib.rs"), MAIN_BODY).expect("checkout main");
        (dir, base_dir, root, base)
    }

    const MAIN_BODY: &str = "pub fn on_main() -> i32 {\n    1\n}\n";
    const FEATURE_BODY: &str = "pub fn on_feature() -> i32 {\n    2\n}\n";

    fn key(root: &Utf8Path, branch: &str) -> SessionKey {
        SessionKey {
            artifact: ArtifactRef::new("github.com/me/pool", branch).expect("artifact"),
            source_root: root.to_owned(),
        }
    }

    async fn lease(
        pool: &std::sync::Arc<LspSessionPool>,
        root: &Utf8Path,
        base: &Utf8Path,
        branch: &str,
        policy: SessionPoolPolicy,
    ) -> SessionLease {
        let source = SourceTree::open(root, branch).expect("open branch");
        pool.acquire(
            key(root, branch),
            &source,
            base,
            &scripted(),
            bounds(),
            policy,
            &ProjectDirs::new(),
        )
        .await
        .expect("session ready")
    }

    /// Two branches of one repo, leased concurrently, run two servers rooted
    /// at two checkouts; each checkout holds its own branch's bytes, and the
    /// branch not checked out never points at the live work tree.
    #[tokio::test(flavor = "multi_thread")]
    async fn two_branches_concurrently_get_two_servers_at_two_checkouts() {
        let (_dir, _base_dir, root, base) = two_branch_repo();
        let pool = LspSessionPool::new();
        let policy = keep(Duration::from_secs(60), 4);
        let (main, feature) = tokio::join!(
            lease(&pool, &root, &base, "main", policy),
            lease(&pool, &root, &base, "feature", policy)
        );
        let (main_pids, feature_pids) = (main.server_pids(), feature.server_pids());
        assert_eq!((main_pids.len(), feature_pids.len()), (1, 1));
        assert_ne!(main_pids, feature_pids, "one server shared by two branches");
        assert_ne!(main.checkout_root(), feature.checkout_root());
        for checkout in [main.checkout_root(), feature.checkout_root()] {
            assert_ne!(checkout, root, "a session pointed at the live work tree");
            assert!(
                !checkout.starts_with(&root),
                "checkout inside the work tree"
            );
        }
        assert_eq!(
            std::fs::read_to_string(main.checkout_root().join("lib.rs")).unwrap(),
            MAIN_BODY
        );
        assert_eq!(
            std::fs::read_to_string(feature.checkout_root().join("lib.rs")).unwrap(),
            FEATURE_BODY
        );
        assert!(alive(main_pids[0]) && alive(feature_pids[0]));
        main.release().await;
        feature.release().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn request_trace_warm_release_drains_and_next_run_uses_its_own_file() {
        use crate::lsp::trace::{TraceDeclaration, TraceWriter};

        let (_dir, _base_dir, root, base) = two_branch_repo();
        let source = SourceTree::open(&root, "main").expect("branch");
        let pool = LspSessionPool::new();
        let evidence = TempDir::new().expect("evidence");
        let mut first_pids = Vec::new();
        let mut sessions = Vec::new();
        for run in 0..2 {
            let path = Utf8PathBuf::from_path_buf(evidence.path().join(format!("run-{run}.jsonl")))
                .expect("UTF-8 evidence");
            let declaration = TraceDeclaration {
                path: path.clone(),
                capacity: NonZeroUsize::new(128).expect("positive capacity"),
            };
            let (writer, sender) = TraceWriter::open(&declaration).expect("trace");
            let mut lease = pool
                .acquire_traced(
                    key(&root, "main"),
                    &source,
                    &base,
                    &scripted(),
                    bounds(),
                    keep(Duration::from_secs(60), 4),
                    &ProjectDirs::new(),
                    Some(sender.sink("lsp.start")),
                )
                .await
                .expect("ready");
            if run == 0 {
                first_pids = lease.server_pids();
                assert!(!lease.reused());
            } else {
                assert!(lease.reused());
                assert_eq!(lease.server_pids(), first_pids);
            }
            lease.sessions().set_trace(Some(sender.sink("lsp.control")));
            let document = lease.checkout_root().join("lib.rs");
            let outcomes = lease
                .sessions()
                .run_each(NonZeroUsize::MIN, move |_, client| {
                    client.hover(document.as_str(), MAIN_BODY, 0, 8)
                })
                .await;
            assert!(lease.release().await.is_empty());
            drop(sender);
            writer
                .finish()
                .await
                .expect("warm idle entry holds no run sender");
            for outcome in outcomes {
                outcome.output.expect("server hover");
            }
            let events: Vec<serde_json::Value> = std::fs::read_to_string(&path)
                .expect("trace")
                .lines()
                .map(|line| serde_json::from_str(line).expect("JSONL"))
                .collect();
            let initializes = events
                .iter()
                .filter(|event| event["method"] == "initialize")
                .count();
            assert_eq!(initializes, if run == 0 { 2 } else { 0 });
            let request = events
                .iter()
                .find(|event| event["method"] == "textDocument/hover")
                .expect("current run query is traced");
            assert_eq!(request["phase"], "lsp.control");
            sessions.push(request["session"].clone());
        }
        assert_eq!(sessions[0], sessions[1]);
        assert!(pool.close_root(&root).await.is_empty());
        assert!(first_pids.into_iter().all(|pid| !alive(pid)));
    }

    /// A second lease of the same branch at the same commit reuses the warm
    /// server and its checkout.
    #[tokio::test(flavor = "multi_thread")]
    async fn same_branch_twice_reuses_its_session() {
        let (_dir, _base_dir, root, base) = two_branch_repo();
        let pool = LspSessionPool::new();
        let policy = keep(Duration::from_secs(60), 4);
        let first = lease(&pool, &root, &base, "main", policy).await;
        assert!(!first.reused());
        let (pids, checkout) = (first.server_pids(), first.checkout_root().to_owned());
        assert!(first.release().await.is_empty());

        let second = lease(&pool, &root, &base, "main", policy).await;
        assert!(second.reused(), "the idle session was not reused");
        assert_eq!(second.server_pids(), pids);
        assert_eq!(second.checkout_root(), checkout);
        second.release().await;
    }

    /// The branch moved: the old server and checkout are closed and a fresh
    /// checkout of the new head is served, never the stale tree.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_moved_branch_restarts_on_its_new_head() {
        let (_dir, _base_dir, root, base) = two_branch_repo();
        let pool = LspSessionPool::new();
        let policy = keep(Duration::from_secs(60), 4);
        let first = lease(&pool, &root, &base, "feature", policy).await;
        let (old_pids, old_checkout) = (first.server_pids(), first.checkout_root().to_owned());
        first.release().await;

        let repo = gix::open(root.as_std_path()).expect("open");
        let parent = repo
            .find_reference("refs/heads/feature")
            .expect("feature ref")
            .peel_to_commit()
            .expect("commit")
            .id;
        let moved = tree_of(&repo, "pub fn moved() {}\n");
        repo.commit_as(sig(), sig(), "refs/heads/feature", "c3", moved, [parent])
            .expect("advance feature");

        let second = lease(&pool, &root, &base, "feature", policy).await;
        assert!(!second.reused());
        assert_ne!(second.server_pids(), old_pids);
        assert!(!alive(old_pids[0]), "the stale server kept running");
        assert_eq!(
            second.checkout_root(),
            old_checkout,
            "one key keeps one copy, brought to the new head"
        );
        assert_eq!(
            std::fs::read_to_string(second.checkout_root().join("lib.rs")).unwrap(),
            "pub fn moved() {}\n"
        );
        second.release().await;
    }

    /// Moves `feature` one commit on, its `lib.rs` now holding `body`.
    fn advance_feature(root: &Utf8Path, body: &str) {
        let repo = gix::open(root.as_std_path()).expect("open");
        let parent = repo
            .find_reference("refs/heads/feature")
            .expect("feature ref")
            .peel_to_commit()
            .expect("commit")
            .id;
        let moved = tree_of(&repo, body);
        repo.commit_as(sig(), sig(), "refs/heads/feature", "next", moved, [parent])
            .expect("advance feature");
    }

    async fn lease_declaring(
        pool: &std::sync::Arc<LspSessionPool>,
        root: &Utf8Path,
        base: &Utf8Path,
        restart_on: &[&str],
    ) -> SessionLease {
        let source = SourceTree::open(root, "feature").expect("open branch");
        let mut detected = scripted();
        detected[0].server.restart_on = restart_on.iter().map(|s| (*s).to_owned()).collect();
        pool.acquire(
            key(root, "feature"),
            &source,
            base,
            &detected,
            bounds(),
            keep(Duration::from_secs(60), 4),
            &ProjectDirs::new(),
        )
        .await
        .expect("session ready")
    }

    /// A server declaring which files reshape its project is kept warm across
    /// a commit that changes none of them: the same process
    /// serves the new head, its copy brought to the new bytes.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_moved_branch_that_reshapes_nothing_keeps_its_server_warm() {
        let (_dir, _base_dir, root, base) = two_branch_repo();
        let pool = LspSessionPool::new();
        let first = lease_declaring(&pool, &root, &base, &["Cargo.toml"]).await;
        let pids = first.server_pids();
        first.release().await;

        advance_feature(&root, "pub fn warm() {}\n");
        let second = lease_declaring(&pool, &root, &base, &["Cargo.toml"]).await;
        assert!(second.reused(), "a warm server was started over");
        assert_eq!(second.server_pids(), pids);
        assert_eq!(
            std::fs::read_to_string(second.checkout_root().join("lib.rs")).unwrap(),
            "pub fn warm() {}\n"
        );
        second.release().await;
    }

    /// The control: the same move restarts the server when the changed file
    /// is one its declaration says reshapes the project.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_moved_branch_changing_a_declared_file_restarts_its_server() {
        let (_dir, _base_dir, root, base) = two_branch_repo();
        let pool = LspSessionPool::new();
        let first = lease_declaring(&pool, &root, &base, &["lib.rs"]).await;
        let pids = first.server_pids();
        first.release().await;

        advance_feature(&root, "pub fn cold() {}\n");
        let second = lease_declaring(&pool, &root, &base, &["lib.rs"]).await;
        assert!(!second.reused());
        assert_ne!(second.server_pids(), pids);
        assert!(!alive(pids[0]), "the restarted server kept running");
        second.release().await;
    }

    /// What the pool keeps running is visible: a set serving an ingest, then
    /// the same set kept warm with its commit, servers and processes.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_pool_shows_what_it_keeps_running() {
        let (_dir, _base_dir, root, base) = two_branch_repo();
        let pool = LspSessionPool::new();
        assert!(pool.warm().is_empty());
        let held = lease(
            &pool,
            &root,
            &base,
            "main",
            keep(Duration::from_secs(60), 4),
        )
        .await;
        let pids = held.server_pids();
        let serving = pool.warm();
        assert_eq!(serving.len(), 1);
        assert!(serving[0].serving && serving[0].key == key(&root, "main"));
        held.release().await;
        let warm = pool.warm();
        assert_eq!(warm.len(), 1);
        assert!(!warm[0].serving);
        assert_eq!(warm[0].pids, pids);
        assert_eq!(warm[0].servers, ["rust"]);
        assert!(warm[0].commit.is_some());
    }

    /// Closing a project stops the servers kept warm for it at once, and a
    /// set still serving an ingest when it closes stops at release instead of
    /// staying warm. Another project's servers are left running.
    #[tokio::test(flavor = "multi_thread")]
    async fn closing_a_project_stops_its_warm_servers() {
        let (_dir, _base_dir, root, base) = two_branch_repo();
        let (_other_dir, _other_base_dir, other_root, other_base) = two_branch_repo();
        let pool = LspSessionPool::new();
        let policy = keep(Duration::from_secs(60), 4);
        let warm = lease(&pool, &root, &base, "main", policy).await;
        let other = lease(&pool, &other_root, &other_base, "main", policy).await;
        let busy = lease(&pool, &root, &base, "feature", policy).await;
        let (warm_pids, other_pids, busy_pids) =
            (warm.server_pids(), other.server_pids(), busy.server_pids());
        warm.release().await;
        other.release().await;

        assert!(pool.close_root(&root).await.is_empty());
        assert!(
            !alive(warm_pids[0]),
            "a closed project's warm server kept running"
        );
        assert!(alive(other_pids[0]), "another project's server was stopped");
        assert!(
            alive(busy_pids[0]),
            "a server serving an ingest was pulled from it"
        );
        busy.release().await;
        assert!(
            !alive(busy_pids[0]),
            "a closed project's server stayed warm after its ingest"
        );
        assert_eq!(pool.warm().len(), 1, "{:?}", pool.warm());
    }

    /// Whether nothing holds the keyed copy `checkout` sits in: a closed
    /// session lets go of it, for the next ingest of its key to sync.
    fn unheld(checkout: &Utf8Path) -> bool {
        let lock = checkout.parent().expect("keyed dir").join("lock");
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(lock.as_std_path())
            .expect("lock file");
        match file.try_lock() {
            Ok(()) => true,
            Err(std::fs::TryLockError::WouldBlock) => false,
            Err(std::fs::TryLockError::Error(error)) => {
                panic!("cannot inspect checkout lock {lock}: {error}");
            }
        }
    }

    /// Who held `checkout`'s lock when [`unheld`] said it was held: every
    /// process `lsof` finds with the lock file open, then whether the lock
    /// is free by now. This test's own pid in the list means the drop left a
    /// handle open; another pid names the process that shares the handle; an
    /// empty list with the lock free means the holder was gone within the
    /// time `lsof` took.
    fn holders(checkout: &Utf8Path) -> String {
        let lock = checkout.parent().expect("keyed dir").join("lock");
        let listed = match std::process::Command::new("lsof")
            .args(["-n", "-P", "--"])
            .arg(lock.as_std_path())
            .stdin(std::process::Stdio::null())
            .output()
        {
            Ok(out) => format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
            Err(error) => format!("lsof could not run: {error}"),
        };
        let now = if unheld(checkout) {
            "free"
        } else {
            "still held"
        };
        format!(
            "checkout lock {lock} held; this test is pid {}; lsof:\n{listed}after lsof the lock \
             is {now}",
            std::process::id()
        )
    }

    /// A declared zero idle lifetime closes the session at release: server
    /// reaped, and its copy let go of, kept for the next ingest of the key.
    #[tokio::test(flavor = "multi_thread")]
    async fn zero_idle_lifetime_closes_server_and_checkout_at_release() {
        let (_dir, _base_dir, root, base) = two_branch_repo();
        let pool = LspSessionPool::new();
        let lease = lease(&pool, &root, &base, "feature", keep(Duration::ZERO, 4)).await;
        let (pids, checkout) = (lease.server_pids(), lease.checkout_root().to_owned());
        assert!(checkout.exists());
        assert!(
            !unheld(&checkout),
            "the control: a live session holds its copy"
        );
        lease.release().await;
        assert!(!alive(pids[0]), "released server still running");
        assert!(
            unheld(&checkout),
            "a closed session still holds its copy: {}",
            holders(&checkout)
        );
    }

    /// The declared idle lifetime is what evicts: an unused session closes
    /// after it, its server gone and its copy let go of.
    #[tokio::test(flavor = "multi_thread")]
    async fn declared_idle_lifetime_evicts_an_unused_session() {
        let (_dir, _base_dir, root, base) = two_branch_repo();
        let pool = LspSessionPool::new();
        let idle = Duration::from_millis(300);
        let lease = lease(&pool, &root, &base, "main", keep(idle, 4)).await;
        let (pids, checkout) = (lease.server_pids(), lease.checkout_root().to_owned());
        lease.release().await;
        assert!(alive(pids[0]), "evicted before the declared lifetime");
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while (alive(pids[0]) || !unheld(&checkout)) && std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            !alive(pids[0]),
            "idle server outlived its declared lifetime"
        );
        assert!(
            unheld(&checkout),
            "idle checkout held past its declared lifetime: {}",
            holders(&checkout)
        );
    }

    /// Past the declared idle capacity the least recently released session
    /// is evicted; the newer one stays warm.
    #[tokio::test(flavor = "multi_thread")]
    async fn declared_idle_capacity_evicts_the_oldest() {
        let (_dir, _base_dir, root, base) = two_branch_repo();
        let pool = LspSessionPool::new();
        let policy = keep(Duration::from_secs(60), 1);
        let older = lease(&pool, &root, &base, "main", policy).await;
        let newer = lease(&pool, &root, &base, "feature", policy).await;
        let (older_pids, older_checkout) = (older.server_pids(), older.checkout_root().to_owned());
        let newer_pids = newer.server_pids();
        older.release().await;
        newer.release().await;
        assert!(!alive(older_pids[0]), "the oldest idle session was kept");
        assert!(unheld(&older_checkout), "{}", holders(&older_checkout));
        assert!(alive(newer_pids[0]), "the newest idle session was evicted");
    }

    /// One branch's session serves one ingest at a time; a second concurrent
    /// lease is refused by name rather than sharing the server.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_leased_session_is_refused_to_a_second_ingest() {
        let (_dir, _base_dir, root, base) = two_branch_repo();
        let pool = LspSessionPool::new();
        let source = SourceTree::open(&root, "main").expect("open");
        let detected = [DetectedServer {
            language: "rust".to_owned(),
            server: crate::lsp::peer::Script::Ready.candidate(),
        }];
        let projects = ProjectDirs::new();
        let acquire = || {
            pool.acquire(
                key(&root, "main"),
                &source,
                &base,
                &detected,
                bounds(),
                keep(Duration::ZERO, 0),
                &projects,
            )
        };
        let held = acquire().await.expect("session ready");
        let err = acquire().await.err().expect("in use");
        assert!(
            matches!(&err, LanguageServerSessionError::SessionInUse { branch, .. } if branch == "main"),
            "{err:?}"
        );
        held.release().await;
    }

    /// A lease dropped without release (a panicking or cancelled ingest)
    /// still reaps its server and lets go of its checkout.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_lease_reaps_server_and_checkout() {
        let (_dir, _base_dir, root, base) = two_branch_repo();
        let pool = LspSessionPool::new();
        let lease = lease(
            &pool,
            &root,
            &base,
            "main",
            keep(Duration::from_secs(60), 4),
        )
        .await;
        let (pids, checkout) = (lease.server_pids(), lease.checkout_root().to_owned());
        drop(lease);
        assert!(!alive(pids[0]));
        assert!(unheld(&checkout), "{}", holders(&checkout));
        let again = self::lease(&pool, &root, &base, "main", keep(Duration::ZERO, 4)).await;
        assert!(!again.reused());
        again.release().await;
    }

    /// Dropping the pool reaps every idle server and lets go of every
    /// checkout.
    #[tokio::test(flavor = "multi_thread")]
    async fn dropping_the_pool_reaps_idle_sessions() {
        let (_dir, _base_dir, root, base) = two_branch_repo();
        let pool = LspSessionPool::new();
        let lease = lease(
            &pool,
            &root,
            &base,
            "main",
            keep(Duration::from_secs(60), 4),
        )
        .await;
        let (pids, checkout) = (lease.server_pids(), lease.checkout_root().to_owned());
        lease.release().await;
        assert!(alive(pids[0]));
        drop(pool);
        assert!(!alive(pids[0]));
        assert!(unheld(&checkout), "{}", holders(&checkout));
    }

    /// A watch that gives each server the next numbered mark and keeps what
    /// it is told.
    #[derive(Default)]
    struct Marks {
        given: std::sync::atomic::AtomicUsize,
        told: Mutex<Vec<Vec<(u32, String)>>>,
    }

    impl ServerWatch for Marks {
        fn mark(&self) -> Option<(&'static str, String)> {
            let n = self
                .given
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Some(("HYLLA_TEST_POOL_MARK", format!("mark-{n}")))
        }

        fn started(&self, servers: &[(u32, String)]) {
            self.told
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(servers.to_vec());
        }
    }

    /// A watched pool asks its watch for a mark before each server it starts,
    /// and tells it each server once, with its pid and that mark; a reuse
    /// starts nothing, asks nothing and tells nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_watched_pool_marks_and_names_each_server_it_starts_once() {
        let (_dir, _base_dir, root, base) = two_branch_repo();
        let marks = Arc::new(Marks::default());
        let pool = LspSessionPool::watched(Arc::clone(&marks) as Arc<dyn ServerWatch>);
        let policy = keep(Duration::from_secs(60), 4);
        let first = lease(&pool, &root, &base, "main", policy).await;
        let pids = first.server_pids();
        first.release().await;
        let again = lease(&pool, &root, &base, "main", policy).await;
        assert!(again.reused());
        again.release().await;

        let told = marks
            .told
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let expected: Vec<(u32, String)> = pids
            .iter()
            .enumerate()
            .map(|(n, &pid)| (pid, format!("mark-{n}")))
            .collect();
        assert!(!expected.is_empty());
        assert_eq!(told, vec![expected]);
        assert!(pool.close_root(&root).await.is_empty());
    }
}
