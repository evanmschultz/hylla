//! Language-server sessions kept per BRANCH across ingests.
//!
//! An entry is keyed by (artifact, branch, source root) and holds one session
//! per detected language, every server rooted at the entry's own checkout of
//! the declared branch's committed tree — never the live work tree. So two
//! branches run separate servers in parallel and neither reads the other's
//! files, and a server always reads exactly the bytes ingest reads. A later
//! ingest of the same key at the same commit, servers and bounds reuses the
//! warm entry; anything else closes it and opens fresh, because a server
//! indexed on another tree would answer about bytes the graph does not hold.
//!
//! How long a released entry stays warm and how many stay warm are the
//! caller's declaration ([`SessionPoolPolicy`]). The pool lives as long as its
//! owner holds it; dropping it, or a lease never released, kills every server
//! and removes every checkout.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::ArtifactRef;

use crate::lsp::detect::DetectedServer;
use crate::lsp::session::{
    LanguageServerSessionError, LspSessions, SessionBounds, SessionCloseFailure,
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
}

/// What one pooled entry serves: one artifact branch read from one source
/// root.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SessionKey {
    /// The artifact and its declared branch.
    pub artifact: ArtifactRef,
    /// The canonical root the branch is read from.
    pub source_root: Utf8PathBuf,
}

/// Where an entry's servers are rooted. A git source gets a checkout of its
/// own, removed with the entry; a directory source has no branch to check out
/// and is served in place.
struct Checkout {
    root: Utf8PathBuf,
    owned: bool,
}

static CHECKOUTS: AtomicU64 = AtomicU64::new(0);

impl Checkout {
    fn of(source: &SourceTree) -> Result<Self, LanguageServerSessionError> {
        let Some(branch) = source.branch() else {
            return Ok(Self {
                root: source.root().to_owned(),
                owned: false,
            });
        };
        let failed = |cause: String| LanguageServerSessionError::Checkout {
            branch: branch.to_owned(),
            cause,
        };
        let parent = std::fs::canonicalize(std::env::temp_dir())
            .map_err(|e| e.to_string())
            .and_then(|p| Utf8PathBuf::from_path_buf(p).map_err(|p| format!("non-UTF-8 {p:?}")))
            .map_err(|e| failed(format!("resolve the temp dir: {e}")))?;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root = parent.join(format!(
            "hylla-lsp-checkout-{}-{nanos}-{}",
            std::process::id(),
            CHECKOUTS.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).map_err(|e| failed(format!("create {root}: {e}")))?;
        let checkout = Self { root, owned: true };
        source
            .materialize(&checkout.root)
            .map_err(|e| failed(e.to_string()))?;
        Ok(checkout)
    }
}

impl Drop for Checkout {
    fn drop(&mut self) {
        if !self.owned {
            return;
        }
        match std::fs::remove_dir_all(&self.root) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!(
                checkout = %self.root,
                cause = %e,
                "language server checkout could not be removed"
            ),
        }
    }
}

/// Field order is drop order: servers are killed before their checkout is
/// removed.
struct Entry {
    sessions: LspSessions,
    checkout: Checkout,
    commit: Option<String>,
    detected: Vec<DetectedServer>,
    bounds: SessionBounds,
}

impl Entry {
    /// A directory source has no commit, so nothing proves its bytes are
    /// unchanged and it is never reused.
    fn serves(
        &self,
        source: &SourceTree,
        detected: &[DetectedServer],
        bounds: &SessionBounds,
    ) -> bool {
        self.commit.is_some()
            && self.commit == source.commit()
            && self.detected == detected
            && self.bounds == *bounds
    }

