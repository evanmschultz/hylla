//! Shared harness: a real git repo authored from `fixtures/foundation/`, the
//! real CLI ingest path, a real on-disk corpus under a temp data dir, and the
//! production enrichment handlers.
//!
//! Every helper panics on a SETUP failure with a message naming the step, so a
//! red test is never mistaken for one whose precondition broke.

// Each test target compiles its own copy of this module and uses a subset.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use async_trait::async_trait;
use camino::{Utf8Path, Utf8PathBuf};
use futures::StreamExt;
use futures::stream::BoxStream;
use hylla_cli::cmd::common;
use hylla_cli::cmd::ingest::{IngestArgs, IngestMode, IngestRunReport};
use hylla_enrich::handlers::ready::enrichment_ready_snapshot;
use hylla_enrich::{
    DeclaredEligibilityPolicy, EnrichmentStore, SubmitOutcome, SummarySubmission, submit_summaries,
};
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Edge, EdgeFamily, EdgeQuery, Enrichment, EnrichmentStatus,
    Node, NodeId, NodeQuery, Scope, Snapshot, SnapshotPredicate,
};
use hylla_settings::LspServer;
use hylla_storage::{CasExpectation, Storage, StorageError};
use hylla_storage_libsql::LibsqlStorage;
use tempfile::TempDir;

pub const ARTIFACT_ID: &str = "hylla-foundation/fixture";
pub const BRANCH: &str = "main";

/// The artifact type and prompt set every fixture ingest declares.
pub const ARTIFACT_TYPE: &str = "code";
pub const PROMPT_SET: &str = "default";

/// `go.mod` has no parse route, so the ingest leaves it out; gopls still reads
/// it from the materialized workspace.
pub const FIXTURE_IGNORE: &[&str] = &["go.mod"];

/// Checked-in fixture root; copied into a fresh git repo per test.
pub const FIXTURE_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/foundation");

/// One tree per language, each ingested as its own artifact, so a language's
/// server is required only by the tests that name it.
pub const LSP_EDGES_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/lsp-edges");

/// The languages the fixture needs a server for. Real servers from PATH: a
/// language with no runnable candidate is a named precondition failure.
pub const LANGUAGES: &[&str] = &["rust", "python", "typescript", "javascript", "go"];

/// The declaration ingest resolves servers from, read rather than restated so the
/// precondition cannot demand a server ingest would never run.
const LSP_SEED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../hylla-settings/seed/lsp_servers.json"
));

/// `language`'s seeded candidate commands, in declared try order.
pub fn seeded_candidates(language: &str) -> Vec<String> {
    let seed: serde_json::Value =
        serde_json::from_str(LSP_SEED).expect("setup: parse the shipped lsp seed");
    let entry = seed
        .as_array()
        .expect("setup: lsp seed is an array")
        .iter()
        .find(|e| e["language"] == language)
        .unwrap_or_else(|| panic!("setup: lsp seed declares no `{language}` server"));
    let candidates: Vec<String> = entry["candidates"]
        .as_array()
        .unwrap_or_else(|| panic!("setup: `{language}` seed entry has no candidates array"))
        .iter()
        .map(|c| {
            c["command"]
                .as_str()
                .unwrap_or_else(|| panic!("setup: `{language}` candidate has no command: {c}"))
                .to_owned()
        })
        .collect();
    assert!(
        !candidates.is_empty(),
        "setup: `{language}` seed entry lists no candidates"
    );
    candidates
}

/// Relative path -> bytes, ordered so git trees and worktrees are deterministic.
pub type Files = BTreeMap<String, Vec<u8>>;

pub fn artifact() -> ArtifactRef {
    ArtifactRef::new(ARTIFACT_ID, BRANCH).expect("setup: artifact ref")
}

pub fn scope() -> Scope {
    Scope::Artifact(artifact())
}

/// Reads the checked-in fixture tree.
pub fn fixture_files() -> Files {
    files_under(FIXTURE_DIR)
}

/// Every file under a checked-in tree, keyed by its path relative to `dir`.
pub fn files_under(dir: &str) -> Files {
    fn walk(root: &Utf8Path, dir: &Utf8Path, out: &mut Files) {
        for entry in std::fs::read_dir(dir).expect("setup: read fixture dir") {
            let entry = entry.expect("setup: fixture dir entry");
            let path = Utf8PathBuf::from_path_buf(entry.path()).expect("setup: utf8 fixture path");
            if entry
                .file_type()
                .expect("setup: fixture file type")
                .is_dir()
            {
                walk(root, &path, out);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .expect("setup: fixture path under root")
                    .as_str()
                    .to_owned();
                out.insert(rel, std::fs::read(&path).expect("setup: read fixture file"));
            }
        }
    }
    let root = Utf8PathBuf::from(dir);
    let mut out = Files::new();
    walk(&root, &root, &mut out);
    assert!(!out.is_empty(), "setup: fixture tree at {root} is empty");
    out
}

/// Fails the test, naming the language and every candidate, when none of its
/// seeded servers is runnable. Probed by spawning each and killing it at once,
/// as ingest's own detection does: no environment read, no PATH parsing. Never
/// waited on, because a server may ignore `--version` and serve stdio until
/// killed — jdtls does, and a precondition that waits on it never returns.
pub fn require_server(language: &str) {
    let mut tried = Vec::new();
    for command in seeded_candidates(language) {
        let spawned = std::process::Command::new(&command)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match spawned {
            Ok(mut child) => {
                child.kill().expect("setup: stop the probed server");
                child.wait().expect("setup: reap the probed server");
                return;
            }
            Err(e) => tried.push(format!("`{command}`: {e}")),
        }
    }
    panic!(
        "precondition: no `{language}` language server runnable from PATH ({}); foundation \
         tests use real servers and never skip",
        tried.join("; ")
    );
}

pub fn require_all_servers() {
    for language in LANGUAGES {
        require_server(language);
    }
}

fn sig() -> gix::actor::SignatureRef<'static> {
    gix::actor::SignatureRef {
        name: "Hylla Foundation".into(),
        email: "foundation@hylla.test".into(),
        time: "1700000000 +0000",
    }
}

/// A real git repo: every write goes through gix objects plus an on-disk
/// index, so the worktree reads clean exactly when it matches the checked-out
/// commit.
pub struct GitRepo {
    pub root: Utf8PathBuf,
    /// Branch -> (commit, files at that commit).
    branches: std::sync::Mutex<BTreeMap<String, (gix::ObjectId, Files)>>,
    checked_out: std::sync::Mutex<String>,
}

impl GitRepo {
    /// `git init` + one commit of `files` on `main`, checked out clean.
    pub fn init(root: Utf8PathBuf, files: Files) -> Self {
        std::fs::create_dir_all(&root).expect("setup: create repo dir");
        gix::init(root.as_std_path()).expect("setup: gix init");
        // Explicit, so the user's init.defaultBranch cannot rename the fixture.
        std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n")
            .expect("setup: point HEAD at main");
        let repo = Self {
            root,
            branches: std::sync::Mutex::new(BTreeMap::new()),
            checked_out: std::sync::Mutex::new(BRANCH.to_owned()),
        };
        repo.commit(BRANCH, None, files.clone(), "fixture");
        repo.write_worktree(&files);
        repo
    }

    fn open(&self) -> gix::Repository {
        gix::open(self.root.as_std_path()).expect("setup: gix open fixture repo")
    }

    fn tree(&self, repo: &gix::Repository, files: &Files) -> gix::ObjectId {
        let mut editor = repo
            .edit_tree(gix::ObjectId::empty_tree(gix::hash::Kind::Sha1))
            .expect("setup: tree editor");
        for (path, bytes) in files {
            let blob = repo.write_blob(bytes).expect("setup: write blob").detach();
            editor
                .upsert(path.as_str(), gix::object::tree::EntryKind::Blob, blob)
                .expect("setup: upsert tree entry");
        }
        editor.write().expect("setup: write tree").detach()
    }

    /// Commits `files` as the whole tree of `branch`, parented on `parent`'s
    /// tip (or `branch`'s own tip when it exists). Does not touch the worktree.
    pub fn commit(&self, branch: &str, parent: Option<&str>, files: Files, message: &str) {
        let repo = self.open();
        let tree = self.tree(&repo, &files);
        let mut branches = self.branches.lock().expect("setup: branch map");
        let parent_id = parent
            .or(branches.contains_key(branch).then_some(branch))
            .map(|b| branches.get(b).expect("setup: parent branch exists").0);
        let commit = repo
            .commit_as(
                sig(),
                sig(),
                format!("refs/heads/{branch}").as_str(),
                message,
                tree,
                parent_id,
            )
            .expect("setup: commit")
            .detach();
        branches.insert(branch.to_owned(), (commit, files));
    }

    pub fn files(&self, branch: &str) -> Files {
        self.branches.lock().expect("setup: branch map")[branch]
            .1
            .clone()
    }