    async fn close(self) -> Vec<SessionCloseFailure> {
        let Self {
            sessions, checkout, ..
        } = self;
        let failures = sessions.close().await;
        drop(checkout);
        failures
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
}

/// Warm language-server sessions, one entry per [`SessionKey`]. Shared by
/// every ingest its owner runs, so reuse spans ingests for as long as the
/// owner holds it.
#[derive(Default)]
pub struct LspSessionPool {
    state: Mutex<PoolState>,
    #[cfg(test)]
    spawned: Mutex<Vec<(u32, Utf8PathBuf)>>,
}

impl LspSessionPool {
    /// An empty pool.
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn lock(&self) -> MutexGuard<'_, PoolState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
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
    /// checkout of `source`'s declared branch with one server per `detected`
    /// language, each handshake bounded by `bounds`. `policy` governs the
    /// entry once the lease is released.
    ///
    /// # Errors
    /// [`LanguageServerSessionError::SessionInUse`] while another lease holds
    /// `key`; [`LanguageServerSessionError::Checkout`] when the branch cannot
    /// be checked out; the refusals of [`LspSessions::start`] and
    /// [`LspSessions::initialize`], after which nothing started survives.
    pub async fn acquire(
        self: &Arc<Self>,
        key: SessionKey,
        source: &SourceTree,
        detected: &[DetectedServer],
        bounds: SessionBounds,
        policy: SessionPoolPolicy,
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
        if let Some(Idle { entry, .. }) = idle {
            if entry.serves(source, detected, &bounds) {
                lease.entry = Some(entry);
                lease.reused = true;
                return Ok(lease);
            }
            warn_close_failures(entry.close().await);
        }
        let checkout = Checkout::of(source)?;
        let mut sessions = LspSessions::start(&checkout.root, detected, bounds).await?;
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
            checkout,
            commit: source.commit(),
            detected: detected.to_vec(),
            bounds,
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
/// to the pool; a lease dropped instead kills its servers and removes its
/// checkout.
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

    /// Returns the sessions to the pool under the lease's policy, closing
    /// whatever the policy does not keep warm. Returns the sessions that did
    /// not shut down within their declared bounds; each was killed regardless.
    pub async fn release(mut self) -> Vec<SessionCloseFailure> {
        self.released = true;
        let entry = self
            .entry
            .take()
            .expect("an acquired lease holds its entry until released");
        let policy = self.policy;
        let (closing, kept) = {
            let mut state = self.pool.lock();
            state.busy.remove(&self.key);
            if policy.idle_timeout.is_zero() || policy.max_idle == 0 {
                (vec![entry], None)
            } else {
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
    use crate::lsp::detect::{DetectedServer, ServerCandidate};
    use crate::source::SourceTree;

    fn rust_analyzer() -> Vec<DetectedServer> {
        vec![DetectedServer {
            language: "rust".to_owned(),
            server: ServerCandidate {
                command: "rust-analyzer".to_owned(),
                args: Vec::new(),
                install_hint: None,
            },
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
        }
    }

    fn keep(idle_timeout: Duration, max_idle: usize) -> SessionPoolPolicy {
        SessionPoolPolicy {
            idle_timeout,
            max_idle,
            query_parallelism: NonZeroUsize::MIN,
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
    /// differs; the work tree holds `main`'s bytes only.
    fn two_branch_repo() -> (TempDir, Utf8PathBuf) {
        let dir = TempDir::new().expect("tempdir");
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
        (dir, root)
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
        branch: &str,
        policy: SessionPoolPolicy,
    ) -> SessionLease {
        let source = SourceTree::open(root, branch).expect("open branch");
        pool.acquire(
            key(root, branch),
            &source,
            &rust_analyzer(),
            bounds(),
            policy,
        )
        .await
        .expect("session ready")
    }

    /// Two branches of one repo, leased concurrently, run two servers rooted
    /// at two checkouts; each checkout holds its own branch's bytes, and the
    /// branch not checked out never points at the live work tree.
    #[tokio::test(flavor = "multi_thread")]
    async fn two_branches_concurrently_get_two_servers_at_two_checkouts() {
        let (_dir, root) = two_branch_repo();
        let pool = LspSessionPool::new();
        let policy = keep(Duration::from_secs(60), 4);
        let (main, feature) = tokio::join!(
            lease(&pool, &root, "main", policy),
            lease(&pool, &root, "feature", policy)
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

    /// A second lease of the same branch at the same commit reuses the warm
    /// server and its checkout.
    #[tokio::test(flavor = "multi_thread")]
    async fn same_branch_twice_reuses_its_session() {
        let (_dir, root) = two_branch_repo();
        let pool = LspSessionPool::new();
        let policy = keep(Duration::from_secs(60), 4);
        let first = lease(&pool, &root, "main", policy).await;
        assert!(!first.reused());
        let (pids, checkout) = (first.server_pids(), first.checkout_root().to_owned());
        assert!(first.release().await.is_empty());

        let second = lease(&pool, &root, "main", policy).await;
        assert!(second.reused(), "the idle session was not reused");
        assert_eq!(second.server_pids(), pids);
        assert_eq!(second.checkout_root(), checkout);
        second.release().await;
    }

    /// The branch moved: the old server and checkout are closed and a fresh
    /// checkout of the new head is served, never the stale tree.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_moved_branch_restarts_on_its_new_head() {
        let (_dir, root) = two_branch_repo();
        let pool = LspSessionPool::new();
        let policy = keep(Duration::from_secs(60), 4);
        let first = lease(&pool, &root, "feature", policy).await;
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

        let second = lease(&pool, &root, "feature", policy).await;
        assert!(!second.reused());
        assert_ne!(second.server_pids(), old_pids);
        assert!(!alive(old_pids[0]), "the stale server kept running");
        assert!(!old_checkout.exists(), "the stale checkout was left behind");
        assert_eq!(
            std::fs::read_to_string(second.checkout_root().join("lib.rs")).unwrap(),
            "pub fn moved() {}\n"
        );
        second.release().await;
    }

    /// A declared zero idle lifetime closes the session at release: server
    /// reaped, checkout removed.
    #[tokio::test(flavor = "multi_thread")]
    async fn zero_idle_lifetime_closes_server_and_checkout_at_release() {
        let (_dir, root) = two_branch_repo();
        let pool = LspSessionPool::new();
        let lease = lease(&pool, &root, "feature", keep(Duration::ZERO, 4)).await;
        let (pids, checkout) = (lease.server_pids(), lease.checkout_root().to_owned());
        assert!(checkout.exists());
        lease.release().await;
        assert!(!alive(pids[0]), "released server still running");
        assert!(!checkout.exists(), "checkout left as temp trash");
    }

    /// The declared idle lifetime is what evicts: an unused session closes
    /// after it, server and checkout both gone.
    #[tokio::test(flavor = "multi_thread")]
    async fn declared_idle_lifetime_evicts_an_unused_session() {
        let (_dir, root) = two_branch_repo();
        let pool = LspSessionPool::new();
        let idle = Duration::from_millis(300);
        let lease = lease(&pool, &root, "main", keep(idle, 4)).await;
        let (pids, checkout) = (lease.server_pids(), lease.checkout_root().to_owned());
        lease.release().await;
        assert!(alive(pids[0]), "evicted before the declared lifetime");
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while (alive(pids[0]) || checkout.exists()) && std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            !alive(pids[0]),
            "idle server outlived its declared lifetime"
        );
        assert!(
            !checkout.exists(),
            "idle checkout outlived its declared lifetime"
        );
    }

    /// Past the declared idle capacity the least recently released session
    /// is evicted; the newer one stays warm.
    #[tokio::test(flavor = "multi_thread")]
    async fn declared_idle_capacity_evicts_the_oldest() {
        let (_dir, root) = two_branch_repo();
        let pool = LspSessionPool::new();
        let policy = keep(Duration::from_secs(60), 1);
        let older = lease(&pool, &root, "main", policy).await;
        let newer = lease(&pool, &root, "feature", policy).await;
        let (older_pids, older_checkout) = (older.server_pids(), older.checkout_root().to_owned());
        let newer_pids = newer.server_pids();
        older.release().await;
        newer.release().await;
        assert!(!alive(older_pids[0]), "the oldest idle session was kept");
        assert!(!older_checkout.exists());
        assert!(alive(newer_pids[0]), "the newest idle session was evicted");
    }

    /// One branch's session serves one ingest at a time; a second concurrent
    /// lease is refused by name rather than sharing the server.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_leased_session_is_refused_to_a_second_ingest() {
        let (_dir, root) = two_branch_repo();
        let pool = LspSessionPool::new();
        let policy = keep(Duration::from_secs(60), 4);
        let held = lease(&pool, &root, "main", policy).await;
        let source = SourceTree::open(&root, "main").expect("open");
        let err = pool
            .acquire(
                key(&root, "main"),
                &source,
                &rust_analyzer(),
                bounds(),
                policy,
            )
            .await
            .err()
            .expect("in use");
        assert!(
            matches!(&err, LanguageServerSessionError::SessionInUse { branch, .. } if branch == "main"),
            "{err:?}"
        );
        held.release().await;
    }

    /// A lease dropped without release (a panicking or cancelled ingest)
    /// still reaps its server and removes its checkout.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_lease_reaps_server_and_checkout() {
        let (_dir, root) = two_branch_repo();
        let pool = LspSessionPool::new();
        let lease = lease(&pool, &root, "main", keep(Duration::from_secs(60), 4)).await;
        let (pids, checkout) = (lease.server_pids(), lease.checkout_root().to_owned());
        drop(lease);
        assert!(!alive(pids[0]));
        assert!(!checkout.exists());
        let again = self::lease(&pool, &root, "main", keep(Duration::ZERO, 4)).await;
        assert!(!again.reused());
        again.release().await;
    }

    /// Dropping the pool reaps every idle server and removes every checkout.
    #[tokio::test(flavor = "multi_thread")]
    async fn dropping_the_pool_reaps_idle_sessions() {
        let (_dir, root) = two_branch_repo();
        let pool = LspSessionPool::new();
        let lease = lease(&pool, &root, "main", keep(Duration::from_secs(60), 4)).await;
        let (pids, checkout) = (lease.server_pids(), lease.checkout_root().to_owned());
        lease.release().await;
        assert!(alive(pids[0]));
        drop(pool);
        assert!(!alive(pids[0]));
        assert!(!checkout.exists());
    }
}