    /// `branch`'s files the fixture ingest reads: [`FIXTURE_IGNORE`] removed by
    /// the ingest's own matcher, so the artifact under test is exactly what
    /// ingest was declared to take. Each pattern must drop a file, or the
    /// declaration has drifted from the fixture.
    pub fn ingested_files(&self, branch: &str) -> Files {
        let ignore =
            hylla_ingest::CallIgnore::new(FIXTURE_IGNORE).expect("setup: fixture ignore compiles");
        let (kept, dropped): (Files, Files) = self
            .files(branch)
            .into_iter()
            .partition(|(path, _)| !ignore.ignores(Utf8Path::new(path)));
        for pattern in FIXTURE_IGNORE {
            let one = hylla_ingest::CallIgnore::new(&[pattern]).expect("setup: pattern compiles");
            assert!(
                dropped.keys().any(|p| one.ignores(Utf8Path::new(p))),
                "setup: fixture ignore `{pattern}` matches no file on `{branch}`"
            );
        }
        assert!(!kept.is_empty(), "setup: fixture ignore drops every file");
        kept
    }

    /// Points HEAD at `branch` and makes the worktree + index match it.
    pub fn checkout(&self, branch: &str) {
        let files = self.files(branch);
        let previous = self.files(&self.checked_out.lock().expect("setup: head").clone());
        for path in previous.keys().filter(|p| !files.contains_key(*p)) {
            std::fs::remove_file(self.root.join(path)).expect("setup: remove stale worktree file");
        }
        std::fs::write(
            self.root.join(".git/HEAD"),
            format!("ref: refs/heads/{branch}\n"),
        )
        .expect("setup: move HEAD");
        self.write_worktree(&files);
        *self.checked_out.lock().expect("setup: head") = branch.to_owned();
    }

    fn write_worktree(&self, files: &Files) {
        for (path, bytes) in files {
            let target = self.root.join(path);
            std::fs::create_dir_all(target.parent().expect("setup: file has parent"))
                .expect("setup: create worktree dir");
            std::fs::write(&target, bytes).expect("setup: write worktree file");
        }
        let repo = self.open();
        let tree = self.tree(&repo, files);
        repo.index_from_tree(&tree)
            .expect("setup: index from tree")
            .write(gix::index::write::Options::default())
            .expect("setup: write index");
    }

    /// Writes worktree bytes WITHOUT committing (a dirty tracked file).
    pub fn write_uncommitted(&self, path: &str, bytes: &str) {
        std::fs::write(self.root.join(path), bytes).expect("setup: write uncommitted file");
    }

    /// Every file on disk under the root except git's own state, in path
    /// order. A tool that writes into the tree it reads appears here as a new
    /// entry, named — which no dirty/clean boolean can do.
    pub fn worktree_files(&self) -> BTreeSet<String> {
        fn walk(root: &Utf8Path, dir: &Utf8Path, out: &mut BTreeSet<String>) {
            for entry in std::fs::read_dir(dir).expect("setup: read worktree dir") {
                let entry = entry.expect("setup: worktree dir entry");
                let path =
                    Utf8PathBuf::from_path_buf(entry.path()).expect("setup: utf8 worktree path");
                if path.file_name() == Some(".git") {
                    continue;
                }
                if entry
                    .file_type()
                    .expect("setup: worktree file type")
                    .is_dir()
                {
                    walk(root, &path, out);
                } else {
                    out.insert(
                        path.strip_prefix(root)
                            .expect("setup: worktree path under root")
                            .to_string(),
                    );
                }
            }
        }
        let mut out = BTreeSet::new();
        walk(&self.root, &self.root, &mut out);
        out
    }
}

/// One isolated foundation world: a temp dir holding the git repo, the data
/// dir, the corpus file and the config that routes to them. Nothing here ever
/// resolves to the real platform data dir.
pub struct Foundation {
    _work: TempDir,
    pub git: GitRepo,
    pub config: Utf8PathBuf,
    pub corpus: Utf8PathBuf,
    /// Paths every ingest of this world declares left out.
    ignore: &'static [&'static str],
}

impl Foundation {
    pub fn new() -> Self {
        Self::with_files(fixture_files())
    }

    pub fn with_files(files: Files) -> Self {
        Self::with_files_ignoring(files, FIXTURE_IGNORE)
    }

    /// `language`'s tree under [`LSP_EDGES_DIR`] as the whole artifact, with
    /// `ignore` left out of the ingest: a project file with no parse route
    /// still reaches the server through the materialized workspace.
    pub fn lsp_edges(language: &str, ignore: &'static [&'static str]) -> Self {
        Self::with_files_ignoring(files_under(&format!("{LSP_EDGES_DIR}/{language}")), ignore)
    }

    fn with_files_ignoring(files: Files, ignore: &'static [&'static str]) -> Self {
        let work = TempDir::new().expect("setup: tempdir");
        let base = Utf8PathBuf::from_path_buf(work.path().to_path_buf()).expect("setup: utf8 tmp");
        let git = GitRepo::init(base.join("checkout"), files);
        let corpus = base.join("corpus.db");
        let config = base.join("hylla.toml");
        let embed_base = hylla_test_support::fixture_server::spawn_echo_embeddings_server(
            hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
        );
        std::fs::write(
            &config,
            format!(
                "data_dir = {data:?}\n[storage]\ndb_path = {corpus:?}\n[gdd]\nwal_dir = {wal:?}\n{decl}",
                data = base.join("data").as_str(),
                corpus = corpus.as_str(),
                wal = base.join("gdd-wal").as_str(),
                decl = embed_declaration(&format!("{embed_base}/v1")),
            ),
        )
        .expect("setup: write config");
        Self {
            _work: work,
            git,
            config,
            corpus,
            ignore,
        }
    }

    pub fn repo_root(&self) -> &Utf8Path {
        &self.git.root
    }

    /// The real `hylla ingest repo --mode embeddings` path for the declared
    /// artifact and branch.
    pub async fn ingest(&self) -> anyhow::Result<IngestRunReport> {
        self.ingest_with(BRANCH, false).await
    }

    pub async fn ingest_with(
        &self,
        branch: &str,
        allow_dirty: bool,
    ) -> anyhow::Result<IngestRunReport> {
        hylla_cli::cmd::ingest::run(
            Some(&self.config),
            IngestArgs {
                repo: self.git.root.clone(),
                mode: IngestMode::Embeddings,
                artifact_id: ARTIFACT_ID.to_owned(),
                branch: branch.to_owned(),
                release_version: None,
                release_label: None,
                allow_dirty,
                doi: None,
                split_max_chars: None,
                artifact_type: ARTIFACT_TYPE.to_owned(),
                prompt_profile: PROMPT_SET.to_owned(),
                ignore: self.ignore.iter().map(|p| (*p).to_owned()).collect(),
            },
        )
        .await
    }

    /// Setup ingest: a failure here is a broken precondition, never the
    /// behaviour under test.
    pub async fn ingest_ok(&self) -> IngestRunReport {
        self.ingest()
            .await
            .unwrap_or_else(|e| panic!("precondition: fixture ingest failed: {e:#}"))
    }

    /// Declares `language`'s server in this world's settings.db.
    pub async fn declare_server(&self, language: &str, command: &str, args: &[&str]) {
        let db = common::open_settings_db(Some(&self.config))
            .await
            .expect("setup: open settings.db");
        db.lsp_set(&LspServer {
            language: language.to_owned(),
            command: command.to_owned(),
            args: args.iter().map(|a| (*a).to_owned()).collect(),
            root_markers: None,
            install_hint: None,
        })
        .await
        .expect("setup: declare language server");
    }

    pub async fn declared_servers(&self) -> Vec<LspServer> {
        let db = common::open_settings_db(Some(&self.config))
            .await
            .expect("setup: open settings.db");
        db.lsp_list(None).await.expect("setup: list servers").items
    }

    pub async fn storage(&self) -> LibsqlStorage {
        common::open_storage(Some(&self.config))
            .await
            .expect("setup: open corpus storage")
    }

    pub async fn nodes(&self) -> Vec<Node> {
        let storage = self.storage().await;
        collect(<LibsqlStorage as Storage>::nodes(
            &storage,
            NodeQuery {
                scope: Some(scope()),
                ..Default::default()
            },
        ))
        .await
    }

    pub async fn edges(&self) -> Vec<Edge> {
        let storage = self.storage().await;
        collect(<LibsqlStorage as Storage>::edges(
            &storage,
            EdgeQuery {
                scope: Some(scope()),
                ..Default::default()
            },
        ))
        .await
    }

    pub async fn head(&self) -> Snapshot {
        let storage = self.storage().await;
        storage
            .get_artifact(&artifact())
            .await
            .expect("precondition: artifact recorded after ingest")
            .latest_version
    }

    /// Raw connection to the corpus file.
    pub async fn raw(&self) -> libsql::Connection {
        libsql::Builder::new_local(self.corpus.as_str())
            .build()
            .await
            .expect("setup: open corpus file")
            .connect()
            .expect("setup: connect corpus")
    }

    /// Eligibility exactly as `hylla serve` builds it: seed the shipped unit
    /// rules insert-if-absent into this world's settings.db, then declare from
    /// whatever rows it holds, routed by ingest's own language rule.
    pub async fn eligibility(&self) -> DeclaredEligibilityPolicy {
        DeclaredEligibilityPolicy::new(self.unit_rules().await, hylla_ingest::router::node_language)
            .expect("setup: one unit-rule declaration per language")
    }

    /// Tier-2 pairing scopes exactly as `hylla serve` builds them, from the
    /// same rows [`Self::eligibility`] reads.
    pub async fn pairing_units(&self) -> hylla_checks::DeclaredUnits {
        hylla_checks::DeclaredUnits::new(
            self.unit_rules().await,
            hylla_ingest::router::node_language,
        )
        .expect("setup: one unit-rule declaration per language")
    }

    /// The summary route this world's own declaration resolves to — the same
    /// provider, model and width ingest embedded content through.
    pub async fn summary_embedder(&self) -> hylla_enrich::SummaryEmbeddingRuntime {
        let (_storage, cascade, dim) = common::open_corpus_with_cascade(Some(&self.config))
            .await
            .expect("setup: open corpus with cascade");
        let dim = dim.expect("setup: corpus declares an embedding width");
        let content = hylla_ingest::resolve_content_embedding_runtime(&cascade, &dim)
            .expect("setup: content-embedding runtime");
        hylla_enrich::SummaryEmbeddingRuntime::new(
            content.bounded(),
            *content.guard(),
            *content.token_counter(),
            content.model(),
            content.dimension(),
        )
        .expect("setup: the declared route serves summaries")
    }

    async fn unit_rules(&self) -> Vec<hylla_model::UnitRules> {
        let db = common::open_settings_db(Some(&self.config))
            .await
            .expect("setup: open settings.db");
        db.seed_default_unit_rules()
            .await
            .expect("setup: seed shipped unit rules");
        db.unit_rules_all().await.expect("setup: load unit rules")
    }

    /// Drives the production ready frontier to exhaustion, submitting a
    /// summary for every offered node, and returns the level each node was
    /// offered at. `summary` names the text submitted for a node.
    pub async fn drain(&self, summary: impl Fn(&Node) -> String) -> BTreeMap<NodeId, u32> {
        let store = RealStore(self.storage().await);
        let policy = self.eligibility().await;
        let embedder = self.summary_embedder().await;
        let at = SnapshotPredicate::at(self.head().await);
        let mut levels = BTreeMap::new();
        loop {
            let ready = enrichment_ready_snapshot(&store, &policy, &scope(), at)
                .await
                .expect("setup: ready frontier");
            if ready.candidates.is_empty() {
                return levels;
            }
            let mut batch = Vec::new();
            for candidate in &ready.candidates {
                for id in &candidate.dispatch.node_ids {
                    levels.insert(id.clone(), candidate.dispatch.level);
                    let node = store
                        .0
                        .get_node(&scope(), id)
                        .await
                        .expect("setup: read ready node");
                    batch.push(submission(id.clone(), &summary(&node)));
                }
            }
            let outcomes = submit_summaries(&store, &policy, &embedder, &scope(), batch).await;
            if let Some(rejected) = outcomes
                .iter()
                .find(|o| matches!(o, SubmitOutcome::Rejected { .. }))
            {
                panic!("setup: frontier-offered summary rejected: {rejected:?}");
            }
        }
    }

    /// Submits one summary through the production handler; setup failure if
    /// the gate refuses it.
    pub async fn summarize(&self, id: &NodeId, text: &str) {
        let store = RealStore(self.storage().await);
        let outcomes = submit_summaries(
            &store,
            &self.eligibility().await,
            &self.summary_embedder().await,
            &scope(),
            vec![submission(id.clone(), text)],
        )
        .await;
        assert!(
            matches!(outcomes.as_slice(), [SubmitOutcome::Accepted { .. }]),
            "setup: summary for {id} refused: {outcomes:?}"
        );
    }

    pub fn store(storage: LibsqlStorage) -> RealStore {
        RealStore(storage)
    }

    /// The settings.db file this world resolves to.
    pub fn settings_path(&self) -> Utf8PathBuf {
        common::resolve_dirs(Some(&self.config))
            .expect("setup: resolve data dirs")
            .settings_db
            .path
    }

    /// Records the checkout as a trusted repo, as `hylla trust add` does.
    pub async fn trust_checkout(&self) {
        let db = common::open_settings_db(Some(&self.config))
            .await
            .expect("setup: open settings.db");
        let canonical = hylla_cli::cmd::trust::canonicalize_for_trust(&self.git.root)
            .expect("setup: canonicalize checkout for trust");
        db.trust_set(
            &canonical,
            hylla_settings::TrustKind::Repo,
            hylla_settings::TrustDecision::Trusted,
        )
        .await
        .expect("setup: trust the checkout");
    }

    /// The production MCP server over this world's corpus, settings and GDD
    /// WAL, wired as `hylla serve` wires its GDD surface, spoken to over an
    /// in-process pipe.
    pub async fn serve(&self) -> McpClient {
        use rmcp::ServiceExt as _;

        let (storage, cascade, dim) = common::open_corpus_with_cascade(Some(&self.config))
            .await
            .expect("setup: open corpus with cascade");
        let dim = dim.expect("setup: corpus declares an embedding width");
        let runtime = hylla_ingest::resolve_content_embedding_runtime(&cascade, &dim)
            .expect("setup: content-embedding runtime");
        let wal = common::resolve_gdd_wal_dir(Some(&self.config)).expect("setup: gdd wal dir");
        let settings = common::open_settings_db(Some(&self.config))
            .await
            .expect("setup: open settings.db");
        let server = hylla_mcp::HyllaServer::with_gdd_wal(
            hylla_mcp::ScopeBinding::unrestricted(),
            std::sync::Arc::new(storage),
            wal,
            runtime,
        )
        .with_trust(hylla_mcp::TrustGate::new(settings.clone()))
        .with_settings(settings);
        server.recover_gdd().expect("setup: recover gdd wal");

        let (client_write, server_read) = tokio::io::duplex(1 << 20);
        let (server_write, client_read) = tokio::io::duplex(1 << 20);
        let task = tokio::spawn(async move {
            let running = server
                .serve((server_read, server_write))
                .await
                .expect("setup: mcp handshake");
            // The client dropping its pipe ends the service; how it ends is not
            // under test.
            let _ = running.waiting().await;
        });
        let mut client = McpClient {
            write: client_write,
            lines: tokio::io::AsyncBufReadExt::lines(tokio::io::BufReader::new(client_read)),
            next_id: 1,
            _task: task,
        };
        client
            .request(
                "initialize",
                serde_json::json!({
                    "protocolVersion": "2025-11-25",
                    "capabilities": {},
                    "clientInfo": {"name": "hylla-foundation", "version": "0"},
                }),
            )
            .await;
        client
            .send(serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await;
        client
    }
}

/// A JSON-RPC line client over the in-process MCP pipe.
pub struct McpClient {
    write: tokio::io::DuplexStream,
    lines: tokio::io::Lines<tokio::io::BufReader<tokio::io::DuplexStream>>,
    next_id: i64,
    _task: tokio::task::JoinHandle<()>,
}

/// A reply slower than this is a hang to surface, never one to wait out.
const MCP_REPLY_BOUND: std::time::Duration = std::time::Duration::from_secs(60);

impl McpClient {
    async fn send(&mut self, message: serde_json::Value) {
        use tokio::io::AsyncWriteExt as _;
        let mut line = message.to_string();
        line.push('\n');
        self.write
            .write_all(line.as_bytes())
            .await
            .expect("setup: write to mcp pipe");
    }

    async fn request(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(
            serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        )
        .await;
        loop {
            let line = tokio::time::timeout(MCP_REPLY_BOUND, self.lines.next_line())
                .await
                .unwrap_or_else(|_| {
                    panic!("mcp `{method}` gave no reply within {MCP_REPLY_BOUND:?}")
                })
                .expect("setup: read mcp pipe")
                .unwrap_or_else(|| panic!("mcp server closed before answering `{method}`"));
            let reply: serde_json::Value =
                serde_json::from_str(&line).expect("setup: mcp reply is json");
            if reply.get("id") == Some(&serde_json::json!(id)) {
                return reply;
            }
        }
    }

    /// `tools/call`: `Ok(structuredContent)` or `Err(the whole error reply)`.
    pub async fn call(
        &mut self,
        tool: &str,
        arguments: serde_json::Value,
    ) -> Result<serde_json::Value, serde_json::Value> {
        let reply = self
            .request(
                "tools/call",
                serde_json::json!({"name": tool, "arguments": arguments}),
            )
            .await;
        match reply.pointer("/result/structuredContent") {
            Some(content) if reply.pointer("/result/isError") != Some(&serde_json::json!(true)) => {
                Ok(content.clone())
            }
            _ => Err(reply),
        }
    }
}

/// Complete `models.embed_content` declaration with SHORT outbound bounds: the
/// route is loopback, so any wait past these is a hang to surface, not wait out.
pub fn embed_declaration(base_url: &str) -> String {
    format!(
        "[models.embed_content]\n\
         model = \"fixture/text-embedding-fixture\"\n\
         embedding_dim = {dim}\n\
         max_input_tokens = {cap}\n\
         margin = 0\n\
         tokenizer = \"cl100k_base\"\n\
         fallback_policy = \"split\"\n\
         \n\
         [providers.fixture]\n\
         base_url = \"{base_url}\"\n\
         auth_mode = \"none\"\n\
         timeout_ms = 3000\n\
         connect_timeout_ms = 500\n",
        dim = hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
        cap = hylla_test_support::fixtures::FIXTURE_MAX_INPUT_TOKENS,
    )
}

fn submission(node_id: NodeId, summary: &str) -> SummarySubmission {
    SummarySubmission {
        node_id,
        enrichment: Enrichment {
            algo_provenance: "hylla-foundation".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 0,
            status: EnrichmentStatus::Enriched,
            summary: summary.to_owned(),
        },
    }
}

pub async fn collect<T>(mut stream: BoxStream<'_, Result<T, StorageError>>) -> Vec<T> {
    let mut out = Vec::new();
    while let Some(item) = stream.next().await {
        out.push(item.expect("setup: storage stream"));
    }
    out
}

/// The production enrichment ports over the real corpus.
pub struct RealStore(pub LibsqlStorage);

#[async_trait]
impl EnrichmentStore for RealStore {
    type Error = StorageError;

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, Self::Error> {
        <LibsqlStorage as Storage>::get_node(&self.0, scope, id).await
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, Self::Error>> {
        <LibsqlStorage as Storage>::nodes(&self.0, q)
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, Self::Error>> {
        <LibsqlStorage as Storage>::edges(&self.0, q)
    }

    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, Self::Error> {
        <LibsqlStorage as Storage>::apply(&self.0, cs).await
    }
}

#[async_trait]
impl hylla_enrich::handlers::submit::EnrichmentSubmitStore for RealStore {
    async fn apply_enrichment_cas(
        &self,
        changes: ChangeSet,
        expectation: CasExpectation,
        summary_embedding: Vec<f32>,
    ) -> Result<ApplyReport, Self::Error> {
        <LibsqlStorage as Storage>::apply_enrichment_submit(
            &self.0,
            changes,
            expectation,
            summary_embedding,
        )
        .await
    }
}

// ---- graph lookups -------------------------------------------------------

pub fn file_of(node: &Node) -> Option<&str> {
    node.core.locator.as_ref().map(|l| l.file_path.as_str())
}

/// The unique node named `name` whose locator lies in `file`. Missing or
/// ambiguous is a precondition failure naming what was found.
pub fn unit<'a>(nodes: &'a [Node], file: &str, name: &str) -> &'a Node {
    let hits: Vec<&Node> = nodes
        .iter()
        .filter(|n| n.core.name.as_str() == name && file_of(n).is_some_and(|f| f.ends_with(file)))
        .collect();
    assert!(
        hits.len() == 1,
        "precondition: expected exactly one node `{name}` in `{file}`, found {}: {:?}",
        hits.len(),
        hits.iter()
            .map(|n| (&n.core.id, &n.core.kind))
            .collect::<Vec<_>>()
    );
    hits[0]
}

/// [`unit`] narrowed to one node kind, for a language whose grammar gives a
/// declarator node the same name as the definition holding it.
pub fn unit_of_kind<'a>(nodes: &'a [Node], file: &str, name: &str, kind: &str) -> &'a Node {
    let hits: Vec<&Node> = nodes
        .iter()
        .filter(|n| {
            n.core.name.as_str() == name
                && n.core.kind.as_str() == kind
                && file_of(n).is_some_and(|f| f.ends_with(file))
        })
        .collect();
    assert!(
        hits.len() == 1,
        "precondition: expected exactly one `{kind}` node `{name}` in `{file}`, found {}: {:?}",
        hits.len(),
        nodes
            .iter()
            .filter(|n| file_of(n).is_some_and(|f| f.ends_with(file)))
            .map(|n| (&n.core.id, &n.core.kind))
            .collect::<Vec<_>>()
    );
    hits[0]
}

pub fn has_relation(edges: &[Edge], from: &NodeId, to: &NodeId, relation: &str) -> bool {
    edges.iter().any(|e| {
        e.edge_family == EdgeFamily::DependsOn
            && e.relation_kind.as_deref() == Some(relation)
            && &e.from == from
            && &e.to == to
    })
}

pub fn contains_children(edges: &[Edge], parent: &NodeId) -> BTreeSet<NodeId> {
    edges
        .iter()
        .filter(|e| e.edge_family == EdgeFamily::Contains && &e.from == parent)
        .map(|e| e.to.clone())
        .collect()
}

pub fn relations_summary(edges: &[Edge]) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for e in edges {
        let key = format!(
            "{}:{}@{}",
            e.edge_family.as_str(),
            e.relation_kind.as_deref().unwrap_or("-"),
            e.algo_provenance
        );
        *out.entry(key).or_insert(0) += 1;
    }
    out
}

/// Number of vector rows the corpus holds for `node` at HEAD. `count(node_id)`
/// because `count(*)` is misplanned on this table.
pub async fn vector_rows(conn: &libsql::Connection, node: &NodeId) -> i64 {
    let mut rows = conn
        .query(
            "SELECT count(node_id) FROM node_embeddings WHERE node_id = ?1 AND version_end IS NULL",
            [node.as_str()],
        )
        .await
        .expect("setup: count vector rows");
    let row = rows
        .next()
        .await
        .expect("setup: row")
        .expect("setup: one row");
    row.get::<i64>(0).expect("setup: count value")
}

pub fn nonzero(k: u32) -> NonZeroU32 {
    NonZeroU32::new(k).expect("setup: nonzero k")
}

/// The facets (content / summary) of `node`'s open vector rows. `Err` carries
/// the storage refusal verbatim: a corpus that cannot say which facet a vector
/// embeds is itself the missing capability.
pub async fn facets(conn: &libsql::Connection, node: &NodeId) -> Result<BTreeSet<String>, String> {
    let mut rows = conn
        .query(
            "SELECT facet FROM node_embeddings WHERE node_id = ?1 AND version_end IS NULL",
            [node.as_str()],
        )
        .await
        .map_err(|e| e.to_string())?;
    let mut out = BTreeSet::new();
    while let Some(row) = rows.next().await.map_err(|e| e.to_string())? {
        out.insert(row.get::<String>(0).map_err(|e| e.to_string())?);
    }
    Ok(out)
}

/// The artifact's own node: the id rooted at `<artifact_id>@<branch>` with no
/// path segment.
pub fn artifact_node_id() -> NodeId {
    hylla_model::NodeIdBuilder::new(&artifact()).build()
}

/// Every node reachable upward from `id` over `contains` edges.
pub fn ancestors(edges: &[Edge], id: &NodeId) -> BTreeSet<NodeId> {
    let mut out = BTreeSet::new();
    let mut frontier = vec![id.clone()];
    while let Some(child) = frontier.pop() {
        for e in edges
            .iter()
            .filter(|e| e.edge_family == EdgeFamily::Contains && e.to == child)
        {
            if out.insert(e.from.clone()) {
                frontier.push(e.from.clone());
            }
        }
    }
    out
}

/// A node owes a new summary when it has none or is flagged for review.
pub fn needs_resummary(node: &Node) -> bool {
    node.enrichment.as_ref().is_none_or(|e| e.review_due)
}

/// The NEAREST node containing every one of `children`, if one exists.
///
/// Ancestry, not direct parenthood: a unit's one containment parent is the
/// per-file holder that tiles its bytes, so a container grouping two files
/// reaches the units inside them only through those holders.
pub fn common_container(edges: &[Edge], children: &[&NodeId]) -> Option<NodeId> {
    let (first, rest) = children.split_first()?;
    let shared = rest.iter().fold(ancestors(edges, first), |acc, child| {
        acc.intersection(&ancestors(edges, child))
            .cloned()
            .collect()
    });
    let parent_of = |id: &NodeId| {
        edges
            .iter()
            .find(|e| e.edge_family == EdgeFamily::Contains && &e.to == id)
            .map(|e| e.from.clone())
    };
    let mut current = (*first).clone();
    // Bounded by the edge count so a containment cycle returns rather than hangs.
    for _ in 0..=edges.len() {
        let parent = parent_of(&current)?;
        if shared.contains(&parent) {
            return Some(parent);
        }
        current = parent;
    }
    None
}
