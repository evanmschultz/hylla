//! MCP tool surface for Hylla — rmcp 3.9 server over stdio, mandatory
//! scope gate, generated tool docs.
//!
//! [`HyllaServer`] wires rmcp's `#[tool_router]`/`#[tool_handler]` macros, the
//! mandatory [`scope`] gate on every read/write/tool-list, the central
//! [`registry`] table naming the full committed `hylla_*` tool surface,
//! [`view`]'s scope-filtered `tools/list` + generated docs, [`filter`]'s
//! graph-nav tunneling primitive, and [`error`]'s typed `McpError`.
//!
//! Every `#[tool]`-tagged method under [`tools`] draws its wire name from
//! [`registry::REGISTRY`] — which is why the registry is declared complete up
//! front rather than grown reactively.

pub mod authority;
pub mod authority_gate;
pub mod board_channel;
pub mod board_columns;
mod board_reply;
pub mod error;
pub mod filter;
mod input_schema;
/// The ingest profile resolution, which lives BELOW this crate: three ingest
/// hosts run it and only one of them is here.
pub use hylla_prompt as prompt_profile;
pub mod query_settings;
pub mod registry;
pub mod scope;
pub mod skills_content;
#[cfg(test)]
mod testing;
pub mod view;

/// The `hylla_*` tool implementations. Declared inline here rather than via
/// a `tools/mod.rs` file
/// — Rust resolves `mod tools { mod search; }`'s children against
/// `src/tools/<name>.rs` regardless of which file the outer `mod tools`
/// block itself lives in, so this needs no `tools/mod.rs` beyond the
/// per-tool files and this declaration.
pub mod tools {
    /// `hylla_admin_agent_type_{upsert,get,list,delete}` — orch-only
    /// administration of the types of agent a user defines.
    pub mod admin_agent_types;
    /// `hylla_admin_artifact_type_{list,get,create,update,delete,default_set}`
    /// and `hylla_admin_prompt_set_types_set` — orch-only artifact-type
    /// registry administration.
    pub mod admin_artifact_types;
    /// `hylla_admin_declared_run_{upsert,get,list,delete}` — orch-only
    /// administration of the runs a user or a workflow declares by name.
    pub mod admin_declared_runs;
    /// `hylla_admin_group_{create,get,list,delete}` — construction-stage
    /// orch-only prompt-group administration.
    pub mod admin_groups;
    /// `hylla_admin_harness_{upsert,list,delete}` — construction-stage
    /// orch-only harness-profile administration.
    pub mod admin_harnesses;
    /// `hylla_admin_node_type_{upsert,list,delete}` — construction-stage
    /// orch-only node-type taxonomy administration.
    pub mod admin_node_types;
    /// `hylla_admin_phone_link_{get,set}` — orch-only phone link settings,
    /// through the same validated write the desktop app uses — and
    /// `hylla_admin_phone_link_network_check_{get,set}`, its network check,
    /// set only with the person's yes.
    pub mod admin_phone_link;
    /// `hylla_admin_prompt_{upsert,get,list,delete}` — construction-stage
    /// orch-only prompt-template administration.
    pub mod admin_prompts;
    /// `hylla_admin_routes_{set,list}` — construction-stage orch-only agent
    /// route administration.
    pub mod admin_routes;
    /// `hylla_admin_workflow_{upsert,get,list}` — construction-stage
    /// orch-only workflow-definition administration.
    pub mod admin_workflows;
    /// Graphify-parity analytics tools: `hylla_god_nodes`,
    /// `hylla_shortest_path`, `hylla_graph_stats`, `hylla_concept_group`.
    pub mod analytics;
    /// `hylla_audit_query_{workflow,agent,run}` — read-only projections over
    /// the `audit.db` promoted tool-call stream.
    pub mod audit;
    /// Editable board catch-up bounds, behind the settings approval gate.
    pub mod board_catchup;
    /// Editable delivery exclusions, behind the settings approval gate.
    pub mod board_delivery;
    /// `hylla_board_embed_failed` and `hylla_board_embed_retry`: the
    /// orchestrator's list of board text the embed worker failed, and its
    /// way to put that text back in the worker's queue.
    pub mod board_embed_failed;
    /// `hylla_board_name_remove`: the orchestrator takes one session's name off the board.
    /// `hylla_board_agents`: an unpinned session whose limit keeps it reads who runs now.
    pub mod board_name;
    /// `hylla_board_search` — one orch-only search over the board — plus the
    /// orch-only `hylla_settings_board_search_get` /
    /// `hylla_settings_board_search_set` that turn board embeddings on or off.
    pub mod board_search;
    /// `hylla_card_{get,comment,ask,outcome}` for a card-pinned agent, the
    /// narrow reads `hylla_board_entry_get` and `hylla_card_children`, and the
    /// orch-only `hylla_board_get`, over the work graph in `work.db`.
    pub mod card;
    /// The concept workflow's feeds, contexts and writes:
    /// `hylla_concept_extract_{feed,context}`,
    /// `hylla_concept_verdict_{ready,context}`, `hylla_submit_concept_verdict`
    /// and the orch-only `hylla_concept_refine`.
    pub mod concept_flow;
    /// `hylla_submit_concepts` / `hylla_link_corpus` — the concept
    /// submission + cross-domain analogy pipeline.
    pub mod concepts;
    /// `hylla_enrichment_context` / `hylla_submit_summary` /
    /// `hylla_enrichment_ready` — the agent-driven enrichment tool trio.
    pub mod enrich;
    /// The file-first two-phase GDD edit leg: `hylla_graph_edit` +
    /// `hylla_graph_edit_{add_node,add_edge,update_metadata,remove_edge}`,
    /// promoted/discarded/adopted through `hylla_gdd_{commit,abandon,resume}`.
    pub mod gdd;
    /// `hylla_ingest` — the privileged, `full`-tier-only ingest tool.
    pub mod ingest;
    /// Cross-node traversal/reverse-lookup tools: `hylla_graph_nav`
    /// (one-call multi-hop subgraph, scope-tunneling) and `hylla_imports_find`.
    pub mod link;
    /// `hylla_query` — one query mixing keyword, vector and graph parts under
    /// declared weights — plus the orch-only `hylla_settings_query_get` /
    /// `hylla_settings_query_set` that declare its defaults.
    pub mod query;
    /// `hylla_node_full` — full detail for a single node.
    pub mod read;
    /// Version/git-hash RANGE → snapshot-bound resolution (F12): the MCP-layer
    /// join turning release/commit ranges into storage `SnapshotPredicate`s.
    pub mod resolve;
    /// `hylla_search` — keyword search, or vector nearest-neighbour when
    /// `mode` is set.
    pub mod search;
    /// `hylla_settings_model_{set,get,list}` — the ORCH-ONLY settings-admin
    /// family for per-algo model tiering (`AuthorityClass::Sm`),
    /// plus `hylla_settings_enrichment_claim_policy_{set,get}`,
    /// `hylla_settings_attachment_limits_{set,get}` and
    /// `hylla_settings_board_sync_{set,get}`.
    pub mod settings;
    /// `hylla_settings_request` and the gate every settings write passes:
    /// nothing changes until the person approves in the app.
    pub mod settings_request;
    /// `hylla_skill_run` / `hylla_skill_list` — the deterministic
    /// skill layer.
    pub mod skill;
    /// `hylla_terminal_{list,close}` and `hylla_agent_launch` — the list of the
    /// desktop's terminals, ending one, and launching an agent in a new one.
    pub mod terminal;
    /// `hylla_workflow_run` / `hylla_workflow_resume` — orch-only drive and resume of a
    /// declared workflow over `hylla-runtime`.
    pub mod workflow_run;
}

pub use authority::{
    AuthorityBinding, AuthorityParseError, ShadowSessionIdentity, VersionPin, VersionRange,
};
pub use authority_gate::{BoundedRead, resolve_bounded_read};
pub use error::{McpError, Untrusted};
pub use registry::AuthorityClass;
pub use scope::ScopeBinding;
pub use tools::card::{CardPin, CardPinError};

/// The persisted-trust source GDD/edit tools consult before touching the
/// filesystem. A thin newtype over one open `settings.db`
/// handle — deliberately NOT a trait: there is exactly ONE trust store
/// (settings.db `trusted_paths`), so a port would be speculative.
///
/// The gate answers a RAW [`hylla_settings::TrustDecision`]; the mandatory
/// `fs::canonicalize`-first step (closing the symlink escape the trust table's
/// purely-lexical matching leaves open) lives in the GDD tool layer that
/// owns the filesystem, NOT here.
#[derive(Clone)]
pub struct TrustGate {
    db: hylla_settings::SettingsDb,
}

impl TrustGate {
    /// Wraps an open `settings.db` handle as the GDD trust source.
    pub fn new(db: hylla_settings::SettingsDb) -> Self {
        Self { db }
    }

    /// The persisted TRUST BINDING for an ALREADY-CANONICALIZED absolute path
    /// (D4c) — the caller MUST have resolved symlinks + `..` first.
    /// Delegates to [`hylla_settings::SettingsDb::trust_binding`]: the plain
    /// deepest-ancestor decision PLUS, when `Trusted`, the matched root and the
    /// artifact it is bound to. The GDD gate enforces the artifact binding on
    /// top of trusted/denied so a trusted root pinned to artifact A refuses a
    /// write claiming artifact B (the AF22/MAJOR-3 counterexample).
    pub(crate) async fn binding(
        &self,
        canonical: &camino::Utf8Path,
    ) -> Result<hylla_settings::TrustBinding, hylla_settings::SettingsError> {
        self.db.trust_binding(canonical).await
    }

    /// Leaves `path` for the owner to decide in the app. A headless agent
    /// cannot grant itself trust; without this its refusal reaches no human.
    pub(crate) async fn request(
        &self,
        path: &camino::Utf8Path,
    ) -> Result<(), hylla_settings::SettingsError> {
        self.db
            .trust_request_record(path, hylla_settings::TrustKind::Repo)
            .await
    }

    /// The checkout `(artifact_id, branch)` was ingested from, or `None` when
    /// this machine has no record of it. Reaches the same one settings handle
    /// the trust binding rides, so the GDD server still holds exactly ONE.
    pub(crate) async fn artifact_root(
        &self,
        artifact_id: &str,
        branch: &str,
    ) -> Result<Option<camino::Utf8PathBuf>, hylla_settings::SettingsError> {
        self.db.artifact_root_get(artifact_id, branch).await
    }

    /// REFCOUNTED first-write reserve (F2, sol r2 finding-2): claims an in-flight
    /// hold on the trusted `root` for `artifact_id`. `root` must be a canonical
    /// trusted-row path the gate just resolved `Trusted`. Returns
    /// [`hylla_settings::Acquired`] (`first: true` = TOFU-bound a previously-null
    /// root; `first: false` = a concurrent SAME-artifact co-holder bumped the
    /// refcount — the sol counterexample fix: the CAS "loser" now HOLDS a ref
    /// instead of proceeding pin-less) or a fail-loud
    /// [`hylla_settings::SettingsError::TrustReserveLost`] on a rival/revoked
    /// root. Delegates to
    /// [`hylla_settings::SettingsDb::trust_acquire_first_write`]. S1
    /// reserve-before-write: [`crate::HyllaServer`]'s `reserve` calls this BEFORE
    /// the leg's disk/graph mutation and settles it via [`Self::release_write`]
    /// (failed leg) or [`Self::settle_durable`] (durable/successful leg).
    pub(crate) async fn acquire_first_write(
        &self,
        root: &camino::Utf8Path,
        artifact_id: &str,
    ) -> Result<hylla_settings::Acquired, hylla_settings::SettingsError> {
        self.db.trust_acquire_first_write(root, artifact_id).await
    }

    /// RELEASES an in-flight reserve after a PRE-durable-mutation failure (F2):
    /// decrements `root`'s refcount for `artifact_id`, unbinding ONLY when the
    /// count hits 0 on a non-durable root — a co-holder keeps the binding alive.
    /// Delegates to [`hylla_settings::SettingsDb::trust_release_write`]; a
    /// non-held release is a fail-loud
    /// [`hylla_settings::SettingsError::TrustReleaseNotHeld`] (caller's
    /// best-effort settle path swallows it).
    pub(crate) async fn release_write(
        &self,
        root: &camino::Utf8Path,
        artifact_id: &str,
    ) -> Result<(), hylla_settings::SettingsError> {
        self.db.trust_release_write(root, artifact_id).await
    }

    /// PROMOTES a held reserve to the PERMANENT TOFU pin after a leg DURABLY
    /// mutated (or succeeded) under `root` (F2 retain-on-durable-mutation): marks
    /// `bound_durable` so no later release can unbind, and consumes this leg's
    /// in-flight ref so the refcount returns cleanly to 0. Delegates to
    /// [`hylla_settings::SettingsDb::trust_settle_durable`]; a non-held settle is
    /// a fail-loud [`hylla_settings::SettingsError::TrustReleaseNotHeld`].
    pub(crate) async fn settle_durable(
        &self,
        root: &camino::Utf8Path,
        artifact_id: &str,
    ) -> Result<(), hylla_settings::SettingsError> {
        self.db.trust_settle_durable(root, artifact_id).await
    }

    /// L2 LSP read seam: reports whether the BYO L1 registry
    /// ([`hylla_settings::SettingsDb::lsp_get`]) has a language server registered
    /// for `language`. `Ok(())` = registered; a typed
    /// [`hylla_settings::SettingsError::LspNotRegistered`] = the fail-closed miss
    /// the GDD `lsp_gate` converts to [`crate::McpError::LspUnavailable`]. Reuses
    /// the same `settings.db` handle the trust binding rides — the GDD server holds
    /// exactly ONE settings handle (this `TrustGate`), so the LSP gate reaches the
    /// registry through it rather than threading a second connection. Any other
    /// `SettingsError` (driver failure) propagates LOUD, never coerced to
    /// registered.
    pub(crate) async fn lsp_registered(
        &self,
        language: &str,
    ) -> Result<(), hylla_settings::SettingsError> {
        self.db.lsp_get(language).await.map(|_| ())
    }

    /// Every language's declared attaching kinds: the unit-rule declaration
    /// ingest cuts items by, so a GDD re-parse cuts the same spans ingest
    /// stored. Delegates to [`hylla_ingest_host::declared_attaching`].
    pub(crate) async fn unit_attaching(
        &self,
    ) -> Result<hylla_ingest::parser::Attaching, hylla_settings::SettingsError> {
        hylla_ingest_host::declared_attaching(&self.db).await
    }

    /// Every language's declared `requires_server`: the unit-rule
    /// declaration ingest reads, so the GDD `lsp_gate` asks for a server
    /// exactly where ingest does. Delegates to
    /// [`hylla_settings::SettingsDb::unit_language_requirements`].
    pub(crate) async fn unit_language_requirements(
        &self,
    ) -> Result<std::collections::BTreeMap<String, bool>, hylla_settings::SettingsError> {
        self.db.unit_language_requirements().await
    }

    /// D7/D8 GDD session-identity registry (full equality): binds a
    /// working band `(artifact, band)` to the FIRST writing identity, or verifies
    /// a later write presents the SAME identity — closing the
    /// cross-shadow-session clobber. Delegates to
    /// [`hylla_settings::SettingsDb::gdd_session_bind_or_check`] over the ONE
    /// settings handle the trust binding rides. Branch rides the `ArtifactRef`
    /// (part of the band-scope key, UNLIKE the trust `artifact_id`-only binding).
    pub(crate) async fn session_bind_or_check(
        &self,
        artifact: &hylla_model::ArtifactRef,
        band: i64,
        identity: &crate::authority::ShadowSessionIdentity,
    ) -> Result<hylla_settings::SessionBind, hylla_settings::SettingsError> {
        self.db
            .gdd_session_bind_or_check(
                artifact.artifact_id.as_str(),
                artifact.branch.as_str(),
                band,
                identity.session_id.as_deref(),
                identity.shadow_id.as_deref(),
            )
            .await
    }

    /// Clears the GDD session registry pin for a promoted (commit) or discarded
    /// (abandon) or handed-off (resume) band so the next session rebinds it —
    /// UNCONDITIONALLY (a band-RESOLVING op removes the pin regardless of owner
    /// generation). Delegates to [`hylla_settings::SettingsDb::gdd_session_clear`].
    pub(crate) async fn session_clear(
        &self,
        artifact: &hylla_model::ArtifactRef,
        band: i64,
    ) -> Result<bool, hylla_settings::SettingsError> {
        self.db
            .gdd_session_clear(
                artifact.artifact_id.as_str(),
                artifact.branch.as_str(),
                band,
            )
            .await
    }

    /// GENERATION-CONDITIONED clear (finding 3): the release-on-FAILURE primitive
    /// for the first-write session-pin guard. Deletes the pin ONLY while its
    /// `generation` still equals the owner token the guard captured at bind — so a
    /// delayed async drop-clear from a refused first write cannot erase a live
    /// same-identity successor's pin (which has since re-stamped a fresh
    /// generation). Delegates to
    /// [`hylla_settings::SettingsDb::gdd_session_clear_generation`].
    pub(crate) async fn session_clear_generation(
        &self,
        artifact: &hylla_model::ArtifactRef,
        band: i64,
        generation: i64,
    ) -> Result<bool, hylla_settings::SettingsError> {
        self.db
            .gdd_session_clear_generation(
                artifact.artifact_id.as_str(),
                artifact.branch.as_str(),
                band,
                generation,
            )
            .await
    }
}

/// This server cannot embed: the embedding declaration it started with did
/// not resolve. Every tool that writes an embedding refuses with it before it
/// reads or writes, so nothing is published vector-less. A search is the
/// exception: `hylla_search` by vector or mixed and `hylla_query`'s vector
/// part answer without the meaning search, marked limited, naming this cause.
/// The message carries the whole cause chain, so it names the missing key or
/// variable.
#[derive(Debug, Clone, thiserror::Error)]
#[error(
    "this server cannot embed, so nothing was done; fix the declaration and restart it: {}",
    .0.explain()
)]
pub struct EmbeddingUnavailable(pub std::sync::Arc<hylla_ingest::ContentRuntimeError>);

#[derive(Clone)]
struct ContentKeyReady {
    key: hylla_ingest::content_runtime::PendingContentKey,
    notice: futures::future::Shared<futures::future::BoxFuture<'static, ()>>,
}

impl EmbeddingUnavailable {
    /// The JSON-RPC refusal: caller-readable, tagged so a client branches on
    /// the tag and never on the sentence, with the typed cause's own name as
    /// `reason`.
    #[must_use]
    pub fn error_data(&self) -> rmcp::ErrorData {
        rmcp::ErrorData::invalid_params(
            self.to_string(),
            Some(serde_json::json!({
                "hylla_error": "embedding-unavailable",
                "reason": self.0.kind(),
            })),
        )
    }
}

/// No unit-rule declaration was wired into this server
/// ([`HyllaServer::with_eligibility`]), so no node can be classed a summary
/// target or not.
#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("no unit-rule declaration is wired into this server; summary eligibility is undecidable")]
pub struct EligibilityNotConfigured;

/// No unit-rule declaration was wired into this server
/// ([`HyllaServer::with_pairing_units`]), so no tier-2 site has a declared
/// unit to pair within.
#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error(
    "no unit-rule declaration is wired into this server; tier-2 pairing scopes are undecidable"
)]
pub struct PairingUnitsNotConfigured;

/// The git author/committer identity `hylla_gdd_commit` stamps every promoted
/// commit with, injected via [`HyllaServer::with_commit_identity`] (mirrors
/// [`HyllaServer::with_trust`]). Load-bearing: `commit_as` takes an EXPLICIT
/// signature (NEVER `gix::Repository::commit`, which reads user gitconfig), so
/// an UNSET identity is a fail-loud reject at the commit leg, NEVER a git
/// default. Owned strings keep the per-connection `Clone` cheap.
///
/// WIRED at `hylla serve`: the CLI resolves the ONE config cascade's
/// `gdd.commit_name`/`gdd.commit_email` keys (hylla-config `resolve_git_identity`)
/// and calls [`HyllaServer::with_commit_identity`] when both are set. When they
/// are UNSET the server leaves the identity `None` (boot never blocks non-GDD
/// usage) and the commit leg alone fail-loud rejects (`CommitIdentityUnset`) at
/// call time — never a gitconfig read. Tests / embedders inject directly.
#[derive(Debug, Clone)]
pub struct CommitIdentity {
    /// Author/committer display name (git `user.name`).
    pub name: String,
    /// Author/committer email (git `user.email`).
    pub email: String,
}

/// The Hylla MCP server: one [`ScopeBinding`] bound for the lifetime of the
/// spawn (gating is chosen once, per consumer, not per-request), one
/// storage backend, plus whatever `#[tool]`-tagged tool
/// implementations the [`tools`] submodules attach to this same struct.
///
/// Holds `scope`, `storage`, and the GDD edit-session `gdd` coordinator
/// behind an `Arc` because rmcp clones the handler value per
/// connection/session (`ServiceExt::serve` takes `self` by value) — an `Arc`
/// clone is O(1) regardless of how large the allow/deny sets grow or which
/// storage backend is wired in, where cloning `ScopeBinding` itself would
/// clone every `HashSet` on every connection.
///
/// `gdd` is deliberately the SAME `Arc<Coordinator>` across every clone: the
/// coordinator owns the one long-lived `bage::session::Session` whose
/// per-file lock map is what serializes concurrent same-file edits.
/// A fresh session per call (or per clone) would carry an empty
/// lock map and let same-file writers interleave, so sharing one instance is
/// load-bearing, not an optimization.
#[derive(Clone)]
pub struct HyllaServer {
    holes_clock: fn() -> time::OffsetDateTime,
    scope: std::sync::Arc<ScopeBinding>,
    /// Continuations belong to this connection and its clones.
    source_cursors: std::collections::hash_map::RandomState,
    storage: std::sync::Arc<dyn hylla_storage::Storage>,
    call_coverage: std::sync::Arc<hylla_ingest::pipeline::CallCoverage>,
    gdd: std::sync::Arc<hylla_gdd::Coordinator>,
    #[cfg(test)]
    ephemeral_wal: Option<std::sync::Arc<tempfile::TempDir>>,
    /// The GDD/edit trust gate. `None` = no trust store
    /// wired: GDD legs fail CLOSED (treated as `Unknown` → refuse), never
    /// open — a headless agent can never self-grant. Production wires a real
    /// [`TrustGate`] via [`HyllaServer::with_trust`]; read-only servers that
    /// never edit leave it `None`.
    trust: Option<TrustGate>,
    /// The `audit.db` read handle the `hylla_audit_query_*` tools query.
    /// `None` = no audit store wired: those tools fail LOUD
    /// (`AuditQueryToolError::AuditNotConfigured`), never fabricate an empty
    /// stream — absent-audit and no-runs-yet are distinct states. Cheap to
    /// clone (an `Arc` handle), so it rides the per-connection `Clone`.
    audit: Option<hylla_audit::AuditDb>,
    /// The live `audit.db` run every tool call of this server is recorded
    /// under, started on the first call so the run carries the initialized
    /// client's identity. Shared across per-connection clones: one server, one
    /// run.
    live_run: std::sync::Arc<tokio::sync::OnceCell<String>>,
    /// The `settings.db` handle the ORCH-ONLY `hylla_settings_model_*` family
    /// reads/mints per-algo model tiering through. `None` = no
    /// settings store wired: those tools fail LOUD
    /// (`SettingsModelToolError::SettingsNotConfigured`), never a silent no-op.
    /// Distinct from the [`TrustGate`]'s settings handle — that one gates GDD
    /// trust; this one is the model-tiering admin surface. Cheap to clone (a
    /// pooled SQLite handle), so it rides the per-connection `Clone`.
    settings: Option<hylla_settings::SettingsDb>,
    /// Base for the copy an ingest roots its language servers at. A server
    /// WRITES into the tree it is rooted at, so it is never rooted at the
    /// repository being read. The HOST resolves this, having already resolved
    /// its data root; this server owns no second reading of the cascade.
    /// `None` = undeclared, and an ingest needing a session refuses by name.
    lsp_workspace_root: Option<camino::Utf8PathBuf>,
    /// Where an ingest that names no `blob_root` stores blobs. The HOST
    /// resolves it from its data root, like `lsp_workspace_root`. `None` = such
    /// an ingest refuses by name rather than writing under the working dir.
    blob_root: Option<camino::Utf8PathBuf>,
    /// The folder the HOST was started in, which names the project an
    /// agent's attachments are copied into. `None` = the desktop's open
    /// project is used, and with none, a file outside every project refuses.
    working_dir: Option<std::path::PathBuf>,
    /// The terminal service the desktop's terminals live in, resolved by the
    /// HOST from its data root, with its declared reply bound. `None` = the
    /// terminal tools refuse by name.
    terminals: Option<tools::terminal::TerminalService>,
    /// Which nodes are summary targets, read from the declared unit rules.
    /// `None` = the enrichment and extract-ready tools refuse by name: an
    /// undeclared policy must never become a guessed one.
    eligibility: Option<std::sync::Arc<dyn hylla_enrich::EligibilityPolicy>>,
    /// Which kinds are units, read from the same declared unit rules; the
    /// tier-2 pairing checks group sites by it. `None` = those checks refuse
    /// by name.
    pairing_units: Option<std::sync::Arc<hylla_checks::DeclaredUnits>>,
    /// The work graph the card tools read and write. `None` = those tools
    /// refuse by name: an unwired board and an empty one are different states.
    work: Option<std::sync::Arc<hylla_work::WorkGraph>>,
    /// Declared size limits on orchestrator board writes. `None` = those
    /// writes refuse by name rather than run unbounded.
    work_limits: Option<hylla_work::WorkLimits>,
    /// The resolved declarations a board embedding model is read from when the
    /// board search setting turns embeddings on, and the split size a
    /// structure-only ingest cuts at. `None` = vector and mixed board search
    /// refuse by name, and that ingest cuts at the shipped size.
    board_cascade: Option<std::sync::Arc<hylla_config::Cascade>>,
    /// Why this serve's own try to make the board's vector index failed, so
    /// a meaning search says so rather than "getting ready" for ever: nothing
    /// on this serve tries again. `None` when it did not fail.
    board_index_failed: Option<std::sync::Arc<(hylla_work::IndexFailCause, String)>>,
    /// settings.db rows left out of `board_cascade` as unreadable, row key to
    /// reason. Empty when every row read.
    unreadable_declarations: std::sync::Arc<std::collections::BTreeMap<String, String>>,
    /// Where a question to the developer is pushed. `None` = questions refuse
    /// by name, so an unwired push is never mistaken for a disabled one.
    notify: Option<hylla_config::NotifyConfig>,
    /// Where Apple push goes: Apple's own hosts, sharing the process's one
    /// provider token, unless a test points it at a stand-in.
    apns: std::sync::Arc<hylla_notify::apns::ApnsSender>,
    /// The phone app a push opens, read from this root's settings. `None` =
    /// pushes carry no tap target rather than a guessed one.
    question_link: Option<hylla_settings::QuestionLink>,
    /// The desktop terminal this serve runs in, stamped on every question it
    /// raises. `None` outside a terminal the app started.
    terminal_identity: Option<String>,
    /// The card and author this serve's agent is pinned to. `None` = no card
    /// pin: agent card tools refuse, and only then may `hylla_board_get` answer.
    card_pin: Option<tools::card::CardPin>,
    /// Whether answers to this session's board questions are pushed to it.
    /// `None` = no channel capability declared and no watcher run.
    board_channel: Option<board_channel::BoardChannel>,
    /// Where sessions hold their board names, read to observe who holds one. A
    /// serve with no channel still observes them. `None` makes every holder
    /// Unknown, never free.
    board_sessions_dir: Option<std::path::PathBuf>,
    /// The prompt profile this serve's agent summarizes under. PINNED
    /// rather than an argument, exactly as the card is: the agent picks no
    /// profile and cannot name another one, so what an operator edited is what
    /// the run gets. `None` = undeclared, and `hylla_enrichment_context`
    /// carries no prompt at all rather than reaching for a profile nobody
    /// named.
    prompt_profile: Option<hylla_settings::ProfileName>,
    /// The shipped taxonomy declaration and the environment READ, once for this
    /// serve.
    ///
    /// Neither layer can change while the serve runs, while a STORED row is
    /// honoured on the next resolution — so the stored rows are not held here.
    /// Filled on first use because a refusal must reach the caller instead of
    /// a constructor that cannot return one. A failure caches nothing, so it
    /// surfaces on every call.
    taxonomy_declaration: std::sync::OnceLock<prompt_profile::TaxonomyDeclaration>,
    /// What `hylla_workflow_{run,resume}` drive declared workflows through. `None` = those tools
    /// refuse by name.
    workflow_control: Option<std::sync::Arc<dyn tools::workflow_run::WorkflowControl>>,
    /// The resolved weighted-graph rerank tuning the `hylla_search` leg
    /// blends with. Defaults to the built-in
    /// `WEIGHTS_DEFAULTS_TOML` layer (so every read-only/test server ranks with
    /// the shipped constants without threading config); a production serve path
    /// overrides it with the config-cascade-resolved values via
    /// [`HyllaServer::with_weights`]. Cheap to clone (five `Resolved<f64>`), so
    /// it rides the per-connection `Clone`.
    weights: hylla_config::WeightsConfig,
    /// How `hylla_search`'s vector mode finds neighbours. Exact until
    /// [`HyllaServer::with_vector_search`] installs a declaration: exact is
    /// the absent-declaration behaviour.
    vector_search: hylla_model::VectorSearchMode,
    /// The git author/committer identity `hylla_gdd_commit` stamps promoted
    /// commits with ([`CommitIdentity`]). `None` = unset: the GDD-commit leg
    /// fails LOUD (`CommitIdentityUnset`), never a gitconfig default. Wired via
    /// [`HyllaServer::with_commit_identity`] — `hylla serve` calls it from the
    /// config-resolved `gdd.commit_*` keys when set; read-only / non-committing
    /// servers (and a serve with the keys unset) leave it `None`.
    commit_identity: Option<CommitIdentity>,
    /// The content-embedding runtime every embedding served here goes through,
    /// or the declaration's own typed reason it could not be resolved. Held,
    /// never raised at startup: the board and every other non-embedding tool
    /// serve whatever the declaration's state, and each tool that needs an
    /// embedding refuses with this reason before it reads or writes anything,
    /// so nothing is published vector-less. Cloning shares the same `Arc`'d
    /// embedder or error, so it rides the per-connection `Clone` without ever
    /// meaning a second, differently-declared provider.
    content_embedding: Result<
        hylla_ingest::embedding::ContentEmbeddingRuntime,
        std::sync::Arc<hylla_ingest::ContentRuntimeError>,
    >,
    key_ready: Option<ContentKeyReady>,
    /// The language-server sessions every ingest served here leases, shared by
    /// every per-connection clone so a branch's servers stay warm between
    /// ingests for as long as the declared pool policy allows.
    lsp_session_pool: std::sync::Arc<hylla_ingest::LspSessionPool>,
    /// Per-`(artifact_id, branch)` GDD edit-vs-exclusive-operation gate. Ordinary
    /// mutating legs (`edit_region`, `create_file`, `move_file`,
    /// `run_add_node`/`_edge`/`_remove_edge`/`_update_metadata`) take the SHARED
    /// (read) side. `delete_file` takes the EXCLUSIVE (write) side for its entire
    /// graph-close -> disk-unlink leg: without draining concurrent disk-first
    /// edits, an edit can land bytes after delete's hash precheck, lose its graph
    /// CAS to the delete close, and leave a present file behind a closed node.
    /// `run_gdd_commit` and the band-resolving remedies also take the EXCLUSIVE
    /// side across their critical sections.
    ///
    /// WHY a RwLock, not a plain Mutex: `promote_working` re-stamps ALL open
    /// band-N rows in one txn, but the commit scans the staged path set + builds
    /// the git tree BEFORE that txn — a concurrent edit landing an open working
    /// row in band N inside that window would be promoted under a git tree lacking
    /// its bytes (graph<->git desync, sol band-race MAJOR). The exclusive side
    /// drains + excludes edits, closing both that window and delete's asymmetric
    /// graph/disk window; the SHARED edit side keeps non-delete edits racing each
    /// other so their region_hash/working-band CAS still surfaces same-region
    /// conflicts (a plain Mutex would serialize edits too, silently turning a
    /// would-be conflict-reject into last-writer-wins).
    /// Keyed so distinct artifacts stay parallel; `Arc` so every per-connection
    /// `Clone` shares ONE lock map. INVARIANT (SCOPE: this `HyllaServer` instance
    /// and its per-connection clones — the ratified deployment is ONE stdio
    /// `hylla serve` per spawned agent): no edit for one (artifact, branch)
    /// executes during that pair's commit critical section. This is an IN-PROCESS
    /// guard only — it does NOT serialize an independently constructed
    /// `HyllaServer` (in this process or another) editing the same
    /// (artifact, branch), whose disjoint lock map could land an open
    /// working row between this process's scan and `promote_working` (which
    /// re-stamps every open band row unconditionally — no session-ownership
    /// predicate at the storage layer). Cross-process concurrency on one
    /// (artifact, branch) is OUT of the MVP model; the V7 ingest/reconcile pass is
    /// the backstop that detects the resulting stranded/desynced working rows.
    gdd_write_locks: std::sync::Arc<
        std::sync::Mutex<
            std::collections::HashMap<String, std::sync::Arc<tokio::sync::RwLock<()>>>,
        >,
    >,
    /// The `(artifact_id, branch)` working bands THIS process has ADOPTED this
    /// boot — the crash-recovery SESSION gate's in-process truth (the
    /// universal crash-recovery rule). A band is adopted when THIS process opened it
    /// fresh (first edit over no working rows) OR an explicit `hylla_gdd_resume`
    /// claimed a pre-existing one. [`HyllaServer::guard_fresh_or_adopted_band`]
    /// refuses the FIRST edit against a working band ABSENT from this set — the
    /// stranded band a restarted server would otherwise SILENTLY continue (the WAL
    /// `recover_gdd` converges edit INTENT, but the working GRAPH rows survive a
    /// crash untouched and nothing else inspects them at boot).
    ///
    /// Distinct from the PERSISTENT per-band identity registry
    /// ([`enforce_write_session`](Self::enforce_write_session), settings.db
    /// `gdd_sessions`): that keys on the lagom shadow identity and only guards
    /// BOUND serves; THIS covers EVERY serve (incl. UNBOUND dev/manual), keyed on
    /// process lifetime, so a restart is detected even with no authority binding.
    ///
    /// A plain `std::sync::Mutex` (NOT `tokio`): the guard SPECULATIVELY claims
    /// adoption with a single non-`await` `insert`, then verifies off-lock — it
    /// never holds the lock across the [`Storage::working_band_state`](hylla_storage::Storage::working_band_state) read, so it
    /// adds NO serialization window that would order two concurrent same-band first
    /// edits (which must still RACE their region_hash/StaleSeq CAS to one winner —
    /// the [`gdd_write_locks`] concurrency invariant). The shared `Arc` rides every
    /// per-connection [`Clone`], so all clones see one set.
    ///
    /// [`gdd_write_locks`]: Self::gdd_write_locks
    gdd_adopted_bands: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
}

/// The built-in default [`hylla_config::WeightsConfig`], resolved from the
/// compile-time-fixed `WEIGHTS_DEFAULTS_TOML` layer.
///
/// The `expect`s are build-time invariants, NOT runtime data handling: the
/// TOML is a `const &str` and its five keys + domains are locked by
/// `hylla-config`'s `weights.rs` tests, so a failure here would be a broken
/// build caught by CI, never a user/config error path. Production does NOT go
/// through this — it resolves the real cascade and injects via
/// [`HyllaServer::with_weights`]; this only backstops constructors that predate
/// the weights field so they keep ranking with the shipped defaults.
fn default_weights() -> hylla_config::WeightsConfig {
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::WEIGHTS_DEFAULTS_TOML)
            .expect("WEIGHTS_DEFAULTS_TOML is a valid defaults layer (weights.rs tests)"),
    );
    hylla_config::resolve_weights_config(&cascade)
        .expect("WEIGHTS_DEFAULTS_TOML resolves all five weights keys in-domain (weights.rs tests)")
}

impl std::fmt::Debug for HyllaServer {
    /// Hand-written (rather than derived) because `Arc<dyn Storage>` is not
    /// `Debug` — the trait doesn't require it, and no adapter is expected to
    /// implement it either.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HyllaServer")
            .field("scope", &self.scope)
            .finish_non_exhaustive()
    }
}

impl HyllaServer {
    /// Builds a server bound to `scope` and backed by `storage`, with the GDD
    /// edit-session WAL rooted at an EPHEMERAL per-server home under the
    /// system temp dir.
    ///
    /// "Per-server, computed once" — never per-call — is the point: it still
    /// gives the one shared `Session` (and therefore cross-call same-file
    /// serialization) this type's invariant requires, unlike the retired
    /// per-call scratch WAL. It is the right home for tests and any caller
    /// that never edits. A real deployment that must survive a restart uses
    /// [`with_gdd_wal`](Self::with_gdd_wal) with the durable, config-resolved
    /// `gdd.wal_dir` home and calls [`recover_gdd`](Self::recover_gdd) on
    /// startup.
    ///
    /// TEST-ONLY: it supplies the content-embedding runtime from this crate's
    /// declared test values, so no production caller can reach a server built on
    /// a declaration nobody made. Production goes through
    /// [`with_gdd_wal`](Self::with_gdd_wal), which demands the resolved runtime.
    #[cfg(test)]
    pub fn new(scope: ScopeBinding, storage: std::sync::Arc<dyn hylla_storage::Storage>) -> Self {
        Self::with_ephemeral_gdd_wal(
            scope,
            storage,
            Ok(crate::testing::content_embedding_runtime()),
        )
        .with_eligibility(crate::testing::eligibility_policy())
        .with_pairing_units(crate::testing::pairing_units())
    }

    #[cfg(test)]
    fn with_ephemeral_gdd_wal(
        scope: ScopeBinding,
        storage: std::sync::Arc<dyn hylla_storage::Storage>,
        content_embedding: Result<
            hylla_ingest::embedding::ContentEmbeddingRuntime,
            hylla_ingest::ContentRuntimeError,
        >,
    ) -> Self {
        let wal = tempfile::Builder::new()
            .prefix("hylla-gdd-wal-")
            .tempdir()
            .expect("ephemeral WAL directory");
        let mut server = Self::with_gdd_wal(scope, storage, wal.path(), content_embedding);
        server.ephemeral_wal = Some(std::sync::Arc::new(wal));
        server
    }

    /// Builds a server whose GDD edit-session WAL lives at `wal_dir`, a
    /// directory this server alone writes and recovers. The directory need not
    /// exist yet — bage creates it lazily on first WAL append and
    /// [`recover_gdd`](Self::recover_gdd) tolerates its absence. The caller
    /// owns startup recovery: call `recover_gdd` once before serving so any
    /// intent a prior crashed process left dangling is converged first.
    ///
    /// A WAL root other processes also use (the config-resolved `gdd.wal_dir`
    /// home of `hylla serve`) takes
    /// [`claiming_gdd_wal`](Self::claiming_gdd_wal) instead: recovery here
    /// replays every intent in `wal_dir`, a live writer's included.
    ///
    /// `content_embedding` is a REQUIRED parameter, not a builder step: the
    /// caller hands over what its resolution produced, runtime or typed error,
    /// so no server exists whose embedding state nobody decided. An error
    /// keeps every tool that needs no embedding serving.
    pub fn with_gdd_wal(
        scope: ScopeBinding,
        storage: std::sync::Arc<dyn hylla_storage::Storage>,
        wal_dir: impl Into<std::path::PathBuf>,
        content_embedding: Result<
            hylla_ingest::embedding::ContentEmbeddingRuntime,
            hylla_ingest::ContentRuntimeError,
        >,
    ) -> Self {
        Self::over_coordinator(
            scope,
            storage,
            hylla_gdd::Coordinator::new(wal_dir.into()),
            content_embedding,
        )
    }

    /// Builds a server whose GDD edit-session WAL is its own locked directory
    /// under `wal_root`, a root every serve on the same data dir shares.
    /// [`recover_gdd`](Self::recover_gdd) then replays only the logs of
    /// processes that are gone, never a live one's.
    ///
    /// # Errors
    /// [`hylla_gdd::CoordinatorError::WalHome`] when the directory cannot be
    /// claimed.
    pub fn claiming_gdd_wal(
        scope: ScopeBinding,
        storage: std::sync::Arc<dyn hylla_storage::Storage>,
        wal_root: impl Into<std::path::PathBuf>,
        content_embedding: Result<
            hylla_ingest::embedding::ContentEmbeddingRuntime,
            hylla_ingest::ContentRuntimeError,
        >,
    ) -> Result<Self, hylla_gdd::CoordinatorError> {
        Ok(Self::over_coordinator(
            scope,
            storage,
            hylla_gdd::Coordinator::claim(wal_root)?,
            content_embedding,
        ))
    }

    fn over_coordinator(
        scope: ScopeBinding,
        storage: std::sync::Arc<dyn hylla_storage::Storage>,
        gdd: hylla_gdd::Coordinator,
        content_embedding: Result<
            hylla_ingest::embedding::ContentEmbeddingRuntime,
            hylla_ingest::ContentRuntimeError,
        >,
    ) -> Self {
        Self {
            holes_clock: time::OffsetDateTime::now_utc,
            scope: std::sync::Arc::new(scope),
            source_cursors: std::collections::hash_map::RandomState::new(),
            call_coverage: std::sync::Arc::new(hylla_ingest::pipeline::CallCoverage::new(
                storage.clone(),
            )),
            storage,
            gdd: std::sync::Arc::new(gdd),
            #[cfg(test)]
            ephemeral_wal: None,
            trust: None,
            audit: None,
            live_run: std::sync::Arc::new(tokio::sync::OnceCell::new()),
            settings: None,
            lsp_workspace_root: None,
            blob_root: None,
            working_dir: None,
            terminals: None,
            eligibility: None,
            pairing_units: None,
            work: None,
            work_limits: None,
            board_cascade: None,
            board_index_failed: None,
            unreadable_declarations: std::sync::Arc::default(),
            notify: None,
            apns: hylla_notify::apns::ApnsSender::apple(),
            question_link: None,
            terminal_identity: None,
            card_pin: None,
            board_channel: None,
            board_sessions_dir: None,
            prompt_profile: None,
            taxonomy_declaration: std::sync::OnceLock::new(),
            workflow_control: None,
            weights: default_weights(),
            vector_search: hylla_model::VectorSearchMode::Exact,
            commit_identity: None,
            content_embedding: content_embedding.map_err(std::sync::Arc::new),
            key_ready: None,
            lsp_session_pool: hylla_ingest::LspSessionPool::new(),
            gdd_write_locks: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::HashMap::new(),
            )),
            gdd_adopted_bands: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::HashSet::new(),
            )),
        }
    }

    /// Overrides the weighted-graph rerank tuning the `hylla_search` leg
    /// blends with. Builder-style so the existing
    /// `HyllaServer::new`/[`HyllaServer::with_gdd_wal`] signatures stay
    /// untouched (every read-only/test server keeps the `WEIGHTS_DEFAULTS_TOML`
    /// defaults); a production serve path resolves the ONE config cascade and
    /// injects the result here so search ranks with the operator's tuning.
    #[must_use]
    pub fn with_weights(mut self, weights: hylla_config::WeightsConfig) -> Self {
        self.weights = weights;
        self
    }

    /// The resolved weighted-graph rerank tuning the `hylla_search` leg blends
    /// with (defaults unless [`HyllaServer::with_weights`] overrode them).
    pub(crate) fn weights(&self) -> &hylla_config::WeightsConfig {
        &self.weights
    }

    /// Installs the operator's resolved vector search declaration.
    #[must_use]
    pub fn with_vector_search(mut self, declared: hylla_config::VectorSearchDeclaration) -> Self {
        self.vector_search = match declared {
            hylla_config::VectorSearchDeclaration::Exact => hylla_model::VectorSearchMode::Exact,
            hylla_config::VectorSearchDeclaration::Approximate { candidates, .. } => {
                hylla_model::VectorSearchMode::Approximate { candidates }
            }
        };
        self
    }

    /// The vector search mode `hylla_search` runs under.
    pub(crate) fn vector_search(&self) -> hylla_model::VectorSearchMode {
        self.vector_search
    }

    /// Wires the persisted-trust gate every GDD/edit leg
    /// consults before touching disk. Builder-style so the existing
    /// `HyllaServer::new`/[`HyllaServer::with_gdd_wal`] signatures — used by
    /// read-only servers and every non-GDD tool test — stay untouched; only a
    /// server that must serve GDD attaches a [`TrustGate`]. Absent, GDD legs
    /// fail closed (refuse as `Unknown`).
    #[must_use]
    pub fn with_trust(mut self, gate: TrustGate) -> Self {
        self.trust = Some(gate);
        self
    }

    /// Wires the git author/committer identity `hylla_gdd_commit` stamps every
    /// promoted commit with ([`CommitIdentity`]). Builder-style so every
    /// non-committing server keeps the existing signatures untouched. `hylla
    /// serve` calls this from the config-resolved `gdd.commit_name`/
    /// `gdd.commit_email` cascade keys when both are set (tests / embedders
    /// inject directly). Absent, the GDD-commit leg fails LOUD
    /// (`CommitIdentityUnset`) — `commit_as` demands an EXPLICIT signature, never
    /// a gitconfig read.
    #[must_use]
    pub fn with_commit_identity(mut self, identity: CommitIdentity) -> Self {
        self.commit_identity = Some(identity);
        self
    }

    /// The wired git commit identity, or `None` when unset (the GDD-commit leg
    /// then fail-loud rejects rather than stamping a gitconfig default).
    pub(crate) fn commit_identity(&self) -> Option<&CommitIdentity> {
        self.commit_identity.as_ref()
    }

    /// Wires the `audit.db` read handle the `hylla_audit_query_*` tools query.
    /// Builder-style — read-only/GDD-only servers that never
    /// serve audit queries leave it unset, and those tools then fail loud
    /// (`AuditNotConfigured`) rather than fabricating an empty stream.
    #[must_use]
    pub fn with_audit(mut self, audit: hylla_audit::AuditDb) -> Self {
        self.audit = Some(audit);
        self
    }

    /// The wired `audit.db` handle, or [`tools::audit::AuditQueryToolError::
    /// AuditNotConfigured`] when none is configured — the fail-loud source the
    /// `hylla_audit_query_*` tools resolve their store through.
    pub(crate) fn audit_db(
        &self,
    ) -> Result<&hylla_audit::AuditDb, tools::audit::AuditQueryToolError> {
        self.audit
            .as_ref()
            .ok_or(tools::audit::AuditQueryToolError::AuditNotConfigured)
    }

    /// Wires the `settings.db` handle the ORCH-ONLY `hylla_settings_model_*`
    /// family reads/mints per-algo model tiering through.
    /// Builder-style — read-only / non-admin servers leave it unset, and those
    /// tools then fail loud (`SettingsNotConfigured`) rather than silently
    /// no-op'ing.
    #[must_use]
    pub fn with_settings(mut self, settings: hylla_settings::SettingsDb) -> Self {
        self.settings = Some(settings);
        self
    }

    /// Takes the host's resolved base for the copy an ingest roots its
    /// language servers at, so nothing a server writes reaches the repository
    /// being read.
    #[must_use]
    pub fn with_lsp_workspace_root(mut self, root: impl Into<camino::Utf8PathBuf>) -> Self {
        self.lsp_workspace_root = Some(root.into());
        self
    }

    /// Takes the host's resolved blob root, used when an ingest call names
    /// none, so blobs land under the data dir and never the working dir.
    #[must_use]
    pub fn with_blob_root(mut self, root: impl Into<camino::Utf8PathBuf>) -> Self {
        self.blob_root = Some(root.into());
        self
    }

    /// Takes the folder the host was started in: an agent's file from outside
    /// that folder's project is copied into the project, never linked where
    /// it lies.
    #[must_use]
    pub fn with_working_dir(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.working_dir = Some(dir.into());
        self
    }

    /// The folder the host was started in, when it said.
    pub(crate) fn working_dir(&self) -> Option<&std::path::Path> {
        self.working_dir.as_deref()
    }

    /// Takes the terminal service the host resolved from its data root, its
    /// declared reply bound, and the declared grace a closed terminal's
    /// processes have before the rest of its session is killed, for
    /// `hylla_terminal_{list,close}` and `hylla_agent_launch`.
    #[must_use]
    pub fn with_terminal_sessions(
        mut self,
        socket: impl Into<std::path::PathBuf>,
        timeout: std::time::Duration,
        close_grace: std::time::Duration,
    ) -> Self {
        self.terminals = Some(tools::terminal::TerminalService {
            socket: socket.into(),
            timeout,
            close_grace,
        });
        self
    }

    /// The wired `settings.db` handle, or
    /// [`tools::settings::SettingsModelToolError::SettingsNotConfigured`] when
    /// none is configured — the fail-loud source the `hylla_settings_model_*`
    /// tools resolve their store through.
    pub(crate) fn settings_db(
        &self,
    ) -> Result<&hylla_settings::SettingsDb, tools::settings::SettingsModelToolError> {
        self.settings
            .as_ref()
            .ok_or(tools::settings::SettingsModelToolError::SettingsNotConfigured)
    }

    /// Wires the declared summary eligibility the enrichment and extract-ready
    /// tools classify nodes with.
    #[must_use]
    pub fn with_eligibility(
        mut self,
        policy: impl hylla_enrich::EligibilityPolicy + 'static,
    ) -> Self {
        self.eligibility = Some(std::sync::Arc::new(policy));
        self
    }

    /// The wired eligibility policy, or [`EligibilityNotConfigured`].
    pub(crate) fn eligibility(
        &self,
    ) -> Result<&dyn hylla_enrich::EligibilityPolicy, EligibilityNotConfigured> {
        self.eligibility.as_deref().ok_or(EligibilityNotConfigured)
    }

    /// Wires the declared units the tier-2 pairing checks group sites by.
    #[must_use]
    pub fn with_pairing_units(mut self, units: hylla_checks::DeclaredUnits) -> Self {
        self.pairing_units = Some(std::sync::Arc::new(units));
        self
    }

    /// The wired pairing units; `None` when no declaration is wired.
    pub(crate) fn pairing_units(&self) -> Option<&hylla_checks::DeclaredUnits> {
        self.pairing_units.as_deref()
    }

    /// Wires the work graph the card tools read and write.
    #[must_use]
    pub fn with_work(mut self, work: hylla_work::WorkGraph) -> Self {
        self.work = Some(std::sync::Arc::new(work));
        self
    }

    /// Wires the declared size limits the orchestrator's board writes obey.
    #[must_use]
    pub fn with_work_limits(mut self, limits: hylla_work::WorkLimits) -> Self {
        self.work_limits = Some(limits);
        self
    }

    pub(crate) fn work_limits(&self) -> Option<&hylla_work::WorkLimits> {
        self.work_limits.as_ref()
    }

    /// Wires the declarations a board embedding model resolves from: the
    /// same cascade the serve opened its stores under, settings.db model rows
    /// included.
    #[must_use]
    pub fn with_board_cascade(mut self, cascade: hylla_config::Cascade) -> Self {
        self.board_cascade = Some(std::sync::Arc::new(cascade));
        self
    }

    pub(crate) fn board_cascade(&self) -> Option<&hylla_config::Cascade> {
        self.board_cascade.as_deref()
    }

    /// Records why this serve's own try to make the board's vector index
    /// failed. Until the index is made elsewhere, a meaning search then says
    /// it could not get ready, with this reason, instead of "getting ready".
    #[must_use]
    pub fn with_board_index_failure(mut self, refusal: &hylla_work::BoardSearchRefusal) -> Self {
        self.board_index_failed = Some(std::sync::Arc::new((
            hylla_work::IndexFailCause::of(refusal),
            refusal.to_string(),
        )));
        self
    }

    pub(crate) fn board_index_failure(&self) -> Option<&(hylla_work::IndexFailCause, String)> {
        self.board_index_failed.as_deref()
    }

    /// The settings.db rows left out of the board cascade because they could
    /// not be read, row key to reason, so a board model refused for a key one
    /// of them would have declared names that row.
    #[must_use]
    pub fn with_unreadable_declarations(
        mut self,
        unreadable: std::collections::BTreeMap<String, String>,
    ) -> Self {
        self.unreadable_declarations = std::sync::Arc::new(unreadable);
        self
    }

    pub(crate) fn unreadable_declarations(&self) -> &std::collections::BTreeMap<String, String> {
        &self.unreadable_declarations
    }

    /// Wires the declared sink questions to the developer are pushed to.
    #[must_use]
    pub fn with_notify(mut self, notify: hylla_config::NotifyConfig) -> Self {
        self.notify = Some(notify);
        self
    }

    pub(crate) fn notify(&self) -> Option<&hylla_config::NotifyConfig> {
        self.notify.as_ref()
    }

    /// Wires the desktop terminal this serve runs in, so each question it
    /// raises names it and the app can tell that terminal's wait is covered.
    #[must_use]
    pub fn with_terminal_identity(mut self, terminal: String) -> Self {
        self.terminal_identity = Some(terminal);
        self
    }

    pub(crate) fn terminal_identity(&self) -> Option<&str> {
        self.terminal_identity.as_deref()
    }

    /// Sends Apple push through `apns` instead of Apple's own hosts: a test
    /// points it at a stand-in at the network boundary.
    #[must_use]
    pub fn with_apns(mut self, apns: std::sync::Arc<hylla_notify::apns::ApnsSender>) -> Self {
        self.apns = apns;
        self
    }

    pub(crate) fn apns(&self) -> &hylla_notify::apns::ApnsSender {
        &self.apns
    }

    /// Wires the phone app a question push opens when tapped; `None`, the
    /// root declares none, sends pushes with no tap target.
    #[must_use]
    pub fn with_question_link(mut self, link: Option<hylla_settings::QuestionLink>) -> Self {
        self.question_link = link;
        self
    }

    pub(crate) fn question_link(&self) -> Option<&hylla_settings::QuestionLink> {
        self.question_link.as_ref()
    }

    /// Pins this serve to one card and author; every card call is checked
    /// against it, and orch-only tools refuse.
    #[must_use]
    pub fn with_card_pin(mut self, pin: tools::card::CardPin) -> Self {
        self.card_pin = Some(pin);
        self
    }

    /// Wires what `hylla_workflow_{run,resume}` drive declared workflows through.
    #[must_use]
    pub fn with_workflow_control(
        mut self,
        control: impl tools::workflow_run::WorkflowControl + 'static,
    ) -> Self {
        self.workflow_control = Some(std::sync::Arc::new(control));
        self
    }

    pub(crate) fn workflow_control(&self) -> Option<&dyn tools::workflow_run::WorkflowControl> {
        self.workflow_control.as_deref()
    }

    pub(crate) fn work_graph(&self) -> Option<&hylla_work::WorkGraph> {
        self.work.as_deref()
    }

    pub(crate) fn card_pin(&self) -> Option<&tools::card::CardPin> {
        self.card_pin.as_ref()
    }

    /// Declares the Claude Code channel capability and pushes answers to this
    /// session's questions from the wired work graph.
    #[must_use]
    pub fn with_board_channel(mut self, channel: board_channel::BoardChannel) -> Self {
        self.board_channel = Some(channel);
        self
    }

    /// Where sessions hold their board names.
    #[must_use]
    pub fn with_board_sessions_dir(mut self, dir: std::path::PathBuf) -> Self {
        self.board_sessions_dir = Some(dir);
        self
    }

    /// Pins this serve to one prompt profile, so every summary it serves
    /// grounding for is asked under the bodies filed under that profile.
    #[must_use]
    pub fn with_prompt_profile(mut self, profile: hylla_settings::ProfileName) -> Self {
        self.prompt_profile = Some(profile);
        self
    }

    pub(crate) fn prompt_profile(&self) -> Option<&hylla_settings::ProfileName> {
        self.prompt_profile.as_ref()
    }

    /// The node-type taxonomy over every layer this serve can see.
    ///
    /// The shipped declaration and the environment are read ONCE for this
    /// serve; the STORED layer is re-read here, so an operator's row is
    /// honoured on the next resolution. This runs once per NODE on the
    /// enrichment path.
    ///
    /// # Errors
    /// Propagates a layer that does not read.
    pub(crate) async fn prompt_taxonomy(
        &self,
    ) -> Result<prompt_profile::Taxonomy, prompt_profile::ProfileResolveError> {
        let declaration = match self.taxonomy_declaration.get() {
            Some(held) => held,
            None => {
                let read = prompt_profile::TaxonomyDeclaration::resolve()?;
                self.taxonomy_declaration.get_or_init(|| read)
            }
        };
        prompt_profile::Taxonomy::over(declaration, self.settings.as_ref()).await
    }

    /// Replays any GDD edit-session WAL intent a prior process left, keeping
    /// landed changes, undoing unfinished ones, and clearing the WAL. A no-op
    /// on a clean/empty home, so it is always safe to call once on startup.
    /// A path recovery left as found fails it with
    /// [`hylla_gdd::CoordinatorError::RecoverLeftPaths`], the only record of it.
    /// A replayed log that had to be kept comes back in the [`hylla_gdd::Recovery`]
    /// for the caller to show.
    pub fn recover_gdd(&self) -> Result<hylla_gdd::Recovery, hylla_gdd::CoordinatorError> {
        self.gdd.recover()
    }

    /// The shared GDD edit-session coordinator — one long-lived
    /// `bage::session::Session` whose per-file lock map serializes concurrent
    /// same-file edits across calls.
    pub(crate) fn gdd(&self) -> &hylla_gdd::Coordinator {
        &self.gdd
    }

    /// The scope binding this server enforces on every read/write/list.
    pub fn scope(&self) -> &ScopeBinding {
        &self.scope
    }

    /// The GDD/edit trust gate, if one is wired. `None` = fail-closed: GDD
    /// legs refuse as `Unknown`.
    pub(crate) fn trust(&self) -> Option<&TrustGate> {
        self.trust.as_ref()
    }

    /// The storage backend every tool method reads/writes through.
    pub fn storage(&self) -> &dyn hylla_storage::Storage {
        self.storage.as_ref()
    }

    /// Observe the host's key read in the background, even if no embedding tool is called.
    #[must_use]
    pub fn with_content_key_read(
        mut self,
        key: hylla_ingest::content_runtime::PendingContentKey,
        notice: impl Future<Output = ()> + Send + 'static,
    ) -> Self {
        use futures::FutureExt;
        let notice = notice.boxed().shared();
        tokio::spawn(notice.clone());
        self.key_ready = Some(ContentKeyReady { key, notice });
        self
    }

    /// The ONE resolved embedding declaration this server serves. Summary and
    /// content facets share it, so neither can drift to a second provider,
    /// model or width behind the other.
    ///
    /// # Errors
    /// [`EmbeddingUnavailable`] carrying the declaration's typed reason; every
    /// tool that needs an embedding asks here first, before it reads or writes.
    /// A search turns the refusal into a limited keyword answer instead.
    pub(crate) async fn content_embedding(
        &self,
    ) -> Result<&hylla_ingest::embedding::ContentEmbeddingRuntime, EmbeddingUnavailable> {
        if let Some(ready) = &self.key_ready {
            ready.notice.clone().await;
            ready
                .key
                .ready()
                .await
                .map_err(|cause| EmbeddingUnavailable(cause.into()))?;
        }
        self.content_embedding
            .as_ref()
            .map_err(|cause| EmbeddingUnavailable(std::sync::Arc::clone(cause)))
    }

    /// Why this server cannot embed, or `None` when it can: what a host
    /// reports at startup, before any tool is called.
    #[must_use]
    pub fn embedding_unavailable(&self) -> Option<&hylla_ingest::ContentRuntimeError> {
        self.content_embedding.as_ref().err().map(AsRef::as_ref)
    }

    /// An owned, `'static` clone of the storage handle — what
    /// [`hylla_ingest::IngestPipeline`] needs now that its build fan-out
    /// shares storage across `Send + 'static` `JoinSet` workers (a borrow
    /// cannot cross a spawned task boundary).
    pub(crate) fn storage_arc(&self) -> std::sync::Arc<dyn hylla_storage::Storage> {
        std::sync::Arc::clone(&self.storage)
    }
}

impl HyllaServer {
    /// Sums every `tools::*` submodule's own `#[tool_router]`-collected
    /// router (`ToolRouter` implements `std::ops::Add`) into the one router
    /// this crate dispatches through — the single point later build units
    /// extend by adding their own `+ Self::..._tool_router()` term here.
    ///
    /// The server reads it once, through [`Self::served_tool_router`], so
    /// `call_tool`, `list_tools` and the `#[tool_handler]` attribute below
    /// can never drift out of sync as sibling `tools::*` modules are added.
    fn combined_tool_router() -> rmcp::handler::server::router::tool::ToolRouter<Self> {
        #[cfg(test)]
        tests::ROUTER_BUILDS.with(|builds| builds.set(builds.get() + 1));
        let mut router = Self::search_tool_router()
            + Self::read_tool_router()
            + Self::analytics_tool_router()
            + Self::link_tool_router()
            + Self::query_tool_router()
            + Self::enrich_tool_router()
            + Self::concepts_tool_router()
            + Self::concept_flow_tool_router()
            + Self::skill_tool_router()
            + Self::gdd_tool_router()
            + Self::ingest_tool_router()
            + Self::audit_tool_router()
            + Self::settings_tool_router()
            + Self::settings_request_tool_router()
            + Self::admin_prompts_tool_router()
            + Self::admin_node_types_tool_router()
            + Self::admin_groups_tool_router()
            + Self::admin_artifact_types_tool_router()
            + Self::admin_workflows_tool_router()
            + Self::admin_harnesses_tool_router()
            + Self::admin_routes_tool_router()
            + Self::admin_agent_types_tool_router()
            + Self::admin_declared_runs_tool_router()
            + Self::admin_phone_link_tool_router()
            + Self::terminal_tool_router()
            + Self::card_tool_router()
            + Self::board_search_tool_router()
            + Self::board_embed_failed_tool_router()
            + Self::board_catchup_tool_router()
            + Self::board_delivery_tool_router()
            + Self::board_name_tool_router()
            + Self::workflow_run_tool_router();
        for route in router.map.values_mut() {
            let schema = input_schema::inline(&route.attr.input_schema).unwrap_or_else(|error| {
                panic!("invalid input schema for tool {}: {error}", route.attr.name)
            });
            route.attr.input_schema = std::sync::Arc::new(schema);
        }
        router
    }

    /// The one combined router every `tools/list`, `tools/call` and tool
    /// lookup reads. Its routes call static methods and hold no server state,
    /// so one build serves every server in the process; building it inlines
    /// every input schema, which costs more than the call it serves.
    fn served_tool_router() -> &'static rmcp::handler::server::router::tool::ToolRouter<Self> {
        static ROUTER: std::sync::LazyLock<
            rmcp::handler::server::router::tool::ToolRouter<HyllaServer>,
        > = std::sync::LazyLock::new(HyllaServer::combined_tool_router);
        &ROUTER
    }

    /// The live router's full tool set, filtered down to what this server's
    /// bound [`ScopeBinding`] allows — the actual logic `ServerHandler::
    /// list_tools` below wraps into a `ListToolsResult`. Factored out (sync,
    /// no `RequestContext`/`Peer` needed) so it's directly unit-testable:
    /// rmcp's `Peer<RoleServer>` constructor is crate-private, so a live
    /// `list_tools`/`call_tool` trait-method round trip isn't reachable from
    /// this crate's own tests (same constraint the existing stdio-round-trip
    /// note above already documents) — this is the part of that dispatch
    /// path that CAN be exercised directly, and is the part the tool-identity
    /// gate actually cares about (does a denied tool ever appear in the list).
    fn visible_router_tools(&self) -> Vec<rmcp::model::Tool> {
        self.visible_tools_in(Self::served_tool_router())
    }

    /// `router`'s tools as this server offers them.
    fn visible_tools_in(
        &self,
        router: &rmcp::handler::server::router::tool::ToolRouter<Self>,
    ) -> Vec<rmcp::model::Tool> {
        let scope = self.scope();
        // A card-pinned serve refuses every board-state write, so it is never
        // offered one.
        let card_pinned = self.card_pin().is_some();
        router
            .list_all()
            .into_iter()
            .filter(|tool| scope.allows_tool(tool.name.as_ref()))
            .filter(|tool| {
                !(card_pinned
                    && (tools::card::is_board_state_write(tool.name.as_ref())
                        || tools::card::is_queue_tool(tool.name.as_ref())))
            })
            .map(|mut tool| {
                if tools::settings_request::needs_approval(tool.name.as_ref()) {
                    let said = tool.description.as_deref().unwrap_or_default();
                    tool.description = Some(
                        format!("{said} {}", tools::settings_request::WAITS_FOR_APPROVAL).into(),
                    );
                }
                tool
            })
            .collect()
    }

    /// Gates then dispatches one call. Every refusal here is an `Err` the
    /// audit wrapper in `call_tool_recorded` records, so a refused call is never
    /// invisible to the audit stream.
    fn gate_and_dispatch(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> impl Future<Output = Result<rmcp::model::CallToolResult, rmcp::ErrorData>> + Send + '_
    {
        // Boxed, as `call_tool` is, for the same reason.
        Box::pin(self.gated_dispatch(request, context))
    }

    /// [`gate_and_dispatch`](Self::gate_and_dispatch), unboxed.
    async fn gated_dispatch(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResult, rmcp::ErrorData> {
        self.scope().check_tool(request.name.as_ref())?;
        if registry::find(request.name.as_ref())
            .is_some_and(|spec| spec.authority == AuthorityClass::Sm)
        {
            let board_write = tools::card::is_board_state_write(request.name.as_ref());
            let code = if board_write {
                tools::card::BOARD_WRITE_FORBIDDEN
            } else {
                "settings-admin-forbidden"
            };
            authority_gate::enforce_orch_only(
                request.name.as_ref(),
                self.scope().authority.as_ref(),
            )
            .map_err(|err| {
                let message = if board_write {
                    format!(
                        "`{}` is orchestrator-only; an agent cannot change a board card's place, pin, archive, text or look, or the board's columns or names",
                        request.name
                    )
                } else {
                    err.to_string()
                };
                rmcp::ErrorData::invalid_params(
                    message,
                    Some(serde_json::json!({ "hylla_error": code })),
                )
            })?;
            // A card pin marks an agent spawn even with no artifact tuple bound,
            // so it closes the orch-only family exactly as an authority pin does.
            if let Some(pin) = self.card_pin() {
                return Err(rmcp::ErrorData::invalid_params(
                    format!(
                        "`{}` is orchestrator-only; this serve is pinned to card `{}`",
                        request.name,
                        pin.card_id()
                    ),
                    Some(serde_json::json!({ "hylla_error": code })),
                ));
            }
        }
        // A settings write never reaches settings.db from here: it becomes a
        // request the person approves in the app.
        if tools::settings_request::needs_approval(request.name.as_ref()) {
            let call = hylla_work::SettingsCall {
                tool: request.name.to_string(),
                arguments: serde_json::Value::Object(request.arguments.unwrap_or_default()),
            };
            return self
                .ask_for_settings_change(vec![call], None, context)
                .await;
        }
        let board_read = board_reply::read_name(request.name.as_ref());
        let id = context.id.clone();
        let version = context.protocol_version();
        let tcc = rmcp::handler::server::tool::ToolCallContext::new(self, request, context);
        let mut result = Self::route_call(tcc).await?;
        if let Some(name) = board_read {
            // The client disconnects on a line over 16 MiB. A declared budget
            // can tighten that transport ceiling, never lift it.
            const MAX_FRAME: usize = 16 * 1024 * 1024;
            let policy = match &self.settings {
                Some(settings) => settings.board_reply().await.map_err(|e| {
                    rmcp::ErrorData::internal_error(
                        format!("cannot read the board reply budget: {e}"),
                        None,
                    )
                })?,
                None => None,
            };
            let limit = policy.map_or(MAX_FRAME, |p| p.max_wire_bytes.get().min(MAX_FRAME));
            board_reply::wire_shape(&mut result, version.as_ref());
            board_reply::check(name, &id, &result, limit)?;
        }
        Ok(result)
    }

    /// Runs one call through the router and takes its finished result
    /// ([`finished_answer`]).
    pub(crate) async fn route_call(
        tcc: rmcp::handler::server::tool::ToolCallContext<'_, Self>,
    ) -> Result<rmcp::model::CallToolResult, rmcp::ErrorData> {
        let name = tcc.name().to_string();
        finished_answer(&name, Self::served_tool_router().call(tcc).await?)
    }

    /// This server's live run id, starting the run on first use. The run is
    /// keyed to the pinned agent when a card pin names one, else to the
    /// initialized client's name, so a reader can find a session's stream
    /// without knowing the server-minted id — and whoever killed that agent can
    /// close the run the killed server could not.
    async fn live_run_id(
        &self,
        audit: &hylla_audit::AuditDb,
        context: &rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<String, rmcp::ErrorData> {
        let run_id = self
            .live_run
            .get_or_try_init(|| async {
                let client = context.peer.peer_info().ok_or_else(|| {
                    audit_write_failed("tool call arrived before client initialization")
                })?;
                let run_id = uuid::Uuid::new_v4().to_string();
                let agent_id = self.card_pin().map_or_else(
                    || client.client_info.name.clone(),
                    |pin| pin.agent_id().to_owned(),
                );
                audit
                    .start_live_run(&hylla_audit::LiveRunStart {
                        run_id: run_id.clone(),
                        workflow_id: None,
                        agent_id,
                        run_kind: "mcp-serve".to_owned(),
                        step_key: None,
                        harness: format!(
                            "{}/{}",
                            client.client_info.name, client.client_info.version
                        ),
                        model: String::new(),
                        started_ms: epoch_ms()?,
                    })
                    .await
                    .map_err(|err| audit_write_failed(&err.to_string()))?;
                Ok::<_, rmcp::ErrorData>(run_id)
            })
            .await?;
        Ok(run_id.clone())
    }
}

/// Current wall-clock time as epoch millis, the unit every audit timestamp uses.
fn epoch_ms() -> Result<i64, rmcp::ErrorData> {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| audit_write_failed(&err.to_string()))?;
    i64::try_from(elapsed.as_millis()).map_err(|err| audit_write_failed(&err.to_string()))
}

/// The `hylla_error` code of a tool that answered in more than one step.
pub const MULTI_STEP_ANSWER: &str = "tool-multi-step-answer";

/// A tool's finished result. Every Hylla tool answers in one step, so an answer that asks the
/// client for input or opens a task is a broken tool: it is refused under
/// [`MULTI_STEP_ANSWER`], never passed on as if it were the answer.
fn finished_answer(
    name: &str,
    response: rmcp::model::CallToolResponse,
) -> Result<rmcp::model::CallToolResult, rmcp::ErrorData> {
    match response {
        rmcp::model::CallToolResponse::Complete(result) => Ok(result),
        _ => Err(rmcp::ErrorData::internal_error(
            format!("`{name}` answered with a multi-step result; Hylla tools answer in one step"),
            Some(serde_json::json!({ "hylla_error": MULTI_STEP_ANSWER })),
        )),
    }
}

/// A call whose audit row cannot be written is refused rather than served
/// unrecorded: an unaudited call is exactly what the stream exists to exclude.
fn audit_write_failed(detail: &str) -> rmcp::ErrorData {
    rmcp::ErrorData::internal_error(
        format!("audit.db tool-call record failed: {detail}"),
        Some(serde_json::json!({ "hylla_error": "audit-write-failed" })),
    )
}

/// The argument key carrying a capability token. A token is a bearer credential and must not
/// reach disk.
const CAPABILITY_ARGUMENT: &str = "capability";

/// The arguments of `hylla_agent_launch` that `audit.db` keeps as sent, and only when each is
/// text. Every other key, the prompt and any misspelling of it among them, is kept as its length
/// and its hash alone.
const LAUNCH_ARGUMENTS_KEPT: &[&str] = &["type", "name", "folder", "space"];

/// The arguments as `audit.db` records them for a call to `tool`: a capability is recorded as
/// present and withheld, so the row still shows one was sent. A launch's prompt is never
/// recorded, nor is one asked for inside a settings request, which records its arguments before
/// it refuses them.
fn audited_arguments(
    tool: &str,
    arguments: Option<&rmcp::model::JsonObject>,
) -> Result<Option<rmcp::model::JsonObject>, rmcp::ErrorData> {
    let Some(arguments) = arguments else {
        return Ok(None);
    };
    let mut recorded = arguments.clone();
    if let Some(token) = recorded.get_mut(CAPABILITY_ARGUMENT) {
        *token = serde_json::json!({ "withheld": "capability" });
    }
    if tool == tools::terminal::LAUNCH_TOOL {
        withhold_launch_text(&mut recorded)?;
    } else if tool == tools::settings_request::REQUEST_TOOL
        && let Some(serde_json::Value::Array(calls)) = recorded.get_mut("calls")
    {
        for call in calls {
            if call.get("tool").and_then(serde_json::Value::as_str)
                != Some(tools::terminal::LAUNCH_TOOL)
            {
                continue;
            }
            match call.get_mut("arguments") {
                Some(serde_json::Value::Object(asked)) => withhold_launch_text(asked)?,
                Some(other) => *other = withheld("arguments", other)?,
                None => {}
            }
        }
    }
    Ok(Some(recorded))
}

/// Replaces every launch argument but the kept ones with [`withheld`].
fn withhold_launch_text(arguments: &mut rmcp::model::JsonObject) -> Result<(), rmcp::ErrorData> {
    for (key, value) in arguments.iter_mut() {
        let kept = LAUNCH_ARGUMENTS_KEPT.contains(&key.as_str())
            && matches!(
                value,
                serde_json::Value::String(_) | serde_json::Value::Null
            );
        if !kept {
            *value = withheld(key, value)?;
        }
    }
    Ok(())
}

/// What `audit.db` keeps of an argument it must not hold: its key, the byte length of its JSON
/// and that JSON's SHA-1, so two rows can still be matched without the text.
fn withheld(key: &str, value: &serde_json::Value) -> Result<serde_json::Value, rmcp::ErrorData> {
    let text = value.to_string();
    Ok(serde_json::json!({
        "withheld": key,
        "bytes": text.len(),
        "sha1": result_digest(text.as_bytes())?,
    }))
}

/// SHA-1 hex over the exact serialized result, `Ok` and `Err` alike, so a
/// reader can match a row to the bytes the client received.
fn result_digest(bytes: &[u8]) -> Result<String, rmcp::ErrorData> {
    let mut hasher = gix::hash::hasher(gix::hash::Kind::Sha1);
    hasher.update(bytes);
    hasher
        .try_finalize()
        .map(|id| id.to_string())
        .map_err(|err| audit_write_failed(&err.to_string()))
}

impl HyllaServer {
    /// [`call_tool`](rmcp::ServerHandler::call_tool), unboxed.
    async fn call_tool_recorded(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
        let Some(audit) = self.audit.as_ref() else {
            return self
                .gate_and_dispatch(request, context)
                .await
                .map(Into::into);
        };
        let started = std::time::Instant::now();
        let tool = request.name.to_string();
        let run_id = self.live_run_id(audit, &context).await?;
        let run_took = started.elapsed();
        let recorded = audited_arguments(request.name.as_ref(), request.arguments.as_ref())?;
        let args_json =
            serde_json::to_string(&recorded).map_err(|err| audit_write_failed(&err.to_string()))?;
        let pending = audit
            .start_live_tool_call(
                &run_id,
                &hylla_audit::LiveToolCallStart {
                    ts_ms: epoch_ms()?,
                    tool_name: request.name.to_string(),
                    args_json,
                },
            )
            .await
            .map_err(|err| audit_write_failed(&err.to_string()))?;
        let opened_took = started.elapsed();

        let outcome = self.gate_and_dispatch(request, context).await;
        let dispatched_took = started.elapsed();

        let (payload, is_error) = match &outcome {
            Ok(result) => (serde_json::to_vec(result), result.is_error == Some(true)),
            Err(error) => (serde_json::to_vec(error), true),
        };
        let payload = payload.map_err(|err| audit_write_failed(&err.to_string()))?;
        let result_bytes =
            i64::try_from(payload.len()).map_err(|err| audit_write_failed(&err.to_string()))?;
        audit
            .finish_live_tool_call(
                &run_id,
                pending.record.seq,
                &hylla_audit::LiveToolCallFinish {
                    result_digest: result_digest(&payload)?,
                    result_bytes,
                    is_error,
                },
            )
            .await
            .map_err(|err| audit_write_failed(&err.to_string()))?;
        let took = started.elapsed();
        if took >= SLOW_CALL {
            // Each mark is the time since the call began.
            tracing::warn!(
                tool,
                run_id = ?run_took,
                audit_opened = ?opened_took,
                dispatched = ?dispatched_took,
                audited = ?took,
                "a tool call was slow"
            );
        }
        outcome.map(Into::into)
    }
}

// `call_tool`/`list_tools` are hand-written below (rather than left to
// `#[tool_handler]`'s own default codegen) to close the tool-identity
// gate: rmcp-macros' generated defaults are bare
// `#router.call(tcc).await` / `Ok(ListToolsResult { tools: #router.list_all(), .. })`
// with no scope check at all — a client that already knows a denied wire
// name could call it directly even though it never appears in `tools/list`.
// `#[tool_handler]`'s own codegen checks `has_method(...)` and skips
// generating a method this impl block already defines by that name, so
// providing these here (instead of an empty `impl ... {}`) is enough to
// wire the gate in without fighting the macro.
//
// `name` is explicit because the macro's no-name fallback is
// `Implementation::from_build_env()`, whose `env!` expands inside rmcp's own
// source — so clients would see this server as `rmcp`/rmcp's version.
// `version` stays UNSET deliberately: omitting it makes the macro emit
// `env!("CARGO_PKG_VERSION")` into THIS crate, tracking the workspace version,
// where a literal would freeze at whatever was typed.
#[rmcp::tool_handler(router = Self::served_tool_router(), name = "hylla")]
impl rmcp::ServerHandler for HyllaServer {
    // Some clients probe every server regardless of its capabilities. Keep the empty
    // answers from before rmcp 3.11 without claiming support for these methods.
    async fn list_resources(
        &self,
        _: Option<rmcp::model::PaginatedRequestParams>,
        _: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::ListResourcesResult, rmcp::ErrorData> {
        Ok(rmcp::model::ListResourcesResult::default())
    }

    async fn list_resource_templates(
        &self,
        _: Option<rmcp::model::PaginatedRequestParams>,
        _: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::ListResourceTemplatesResult, rmcp::ErrorData> {
        Ok(rmcp::model::ListResourceTemplatesResult::default())
    }

    async fn list_prompts(
        &self,
        _: Option<rmcp::model::PaginatedRequestParams>,
        _: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::ListPromptsResult, rmcp::ErrorData> {
        Ok(rmcp::model::ListPromptsResult::default())
    }

    async fn complete(
        &self,
        _: rmcp::model::CompleteRequestParams,
        _: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CompleteResult, rmcp::ErrorData> {
        Ok(rmcp::model::CompleteResult::default())
    }

    /// The macro's `get_info` plus, only when a board channel is declared, the
    /// Claude Code channel capability and what its events mean. A client that
    /// never opted in would drop the events anyway; declaring it unasked is
    /// noise in every session.
    fn get_info(&self) -> rmcp::model::ServerConfig {
        let mut capabilities = rmcp::model::ServerCapabilities::builder()
            .enable_tools()
            .build();
        let info = |capabilities| {
            rmcp::model::ServerConfig::new(capabilities).with_server_info(
                rmcp::model::Implementation::new("hylla", env!("CARGO_PKG_VERSION")),
            )
        };
        let Some(channel) = &self.board_channel else {
            return info(capabilities);
        };
        // The channel's watcher says when the person's columns change, so
        // the tool list that names them is read again.
        if let Some(tools) = capabilities.tools.as_mut() {
            tools.list_changed = Some(true);
        }
        capabilities.experimental = Some(std::collections::BTreeMap::from([(
            board_channel::CHANNEL_CAPABILITY.to_owned(),
            rmcp::model::JsonObject::new(),
        )]));
        info(capabilities)
            .with_instructions(channel.instructions(self.scope().allows_tool("hylla_board_next")))
    }

    /// Only the revisions that start a session with `initialize`. The board name is recorded in
    /// that handshake and the audit run is keyed to the client it names, so a client on a later
    /// revision that skips it is refused (rmcp answers `unsupported protocol version`) instead of
    /// served unnamed.
    fn supported_protocol_versions(
        &self,
    ) -> std::borrow::Cow<'static, [rmcp::model::ProtocolVersion]> {
        std::borrow::Cow::Borrowed(rmcp::model::ProtocolVersion::known_up_to(
            &rmcp::model::ProtocolVersion::LATEST_WITH_INITIALIZE,
        ))
    }

    /// rmcp's own handshake, after recording this session's board name: only
    /// a client that asks to start a session gives a serve its name, so one
    /// that never starts is never offered as someone to send to. A
    /// card-pinned serve is reached on its card and takes no name; one with no
    /// `settings.db` has nowhere to record it.
    async fn initialize(
        &self,
        request: rmcp::model::InitializeRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::InitializeResult, rmcp::ErrorData> {
        if let (Some(channel), Some(settings)) = (&self.board_channel, &self.settings)
            && channel.card().is_none()
        {
            board_channel::bind_board_name(settings, channel.author())
                .await
                .map_err(|e| {
                    rmcp::ErrorData::internal_error(
                        format!(
                            "could not record the board name {:?}: {e}",
                            channel.author().as_str()
                        ),
                        None,
                    )
                })?;
        }
        context.peer.set_peer_info(request.clone());
        let mut info = self.get_info();
        // As rmcp does: the client's version when rmcp knows it.
        if rmcp::model::ProtocolVersion::KNOWN_VERSIONS.contains(&request.protocol_version) {
            info.protocol_version = request.protocol_version;
        }
        Ok(info)
    }

    /// Rejects a direct `tools/call` for a wire name [`ScopeBinding`] denies
    /// BEFORE it ever reaches a `#[tool]` method body — the per-call half of
    /// the "disallowed tools never appear in `tools/list`" gate.
    /// Advertising a tool nowhere near a caller (via `list_tools` below) is
    /// necessary but not sufficient: a caller that already has the wire name
    /// (from documentation, a prior session, guessing) must still be turned
    /// away here.
    ///
    /// With an `audit.db` wired, the call is recorded Pending BEFORE any gate
    /// runs and finished with the exact outcome after, so refusals land in the
    /// stream too.
    fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> impl Future<Output = Result<rmcp::model::CallToolResponse, rmcp::ErrorData>>
    + rmcp::service::MaybeSendFuture
    + '_ {
        // Boxed, so rmcp's request loop holds a pointer rather than copies of a call's whole
        // state: in a debug build those copies pass a 2 MiB worker stack.
        Box::pin(self.call_tool_recorded(request, context))
    }

    /// Filters the router's full tool set down to the ones this server's
    /// bound [`ScopeBinding`] allows — mirrors
    /// [`view::visible_tools`]'s registry-driven filter, but this is the
    /// path an actual MCP client's `tools/list` request goes through (the
    /// registry-driven view is generated docs + a unit-testable pure
    /// function, not itself wired into the live server).
    async fn list_tools(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        _context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::ListToolsResult, rmcp::ErrorData> {
        let mut tools = self.visible_router_tools();
        self.advertise_board_search_modes(&mut tools).await;
        // With no settings.db there are no declared columns to say.
        if let Some(settings) = &self.settings {
            let columns = hylla_work::board_columns(settings).await.map_err(|e| {
                rmcp::ErrorData::internal_error(
                    format!("could not read the board's columns for the tool list: {e}"),
                    None,
                )
            })?;
            board_columns::advertise(&mut tools, columns.list());
        }
        Ok(rmcp::model::ListToolsResult::with_all_items(tools))
    }
}

/// A call or board read that takes this long is logged with where its time
/// went: a board read is milliseconds, so a second is a wait, never work.
pub(crate) const SLOW_CALL: std::time::Duration = std::time::Duration::from_secs(1);

/// Errors serving [`HyllaServer`] over stdio: initialization can fail
/// before the connection is even established, and the service task itself
/// can fail to join after the transport closes — both are real, distinct
/// failure modes a caller may want to branch on, so neither is flattened
/// into the other.
///
/// A person reads the line a failed serve leaves, so a variant a person can
/// meet names its cause once, in plain words, and the way back. Such a cause
/// is held, not chained: the CLI prints a chained cause again after the line.
#[derive(Debug, thiserror::Error)]
pub enum ServeStdioError {
    /// The MCP initialize handshake failed: the client left or spoke out of
    /// turn, or the start could not be answered. No session exists yet, so the
    /// way back is to start the server again.
    #[error(
        "mcp stdio server could not start a session: {}; the serve ends, so start it again \
         (/mcp)",
        plain_start(.0)
    )]
    Initialize(Box<rmcp::service::ServerInitializeError>),
    /// A task of the session panicked or was cancelled after a successful
    /// handshake. A panic's own report already names its message and place on
    /// stderr, so the line names only what happened.
    #[error(
        "mcp stdio server task failed: {}; the serve ends so the session can reconnect (/mcp)",
        plain_join(.0)
    )]
    Join(tokio::task::JoinError),
    /// The declared board channel could not start or stopped with an error.
    #[error(transparent)]
    BoardChannel(#[from] board_channel::BoardChannelError),
    /// The board channel stopped while the session still served tools. A session left with its
    /// tools and no channel waits for board items that never come, so the serve ends instead and
    /// the client can start it again.
    #[error(
        "the board channel stopped while the session still ran; the serve ends so the session can \
         reconnect (/mcp)"
    )]
    ChannelStopped,
    /// The service loop ended for a reason other than its transport closing.
    #[error("mcp stdio server stopped without its client leaving: {reason}")]
    Stopped {
        /// rmcp's quit reason, as it prints.
        reason: String,
    },
    /// The session ended but its `audit.db` run could not be closed. The line says what the run
    /// is left as, by its cause: still open, closed elsewhere or missing when `hylla-audit` judged
    /// the run's state, and otherwise only that nothing was written. The session is gone either
    /// way, so the way back is the session's own. The cause is held, not chained: this line is
    /// also the serve's log record when the session failed too, and a log record prints no chain.
    #[error(
        "could not close audit run {run_id} as `{outcome}`: {}, and the serve ends so the \
         session can reconnect (/mcp)",
        close_failure(.cause)
    )]
    AuditClose {
        /// The live run the session opened.
        run_id: String,
        /// The outcome it should have been closed with.
        outcome: String,
        /// Why the close failed.
        cause: hylla_audit::AuditError,
    },
    /// The clock gave no end time to close the session's audit run with. `audit.db` was not
    /// asked to close it, so the line claims nothing about the run.
    #[error(
        "could not close audit run {run_id}: the clock gave no end time ({detail}); nothing was \
         written to audit.db, and the serve ends so the session can reconnect (/mcp)"
    )]
    AuditCloseClock {
        /// The live run the session opened.
        run_id: String,
        /// The clock's failure.
        detail: String,
    },
}

impl From<tokio::task::JoinError> for ServeStdioError {
    fn from(error: tokio::task::JoinError) -> Self {
        Self::Join(error)
    }
}

/// Why the handshake failed, in words a person reads. rmcp's own text dumps the client's message
/// as Rust data and names the transport's Rust types.
fn plain_start(error: &rmcp::service::ServerInitializeError) -> String {
    use rmcp::service::ServerInitializeError as Start;
    match error {
        Start::ConnectionClosed(_) => {
            "the client closed the connection before it asked to start".to_owned()
        }
        Start::ExpectedInitializeRequest(_) => {
            "the client's first message did not ask to start a session".to_owned()
        }
        Start::UnexpectedInitializeResponse(_) => {
            "the serve answered the start with something other than a session".to_owned()
        }
        Start::InitializeFailed(refused) => {
            format!(
                "the serve refused the start: {}",
                board_channel::one_line(&refused.message)
            )
        }
        Start::TransportError { error, .. } => format!(
            "the answer to the client could not be written: {}",
            board_channel::write_cause(&*error.error)
        ),
        Start::Cancelled => "the start was cancelled".to_owned(),
        // rmcp marks the error non-exhaustive: a cause it adds later keeps its own words.
        other => board_channel::one_line(other),
    }
}

/// What the line says when the close failed before `hylla-audit` read what the run is. The close
/// is one transaction, so nothing of it was stored, and nothing more about the run is known.
const NOTHING_WRITTEN: &str = "nothing was written to audit.db";

/// Why a run did not close and what it is left as, in words that do not name the run again: the
/// line names it once already. A cause found after `hylla-audit` judged the run's state says what
/// the row is; any other says only that nothing was written.
fn close_failure(cause: &hylla_audit::AuditError) -> String {
    use hylla_audit::AuditError as A;
    let nothing_written = |why: String| format!("{why}; {NOTHING_WRITTEN}");
    match cause {
        A::RunNotFound { .. } => "it is missing from audit.db".to_owned(),
        A::RunNotRunning { .. } => {
            "it is not running: it was closed elsewhere in audit.db".to_owned()
        }
        A::PendingToolCalls { count, .. } => {
            format!("it has {count} pending tool call(s); it stays open in audit.db")
        }
        // The end time is checked against the start before the run's state is read.
        A::InvalidRunCompletion { reason, .. } => nothing_written(format!(
            "its close was refused: {}",
            board_channel::one_line(reason)
        )),
        // A malformed row is neither open nor closed; its own words follow the run's id, which
        // the line has named already.
        A::CorruptRow {
            run_id: Some(_),
            detail,
        } => nothing_written(format!(
            "its row in audit.db is malformed: it {}",
            board_channel::one_line(detail)
        )),
        A::CorruptRow {
            run_id: None,
            detail,
        } => nothing_written(format!(
            "a row in audit.db is malformed: {}",
            board_channel::one_line(detail)
        )),
        // A time with no stored form, a driver failure or a lock that outlasts the declared
        // wait can each come before the run is read, and the rest never come from a close.
        // Each is listed, so a new cause is judged here before it can claim anything.
        A::UnsupportedSchemaVersion { .. }
        | A::NotWriteAhead { .. }
        | A::EmptyRunId
        | A::PaddedRunId { .. }
        | A::WorkflowAuditExists { .. }
        | A::RunAlreadyExists { .. }
        | A::ToolCallNotFound { .. }
        | A::ToolCallNotPending { .. }
        | A::SequenceExhausted { .. }
        | A::InvalidToolCallCompletion { .. }
        | A::PromoteContainsPendingState { .. }
        | A::Time(_)
        | A::PromoteDivergence { .. }
        | A::PctOutOfRange { .. }
        | A::EmptyAdmissionScope { .. }
        | A::EmptyWorkflowId
        | A::Backend(_)
        | A::LockContended { .. }
        | A::BlankModelCallField { .. }
        | A::InvalidModelCall { .. }
        | A::ModelCallNotFound { .. }
        | A::ModelCallDivergence { .. }
        | A::InvalidModelCallRetention { .. } => nothing_written(board_channel::one_line(cause)),
    }
}

/// What happened to a session task, in words a person reads.
fn plain_join(error: &tokio::task::JoinError) -> &'static str {
    if error.is_panic() {
        "a session task panicked; its report is above"
    } else {
        "a session task was cancelled"
    }
}

/// The live run's outcome when its session ends on the client closing the pipe.
const SESSION_EXITED: &str = "exited";
/// The live run's outcome when its session ends on an error.
const SESSION_FAILED: &str = "failed";
/// xxHash64 of the empty byte string. A live session keeps no transcript file: its stream is its
/// own `tool_calls` rows.
const NO_TRANSCRIPT_XXH64: &str = "ef46db3751d8e999";

/// Serves `server` over stdio (`transport-io`) until the client disconnects
/// (stdin EOF) or the service task ends.
///
/// This is the minimal compiling shape verified live against
/// docs.rs/rmcp/2.1.0 and the `modelcontextprotocol/rust-sdk` README
/// (`.serve(stdio()).await?; service.waiting().await?;`) — a stdio MCP
/// server's natural cancellation point is EOF on stdin (the client closing
/// the pipe), which `waiting()` already observes; an explicit
/// `CancellationToken` seam belongs to the CLI bin (`hylla serve`, a later
/// build unit) that owns process-level signal handling, not this library
/// function.
///
/// A declared board channel counts nothing as seen when it starts, so an item
/// written while the client connects is still pushed.
///
/// However the session ends, a live `audit.db` run it opened is closed with
/// that ending — never left reading as running.
pub async fn serve_stdio(server: HyllaServer) -> Result<(), ServeStdioError> {
    serve_with_audit(server, serve_session).await
}

async fn serve_with_audit(
    server: HyllaServer,
    serve: impl AsyncFnOnce(HyllaServer) -> Result<(), ServeStdioError>,
) -> Result<(), ServeStdioError> {
    let audit = server.audit.clone();
    let live_run = std::sync::Arc::clone(&server.live_run);
    let served = serve(server).await;
    finish_session(
        served,
        async |clean| match (audit, live_run.get()) {
            (Some(audit), Some(run_id)) => close_live_run(&audit, run_id, clean).await,
            _ => Ok(()),
        },
        |closed| tracing::error!("{closed}"),
    )
    .await
}

async fn finish_session(
    served: Result<(), ServeStdioError>,
    close: impl AsyncFnOnce(bool) -> Result<(), ServeStdioError>,
    report: impl FnOnce(&ServeStdioError),
) -> Result<(), ServeStdioError> {
    let closed = close(served.is_ok()).await;
    match (served, closed) {
        // Two failures, so two lines: the run's here, the session's where the caller prints it.
        (Err(served), Err(closed)) => {
            report(&closed);
            Err(served)
        }
        (Err(served), Ok(())) => Err(served),
        (Ok(()), closed) => closed,
    }
}

async fn close_live_run(
    audit: &hylla_audit::AuditDb,
    run_id: &str,
    clean: bool,
) -> Result<(), ServeStdioError> {
    let outcome = if clean {
        SESSION_EXITED
    } else {
        SESSION_FAILED
    };
    let failed = |cause| ServeStdioError::AuditClose {
        run_id: run_id.to_owned(),
        outcome: outcome.to_owned(),
        cause,
    };
    let ended_ms = epoch_ms().map_err(|err| ServeStdioError::AuditCloseClock {
        run_id: run_id.to_owned(),
        detail: err.message.to_string(),
    })?;
    audit
        .finish_live_run(
            run_id,
            &hylla_audit::LiveRunFinish {
                ended_ms,
                outcome: outcome.to_owned(),
                usage_json: "{}".to_owned(),
                transcript_xxh64: NO_TRANSCRIPT_XXH64.to_owned(),
            },
        )
        .await
        .map(|_| ())
        .map_err(failed)
}

fn session_watcher(
    server: &HyllaServer,
) -> Result<Option<board_channel::Watcher>, ServeStdioError> {
    let watcher = match (&server.board_channel, &server.work) {
        (None, _) => None,
        (Some(_), None) => return Err(board_channel::BoardChannelError::NoWorkGraph.into()),
        (Some(channel), Some(work)) => Some(board_channel::Watcher::start(
            channel.clone(),
            std::sync::Arc::clone(work),
            server.settings.clone(),
        )),
    };
    Ok(watcher)
}

async fn serve_session(server: HyllaServer) -> Result<(), ServeStdioError> {
    use rmcp::ServiceExt as _;

    let watcher = session_watcher(&server)?;
    let running = server
        .serve(rmcp::transport::io::stdio())
        .await
        .map_err(|start| ServeStdioError::Initialize(Box::new(start)))?;
    let Some(watcher) = watcher else {
        return session_ended(running.waiting().await?);
    };
    let watch = watcher.run(running.peer().clone());
    supervise(running, watch).await
}

/// Serves until the session ends, with `watch` delivering its board channel alongside. A session
/// never outlives its channel: one left with its tools and no channel would wait for board items
/// that never come.
async fn supervise<W>(
    running: rmcp::service::RunningService<rmcp::RoleServer, HyllaServer>,
    watch: W,
) -> Result<(), ServeStdioError>
where
    W: std::future::Future<Output = Result<(), board_channel::BoardChannelError>> + Send + 'static,
{
    let stop = running.cancellation_token();
    let mut watch = tokio::spawn(watch);
    let served = running.waiting();
    tokio::pin!(served);
    tokio::select! {
        done = &mut served => {
            watch.abort();
            session_ended(done?)
        }
        stopped = &mut watch => {
            stopped??;
            // The watcher saw its transport closed. A loop that had already ended keeps the reason
            // it ended with; only one still serving ends as cancelled here.
            stop.cancel();
            match served.await? {
                rmcp::service::QuitReason::Cancelled => Err(ServeStdioError::ChannelStopped),
                ended => session_ended(ended),
            }
        }
    }
}

/// A closed transport is the session's normal end; nothing else ends it cleanly.
fn session_ended(reason: rmcp::service::QuitReason) -> Result<(), ServeStdioError> {
    match reason {
        rmcp::service::QuitReason::Closed => Ok(()),
        rmcp::service::QuitReason::JoinError(source) => Err(ServeStdioError::Join(source)),
        other => Err(ServeStdioError::Stopped {
            reason: format!("{other:?}"),
        }),
    }
}

#[cfg(test)]
mod tests_input_schema;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_storage_sqlite::SqliteStorage;

    use super::*;

    /// A real (not mocked) in-memory storage fixture — the fast, no-Docker
    /// tier `hylla-storage-sqlite` is built for, used here only to give `HyllaServer`
    /// a real `Arc<dyn Storage>` to hold.
    async fn test_storage() -> Arc<dyn hylla_storage::Storage> {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        Arc::new(storage)
    }

    thread_local! {
        /// How many times this thread built the combined router.
        pub(super) static ROUTER_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Every `tools/list` and `tools/call` reads one router built once per
    /// process, and it lists what a fresh build lists, byte for byte. The
    /// count is per thread, so a sibling test building its own router does not
    /// move it; this thread may build none if another one built it first.
    #[tokio::test]
    async fn the_served_router_is_built_once_and_lists_what_a_fresh_build_lists() {
        let mut binding = ScopeBinding::unrestricted();
        binding.tools_deny = std::collections::HashSet::from([String::from("hylla_board_next")]);
        let servers = [
            HyllaServer::new(ScopeBinding::unrestricted(), test_storage().await),
            HyllaServer::new(binding, test_storage().await),
        ];
        let before = ROUTER_BUILDS.with(std::cell::Cell::get);
        let served: Vec<String> = (0..3)
            .flat_map(|_| servers.iter().map(HyllaServer::visible_router_tools))
            .map(|tools| serde_json::to_string(&tools).expect("tools serialize"))
            .collect();
        let builds = ROUTER_BUILDS.with(std::cell::Cell::get) - before;
        assert!(
            builds <= 1,
            "six tool lists built the router {builds} times"
        );

        let fresh = HyllaServer::combined_tool_router();
        for (served, server) in served.iter().zip(servers.iter().cycle()) {
            let built =
                serde_json::to_string(&server.visible_tools_in(&fresh)).expect("tools serialize");
            assert_eq!(served, &built, "the served list differs from a fresh build");
        }
        assert!(
            !served[1].contains("\"hylla_board_next\""),
            "the scoped server still lists its denied tool"
        );
    }

    /// The serve offers only revisions that start with `initialize`: the newest such one is
    /// offered, and no revision that skips the handshake is.
    #[tokio::test]
    async fn every_offered_protocol_revision_starts_with_initialize() {
        use rmcp::ServerHandler as _;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), test_storage().await);
        let offered = server.supported_protocol_versions();
        assert!(
            offered.contains(&rmcp::model::ProtocolVersion::LATEST_WITH_INITIALIZE),
            "{offered:?}"
        );
        assert!(
            offered
                .iter()
                .all(rmcp::model::ProtocolVersion::has_initialize),
            "{offered:?}"
        );
        assert!(
            !offered.contains(&rmcp::model::ProtocolVersion::NO_INITIALIZE),
            "{offered:?}"
        );
    }

    #[tokio::test]
    async fn ephemeral_wal_lives_until_the_last_server_clone_drops() {
        let server = HyllaServer::new(ScopeBinding::unrestricted(), test_storage().await);
        let wal = server
            .ephemeral_wal
            .as_ref()
            .expect("owned WAL")
            .path()
            .to_path_buf();
        let clone = server.clone();
        std::fs::write(wal.join("owned-probe"), b"probe").expect("write inside WAL");
        drop(server);
        assert!(wal.join("owned-probe").is_file());
        clone.recover_gdd().expect("live coordinator");
        drop(clone);
        assert!(!wal.exists(), "leaked WAL: {}", wal.display());
    }

    #[tokio::test]
    async fn ephemeral_wal_is_removed_on_error_and_unwind() {
        let storage = test_storage().await;
        let mut wal = std::path::PathBuf::new();
        let failed: Result<(), &str> = (|| {
            let server = HyllaServer::new(ScopeBinding::unrestricted(), storage.clone());
            wal = server
                .ephemeral_wal
                .as_ref()
                .expect("owned WAL")
                .path()
                .to_path_buf();
            std::fs::write(wal.join("owned-probe"), b"probe").expect("write inside WAL");
            Err("operation failed")?;
            Ok(())
        })();
        assert_eq!(failed, Err("operation failed"));
        assert!(!wal.exists(), "leaked WAL: {}", wal.display());
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let server = HyllaServer::new(ScopeBinding::unrestricted(), storage);
            wal = server
                .ephemeral_wal
                .as_ref()
                .expect("owned WAL")
                .path()
                .to_path_buf();
            std::fs::write(wal.join("owned-probe"), b"probe").expect("write inside WAL");
            panic!("operation panicked");
        }));
        assert!(panicked.is_err());
        assert!(!wal.exists(), "leaked WAL: {}", wal.display());
    }

    /// A session's live run is closed with how the session ended: `exited` on a clean end,
    /// `failed` on an error — and a run still holding a pending call refuses loudly rather than
    /// losing that call.
    #[tokio::test]
    async fn a_live_run_closes_with_the_sessions_real_ending() {
        let audit = hylla_audit::AuditDb::open_in_memory().await.expect("audit");
        for (run_id, clean, expected) in [("clean", true, "exited"), ("broken", false, "failed")] {
            audit
                .start_live_run(&hylla_audit::LiveRunStart {
                    run_id: run_id.to_owned(),
                    workflow_id: None,
                    agent_id: "client".to_owned(),
                    run_kind: "mcp-serve".to_owned(),
                    step_key: None,
                    harness: "client/0".to_owned(),
                    model: String::new(),
                    started_ms: 1,
                })
                .await
                .expect("start");
            close_live_run(&audit, run_id, clean).await.expect("close");
            let run = audit
                .runs_by_agent("client", None)
                .await
                .expect("runs")
                .items
                .into_iter()
                .find(|r| r.run_id == run_id)
                .expect("row");
            assert_eq!(run.outcome, expected);
            assert!(run.ended_ms.is_some());
        }

        audit
            .start_live_run(&hylla_audit::LiveRunStart {
                run_id: "mid-call".to_owned(),
                workflow_id: None,
                agent_id: "client".to_owned(),
                run_kind: "mcp-serve".to_owned(),
                step_key: None,
                harness: "client/0".to_owned(),
                model: String::new(),
                started_ms: 1,
            })
            .await
            .expect("start");
        audit
            .start_live_tool_call(
                "mid-call",
                &hylla_audit::LiveToolCallStart {
                    ts_ms: 2,
                    tool_name: "t".to_owned(),
                    args_json: "{}".to_owned(),
                },
            )
            .await
            .expect("pending call");
        assert!(matches!(
            close_live_run(&audit, "mid-call", true).await,
            Err(ServeStdioError::AuditClose { .. })
        ));
    }

    /// Compile-time proof `HyllaServer` actually implements `ServerHandler`
    /// — the load-bearing claim of "mcp-skeleton" (`#[tool_router]`/
    /// `#[tool_handler]` wiring compiles and produces a usable handler).
    /// A live stdio/JSON-RPC round trip isn't exercised here: rmcp's
    /// in-memory `(AsyncRead, AsyncWrite)` transport requires the
    /// `transport-async-rw` feature, which is not enabled in the workspace
    /// pin (`features = ["server", "transport-io"]`) — the crate builder
    /// may not add features, so that tier is out of reach for this unit and
    /// is left to a real stdio subprocess test in the `hylla-cli` build
    /// unit (which owns the actual `hylla serve` binary).
    fn _assert_server_handler<T: rmcp::ServerHandler>() {}
    const _: fn() = _assert_server_handler::<HyllaServer>;

    /// The coordinate this server's taxonomy resolves `code.function_item` to.
    async fn resolved_key(server: &HyllaServer) -> String {
        server
            .prompt_taxonomy()
            .await
            .expect("the taxonomy resolves")
            .required_coordinate_for_kind("code.function_item", "summarize")
            .expect("declared")
            .expect("a function is summarized")
            .0
    }

    /// THE STORED LAYER IS READ EVERY TIME, though the shipped declaration and
    /// the environment are held for the serve: a row written after the first
    /// resolution reaches the next one, with no restart.
    #[tokio::test]
    async fn a_stored_row_written_while_the_serve_runs_reaches_the_next_resolution() {
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), test_storage().await)
            .with_settings(settings.clone());
        let shipped = resolved_key(&server).await;
        assert_ne!(shipped, "code.from_store", "the control must differ");

        settings
            .prompt_node_type_upsert(
                "code.function_item",
                &hylla_config::NodeType {
                    semantic: "function".to_owned(),
                    required: vec![hylla_config::RequiredPrompt {
                        action: "summarize".to_owned(),
                        key: "code.from_store".to_owned(),
                    }],
                },
            )
            .await
            .expect("write the stored row");
        assert_eq!(
            resolved_key(&server).await,
            "code.from_store",
            "a stored row written while the serve ran was not honoured"
        );
    }

    /// THE PER-NODE BODY LOOKUP READS NO PROFILE REGISTRY. The caller already
    /// holds a normalized `ProfileName` — the artifact's recorded pin or the
    /// serve's — so re-parsing it and re-reading `prompt_groups` spent a parse
    /// and a query per node to re-derive what the caller handed in.
    ///
    /// COUNTED: five bodies served under a profile the registry does not list at
    /// all. Before this change all five refused `MissingGroup`.
    /// `prompt_templates` carries no foreign key to `prompt_groups`
    /// (`migrate.rs`), so a body under an unlisted group is a real row.
    ///
    /// THE CONTROL is the INGEST gate over that same unlisted group, which must
    /// still refuse: the registry check belongs there, once per run, and taking
    /// it off the per-node path must not delete it.
    #[tokio::test]
    async fn the_per_node_body_lookup_reads_no_profile_registry() {
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        let group = hylla_settings::ProfileName::parse("math-books").expect("usable name");
        let taxonomy = prompt_profile::Taxonomy::shipped().expect("the shipped taxonomy reads");
        let key = taxonomy
            .required_coordinate_for_kind("code.function_item", "summarize")
            .expect("declared")
            .expect("a function is summarized");
        // A write lands only in a component that exists, so the body is written
        // over a shipped layer that holds `math-books` with no row: the group
        // exists for the write and stays UNLISTED in `prompt_groups`.
        let beneath = [hylla_settings::ComponentSeed {
            name: group.clone(),
            description: hylla_settings::Description::parse("math").expect("description"),
            bodies: Vec::new(),
        }];
        settings
            .prompt_upsert(&beneath, &group, &key.0, &key.1, "summarize it.")
            .await
            .expect("write the body");

        let body = || async {
            prompt_profile::resolve_node_body(
                &taxonomy,
                &settings,
                &group,
                "code.function_item",
                prompt_profile::SUMMARIZE_ACTION,
            )
            .await
        };
        assert!(
            settings.group_get(&group).await.is_err(),
            "the fixture must leave the group UNLISTED, or the count proves nothing"
        );
        let mut served = 0;
        for _ in 0..5 {
            if matches!(body().await, Ok(Some(_))) {
                served += 1;
            }
        }
        assert_eq!(served, 5, "the per-node lookup still reads the registry");

        let gate = prompt_profile::resolve_declared_profile(&settings, group.as_str()).await;
        assert!(
            matches!(
                gate,
                Err(prompt_profile::ProfileResolveError::MissingGroup { .. })
            ),
            "the INGEST gate stopped refusing an undeclared profile: {gate:?}"
        );
    }

    /// Model identity of [`caller_runtime`], distinct from every other declared
    /// model in this crate's fixtures.
    const CALLER_MODEL: &str = "caller-supplied-embedding-model";

    /// Width of [`caller_runtime`], distinct from the crate fixture's.
    const CALLER_DIMENSION: u32 = 3;

    /// A runtime differing from [`crate::testing::content_embedding_runtime`] in
    /// EVERY value the argument-identity test reads: Hylla's own client, its
    /// own model, width and vector. Minting the expectation from the same
    /// constructor the code under test could itself call would leave a
    /// parameter-ignoring `with_gdd_wal` green; this one cannot be produced by
    /// any constructor `with_gdd_wal` has access to.
    fn caller_runtime() -> hylla_ingest::embedding::ContentEmbeddingRuntime {
        crate::testing::loopback_runtime(
            CALLER_MODEL,
            std::num::NonZeroU32::new(CALLER_DIMENSION).expect("nonzero caller dimension"),
        )
        .0
    }

    /// The runtime the CALLER passed is the one the server holds, and it is
    /// LIVE: it embeds at its declared width. A field populated with anything
    /// other than the argument — including one freshly minted from this crate's
    /// own fixture — would let an ingest run against a declaration nobody made.
    #[tokio::test]
    async fn with_gdd_wal_holds_the_live_runtime_it_was_given() {
        let declared = caller_runtime();
        assert_ne!(
            declared.model(),
            crate::testing::content_embedding_runtime().model(),
            "the passed runtime must be distinguishable from a freshly minted one"
        );
        let server = HyllaServer::with_gdd_wal(
            ScopeBinding::unrestricted(),
            test_storage().await,
            std::env::temp_dir().join(format!("hylla-gdd-wal-{}", uuid::Uuid::new_v4())),
            Ok(declared.clone()),
        );

        let held = server
            .content_embedding()
            .await
            .expect("a resolved runtime");
        assert!(server.embedding_unavailable().is_none());
        assert_eq!(held.model(), CALLER_MODEL);
        assert_eq!(held.dimension().get(), CALLER_DIMENSION);
        let vectors = held
            .embedder()
            .embed(&["alpha"])
            .await
            .expect("the held runtime embeds");
        assert_eq!(
            vectors,
            vec![vec![
                crate::testing::LOOPBACK_COMPONENT;
                CALLER_DIMENSION as usize
            ]]
        );
        assert_ne!(
            vectors[0],
            crate::testing::expected_vector(),
            "the held vector must be distinguishable from the crate fixture's"
        );
    }

    /// A variable no test environment sets, so the refusal names it alone.
    const ABSENT_KEY: &str = "HYLLA_MCP_TEST_ABSENT_EMBED_KEY";

    async fn unembeddable() -> HyllaServer {
        HyllaServer::with_gdd_wal(
            ScopeBinding::unrestricted(),
            test_storage().await,
            std::env::temp_dir().join(format!("hylla-gdd-wal-{}", uuid::Uuid::new_v4())),
            Err(hylla_ingest::ContentRuntimeError::ApiKeyEnvVarUnset {
                algo: hylla_ingest::EMBED_CONTENT_ALGO.to_owned(),
                var: ABSENT_KEY.to_owned(),
                looked_in: hylla_config::login_shell::LOOKED_IN_THIS_PROCESS,
            }),
        )
    }

    /// A declaration that did not resolve still builds a server, and the
    /// server can say why it cannot embed before any tool is called.
    #[tokio::test]
    async fn a_server_that_cannot_embed_still_builds_and_says_why() {
        let server = unembeddable().await;
        let why = server.embedding_unavailable().expect("the cause is held");
        assert!(why.explain().contains(ABSENT_KEY), "{}", why.explain());
        let refusal = server
            .content_embedding()
            .await
            .expect_err("no runtime to hand out");
        assert!(refusal.to_string().contains(ABSENT_KEY), "{refusal}");
    }

    /// The wire refusal is the caller's, tagged, names the variable, and is
    /// one short line: it rides an MCP reply and the phone link unchanged.
    #[tokio::test]
    async fn the_refusal_is_one_short_tagged_line_naming_the_variable() {
        let server = unembeddable().await;
        let data = server
            .content_embedding()
            .await
            .expect_err("refused")
            .error_data();
        assert_eq!(data.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(
            data.data.as_ref().expect("tagged")["hylla_error"],
            serde_json::json!("embedding-unavailable")
        );
        assert_eq!(
            data.data.as_ref().expect("tagged")["reason"],
            serde_json::json!("api-key-env-var-unset"),
            "the typed cause is named beside the tag"
        );
        assert!(data.message.contains(ABSENT_KEY), "{}", data.message);
        assert!(!data.message.contains('\n'), "{}", data.message);
        let wire = serde_json::to_vec(&data).expect("serializes");
        assert!(wire.len() < 1024, "{} bytes: {}", wire.len(), data.message);
    }

    /// An embeddings ingest on a server that cannot embed refuses before it
    /// reads the repository; a structural one is not refused for embeddings.
    #[tokio::test]
    async fn an_embeddings_ingest_refuses_and_a_structural_one_does_not() {
        let server = unembeddable().await;
        let params = |mode: &str| -> crate::tools::ingest::IngestParams {
            serde_json::from_value(serde_json::json!({
                "repo": "/nonexistent/hylla-mcp-unembeddable",
                "artifact_id": "github.com/hylla-io/unembeddable",
                "version": "0.0.1",
                "mode": mode,
                "artifact_type": "docs",
                "prompt_profile": "default",
            }))
            .expect("params")
        };
        let refused = server
            .run_ingest(params("embeddings"))
            .await
            .expect_err("cannot embed");
        assert!(
            matches!(
                refused,
                crate::tools::ingest::IngestToolError::EmbeddingUnavailable(_)
            ),
            "{refused:?}"
        );
        let structural = server
            .run_ingest(params("structural"))
            .await
            .expect_err("the repository does not exist");
        assert!(
            !matches!(
                structural,
                crate::tools::ingest::IngestToolError::EmbeddingUnavailable(_)
            ),
            "a structural ingest needs no embedding: {structural:?}"
        );
    }

    #[tokio::test]
    async fn scope_accessor_returns_the_bound_scope() {
        let mut binding = ScopeBinding::unrestricted();
        binding.tools_deny = std::collections::HashSet::from([String::from("hylla_ingest")]);
        let server = HyllaServer::new(binding, test_storage().await);
        assert!(!server.scope().allows_tool("hylla_ingest"));
        assert!(server.scope().allows_tool("hylla_search"));
    }

    /// An unpinned serve whose scope drops the queue is not told of it: the
    /// channel's instructions go by the scope the serve really runs under.
    #[tokio::test]
    async fn a_serve_whose_scope_drops_the_queue_is_not_told_of_it() {
        use rmcp::ServerHandler as _;
        let channel = || {
            board_channel::BoardChannel::new(
                std::time::Duration::from_millis(1),
                hylla_work::Author::new("b-x").expect("author"),
                None,
            )
        };
        let open = HyllaServer::new(ScopeBinding::unrestricted(), test_storage().await)
            .with_board_channel(channel());
        assert!(
            open.get_info()
                .instructions
                .is_some_and(|said| said.contains("hylla_board_next")),
            "control: an open serve is told"
        );
        let mut binding = ScopeBinding::unrestricted();
        binding.tools_deny = std::collections::HashSet::from([String::from("hylla_board_next")]);
        let scoped = HyllaServer::new(binding, test_storage().await).with_board_channel(channel());
        let said = scoped
            .get_info()
            .instructions
            .expect("channel instructions");
        assert!(!said.contains("hylla_board_next"), "{said}");
    }

    #[tokio::test]
    async fn cloning_the_server_shares_the_same_scope_binding() {
        let server = HyllaServer::new(ScopeBinding::unrestricted(), test_storage().await);
        let cloned = server.clone();
        assert!(std::sync::Arc::ptr_eq(&server.scope, &cloned.scope));
    }

    /// Proves the actual live router (not just `registry::REGISTRY`) carries
    /// every read/analytics tool: a `#[tool]` method reachable through the
    /// summed router but absent from the registry is invisible to
    /// `tools/list` and to the generated docs.
    #[tokio::test]
    async fn combined_router_lists_every_tool_this_unit_ships() {
        let server = HyllaServer::new(ScopeBinding::unrestricted(), test_storage().await);
        let names: std::collections::HashSet<_> = server
            .visible_router_tools()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();
        for wire_name in [
            "hylla_search",
            "hylla_node_full",
            "hylla_graph_nav",
            "hylla_imports_find",
            "hylla_god_nodes",
            "hylla_shortest_path",
            "hylla_graph_stats",
            "hylla_concept_group",
        ] {
            assert!(
                names.contains(wire_name),
                "{wire_name} missing from the live router's tool list"
            );
        }
        // GENERATED TOOL DOCS: agents read the RENDERED string, not the
        // source, so a wire name must reach it. Old-name absence is
        // proved structurally by `registry_and_router_are_in_bidirectional_
        // parity` (set equality both ways), not by a literal here.
        let docs = crate::view::generate_docs();
        assert!(
            docs.contains("`hylla_concept_group`"),
            "generated tool docs must carry the renamed wire name"
        );
    }

    /// The mcp-enrich/concept/skill-tools counterpart to the analytics
    /// test above: proves the live router carries all 7 wire names this
    /// unit ships AND that every one of them also appears in
    /// [`crate::registry::REGISTRY`] — closing the QA-found gap where
    /// `hylla_enrichment_ready`/`hylla_link_corpus` were live/callable
    /// through the summed router but absent from the registry (and thus
    /// silently missing from `tools/list`'s generated docs).
    #[tokio::test]
    async fn combined_router_lists_every_enrich_concept_skill_tool_and_the_registry_agrees() {
        let server = HyllaServer::new(ScopeBinding::unrestricted(), test_storage().await);
        let router_names: std::collections::HashSet<_> = server
            .visible_router_tools()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();
        for wire_name in [
            "hylla_enrichment_context",
            "hylla_submit_summary",
            "hylla_enrichment_ready",
            "hylla_submit_concepts",
            "hylla_link_corpus",
            "hylla_concept_extract_ready",
            "hylla_concept_extract_mark_done",
            "hylla_skill_run",
            "hylla_skill_list",
        ] {
            assert!(
                router_names.contains(wire_name),
                "{wire_name} missing from the live router's tool list"
            );
            assert!(
                crate::registry::find(wire_name).is_some(),
                "{wire_name} is live/callable but missing from registry::REGISTRY"
            );
        }
    }

    /// The load-bearing tool-identity proof: `visible_router_tools` (the exact
    /// method `ServerHandler::list_tools` wraps) must never advertise a
    /// wire name `tools_deny` excludes — this is the router-facing half of
    /// the gate, distinct from `view::visible_tools`'s registry-facing one,
    /// and it's the half that was previously never wired into anything the
    /// live server actually calls.
    #[tokio::test]
    async fn visible_router_tools_excludes_a_denied_wire_name() {
        let mut binding = ScopeBinding::unrestricted();
        binding.tools_deny = std::collections::HashSet::from([String::from("hylla_god_nodes")]);
        let server = HyllaServer::new(binding, test_storage().await);
        let names: Vec<_> = server
            .visible_router_tools()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();
        assert!(!names.contains(&String::from("hylla_god_nodes")));
        assert!(names.contains(&String::from("hylla_search")));
    }

    /// Every tool that asks before it writes says so in the list an agent
    /// reads, and the generated docs say the same; no other tool does.
    #[tokio::test]
    async fn every_settings_writer_says_it_asks_first_in_the_tool_list_and_the_docs() {
        let server = HyllaServer::new(ScopeBinding::unrestricted(), test_storage().await);
        let waits = tools::settings_request::WAITS_FOR_APPROVAL;
        let docs = view::generate_docs();
        let mut gated = 0;
        for tool in server.visible_router_tools() {
            let asks = tools::settings_request::needs_approval(tool.name.as_ref());
            let said = tool.description.as_deref().unwrap_or_default();
            assert_eq!(said.ends_with(waits), asks, "{}", tool.name);
            let row = docs
                .lines()
                .find(|l| l.starts_with(&format!("| `{}` |", tool.name)))
                .unwrap_or_else(|| panic!("{} has no docs row", tool.name));
            assert_eq!(row.contains(waits), asks, "{row}");
            gated += usize::from(asks);
        }
        assert!(gated >= 20, "{gated}");
    }

    /// The `hylla_ingest` counterpart to the analytics/enrich-concept-skill
    /// router tests above: proves `hylla_ingest` is BOTH live/callable through the
    /// summed router AND named in `crate::registry::REGISTRY` — the exact
    /// registry↔router gap this build unit was dispatched to close (the
    /// registry already named the tool; nothing backed it and
    /// `combined_tool_router` never summed its router term in).
    #[tokio::test]
    async fn combined_router_lists_hylla_ingest_and_the_registry_agrees() {
        let server = HyllaServer::new(ScopeBinding::unrestricted(), test_storage().await);
        let router_names: std::collections::HashSet<_> = server
            .visible_router_tools()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();
        assert!(
            router_names.contains("hylla_ingest"),
            "hylla_ingest missing from the live router's tool list"
        );
        assert!(
            crate::registry::find("hylla_ingest").is_some(),
            "hylla_ingest is live/callable but missing from registry::REGISTRY"
        );
    }

    /// W6b counterpart to the analytics/enrich router tests: proves the three
    /// `hylla_audit_query_*` tools are BOTH live/callable through the summed
    /// router AND named (live, non-planned) in `registry::REGISTRY` — the U5
    /// registry↔router parity suite extended to the new audit query surface.
    /// The server is built WITHOUT an audit.db (`new`, no `with_audit`): router
    /// presence is independent of whether the store is wired, so the parity
    /// gate holds regardless.
    #[tokio::test]
    async fn combined_router_lists_every_audit_query_tool_and_the_registry_agrees() {
        let server = HyllaServer::new(ScopeBinding::unrestricted(), test_storage().await);
        let router_names: std::collections::HashSet<_> = server
            .visible_router_tools()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();
        for wire_name in [
            "hylla_audit_query_workflow",
            "hylla_audit_query_agent",
            "hylla_audit_query_run",
        ] {
            assert!(
                router_names.contains(wire_name),
                "{wire_name} missing from the live router's tool list"
            );
            let spec = crate::registry::find(wire_name)
                .unwrap_or_else(|| panic!("{wire_name} missing from registry::REGISTRY"));
            assert!(
                !spec.planned,
                "{wire_name} must be a live (non-planned) entry"
            );
        }
    }

    /// GENERATED TOOL DOCS — the load-bearing bidirectional
    /// registry↔router parity gate. Proved in BOTH directions against
    /// the live summed router (not `registry::REGISTRY` echoing itself):
    ///   (1) every routed/callable wire name is a `!planned` registry entry —
    ///       no routed tool is absent from the registry, none is mislabeled
    ///       `planned`;
    ///   (2) every `!planned` registry entry is routed — no live entry is a
    ///       ghost;
    ///   (3) every `planned` registry entry is NOT routed — a committed
    ///       surface with no impl yet is documented but never callable.
    /// This is the single test that would have caught both the `hylla_graph_edit`
    /// routed-but-unregistered gap and any future ghost regression.
    #[tokio::test]
    async fn registry_and_router_are_in_bidirectional_parity() {
        let server = HyllaServer::new(ScopeBinding::unrestricted(), test_storage().await);
        let routed: std::collections::HashSet<String> = server
            .visible_router_tools()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();

        // Direction 1: every callable tool is a live (non-planned) registry entry.
        for name in &routed {
            let spec = crate::registry::find(name)
                .unwrap_or_else(|| panic!("routed tool {name} absent from registry::REGISTRY"));
            assert!(
                !spec.planned,
                "routed tool {name} is callable but flagged `planned` in the registry"
            );
        }

        // Direction 2 + planned-ghost invariant: registry drives router presence.
        for spec in crate::registry::REGISTRY {
            if spec.planned {
                assert!(
                    !routed.contains(spec.wire_name),
                    "planned ghost {} is callable through the router",
                    spec.wire_name
                );
            } else {
                assert!(
                    routed.contains(spec.wire_name),
                    "live registry entry {} has no routed implementation",
                    spec.wire_name
                );
            }
        }

        // No committed surface is a ghost: every registry entry is callable.
        let ghosts: Vec<&str> = crate::registry::REGISTRY
            .iter()
            .filter(|spec| spec.planned)
            .map(|spec| spec.wire_name)
            .collect();
        assert!(ghosts.is_empty(), "planned ghosts remain: {ghosts:?}");
        // The GDD write family is live-and-routed.
        for live in [
            "hylla_graph_edit",
            "hylla_graph_edit_add_node",
            "hylla_graph_edit_add_edge",
            "hylla_graph_edit_update_metadata",
            "hylla_graph_edit_remove_edge",
        ] {
            let spec = crate::registry::find(live).unwrap_or_else(|| panic!("{live} registered"));
            assert!(!spec.planned, "{live} must be live (not planned)");
            assert!(routed.contains(live), "{live} must be callable");
        }
    }

    /// Wire names in the admission/capability-mint family. WIDER than anything we
    /// ship on purpose: a mint spelled a new way must still be caught, and a false
    /// positive costs one review while a miss costs the allowlist.
    fn mint_shaped<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
        names
            .into_iter()
            .filter(|name| {
                ["mint", "admission", "capability"]
                    .iter()
                    .any(|marker| name.contains(marker))
            })
            .collect()
    }

    /// No MCP tool mints a capability. Unforgeability rests on the TOOL
    /// ALLOWLIST — not on the capability digest, not on the audit row. A reader who
    /// thinks the hash gates something will weaken the allowlist believing the mint
    /// is protected elsewhere.
    ///
    /// ORACLE = the advertised inventory, both arms: `registry::REGISTRY` (the
    /// committed surface, `planned` entries included) and the live router. This
    /// grades SPELLING only, so it cannot stand alone — the reachability half is
    /// [`no_dependency_path_reaches_the_minting_crate`], which no rename evades.
    ///
    /// Registry↔router PARITY cannot stand in for this: it grades agreement, and a
    /// mint added to both sides keeps it green.
    ///
    /// [`mint_shaped`] carries the control arm — it must NAME a mint when one is
    /// present, or the two assertions below pass vacuously forever.
    #[tokio::test]
    async fn mint_is_not_reachable_through_the_advertised_tool_surface() {
        assert_eq!(
            mint_shaped([
                "hylla_search",
                "hylla_capability_mint",
                "hylla_admission_grant"
            ]),
            vec!["hylla_capability_mint", "hylla_admission_grant"],
            "control arm dead: the oracle no longer names a mint-shaped tool"
        );

        let registered = mint_shaped(crate::registry::REGISTRY.iter().map(|s| s.wire_name));
        assert!(
            registered.is_empty(),
            "mint-shaped tool in the committed surface: {registered:?}"
        );

        let server = HyllaServer::new(ScopeBinding::unrestricted(), test_storage().await);
        let routed: Vec<String> = server
            .visible_router_tools()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();
        let callable = mint_shaped(routed.iter().map(String::as_str));
        assert!(
            callable.is_empty(),
            "mint-shaped tool callable through the router: {callable:?}"
        );
    }

    /// Crate owning `mint_and_record_root`. A tool can only mint if `hylla-mcp`
    /// reaches this crate — at ANY depth, under any tool name.
    const MINTING_CRATE: &str = "hylla-runtime";

    /// Package identity as the lockfile itself spells it in a dependency entry:
    /// name AND version. The name alone is not an identity — this lock resolves
    /// 29 names at more than one version, 32 entries beyond one per name — and
    /// two versions of one package carry DIFFERENT dependency lists, so a
    /// name-keyed map drops one of them and the edges only it had.
    #[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
    struct PackageId {
        name: String,
        version: String,
    }

    /// A dependency entry: `"name"` when the name resolves to exactly one
    /// package, `"name version (source)"` when it does not. Cargo omits the
    /// version ONLY in the unambiguous case, which is what makes the versionless
    /// form resolvable rather than a guess.
    struct DepRef {
        name: String,
        version: Option<String>,
    }

    /// Resolved package -> direct dependencies, read from the workspace lockfile.
    /// Lockfile over manifest: names are post-resolution, so a `package = "…"`
    /// alias cannot hide an edge, and dev/build edges are carried too.
    fn locked_dependency_graph() -> std::collections::BTreeMap<PackageId, Vec<PackageId>> {
        parse_locked_dependency_graph(&lockfile_text())
    }

    /// The workspace lockfile as bytes, so a test can grade the parsed graph
    /// against the same text a second, independent reader tallies.
    fn lockfile_text() -> String {
        let lock = std::path::Path::new(hylla_config::source_root::test_package_dir_str())
            .join("../../Cargo.lock");
        std::fs::read_to_string(&lock).unwrap_or_else(|e| panic!("read {}: {e}", lock.display()))
    }

    /// Parse split from the read so the keying is gradable against a lockfile
    /// holding one package at two versions, which is otherwise only observable
    /// through whatever the workspace happens to resolve.
    ///
    /// Fails loud on an unresolvable dependency entry: a silently dropped edge is
    /// exactly the miss this graph exists to rule out.
    fn parse_locked_dependency_graph(
        text: &str,
    ) -> std::collections::BTreeMap<PackageId, Vec<PackageId>> {
        let mut packages: Vec<(PackageId, Vec<DepRef>)> = Vec::new();
        let mut name: Option<String> = None;
        let mut version: Option<String> = None;
        let mut deps: Vec<DepRef> = Vec::new();
        let mut in_deps = false;

        let flush = |name: &mut Option<String>,
                     version: &mut Option<String>,
                     deps: &mut Vec<DepRef>,
                     packages: &mut Vec<(PackageId, Vec<DepRef>)>| {
            if let Some(name) = name.take() {
                let version = version
                    .take()
                    .unwrap_or_else(|| panic!("lockfile package {name} carries no version"));
                packages.push((PackageId { name, version }, std::mem::take(deps)));
            }
            deps.clear();
        };

        for line in text.lines() {
            let line = line.trim_end();
            if in_deps {
                if line == "]" {
                    in_deps = false;
                    continue;
                }
                let entry = line.trim().trim_matches(|c| c == '"' || c == ',');
                let mut parts = entry.split_whitespace();
                if let Some(name) = parts.next() {
                    deps.push(DepRef {
                        name: name.to_string(),
                        version: parts.next().map(str::to_string),
                    });
                }
            } else if line == "[[package]]" {
                flush(&mut name, &mut version, &mut deps, &mut packages);
            } else if let Some(rest) = line.strip_prefix("name = \"") {
                name = rest.strip_suffix('"').map(str::to_string);
            } else if let Some(rest) = line.strip_prefix("version = \"") {
                version = rest.strip_suffix('"').map(str::to_string);
            } else if line == "dependencies = [" {
                in_deps = true;
            }
        }
        flush(&mut name, &mut version, &mut deps, &mut packages);

        let ids: Vec<PackageId> = packages.iter().map(|(id, _)| id.clone()).collect();
        packages
            .into_iter()
            .map(|(id, refs)| {
                let resolved = refs
                    .into_iter()
                    .map(|dep| resolve_dep(&ids, &id, &dep))
                    .collect();
                (id, resolved)
            })
            .collect()
    }

    /// Versioned entry resolves exactly; a versionless one resolves only when the
    /// name is unique, which is the condition under which cargo omitted it.
    fn resolve_dep(ids: &[PackageId], from: &PackageId, dep: &DepRef) -> PackageId {
        let mut candidates = ids.iter().filter(|id| {
            id.name == dep.name && dep.version.as_ref().is_none_or(|v| *v == id.version)
        });
        let first = candidates.next().unwrap_or_else(|| {
            panic!(
                "{}'s dependency {} {:?} names no package in the lockfile",
                from.name, dep.name, dep.version
            )
        });
        assert!(
            candidates.next().is_none(),
            "{}'s dependency {} is versionless but the name resolves to several packages",
            from.name,
            dep.name
        );
        first.clone()
    }

    /// Transitive closure over every package named `root`, at any version.
    fn crates_reachable_from(
        graph: &std::collections::BTreeMap<PackageId, Vec<PackageId>>,
        root: &str,
    ) -> std::collections::BTreeSet<PackageId> {
        let mut seen = std::collections::BTreeSet::new();
        let mut queue: std::collections::VecDeque<PackageId> =
            graph.keys().filter(|id| id.name == root).cloned().collect();
        while let Some(id) = queue.pop_front() {
            for dep in graph.get(&id).into_iter().flatten() {
                if seen.insert(dep.clone()) {
                    queue.push_back(dep.clone());
                }
            }
        }
        seen
    }

    /// Any version of `name` reached.
    fn reaches(reachable: &std::collections::BTreeSet<PackageId>, name: &str) -> bool {
        reachable.iter().any(|id| id.name == name)
    }

    /// MCP-cannot-mint stated as the fact that makes it true: no path in the
    /// resolved crate graph runs from `hylla-mcp` to [`MINTING_CRATE`], so no
    /// handler can call `mint_and_record_root` however it is spelled. The name
    /// filter above grades spelling; deny-by-name is not a boundary, and an
    /// oracle keyed on a name is that same error one level up.
    ///
    /// GUARDS against a vacuous pass: the lockfile must parse, the minting crate
    /// must still exist under that name, and the closure must run past depth one.
    #[test]
    fn no_dependency_path_reaches_the_minting_crate() {
        let graph = locked_dependency_graph();
        assert!(
            graph.keys().any(|id| id.name == MINTING_CRATE),
            "{MINTING_CRATE} absent from the lockfile: oracle dead, re-point it at the mint's crate"
        );

        let reachable = crates_reachable_from(&graph, "hylla-mcp");
        assert!(
            reaches(&reachable, "hylla-model"),
            "lockfile parse or BFS broken: a direct dependency is not reached"
        );
        assert!(
            reaches(&reachable, "bage"),
            "BFS stops at depth one: a transitive dependency is not reached"
        );

        assert!(
            !reaches(&reachable, MINTING_CRATE),
            "hylla-mcp reaches {MINTING_CRATE}: a tool can now call the mint under ANY name"
        );
    }

    /// Package blocks and per-name block counts read straight off the lockfile
    /// text. Deliberately NOT the graph builder: the graph must be graded
    /// against the file, and a tally sharing the builder's keying could not see
    /// the builder losing a package.
    fn lockfile_package_tally(text: &str) -> (usize, std::collections::BTreeMap<String, usize>) {
        let mut blocks = 0usize;
        let mut per_name: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        for line in text.lines() {
            let line = line.trim_end();
            if line == "[[package]]" {
                blocks += 1;
            } else if let Some(name) = line
                .strip_prefix("name = \"")
                .and_then(|rest| rest.strip_suffix('"'))
            {
                *per_name.entry(name.to_string()).or_default() += 1;
            }
        }
        (blocks, per_name)
    }

    /// Names resolving at more than one version, below which the range below has
    /// too few real subjects to be grading anything. Set well under what the
    /// lock currently resolves so ordinary bumps do not trip it — a drop past
    /// this is a lock that stopped exercising the property, and the assertion
    /// must SAY SO rather than pass over an empty set.
    const DUPLICATE_NAME_FLOOR: usize = 12;

    /// Of those, names whose versions carry DIFFERENT dependency lists. These
    /// are the only entries where collapsing the key actually loses edges, so
    /// they, not the raw duplicate count, are what keeps the range live.
    const DIVERGENT_DUPLICATE_FLOOR: usize = 5;

    /// Dependency entries carrying an explicit version. Only these state which
    /// version an edge points at, so below this the lock stops witnessing
    /// whether edges are routed or merely name-matched.
    const VERSIONED_DEP_ENTRY_FLOOR: usize = 80;

    /// Dependency entries carrying NO version — the bulk of the lock's edges,
    /// and the ones a versioned-only range never looks at. Below this the
    /// per-package edge comparison has almost no versionless subjects left and
    /// stops witnessing the class it was added for.
    const VERSIONLESS_DEP_ENTRY_FLOOR: usize = 600;

    /// The reachability oracle above is only as sound as its package identity.
    /// Keyed on the name alone, one package at two versions collapses to a
    /// single entry and the losing version's edges vanish — so a path from
    /// `hylla-mcp` to the mint running through the dropped version would read as
    /// absent.
    ///
    /// Ranges over EVERY package the workspace actually resolves rather than a
    /// fixture, so an identity that is correct only for chosen names cannot
    /// satisfy it, and over EVERY dependency entry rather than the versioned
    /// quarter, so dropping any single edge is visible.
    ///
    /// Target identity is graded as name AND version for EVERY edge, versionless
    /// ones included: a versionless entry's target is the unique block of that
    /// name, so the expectation is exact rather than a guess, and it is derived
    /// from the file by [`expected_dep_targets`] rather than by the resolver
    /// under test. A name-only comparison leaves the versionless majority's
    /// target version ungraded, which is where the resolver can point an edge at
    /// a version the lock never held.
    ///
    /// The versioned/versionless split is itself asserted against a second tally
    /// of the file, because the split decides which edges resolve by name: a
    /// reader that misclassifies an edge would otherwise move it out of the
    /// graded class without reddening anything.
    #[test]
    fn every_locked_package_keeps_its_own_identity_and_dependency_list() {
        let text = lockfile_text();
        let (blocks, per_name) = lockfile_package_tally(&text);
        let graph = parse_locked_dependency_graph(&text);

        assert_eq!(
            graph.len(),
            blocks,
            "lockfile holds {blocks} packages but the graph holds {}: keys collapsed",
            graph.len()
        );

        for (name, blocks_for_name) in &per_name {
            let keys = graph.keys().filter(|id| &id.name == name).count();
            assert_eq!(
                keys, *blocks_for_name,
                "{name} is locked at {blocks_for_name} versions but keys {keys} entries"
            );
        }

        let duplicated: Vec<&String> = per_name
            .iter()
            .filter(|(_, count)| **count > 1)
            .map(|(name, _)| name)
            .collect();
        assert!(
            duplicated.len() >= DUPLICATE_NAME_FLOOR,
            "only {} names resolve at several versions, under the {DUPLICATE_NAME_FLOOR} floor: \
             this check no longer ranges over the property it grades",
            duplicated.len()
        );

        let divergent = duplicated
            .iter()
            .filter(|name| {
                let lists: std::collections::BTreeSet<&Vec<PackageId>> = graph
                    .iter()
                    .filter(|(id, _)| &&id.name == *name)
                    .map(|(_, deps)| deps)
                    .collect();
                lists.len() > 1
            })
            .count();
        assert!(
            divergent >= DIVERGENT_DUPLICATE_FLOOR,
            "only {divergent} duplicated names carry differing dependency lists, under the \
             {DIVERGENT_DUPLICATE_FLOOR} floor: collapsing a key would now lose almost no edges, \
             so a green run here is not evidence"
        );

        let entries = lockfile_dep_entries(&text);
        let versionless = entries.iter().filter(|(_, _, v)| v.is_none()).count();
        assert!(
            versionless >= VERSIONLESS_DEP_ENTRY_FLOOR,
            "only {versionless} dependency entries omit a version, under the \
             {VERSIONLESS_DEP_ENTRY_FLOOR} floor: the comparison below no longer ranges over the \
             edge class a versioned-only check misses"
        );

        let split_from_entries = (
            entries.iter().filter(|(_, _, v)| v.is_some()).count(),
            versionless,
        );
        assert_eq!(
            split_from_entries,
            lockfile_dep_entry_split(&text),
            "the entry reader and the file disagree on how many edges spell a version: the split \
             decides which edges the identity comparison resolves by name, so a reader miscounting \
             it moves edges out of the graded class in silence"
        );

        let want = expected_dep_targets(&text);
        for (from, deps) in &graph {
            let mut resolved = deps.clone();
            resolved.sort();
            let mut expected = want.get(from).cloned().unwrap_or_default();
            expected.sort();
            assert_eq!(
                resolved, expected,
                "{} {}'s edges differ from the ones the lock spells: an edge was dropped or \
                 retargeted",
                from.name, from.version
            );
        }

        let versioned = lockfile_versioned_dep_entries(&text);
        assert!(
            versioned.len() >= VERSIONED_DEP_ENTRY_FLOOR,
            "only {} dependency entries name a version, under the {VERSIONED_DEP_ENTRY_FLOOR} \
             floor: the lock no longer distinguishes which version an edge points at",
            versioned.len()
        );
        for (from, dep) in &versioned {
            let deps = graph
                .get(from)
                .unwrap_or_else(|| panic!("{from:?} is locked but absent from the graph"));
            assert!(
                deps.contains(dep),
                "{}'s edge to {} resolved away from the version the lock names: {dep:?} not in \
                 {deps:?}",
                from.name,
                dep.name
            );
        }
    }

    /// EVERY dependency entry in the file — versioned or not — paired with the
    /// package holding it, read off the text rather than through the graph. The
    /// versioned entries are the minority; a range stopping there grades a
    /// quarter of the edges while claiming every dependency list.
    fn lockfile_dep_entries(text: &str) -> Vec<(PackageId, String, Option<String>)> {
        let mut entries = Vec::new();
        let mut name: Option<String> = None;
        let mut version: Option<String> = None;
        let mut in_deps = false;
        for line in text.lines() {
            let line = line.trim_end();
            if in_deps {
                if line == "]" {
                    in_deps = false;
                    continue;
                }
                let mut parts = line
                    .trim()
                    .trim_matches(|c| c == '"' || c == ',')
                    .split(' ');
                if let (Some(dep_name), Some(from), Some(from_version)) =
                    (parts.next(), name.as_ref(), version.as_ref())
                {
                    entries.push((
                        PackageId {
                            name: from.clone(),
                            version: from_version.clone(),
                        },
                        dep_name.to_string(),
                        parts.next().map(str::to_string),
                    ));
                }
            } else if let Some(rest) = line
                .strip_prefix("name = \"")
                .and_then(|rest| rest.strip_suffix('"'))
            {
                name = Some(rest.to_string());
            } else if let Some(rest) = line
                .strip_prefix("version = \"")
                .and_then(|rest| rest.strip_suffix('"'))
            {
                version = Some(rest.to_string());
            } else if line == "dependencies = [" {
                in_deps = true;
            }
        }
        entries
    }

    /// Every package block as the file spells it, name paired with version.
    /// Deliberately NOT the graph builder: the target a versionless edge must
    /// resolve to is derivable only from these blocks, and an expectation built
    /// through the builder's own resolver could not see it retarget an edge.
    fn lockfile_blocks(text: &str) -> Vec<PackageId> {
        let mut blocks = Vec::new();
        let mut name: Option<String> = None;
        let mut version: Option<String> = None;
        let mut push = |name: &mut Option<String>, version: &mut Option<String>| {
            if let Some(name) = name.take() {
                let version = version
                    .take()
                    .unwrap_or_else(|| panic!("lockfile package {name} carries no version"));
                blocks.push(PackageId { name, version });
            }
        };
        for line in text.lines() {
            let line = line.trim_end();
            if line == "[[package]]" {
                push(&mut name, &mut version);
            } else if let Some(rest) = line
                .strip_prefix("name = \"")
                .and_then(|rest| rest.strip_suffix('"'))
            {
                name = Some(rest.to_string());
            } else if let Some(rest) = line
                .strip_prefix("version = \"")
                .and_then(|rest| rest.strip_suffix('"'))
            {
                version = Some(rest.to_string());
            }
        }
        push(&mut name, &mut version);
        blocks
    }

    /// The full target — name AND version — every dependency entry names,
    /// resolved from the file's own package blocks. A versioned entry states its
    /// target; a versionless one is the unique block of that name, which is the
    /// only condition under which cargo omits the version, so an ambiguous one is
    /// malformed input and says so rather than picking a candidate.
    fn expected_dep_targets(text: &str) -> std::collections::BTreeMap<PackageId, Vec<PackageId>> {
        let blocks = lockfile_blocks(text);
        let mut by_name: std::collections::BTreeMap<&str, Vec<&PackageId>> =
            std::collections::BTreeMap::new();
        for id in &blocks {
            by_name.entry(id.name.as_str()).or_default().push(id);
        }

        let mut want: std::collections::BTreeMap<PackageId, Vec<PackageId>> =
            std::collections::BTreeMap::new();
        for (from, dep_name, dep_version) in lockfile_dep_entries(text) {
            let candidates = by_name.get(dep_name.as_str()).unwrap_or_else(|| {
                panic!(
                    "{}'s dependency {dep_name} names no package block in the lockfile",
                    from.name
                )
            });
            let target = match dep_version {
                Some(version) => PackageId {
                    name: dep_name,
                    version,
                },
                None => {
                    assert_eq!(
                        candidates.len(),
                        1,
                        "{}'s dependency {dep_name} omits a version but the name resolves to \
                         {} packages",
                        from.name,
                        candidates.len()
                    );
                    candidates[0].clone()
                }
            };
            assert!(
                candidates.contains(&&target),
                "{}'s dependency {target:?} names no package block in the lockfile",
                from.name
            );
            want.entry(from).or_default().push(target);
        }
        want
    }

    /// Dependency entries counted (versioned, versionless) straight off the text,
    /// without the shared entry reader. The split decides which edges the
    /// identity comparison must resolve by name, so counting it twice makes it an
    /// asserted property instead of an input the comparison trusts.
    fn lockfile_dep_entry_split(text: &str) -> (usize, usize) {
        let mut versioned = 0usize;
        let mut versionless = 0usize;
        let mut in_deps = false;
        for line in text.lines() {
            let line = line.trim_end();
            if in_deps {
                if line == "]" {
                    in_deps = false;
                    continue;
                }
                match line
                    .trim()
                    .trim_matches(|c| c == '"' || c == ',')
                    .split_whitespace()
                    .count()
                {
                    0 => {}
                    1 => versionless += 1,
                    _ => versioned += 1,
                }
            } else if line == "dependencies = [" {
                in_deps = true;
            }
        }
        (versioned, versionless)
    }

    /// The subset of entries that spell a version. The lock states exactly which
    /// package each of these edges points at, so it — not the resolver — is what
    /// says whether an edge was routed to the right version.
    fn lockfile_versioned_dep_entries(text: &str) -> Vec<(PackageId, PackageId)> {
        lockfile_dep_entries(text)
            .into_iter()
            .filter_map(|(from, dep_name, dep_version)| {
                dep_version.map(|version| {
                    (
                        from,
                        PackageId {
                            name: dep_name,
                            version,
                        },
                    )
                })
            })
            .collect()
    }

    /// Fixture package names are BUILT, not spelled, and there are several of
    /// them, so an identity special-cased on a literal name cannot satisfy this.
    fn generated_duplicate_names() -> Vec<String> {
        (0..4u32).map(|i| format!("p{i}q{}", i * 7 + 3)).collect()
    }

    /// Leaf reachable ONLY through one version of its parent, so a collapsed key
    /// strands it.
    fn generated_leaf_name(pkg: &str, version: &str) -> String {
        format!("{pkg}_only_via_{}", version.replace('.', "_"))
    }

    fn synthetic_lock_with_duplicates(names: &[String], versions: &[&str]) -> String {
        use std::fmt::Write as _;
        let mut lock =
            String::from("[[package]]\nname = \"root\"\nversion = \"0.1.0\"\ndependencies = [\n");
        for name in names {
            for version in versions {
                let _ = writeln!(lock, " \"{name} {version}\",");
            }
        }
        lock.push_str("]\n\n");
        for name in names {
            for version in versions {
                let _ = write!(
                    lock,
                    "[[package]]\nname = \"{name}\"\nversion = \"{version}\"\ndependencies = [\n \"{}\",\n]\n\n",
                    generated_leaf_name(name, version)
                );
            }
        }
        for name in names {
            for version in versions {
                let _ = write!(
                    lock,
                    "[[package]]\nname = \"{}\"\nversion = \"0.1.0\"\n\n",
                    generated_leaf_name(name, version)
                );
            }
        }
        lock
    }

    /// Same property as the range above, on input the workspace cannot supply:
    /// three versions of one name, each holding an edge no other version holds.
    #[test]
    fn generated_multi_version_packages_keep_separate_dependency_lists() {
        let names = generated_duplicate_names();
        let versions = ["1.0.0", "2.0.0", "3.0.0"];
        let graph =
            parse_locked_dependency_graph(&synthetic_lock_with_duplicates(&names, &versions));
        let reachable = crates_reachable_from(&graph, "root");

        for name in &names {
            let keys: Vec<&PackageId> = graph.keys().filter(|id| &id.name == name).collect();
            assert_eq!(
                keys.len(),
                versions.len(),
                "{name} at {} versions collapsed to {keys:?}: the key is not an identity",
                versions.len()
            );
            for version in versions {
                let deps = graph
                    .get(&PackageId {
                        name: name.clone(),
                        version: version.to_string(),
                    })
                    .map(|deps| deps.iter().map(|id| id.name.clone()).collect::<Vec<_>>());
                assert_eq!(deps, Some(vec![generated_leaf_name(name, version)]));
                assert!(
                    reaches(&reachable, &generated_leaf_name(name, version)),
                    "an edge held only by {name} {version} is unreachable"
                );
            }
        }
    }

    /// Cargo omits a dependency's version ONLY where the name resolves
    /// uniquely, so a versionless entry naming several packages is malformed
    /// input the parser cannot resolve. It must say so: guessing a candidate
    /// would route an edge to the wrong package, which is the same lost-edge
    /// failure the versioned key exists to prevent. Real cargo output never
    /// reaches this branch, so nothing but a built lock can exercise it.
    #[test]
    #[should_panic(expected = "is versionless but the name resolves to several packages")]
    fn a_versionless_entry_naming_several_packages_fails_loud() {
        let names = generated_duplicate_names();
        let ambiguous = &names[0];
        let mut lock =
            String::from("[[package]]\nname = \"root\"\nversion = \"0.1.0\"\ndependencies = [\n");
        lock.push_str(&format!(" \"{ambiguous}\",\n]\n\n"));
        for version in ["1.0.0", "2.0.0"] {
            lock.push_str(&format!(
                "[[package]]\nname = \"{ambiguous}\"\nversion = \"{version}\"\n\n"
            ));
        }
        parse_locked_dependency_graph(&lock);
    }

    /// The other half of the tool-identity gate: even a caller that knows a
    /// denied wire name (bypassing `tools/list` entirely) must be turned
    /// away. `ServerHandler::call_tool`'s `RequestContext`/`Peer<RoleServer>`
    /// can't be constructed from outside `rmcp` (`Peer::new` is
    /// crate-private — the same constraint documented on
    /// `_assert_server_handler` above), so this exercises the exact check
    /// `call_tool` runs (`self.scope().check_tool(...)`) directly against a
    /// real bound `ScopeBinding`, proving the gate a direct call would hit
    /// actually rejects the wire name before any router dispatch.
    #[tokio::test]
    async fn a_denied_wire_name_is_rejected_by_the_same_check_call_tool_runs() {
        let mut binding = ScopeBinding::unrestricted();
        binding.tools_deny = std::collections::HashSet::from([String::from("hylla_ingest")]);
        let server = HyllaServer::new(binding, test_storage().await);
        let err = server
            .scope()
            .check_tool("hylla_ingest")
            .expect_err("a denied wire name must be rejected before any router dispatch");
        assert_eq!(
            err,
            McpError::ToolNotEnabled {
                wire_name: "hylla_ingest".into()
            }
        );
    }

    /// `hylla_gdd_{commit,abandon}` shorthand -> the individual wire names the
    /// registry actually keys on.
    fn expand_braces(span: &str) -> Vec<String> {
        match span.split_once('{') {
            None => vec![span.to_string()],
            Some((prefix, rest)) => rest
                .trim_end_matches('}')
                .split(',')
                .map(|member| format!("{prefix}{}", member.trim()))
                .collect(),
        }
    }

    /// The `hylla_*` wire names a doc block CLAIMS. A span carrying `::` is a
    /// Rust path and resolves to no tool. Every shipped wire name is
    /// underscored, so a `hylla.`-dotted span names nothing that can ever exist
    /// — a defect, never a skip. A `*` glob claims a FAMILY, so it resolves by
    /// prefix against the registry rather than escaping the oracle.
    fn documented_wire_names(block: &str, doc_marker: &str) -> Vec<String> {
        let mut names = Vec::new();
        for span in backticked_spans(block, doc_marker) {
            assert!(
                !span.starts_with("hylla."),
                "`{span}` is dotted; shipped wire names are underscored"
            );
            if !span.starts_with("hylla_") || span.contains("::") {
                continue;
            }
            if let Some((prefix, _)) = span.split_once('*') {
                assert!(
                    crate::registry::REGISTRY
                        .iter()
                        .any(|t| t.wire_name.starts_with(prefix)),
                    "`{span}` claims a tool family no registry entry joins"
                );
                continue;
            }
            names.extend(expand_braces(span));
        }
        names
    }

    /// The raw claim surface, WIDER than what [`documented_wire_names`] judges:
    /// it keeps the `::` paths and globs the resolver skips. Shared so a reach
    /// anchor is asserted against the SAME bytes the resolver reads — a second
    /// splitter could drift and anchor prose no oracle ever sees.
    ///
    /// Reads a line at a time, and takes a line only when its text OPENS with
    /// `doc_marker`. Two consequences: a span wrapped across lines is dropped
    /// and an odd backtick count shifts the parity of the rest of that line; and
    /// a comment trailing code, or a block-comment line that does not itself
    /// open with the marker, is not read — a fabricated name written there is
    /// outside this oracle.
    fn backticked_spans<'a>(
        block: &'a str,
        doc_marker: &'a str,
    ) -> impl Iterator<Item = &'a str> + 'a {
        block
            .lines()
            .filter(move |l| l.trim_start().starts_with(doc_marker))
            .flat_map(|line| line.split('`').skip(1).step_by(2))
    }

    /// Panics unless every name is a registry entry that is actually callable —
    /// a `planned` entry is documented-but-never-callable, so prose
    /// presenting it as shipped is the same defect class as a fabricated name.
    fn assert_live(names: &[String], origin: &str) {
        for name in names {
            let spec = crate::registry::find(name).unwrap_or_else(|| {
                panic!("{origin} names `{name}`, which is absent from registry::REGISTRY")
            });
            assert!(
                !spec.planned,
                "{origin} names `{name}` as shipped, but the registry flags it \
                 `planned` (never callable)"
            );
        }
    }

    /// Registry and error prose describe the COMMITTED surface, which
    /// includes entries carried `planned` (documented, never callable).
    /// Membership is therefore the property, not liveness — but a
    /// name absent from the registry entirely is still fabricated.
    fn assert_registered(names: &[String], origin: &str) {
        for name in names {
            assert!(
                crate::registry::find(name).is_some(),
                "{origin} names `{name}`, which is absent from registry::REGISTRY"
            );
        }
    }

    // HYLLA_PROSE_SEAM BEGIN

    /// The token a scanned file writes to declare where its shipped prose ends.
    ///
    /// Text below the declaration moves the cut only by spelling the token
    /// itself, and that is a hard failure rather than a silent move.
    const SCAN_BOUNDARY: &str = "HYLLA_DOC_SCAN_END";

    /// Why a boundary declaration is unusable — variants, tags and panic bodies
    /// from ONE declaration.
    ///
    /// A cause absent from these rows is not a variant, so mentioning it fails
    /// to compile; and [`UnusableBoundary::ALL`] expands from these rows too, so
    /// there is no second list to fall out of. Omission is INEXPRESSIBLE rather
    /// than detected — two enumerations agreeing would prove nothing beyond one
    /// hand having written both.
    ///
    /// Each panic body is composed with its variant's [`UnusableBoundary::marker`]
    /// appended, so a fixture row names a BRANCH rather than a phrase of English.
    ///
    /// RESIDUAL, open: a guard site and its fixture cause column are two hand
    /// written spellings of one pairing, reconciled against each other — so
    /// editing ONE of them reddens, while editing BOTH to agree passes. This
    /// declaration covers the cause INVENTORY, and that pairing sits outside
    /// it.
    macro_rules! unusable_boundary {
        ($($variant:ident => $tag:literal, $body:literal;)+) => {
            #[derive(Clone, Copy, PartialEq, Eq, Debug)]
            enum UnusableBoundary { $($variant,)+ }

            impl UnusableBoundary {
                /// The cause inventory, expanded from the variant rows
                /// themselves, so it is complete BY CONSTRUCTION — completeness
                /// is not a property a test needs to check. What it does NOT buy
                /// is provocation: reaching a cause is bought by reconciling the
                /// fixture table against this list. The panic BODY stays
                /// unasserted either way.
                const ALL: &'static [Self] = &[$(Self::$variant,)+];

                /// The tag its panic message carries, bracket-delimited: the
                /// brackets are what discriminate, so a tag occurring inside
                /// another branch's English still cannot read as this branch.
                fn marker(self) -> String {
                    let tag = match self { $(Self::$variant => $tag,)+ };
                    format!("[{SCAN_BOUNDARY}:{tag}]")
                }

                /// The whole panic text: the file, why the declaration is
                /// unusable, and the tag.
                fn message(self, path: &str) -> String {
                    let body = match self { $(Self::$variant => format!($body),)+ };
                    format!("{path} {body} {}", self.marker())
                }
            }
        };
    }

    unusable_boundary! {
        Absent => "absent",
            "declares no `{SCAN_BOUNDARY}`, so where its shipped prose ends is \
             unknown and the wire names it claims go unchecked";
        Duplicated => "duplicated",
            "declares `{SCAN_BOUNDARY}` more than once, so which one ends its \
             shipped prose is ambiguous";
        NotComment => "not-comment",
            "declares `{SCAN_BOUNDARY}` on a line that opens no `//` comment, so \
             the declaration is not written in the form the region reader \
             recognises";
        MidLine => "mid-line",
            "declares `{SCAN_BOUNDARY}` after prose on its comment line, so the \
             line-granular cut would discard prose sitting ABOVE the declaration \
             — and a `//`-opening line is what the span scanner reads, so a wire \
             name written there would go unchecked";
        NoProseAbove => "no-prose-above",
            "declares `{SCAN_BOUNDARY}` above all of its prose, so its shipped \
             region holds no prose to read and every wire name it claims is \
             scanned over nothing";
    }

    /// The region of `src` whose wire-name claims are checked: the bytes above
    /// the line where the file declares [`SCAN_BOUNDARY`].
    ///
    /// A file that declares it zero times, more than once, on a line opening no
    /// `//` comment, after prose on its comment line, or with nothing but
    /// whitespace above it panics here naming that file.
    ///
    /// Which spellings left of the token this accepts is specified by the rows
    /// of [`ACCEPTED_BOUNDARY_FORMS`], and which shapes it refuses by the rows
    /// of [`UNUSABLE_BOUNDARY_FIXTURES`]. Read the rows; prose about them rots,
    /// and the rows are machine-checked.
    ///
    /// The cut is line-granular, so prose left of the token would sit above the
    /// declaration on a `//`-opening line — the form [`backticked_spans`] reads
    /// — and a wire name written there would escape the registry check. That is
    /// WHY [`UnusableBoundary::MidLine`] refuses such a line here instead of
    /// cutting it. Prose to the RIGHT is below the declaration and unscanned by
    /// intent.
    ///
    /// Emptiness is judged on the REGION, not on the declaration's line number:
    /// a token one blank line down cuts a region of whitespace.
    fn shipped_region<'a>(path: &str, src: &'a str) -> &'a str {
        let mut declared = src.match_indices(SCAN_BOUNDARY);
        let Some((at, _)) = declared.next() else {
            panic!("{}", UnusableBoundary::Absent.message(path))
        };
        assert!(
            declared.next().is_none(),
            "{}",
            UnusableBoundary::Duplicated.message(path)
        );
        let cut = src[..at].rfind('\n').map_or(0, |nl| nl + 1);
        // `///` and `//!` are read by the span scanner exactly as `//` is, so the
        // slashes and an inner-doc bang are marker rather than prose to discard.
        let in_comment = src[cut..at].trim_start().strip_prefix("//").map(|rest| {
            let slashes = rest.trim_start_matches('/');
            slashes.strip_prefix('!').unwrap_or(slashes)
        });
        assert!(
            in_comment.is_some(),
            "{}",
            UnusableBoundary::NotComment.message(path)
        );
        assert!(
            in_comment.is_some_and(|rest| rest.trim().is_empty()),
            "{}",
            UnusableBoundary::MidLine.message(path)
        );
        assert!(
            !src[..cut].trim().is_empty(),
            "{}",
            UnusableBoundary::NoProseAbove.message(path)
        );
        &src[..cut]
    }

    /// THE property: the region ends where the file DECLARES it, so rewriting
    /// the test module below the declaration leaves the cut where it was.
    #[test]
    fn the_declared_cut_holds_one_byte_offset_across_the_spelling_table() {
        const SHIPPED: &str = "pub fn shipped() {}\n";
        const SPELLINGS: &[&str] = &[
            "#[cfg(test)]\nmod t {}",
            "#[cfg( test )]\nmod t {}",
            "# [cfg(test)]\nmod t {}",
            "#[cfg(all(test))]\nmod t {}",
            "#[cfg(any(test,))]\nmod t {}",
            "#[cfg(test)]\npub mod t {}",
            "#[cfg(test)]\npub(crate) mod t {}",
            "#[cfg(test)]\n/// why\nmod t {}",
            "#[cfg(test)]\n/* why */\nmod t {}",
            "#[cfg(test)]\n// why\nmod t {}",
            "#[cfg(test)]\npub (crate)\nmod t {}",
            "#[cfg(test)] #[allow(dead_code)]\nmod t {}",
            "#[cfg(test)]\n#[allow(dead_code)] mod t {}",
            "#[cfg(test)]\n#[allow(\n    dead_code\n)]\nmod t {}",
            "#[cfg(test)]\n#[cfg(not(miri))]\nmod t {}",
            "#[cfg(test)]\nmod t {\n    const S: &str = \"*/\";\n}",
        ];
        for spelling in SPELLINGS {
            let src = format!("{SHIPPED}// {SCAN_BOUNDARY} why\n{spelling}\n");
            assert_eq!(
                shipped_region("fixture.rs", &src),
                SHIPPED,
                "`{spelling}` moved the cut off the declared boundary"
            );
        }
    }

    /// The bytes [`shipped_region`] tolerates LEFT of the token, one row per
    /// decision its grammar makes: `whitespace* // slash* bang? whitespace*`.
    ///
    /// Rows, not a sentence — a sentence generalising over them is what keeps
    /// going stale. Add a row to change what the predicate accepts.
    ///
    /// The axes: extra slashes, an inner-doc bang, the two TOGETHER, and a
    /// separator and a leading run that are each a blank, a tab, outside ASCII,
    /// or absent — `trim_start` and `trim` range over Unicode whitespace, so
    /// the exotic spellings are DECIDED here rather than merely tolerated. Rows
    /// fix one axis value at a time; their cross product is not enumerable and
    /// is not claimed.
    ///
    /// WHY the doc-comment spellings sit here: [`backticked_spans`] reads a
    /// `///` or `//!` line as it reads a `//` one, so prose above such a
    /// declaration is scanned, and refusing the spelling would refuse a
    /// declaration the oracle covers. The comment opener does not by itself
    /// decide usability — prose left of the token is refused as
    /// [`UnusableBoundary::MidLine`] (`fabricated_left_of_token.rs`), and a
    /// declaration with only whitespace above it as
    /// [`UnusableBoundary::NoProseAbove`] (`first_line.rs`).
    ///
    /// The bang sits AFTER the slash run. A slash to its right survives the
    /// strip and reads as prose, so that spelling is refused as
    /// [`UnusableBoundary::MidLine`] (`bang_before_slashes.rs`) — which is why
    /// the axis has row `"///! "` and no row for the reverse order.
    const ACCEPTED_BOUNDARY_FORMS: &[&str] = &[
        "// ",
        "/// ",
        "//// ",
        "//! ",
        "///! ",
        "////! ",
        "   // ",
        "\t/// ",
        "  //! ",
        "\u{a0}// ",
        "//",
        "//!",
        "//\t",
        "//\u{a0}",
    ];

    /// Each row of [`ACCEPTED_BOUNDARY_FORMS`] declares a usable boundary.
    #[test]
    fn every_row_of_the_accepted_comment_form_table_declares_a_usable_boundary() {
        const SHIPPED: &str = "pub fn shipped() {}\n";
        for left in ACCEPTED_BOUNDARY_FORMS {
            let src = format!("{SHIPPED}{left}{SCAN_BOUNDARY} why\n#[cfg(test)]\nmod t {{}}\n");
            assert_eq!(
                shipped_region("fixture.rs", &src),
                SHIPPED,
                "{left:?} opens a comment the span scanner reads, so it \
                 declares a usable boundary"
            );
        }
    }

    /// The shapes [`shipped_region`] refuses, each row naming the cause its
    /// panic must carry.
    const UNUSABLE_BOUNDARY_FIXTURES: &[(&str, &str, UnusableBoundary)] = &[
        (
            "registry.rs",
            "pub fn shipped() {}\n#[cfg(test)]\nmod t {}\n",
            UnusableBoundary::Absent,
        ),
        (
            "error.rs",
            "pub fn shipped() {}\n",
            UnusableBoundary::Absent,
        ),
        (
            "twice.rs",
            "// HYLLA_DOC_SCAN_END\npub fn f() {}\n// HYLLA_DOC_SCAN_END\n",
            UnusableBoundary::Duplicated,
        ),
        (
            "trailing_comment.rs",
            "pub fn shipped() {} // HYLLA_DOC_SCAN_END\nmod t {}\n",
            UnusableBoundary::NotComment,
        ),
        (
            "whitespace_prefix.rs",
            "pub fn shipped() {}\n   HYLLA_DOC_SCAN_END\n",
            UnusableBoundary::NotComment,
        ),
        (
            "token_only.rs",
            "HYLLA_DOC_SCAN_END",
            UnusableBoundary::NotComment,
        ),
        (
            "block_comment.rs",
            "pub fn shipped() {}\n/* HYLLA_DOC_SCAN_END */\n",
            UnusableBoundary::NotComment,
        ),
        (
            "fabricated_left_of_token.rs",
            "pub fn shipped() {}\n// see `hylla_bogus` HYLLA_DOC_SCAN_END why\n",
            UnusableBoundary::MidLine,
        ),
        (
            "bang_before_slashes.rs",
            "pub fn shipped() {}\n//!/ HYLLA_DOC_SCAN_END\n",
            UnusableBoundary::MidLine,
        ),
        (
            "doc_comment_prose_left_of_token.rs",
            "pub fn shipped() {}\n/// see `hylla_bogus` HYLLA_DOC_SCAN_END why\n",
            UnusableBoundary::MidLine,
        ),
        (
            "first_line.rs",
            "// HYLLA_DOC_SCAN_END\npub fn shipped() {}\n#[cfg(test)]\nmod t {}\n",
            UnusableBoundary::NoProseAbove,
        ),
        (
            "blank_prefix.rs",
            "\n// HYLLA_DOC_SCAN_END\npub fn shipped() {}\n#[cfg(test)]\nmod t {}\n",
            UnusableBoundary::NoProseAbove,
        ),
    ];

    /// A boundary that rots is a scan over the wrong bytes, so an unusable
    /// declaration stops the build and says which file to fix.
    ///
    /// Branch identity is the tag the panic carries, matched against the whole
    /// of [`UnusableBoundary::ALL`]: a message reworded into another branch's
    /// English still cannot read as that branch.
    ///
    /// The cause column of [`UNUSABLE_BOUNDARY_FIXTURES`] is then reconciled
    /// against [`UnusableBoundary::ALL`], which buys PROVOCATION: a declared
    /// cause with no row here would have its branch entered by nothing, while
    /// still passing the tag sweep by being absent from unrelated rows' panics.
    ///
    /// UNASSERTED: the English BODY each row declares. [`UnusableBoundary::message`]
    /// prepends the path and appends the tag, so a check for those two on a
    /// message it built holds by construction. A body rewritten into a false
    /// claim passes here.
    #[test]
    fn a_file_whose_boundary_declaration_is_unusable_fails_loud_and_names_it() {
        let mut provoked: Vec<UnusableBoundary> = Vec::new();
        for &(path, src, cause) in UNUSABLE_BOUNDARY_FIXTURES {
            provoked.push(cause);
            let panic = std::panic::catch_unwind(|| shipped_region(path, src))
                .expect_err("an unusable boundary declaration is a hard failure");
            let message = panic
                .downcast_ref::<String>()
                .expect("the failure panics with a formatted message");
            for candidate in UnusableBoundary::ALL {
                assert_eq!(
                    message.contains(&candidate.marker()),
                    *candidate == cause,
                    "{path}: expected the {cause:?} tag and no other, got: {message}"
                );
            }
        }
        for cause in UnusableBoundary::ALL {
            assert!(
                provoked.contains(cause),
                "{cause:?} has no fixture row, so its branch is entered by \
                 nothing and the sweep above passes it by finding its tag \
                 absent from unrelated rows"
            );
        }
    }

    // HYLLA_PROSE_SEAM END

    /// The token bounding the prose [`the_seams_prose_quantifies_universally_only_over_a_domain_a_test_walks`]
    /// governs, written as a `// <token> BEGIN` / `// <token> END` pair.
    ///
    /// Declared rather than pinned to line numbers so prose inserted between the
    /// markers is governed without being named.
    const PROSE_SEAM: &str = "HYLLA_PROSE_SEAM";

    /// The bytes between the seam's two [`PROSE_SEAM`] markers.
    ///
    /// A marker count other than one on either side panics: a second marker
    /// would silently move the region, which is the failure the declaration
    /// exists to prevent.
    fn prose_seam(src: &str) -> &str {
        let (open, close) = (
            format!("// {PROSE_SEAM} BEGIN"),
            format!("// {PROSE_SEAM} END"),
        );
        for marker in [&open, &close] {
            assert_eq!(
                src.matches(marker.as_str()).count(),
                1,
                "`{marker}` is written {} times; the seam bounds must be unambiguous",
                src.matches(marker.as_str()).count()
            );
        }
        let from = src.find(&open).expect("the seam opens") + open.len();
        let to = src.find(&close).expect("the seam closes");
        &src[from..to]
    }

    /// Double quotes that open or close a literal. A backslash-escaped quote is
    /// text, so counting it would flip [`walked_domains`]'s string state on a
    /// line that opens nothing.
    fn unescaped_quotes(line: &str) -> usize {
        let mut count = 0usize;
        let mut escaped = false;
        for ch in line.chars() {
            match ch {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => count += 1,
                _ => {}
            }
        }
        count
    }

    /// The domains the seam's code walks: what a `for … in <Ident>` iterates.
    ///
    /// Read off the seam's own bytes, so a table that stops being walked stops
    /// licensing prose quantified over it, and a table newly walked starts
    /// licensing it — no second list to keep in step.
    ///
    /// Lines inside a `/* … */` comment or inside a multi-line string literal
    /// are dropped: neither walk iterates anything, so neither may license
    /// prose. A fixture spelling a walk it never runs is the shape that
    /// otherwise mints a domain out of nothing.
    ///
    /// Both states are read TEXTUALLY, line at a time. A line whose
    /// [`unescaped_quotes`] count is odd flips the string state, which is what
    /// a literal opening or closing mid-file looks like; a raw string spelling
    /// a lone backslash-quote, or a `'"'` character literal, flips it wrongly.
    fn walked_domains(seam: &str) -> Vec<&str> {
        let mut depth = 0usize;
        let mut in_string = false;
        let mut live = Vec::new();
        for line in seam.lines() {
            if depth == 0 && !in_string {
                live.push(line);
            }
            if !in_string {
                let (opened, closed) = (line.matches("/*").count(), line.matches("*/").count());
                depth = (depth + opened).saturating_sub(closed);
            }
            if unescaped_quotes(line) % 2 == 1 {
                in_string = !in_string;
            }
        }
        live.into_iter()
            .filter_map(|l| l.trim().strip_prefix("for "))
            .filter_map(|rest| rest.split(" in ").nth(1))
            .map(|domain| domain.trim_end_matches('{').trim())
            .filter(|domain| domain.starts_with(char::is_uppercase))
            .collect()
    }

    /// Runs of `//`-opening lines, marker stripped and joined: the unit a claim
    /// and the reference licensing it share.
    fn doc_paragraphs(seam: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut open = String::new();
        for line in seam.lines() {
            let body = line
                .trim()
                .strip_prefix("//")
                .map(|rest| rest.trim_start_matches('/').trim_start_matches('!').trim());
            match body {
                Some(text) if !text.is_empty() => {
                    open.push(' ');
                    open.push_str(text);
                }
                _ if !open.is_empty() => out.push(std::mem::take(&mut open)),
                _ => {}
            }
        }
        out
    }

    /// The paragraph cut at a period that closes a sentence: one followed by
    /// whitespace, or one ending the paragraph.
    ///
    /// The unit a quantifier and the reference licensing it must share. The
    /// period inside `first_line.rs` is followed by a letter, so a filename
    /// does not cut; an abbreviation spelled with a trailing space would.
    fn sentences(paragraph: &str) -> Vec<&str> {
        let mut out = Vec::new();
        let mut start = 0;
        for (at, _) in paragraph.match_indices('.') {
            let end = at + 1;
            let next = paragraph[end..].chars().next();
            if next.is_none_or(char::is_whitespace) {
                out.push(paragraph[start..end].trim());
                start = end;
            }
        }
        let tail = paragraph[start..].trim();
        if !tail.is_empty() {
            out.push(tail);
        }
        out
    }

    /// True when `word` occurs in `haystack` bounded by non-alphanumerics, so
    /// `all` does not read out of `really` nor `any` out of `company`.
    fn contains_word(haystack: &str, word: &str) -> bool {
        haystack.match_indices(word).any(|(at, _)| {
            let before = haystack[..at].chars().next_back();
            let after = haystack[at + word.len()..].chars().next();
            !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
        })
    }

    /// The words [`quantifiers`] reads as universal quantification. An
    /// ENUMERATION, and the guard reaches no further than it does.
    const VOCABULARY: &[&str] = &[
        "every",
        "all",
        "any",
        "always",
        "none",
        "never",
        "specifies",
        "specified",
        "specification",
    ];

    /// The sentence with its backticked spans dropped: the text a quantifier
    /// must be spelled in to count as one.
    ///
    /// WHY: `contains_word` bounds on non-alphanumerics, so `all` reads out of a
    /// backticked `UnusableBoundary::ALL` — and the licence that word then
    /// demands is that same span. Quantifier and licence would be the same
    /// bytes, and the assertion could not fail. Locked by
    /// [`a_word_read_out_of_a_domain_token_is_not_a_quantifier`].
    ///
    /// An UNCLOSED final piece is prose, not a span, and is kept. [`sentences`]
    /// cuts on a period and can cut a span in half, leaving one half an odd
    /// backtick count; taking only the even pieces would drop every byte after
    /// the last backtick and report nothing — a SILENT miss, not a false alarm.
    /// Locked by [`a_quantifier_after_an_odd_backtick_count_is_still_read`].
    fn prose_outside_backticks(sentence: &str) -> String {
        let pieces: Vec<&str> = sentence.split('`').collect();
        let last = pieces.len() - 1;
        pieces
            .iter()
            .enumerate()
            .filter(|(at, _)| at % 2 == 0 || *at == last)
            .map(|(_, piece)| *piece)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The [`VOCABULARY`] word a sentence spells outside its backticks.
    fn quantifier_outside_backticks(sentence: &str) -> Option<&'static str> {
        let lowered = prose_outside_backticks(sentence).to_lowercase();
        VOCABULARY
            .iter()
            .copied()
            .find(|w| contains_word(&lowered, w))
    }

    /// The quantifier-bearing sentences of `paragraph`, tagged with whether a
    /// backticked span in THAT sentence resolves to a walked domain.
    ///
    /// Scope is the [`sentences`] unit rather than the paragraph, a narrowing
    /// locked by [`a_quantifier_is_licensed_only_by_its_own_sentence`].
    fn quantifiers<'a>(paragraph: &'a str, domains: &[&str]) -> Vec<(&'static str, &'a str, bool)> {
        sentences(paragraph)
            .into_iter()
            .filter_map(|sentence| {
                let word = quantifier_outside_backticks(sentence)?;
                let licensed = backticked_spans(sentence, "").any(|span| domains.contains(&span));
                Some((word, sentence, licensed))
            })
            .collect()
    }

    /// The quantifier-bearing sentences left unlicensed: what the guard
    /// REFUSES.
    ///
    /// Named so a fixture drives this decision too. Liveness proved on prose
    /// this file owns cannot depend on what the seam happens to say this week:
    /// a floor read off the seam would make quantifier-free prose — the end
    /// state the guard pushes toward — the failing case.
    fn unlicensed<'a>(paragraphs: &'a [String], domains: &[&str]) -> Vec<(&'static str, &'a str)> {
        paragraphs
            .iter()
            .flat_map(|paragraph| quantifiers(paragraph, domains))
            .filter(|(_, _, licensed)| !licensed)
            .map(|(word, sentence, _)| (word, sentence))
            .collect()
    }

    /// The refusal FIRES on an unlicensed quantifier and HOLDS on a licensed
    /// one, on text this test owns. Without the firing half, a `quantifiers`
    /// returning nothing would leave the live-seam guard green.
    #[test]
    fn the_licence_decision_refuses_an_unlicensed_quantifier_and_admits_a_licensed_one() {
        const DOMAINS: &[&str] = &["SPELLINGS"];
        let refused = vec!["Every row holds.".to_string()];
        assert_eq!(
            unlicensed(&refused, DOMAINS),
            vec![("every", "Every row holds.")]
        );
        let admitted = vec!["Every row of `SPELLINGS` holds.".to_string()];
        assert_eq!(unlicensed(&admitted, DOMAINS), vec![]);
    }

    /// The strip DROPS the spans and KEEPS the rest, whatever the quantifier's
    /// position relative to them. A span AHEAD of the quantifier separates the
    /// strip from a truncation at the first backtick; a span BEHIND it, and a
    /// sentence carrying two, separate it from a strip that keeps only one
    /// piece. Odd counts are
    /// [`a_quantifier_after_an_odd_backtick_count_is_still_read`].
    #[test]
    fn a_quantifier_spelled_after_a_backticked_span_is_still_read() {
        const DOMAINS: &[&str] = &["SPELLINGS"];
        assert_eq!(
            quantifiers("The `SPELLINGS` rows all hold.", DOMAINS),
            vec![("all", "The `SPELLINGS` rows all hold.", true)]
        );
        assert_eq!(
            quantifiers("All `SPELLINGS` rows hold.", DOMAINS),
            vec![("all", "All `SPELLINGS` rows hold.", true)]
        );
        assert_eq!(
            quantifiers("The `SPELLINGS` and `SENTENCES` rows all hold.", DOMAINS),
            vec![(
                "all",
                "The `SPELLINGS` and `SENTENCES` rows all hold.",
                true
            )]
        );
    }

    /// A word the reader can only find inside a domain token is not a claim the
    /// author made, and the span it would cite as licence is itself.
    #[test]
    fn a_word_read_out_of_a_domain_token_is_not_a_quantifier() {
        assert_eq!(
            quantifiers("The list is `UnusableBoundary::ALL`.", &["SPELLINGS"]),
            vec![]
        );
        assert_eq!(
            quantifiers("All rows hold.", &["SPELLINGS"]),
            vec![("all", "All rows hold.", false)]
        );
    }

    /// The licensing span sits in the quantifier's own sentence: a backtick a
    /// sentence away licenses nothing.
    #[test]
    fn a_quantifier_is_licensed_only_by_its_own_sentence() {
        const DOMAINS: &[&str] = &["SPELLINGS"];
        assert_eq!(
            quantifiers("Every row holds. The rows are `SPELLINGS`.", DOMAINS),
            vec![("every", "Every row holds.", false)]
        );
        assert_eq!(
            quantifiers("Every row of `SPELLINGS` holds.", DOMAINS),
            vec![("every", "Every row of `SPELLINGS` holds.", true)]
        );
    }

    /// A walk inside a block comment iterates nothing, so it may license
    /// nothing.
    #[test]
    fn a_commented_out_walk_licenses_no_prose() {
        let seam = "for row in LIVE {\n/* stale:\nfor row in DEAD {\n*/\nfor row in ALSO_LIVE {\n";
        assert_eq!(walked_domains(seam), vec!["LIVE", "ALSO_LIVE"]);
    }

    /// A walk spelled inside a string literal iterates nothing, so it may
    /// license nothing. Minting a domain from a fixture's text lets prose cite
    /// a table no code walks — the licence would be satisfied by a loop that
    /// never runs.
    #[test]
    fn a_walk_inside_a_string_literal_licenses_no_prose() {
        let seam = "for row in LIVE {\nlet fixture = \"\nfor row in FABRICATED {\n\";\nfor row in ALSO_LIVE {\n";
        assert_eq!(walked_domains(seam), vec!["LIVE", "ALSO_LIVE"]);
    }

    /// A backslash-escaped quote is text, not a delimiter. This fixture spells
    /// one real quote beside one escaped, so a count blind to the backslash
    /// reads the line as even, leaves the string state alone, and harvests the
    /// walk written inside the literal.
    #[test]
    fn an_escaped_quote_is_text_and_leaves_the_string_state_alone() {
        let seam = "for row in LIVE {\nlet fixture = \"a \\\" quote\nfor row in FABRICATED {\n\";\nfor row in ALSO_LIVE {\n";
        assert_eq!(walked_domains(seam), vec!["LIVE", "ALSO_LIVE"]);
    }

    /// A stray backtick ahead of a universal must not hide it. Taking only the
    /// even pieces drops every byte after the last backtick, and the failure is
    /// SILENT: the quantifier is never read, so nothing is reported and the
    /// seam guard stays green.
    ///
    /// Paired with [`a_quantifier_with_no_backtick_ahead_of_it_is_read`], which
    /// is the same sentence WITHOUT the backtick and holds either way — the
    /// pair separates the parity defect from a general failure to detect.
    #[test]
    fn a_quantifier_after_an_odd_backtick_count_is_still_read() {
        const DOMAINS: &[&str] = &["SPELLINGS"];
        let stray = "The ` marks every row.";
        assert_eq!(
            unlicensed(&[stray.to_string()], DOMAINS),
            vec![("every", stray)]
        );
    }

    /// The CONTROL for [`a_quantifier_after_an_odd_backtick_count_is_still_read`]:
    /// backtick-free, so no parity question arises and the refusal must fire
    /// whatever the strip does with unpaired pieces.
    #[test]
    fn a_quantifier_with_no_backtick_ahead_of_it_is_read() {
        const DOMAINS: &[&str] = &["SPELLINGS"];
        let control = "The marks every row.";
        assert_eq!(
            unlicensed(&[control.to_string()], DOMAINS),
            vec![("every", control)]
        );
    }

    /// Each spelling the guard treats as universal is read out of a sentence
    /// written here as literal prose.
    ///
    /// The sentences are written out rather than built from [`VOCABULARY`]:
    /// text built from the list under test moves whenever that list does. The
    /// set equality is order-insensitive and refuses a repeated spelling on
    /// either side, so a spelling added to [`VOCABULARY`] without a sentence
    /// reddens, a sentence added without a spelling reddens, and a spelling
    /// deleted from [`VOCABULARY`] alone reddens.
    ///
    /// RESIDUAL, by construction: a spelling deleted from [`VOCABULARY`]
    /// together with its sentence leaves the two sides equal, so this test
    /// cannot distinguish that vocabulary change from an intended one.
    #[test]
    fn each_universal_spelling_is_read_as_a_quantifier() {
        /// The sentence each spelling is read out of, written as prose. A
        /// multi-word spelling's sentence must be the one that shows which
        /// word [`quantifier_outside_backticks`] returns for it.
        const SPELLED_IN_PROSE: &[(&str, &str)] = &[
            ("every", "Every row holds."),
            ("all", "All rows hold."),
            ("any", "Any row holds."),
            ("always", "A row always holds."),
            ("none", "None of the rows hold."),
            ("never", "A row never holds."),
            ("specifies", "The header specifies the rows."),
            ("specified", "The rows are specified."),
            ("specification", "The specification names the rows."),
        ];
        let spelled: std::collections::BTreeSet<&str> =
            SPELLED_IN_PROSE.iter().map(|(word, _)| *word).collect();
        assert_eq!(
            spelled.len(),
            SPELLED_IN_PROSE.len(),
            "a spelling is written twice in this table"
        );
        let vocabulary: std::collections::BTreeSet<&str> = VOCABULARY.iter().copied().collect();
        assert_eq!(
            vocabulary.len(),
            VOCABULARY.len(),
            "a spelling is written twice in `VOCABULARY`"
        );
        assert_eq!(
            spelled, vocabulary,
            "this table and `VOCABULARY` disagree about which spellings exist"
        );
        for (word, sentence) in SPELLED_IN_PROSE {
            assert_eq!(
                quantifier_outside_backticks(sentence),
                Some(*word),
                "`{word}` is not read as a quantifier out of {sentence:?}"
            );
        }
    }

    /// The walk spans ALL paragraphs. The live-seam call passes many, so a
    /// walk narrowed to the first would report a seam whose later prose is
    /// unlicensed as compliant.
    #[test]
    fn unlicensed_reads_past_the_first_paragraph() {
        const DOMAINS: &[&str] = &["SPELLINGS"];
        let paragraphs = vec![
            "Rows of `SPELLINGS` all hold.".to_string(),
            "Every row holds.".to_string(),
        ];
        assert_eq!(
            unlicensed(&paragraphs, DOMAINS),
            vec![("every", "Every row holds.")]
        );
    }

    /// The scan takes lines OPENING `//`, joins a run into ONE paragraph, and
    /// ends the run at the first line that is not one. The paragraph is the
    /// unit a quantifier and its licence share, so a run cut or joined wrongly
    /// decides licensing over the wrong bytes — and the one other call site
    /// reads a COUNT, which a wrongly cut run still satisfies.
    #[test]
    fn doc_paragraphs_joins_a_comment_run_and_ends_it_at_code() {
        let seam = "    /// Every row holds.\n    /// The rows are `SPELLINGS`.\n    for row in SPELLINGS {\n    // A second run.\n    let x = 1; // trailing, unread\n";
        assert_eq!(
            doc_paragraphs(seam),
            vec![
                " Every row holds. The rows are `SPELLINGS`.".to_string(),
                " A second run.".to_string(),
            ]
        );
    }

    /// A universal claim about the PREDICATE rots the moment the predicate
    /// moves, and an author sweeping their own prose catches some and misses
    /// some BY CONSTRUCTION — writing a universal is the default when
    /// documenting a predicate, so the sweep is not an oracle. This is.
    ///
    /// A quantifier is licensed by a domain [`walked_domains`] resolves,
    /// backticked in the quantifier's OWN [`sentences`] unit — and it must be
    /// spelled OUTSIDE those backticks, or the token would license the word read
    /// out of it. Prose backticking
    /// a table a test walks quantifies over ROWS, which the row-reconciliation
    /// tests already check, rather than over the predicate's inputs, which
    /// nothing checks. So the seam keeps its true table-quantified sentences and
    /// loses the rest.
    ///
    /// The sentence IS the association. Inside it the tie is CO-OCCURRENCE, not
    /// a parse of what the quantifier ranges over — nothing here reads scope.
    ///
    /// RESIDUAL, open, and NOT enumerable — what follows is the known part.
    /// The vocabulary is a closed word list, so a universal spelled outside it
    /// is invisible, and the quantifier-free completeness claim is the shape
    /// that reached this seam. Only a line OPENING `//` is prose to this scan,
    /// so string literals — panic bodies inside the [`unusable_boundary!`]
    /// invocation, assertion messages — the interior of a block comment, and a
    /// comment trailing code go unread. Prose outside the seam markers is
    /// ungoverned, this docstring included. A run closed by the seam's end
    /// rather than by a line of code is never flushed, so prose written last is
    /// unread. And a sentence naming a walked table
    /// for an unrelated reason licenses whatever else it quantifies over.
    #[test]
    fn the_seams_prose_quantifies_universally_only_over_a_domain_a_test_walks() {
        let seam = prose_seam(include_str!("lib.rs"));
        let domains = walked_domains(seam);
        assert!(
            !domains.is_empty(),
            "the seam walks no table, so nothing in it can license a quantifier"
        );

        let paragraphs = doc_paragraphs(seam);
        assert!(
            paragraphs.len() >= 20,
            "the scan must reach the seam's prose, got {} paragraphs",
            paragraphs.len()
        );
        // Quantifier-free seam prose is the end state this guard pushes
        // toward, so it must be the GREEN case; floored here, compliance would
        // be the failing case. WHAT THE FIXTURES FLOOR IS NARROWER THAN THIS
        // CALL: they drive `unlicensed` on text they own, never this chain over
        // real bytes. The asserts above floor `walked_domains` and
        // `doc_paragraphs`; `sentences` and `quantifier_outside_backticks` are
        // floored by NOTHING here, and either returning nothing leaves this
        // green. Their fixtures are the only thing keeping the scan live.
        let refused = unlicensed(&paragraphs, &domains);
        assert!(
            refused.is_empty(),
            "a quantifier here ranges over the predicate, not over a table \
             a test walks ({domains:?}); state it as rows or drop it: {refused:?}"
        );
    }

    /// The ANCHOR surface: spans opening with the wire-name prefix. WIDER than
    /// what [`documented_wire_names`] resolves, which additionally skips `::`
    /// paths — so a Rust path may anchor a region it names no tool in. That is
    /// deliberate, and it is what makes `error.rs` anchorable at all. A bare
    /// `hylla` crate mention and a `hylla-` hyphenated path are outside the
    /// prefix, so neither anchors anything.
    fn wire_name_spans<'a>(
        prose: &'a str,
        doc_marker: &'a str,
    ) -> impl Iterator<Item = &'a str> + 'a {
        backticked_spans(prose, doc_marker).filter(|span| span.starts_with("hylla_"))
    }

    /// `registry.rs` and `error.rs` name tools in module headers, variant docs
    /// and inline array comments — prose no header oracle reads, where a dotted
    /// or globbed spelling is invisible to a filter matching only the
    /// underscored form. A fabricated name in that prose fails the build at the
    /// span that writes it.
    ///
    /// Scope is the shipped region of each file, and within it the comment form
    /// [`backticked_spans`] reads: a line OPENING with `//`. A comment trailing
    /// code, and a block-comment line that does not itself open that way, are
    /// outside it.
    #[test]
    fn every_wire_name_in_the_registry_and_error_prose_names_a_registry_entry() {
        // Each anchor is the file's deepest `hylla_`-prefixed span, and the
        // assertion below holds it in that POSITION rather than merely present.
        const SOURCES: &[(&str, &str, &str)] = &[
            ("registry.rs", include_str!("registry.rs"), "hylla_gdd_read"),
            (
                "error.rs",
                include_str!("error.rs"),
                "hylla_settings::SettingsDb::lsp_set",
            ),
        ];

        for (path, src, deepest) in SOURCES {
            let prose = shipped_region(path, src);
            assert_registered(&documented_wire_names(prose, "//"), path);
            assert_eq!(
                wire_name_spans(prose, "//").last(),
                Some(*deepest),
                "{path}: `{deepest}` is no longer the deepest `hylla_` span in \
                 the scanned region — the scan stopped short of it, it was \
                 deleted or renamed, or a newer span sits below it and the prose \
                 between them is unguarded"
            );
        }
    }

    /// `#[tool(name = "…")]` IS the routing fact, so the tools a file routes are
    /// read off its own bytes.
    fn routed_wire_names(src: &str) -> std::collections::BTreeSet<String> {
        src.lines()
            .filter_map(|l| l.trim().strip_prefix("name = \""))
            .filter_map(|rest| rest.split('"').next())
            .filter(|n| n.starts_with("hylla_"))
            .map(str::to_string)
            .collect()
    }

    /// The [`tools`] module docs assert which `hylla_*` tools each submodule
    /// ships, and no other test reads that prose — an unoracled surface where
    /// false claims accumulated. Scans the block's own bytes so a documented
    /// name that is absent from [`crate::registry::REGISTRY`], or registered
    /// `planned`, fails the build.
    #[test]
    fn every_wire_name_in_the_tools_module_docs_is_a_live_registry_entry() {
        const SRC: &str = include_str!("lib.rs");
        let block = SRC
            .split_once("pub mod tools {")
            .expect("the tools module block opens")
            .1
            .split_once("\n}\n")
            .expect("the tools module block closes")
            .0;

        let names = documented_wire_names(block, "///");
        assert_live(&names, "the tools module docs");
        assert!(
            names.len() >= 20,
            "the scan must reach the documented wire surface, got {} names",
            names.len()
        );
    }

    /// Same oracle one file deeper, where the FILE IS THE MODULE: a header's
    /// summary paragraph is checked against the tools that same file routes, so
    /// a live name filed under the wrong module no longer passes. Bidirectional
    /// — a routed tool the header omits is the defect `tools/gdd.rs` carried.
    ///
    /// Only the summary paragraph binds; later prose may reference sibling
    /// modules' tools.
    #[test]
    fn every_tools_module_header_states_exactly_the_wire_surface_that_file_routes() {
        const HEADERS: &[(&str, &str)] = &[
            (
                "tools/admin_agent_types.rs",
                include_str!("tools/admin_agent_types.rs"),
            ),
            (
                "tools/admin_artifact_types.rs",
                include_str!("tools/admin_artifact_types.rs"),
            ),
            (
                "tools/admin_declared_runs.rs",
                include_str!("tools/admin_declared_runs.rs"),
            ),
            (
                "tools/admin_groups.rs",
                include_str!("tools/admin_groups.rs"),
            ),
            (
                "tools/admin_harnesses.rs",
                include_str!("tools/admin_harnesses.rs"),
            ),
            (
                "tools/admin_node_types.rs",
                include_str!("tools/admin_node_types.rs"),
            ),
            (
                "tools/admin_phone_link.rs",
                include_str!("tools/admin_phone_link.rs"),
            ),
            (
                "tools/admin_prompts.rs",
                include_str!("tools/admin_prompts.rs"),
            ),
            (
                "tools/admin_routes.rs",
                include_str!("tools/admin_routes.rs"),
            ),
            (
                "tools/admin_workflows.rs",
                include_str!("tools/admin_workflows.rs"),
            ),
            ("tools/board_name.rs", include_str!("tools/board_name.rs")),
            ("tools/analytics.rs", include_str!("tools/analytics.rs")),
            ("tools/audit.rs", include_str!("tools/audit.rs")),
            (
                "tools/board_embed_failed.rs",
                include_str!("tools/board_embed_failed.rs"),
            ),
            (
                "tools/board_search.rs",
                include_str!("tools/board_search.rs"),
            ),
            (
                "tools/board_catchup.rs",
                include_str!("tools/board_catchup.rs"),
            ),
            (
                "tools/board_delivery.rs",
                include_str!("tools/board_delivery.rs"),
            ),
            ("tools/card.rs", include_str!("tools/card.rs")),
            (
                "tools/concept_flow.rs",
                include_str!("tools/concept_flow.rs"),
            ),
            ("tools/concepts.rs", include_str!("tools/concepts.rs")),
            ("tools/enrich.rs", include_str!("tools/enrich.rs")),
            ("tools/gdd.rs", include_str!("tools/gdd.rs")),
            ("tools/ingest.rs", include_str!("tools/ingest.rs")),
            ("tools/link.rs", include_str!("tools/link.rs")),
            ("tools/query.rs", include_str!("tools/query.rs")),
            ("tools/read.rs", include_str!("tools/read.rs")),
            ("tools/resolve.rs", include_str!("tools/resolve.rs")),
            ("tools/search.rs", include_str!("tools/search.rs")),
            ("tools/settings.rs", include_str!("tools/settings.rs")),
            (
                "tools/settings_request.rs",
                include_str!("tools/settings_request.rs"),
            ),
            ("tools/skill.rs", include_str!("tools/skill.rs")),
            ("tools/terminal.rs", include_str!("tools/terminal.rs")),
            (
                "tools/workflow_run.rs",
                include_str!("tools/workflow_run.rs"),
            ),
        ];

        let mut swept: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for (path, src) in HEADERS {
            let summary = src
                .lines()
                .take_while(|l| l.starts_with("//!") && l.trim_end() != "//!")
                .collect::<Vec<_>>()
                .join("\n");
            let documented = documented_wire_names(&summary, "//!");
            assert_live(&documented, path);

            let routed = routed_wire_names(src);
            for name in &documented {
                assert!(
                    routed.contains(name),
                    "{path}'s header claims `{name}`, which {path} does not route"
                );
            }
            for name in &routed {
                assert!(
                    documented.contains(name),
                    "{path} routes `{name}`, which its header summary does not state"
                );
            }
            swept.extend(routed);
        }

        let live: std::collections::BTreeSet<&str> = crate::registry::REGISTRY
            .iter()
            .filter(|t| !t.planned)
            .map(|t| t.wire_name)
            .collect();
        let swept_refs: std::collections::BTreeSet<&str> =
            swept.iter().map(String::as_str).collect();
        assert_eq!(
            swept_refs, live,
            "the header table must cover every live registry tool — a tools/*.rs \
             file missing from it is an unoracled header"
        );
    }
}

/// AUTHORITY CONFORMANCE SWEEP (G14-B5) — the invariant gate that FAILS the
/// build when a FUTURE `R`/`RProjection` tool is added WITHOUT the bounded-read
/// authority contract, so the next tool cannot silently skip it. Every leg is
/// table-driven from [`crate::registry::REGISTRY`] (never a hand-listed tool
/// array): a new live read-class entry is swept in automatically and trips the
/// gate until it carries the contract.
///
/// Three legs:
///   1. [`tests_conformance::every_live_read_tool_is_routed_and_mandates_the_authority_contract`]
///      — SCHEMA leg (generic, straight off the live combined router): every
///      live `R`/`RProjection` entry IS routed AND its wire schema mandates
///      `artifact_id`+`branch` (missing-authority → deserialization rejection),
///      offers an OPTIONAL `version_pin` (absent = latest), and sets
///      `additionalProperties:false` (unknown extra field → rejection).
///   2. [`tests_conformance::bound_server_refuses_every_read_class_off_scope_with_zero_graph_data`]
///      — BEHAVIORAL leg (real in-memory SQLite, two branches, secret content
///      on `dev`, server bound to `main`): for EACH swept name the shared
///      [`HyllaServer::resolve_authority`] funnel refuses artifact-B /
///      branch-`dev` / snapshot-`N+1` with the stable typed tag, and the FULL
///      serialized wire error carries ZERO graph data (no seeded id/label/
///      content) — the G14-D zero-data leg.
///   3. [`tests_conformance::missing_authority_is_typed_and_pre_storage_for_every_read_class`]
///      — an empty (present-but-invalid) authority tuple is a typed
///      `authority-missing` refusal resolved BEFORE any storage touch.
///
/// LIMITATION (fail-loud honest, not a silent gap): a per-tool live JSON-RPC
/// round trip through the router is NOT reachable from this crate's tests —
/// rmcp's `Peer`/`RequestContext` constructor is crate-private AND the `client`
/// role is absent from the workspace feature pin (`server`+`transport-io`
/// only); builders may not add features. The behavioral legs therefore drive
/// the ONE shared `resolve_authority` choke point EVERY read tool's body
/// funnels through (that every tool DOES funnel through it is locked by leg 1's
/// schema gate + the U5 routed-parity suite above), which is exactly where the
/// artifact/branch/snapshot refusals + error-body hygiene live.
#[cfg(test)]
mod tests_conformance {
    use std::sync::Arc;

    use hylla_model::{
        ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotPredicate,
        SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    use super::*;
    use crate::authority::{AuthorityBinding, VersionPin};
    use crate::registry::{AuthorityClass, REGISTRY};
    use crate::tools::search::ToolError;

    /// Unique dev-branch graph data that must NEVER appear in a refusal body.
    const SECRET_NAME: &str = "SUPERSECRETdevpayloadA1B2";
    const SECRET_CONTENT: &str = "SECRETcontentbodyZZ9-do-not-leak";
    const SECRET_SEGMENT: &str = "supersecretsegmentfile.rs";

    fn main_ref() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/g14b5-fixture", "main").unwrap()
    }

    fn dev_ref() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/g14b5-fixture", "dev").unwrap()
    }

    /// THE swept set: every live (`!planned`) registry entry classified `R` or
    /// `RProjection`. The single source the whole sweep iterates — a new read
    /// tool lands here automatically the moment it is registered.
    fn live_read_class_wire_names() -> Vec<&'static str> {
        let names: Vec<&'static str> = REGISTRY
            .iter()
            .filter(|t| {
                !t.planned && matches!(t.authority, AuthorityClass::R | AuthorityClass::RProjection)
            })
            .map(|t| t.wire_name)
            .collect();
        assert!(
            !names.is_empty(),
            "the sweep must cover at least one live read-class tool"
        );
        names
    }

    fn plain_node(a: &ArtifactRef, seg: &str, kind: &str, name: &str, snap: Snapshot) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(a).segment(seg).build(),
                scope: Scope::Artifact(a.clone()),
                kind: kind.into(),
                name: name.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(snap),
            enrichment: None,
            position: None,
        }
    }

    fn changeset(scope: Scope, nodes: Vec<Node>) -> ChangeSet {
        ChangeSet {
            scope,
            evict_file_paths: Vec::new(),
            nodes,
            edges: Vec::new(),
        }
    }

    /// A real in-memory store seeded with an innocuous `main` node and a
    /// SECRET-labelled `dev` node (name + content + id-segment all carry the
    /// secret), plus a `HyllaServer` bound to `main` @ committed band 1. Returns
    /// the server and the secret dev node's full id string (the exact bytes a
    /// leak would surface). The store genuinely HOLDS the secret so the
    /// zero-leak result is real, not an empty-store artifact.
    async fn bound_to_main_server() -> (HyllaServer, String) {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let main = main_ref();
        let dev = dev_ref();
        let one = Snapshot::committed(1).unwrap();

        let main_node = plain_node(&main, "main_ok.rs", "code.Function", "mainok", one);
        let mut dev_node = plain_node(&dev, SECRET_SEGMENT, "code.Function", SECRET_NAME, one);
        dev_node.core.content = Some(SECRET_CONTENT.into());
        let secret_id = dev_node.core.id.to_string();

        storage
            .apply(changeset(Scope::Artifact(main.clone()), vec![main_node]))
            .await
            .expect("apply main");
        storage
            .apply(changeset(Scope::Artifact(dev.clone()), vec![dev_node]))
            .await
            .expect("apply dev secret");

        let binding = AuthorityBinding {
            artifact: main.clone(),
            version_pin: VersionPin::Snapshot(one),
            version_range: None,
            identity: None,
        };
        let server = HyllaServer::new(
            ScopeBinding::unrestricted().with_authority(Some(binding)),
            Arc::new(storage),
        );
        (server, secret_id)
    }

    /// Drives the shared `resolve_authority` funnel and returns the typed
    /// [`McpError`] refusal — the choke point every read tool routes through.
    /// A success (or a non-`Scope` error) is a fail-loud conformance failure.
    async fn refuse(
        server: &HyllaServer,
        name: &str,
        artifact_id: &str,
        branch: &str,
        pin: &str,
        what: &str,
    ) -> McpError {
        match server
            .resolve_authority(artifact_id.to_string(), branch.to_string(), Some(pin), None)
            .await
        {
            Ok(_) => panic!("{name}: {what} must be refused, but resolve_authority succeeded"),
            Err(ToolError::Scope(m)) => m,
            Err(other) => panic!("{name}: {what} expected a typed McpError refusal, got {other:?}"),
        }
    }

    /// Serializes the FULL wire error a refusal maps to (`McpError` →
    /// `rmcp::ErrorData` → JSON) and asserts it carries the stable machine tag
    /// AND leaks none of the seeded graph-data strings.
    fn assert_tagged_and_leak_free(
        name: &str,
        err: McpError,
        expected_tag: &str,
        secrets: &[&str],
    ) {
        let data: rmcp::ErrorData = err.into();
        let wire = serde_json::to_string(&data).expect("error data serializes");
        assert!(
            wire.contains(expected_tag),
            "{name}: refusal must carry the stable tag `{expected_tag}` — got {wire}"
        );
        for secret in secrets {
            assert!(
                !wire.contains(secret),
                "{name}: refusal wire body leaked graph data `{secret}` — {wire}"
            );
        }
    }

    /// Leg 1 (AC1a schema + AC1b): every live read-class registry entry is
    /// routed and its wire schema mandates the authority triple + rejects
    /// unknown fields. Generic — reads schemas straight off the live combined
    /// router, so a new tool is swept automatically.
    #[tokio::test]
    async fn every_live_read_tool_is_routed_and_mandates_the_authority_contract() {
        let schemas: std::collections::HashMap<
            String,
            std::sync::Arc<serde_json::Map<String, Value>>,
        > = HyllaServer::combined_tool_router()
            .list_all()
            .into_iter()
            .map(|t| (t.name.to_string(), t.input_schema))
            .collect();

        for name in live_read_class_wire_names() {
            let schema = schemas.get(name).unwrap_or_else(|| {
                panic!(
                    "{name} is classified R/RProjection in REGISTRY but has NO routed \
                     implementation — a read-class tool cannot exist unrouted"
                )
            });

            // AC1b: an unknown/extra wire field must be rejected, never dropped.
            assert_eq!(
                schema.get("additionalProperties"),
                Some(&Value::Bool(false)),
                "{name} must set deny_unknown_fields (additionalProperties:false) so an \
                 extra wire field is rejected, not silently ignored"
            );

            // AC1a: the artifact and branch are schema-mandatory, so a request that
            // omits either fails deserialization before any handler/storage.
            let required = schema
                .get("required")
                .and_then(Value::as_array)
                .unwrap_or_else(|| {
                    panic!("{name} schema has no `required` array — authority is not mandatory")
                });
            let requires = |field: &str| required.iter().any(|v| v.as_str() == Some(field));
            for field in ["artifact_id", "branch"] {
                assert!(
                    requires(field),
                    "{name} must make `{field}` mandatory (schema `required`) so a \
                     missing-authority call is rejected at deserialization"
                );
            }
            // The pin is offered and optional — absent means latest.
            assert!(
                schema
                    .get("properties")
                    .and_then(Value::as_object)
                    .is_some_and(|props| props.contains_key("version_pin")),
                "{name} must offer `version_pin`"
            );
            assert!(
                !requires("version_pin"),
                "{name} must not require `version_pin`: a query with no pin asks for the latest"
            );
        }
    }

    /// Leg 2 (AC2 bound matrix + AC3 zero-data e2e): a main-bound server refuses
    /// an off-scope artifact / off-branch (`dev`) / snapshot-past-ceiling call
    /// for EVERY swept read tool with the stable typed tag, and no refusal body
    /// leaks the secret dev-branch content seeded in a REAL store.
    #[tokio::test]
    async fn bound_server_refuses_every_read_class_off_scope_with_zero_graph_data() {
        let (server, secret_id) = bound_to_main_server().await;
        let main = main_ref();
        let secrets = [
            SECRET_NAME,
            SECRET_CONTENT,
            secret_id.as_str(),
            SECRET_SEGMENT,
        ];

        for name in live_read_class_wire_names() {
            // (i) artifact B — outside the bound artifact.
            let err = refuse(
                &server,
                name,
                "github.com/hylla-io/g14b5-OTHER",
                "main",
                "@LATEST",
                "an off-scope artifact",
            )
            .await;
            assert_eq!(
                err,
                McpError::ArtifactOutOfScope {
                    artifact_id: "github.com/hylla-io/g14b5-OTHER".into(),
                },
                "{name}: artifact B must be artifact-out-of-scope"
            );
            assert_tagged_and_leak_free(name, err, "artifact-out-of-scope", &secrets);

            // (ii) branch dev — the SECRET branch; must never surface its data.
            let err = refuse(
                &server,
                name,
                main.artifact_id.as_str(),
                "dev",
                "@LATEST",
                "an off-branch (dev) call",
            )
            .await;
            assert_eq!(
                err,
                McpError::BranchMismatch {
                    requested: "dev".into(),
                    pinned: "main".into(),
                },
                "{name}: branch dev must be branch-mismatch"
            );
            assert_tagged_and_leak_free(name, err, "branch-mismatch", &secrets);

            // (iii) snapshot N+1 — band 2, past the pinned band-1 ceiling.
            let err = refuse(
                &server,
                name,
                main.artifact_id.as_str(),
                "main",
                "snapshot:2000000",
                "a snapshot past the pinned ceiling",
            )
            .await;
            assert_eq!(
                err,
                McpError::SnapshotBoundExceeded {
                    requested: Snapshot::committed(2).unwrap().value(),
                    ceiling: Snapshot::committed(1).unwrap().value(),
                },
                "{name}: snapshot N+1 must be snapshot-bound-exceeded"
            );
            assert_tagged_and_leak_free(name, err, "snapshot-bound-exceeded", &secrets);
        }
    }

    /// AC1c: a well-formed, in-scope, at-ceiling bound call resolves to a
    /// concrete [`BoundedRead`] pinned to the bound artifact+snapshot — the
    /// success shape the shared funnel returns for every read tool.
    #[tokio::test]
    async fn a_well_formed_in_scope_bound_call_resolves_to_a_concrete_bounded_read() {
        let (server, _secret) = bound_to_main_server().await;
        let main = main_ref();
        for name in live_read_class_wire_names() {
            let bounded = server
                .resolve_authority(
                    main.artifact_id.to_string(),
                    "main".into(),
                    Some("snapshot:1000000"),
                    None,
                )
                .await
                .unwrap_or_else(|e| {
                    panic!("{name}: an in-scope at-ceiling bound call must succeed: {e:?}")
                });
            assert_eq!(
                bounded.at,
                SnapshotPredicate::At(Snapshot::committed(1).unwrap()),
                "{name}: the resolved read point is the pinned committed snapshot"
            );
            assert_eq!(
                bounded.artifact_ref, main,
                "{name}: pinned to the bound artifact"
            );
        }
    }

    /// Leg 3 (AC1a resolve-level): an empty (present-but-invalid) authority
    /// tuple is a typed `authority-missing` refusal resolved BEFORE any storage
    /// touch — no secret from the seeded store can surface.
    #[tokio::test]
    async fn missing_authority_is_typed_and_pre_storage_for_every_read_class() {
        let (server, secret_id) = bound_to_main_server().await;
        let secrets = [
            SECRET_NAME,
            SECRET_CONTENT,
            secret_id.as_str(),
            SECRET_SEGMENT,
        ];
        for name in live_read_class_wire_names() {
            let err = refuse(
                &server,
                name,
                "",
                "main",
                "@LATEST",
                "an empty artifact_id (missing authority)",
            )
            .await;
            assert!(
                matches!(err, McpError::AuthorityMissing { .. }),
                "{name}: an empty artifact_id must be a typed authority-missing refusal, got {err:?}"
            );
            assert_tagged_and_leak_free(name, err, "authority-missing", &secrets);
        }
    }

    /// At the shared funnel: unbound, an absent pin resolves to HEAD
    /// exactly as `@LATEST` does. A bound spawn whose ceiling sits behind HEAD
    /// reads its ceiling, and an explicit `@LATEST` past it still refuses.
    #[tokio::test]
    async fn an_absent_pin_is_the_latest_the_caller_may_read() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let main = main_ref();
        let one = Snapshot::committed(1).unwrap();
        let two = Snapshot::committed(2).unwrap();
        for (seg, snap) in [("one.rs", one), ("two.rs", two)] {
            storage
                .apply(changeset(
                    Scope::Artifact(main.clone()),
                    vec![plain_node(&main, seg, "code.Function", seg, snap)],
                ))
                .await
                .expect("apply band");
        }
        let storage = Arc::new(storage);

        let unbound = HyllaServer::new(ScopeBinding::unrestricted(), storage.clone());
        let absent = unbound
            .resolve_authority(main.artifact_id.to_string(), "main".into(), None, None)
            .await
            .expect("an absent pin resolves");
        let latest = unbound
            .resolve_authority(
                main.artifact_id.to_string(),
                "main".into(),
                Some("@LATEST"),
                None,
            )
            .await
            .expect("@LATEST resolves");
        assert_eq!(absent, latest);
        assert_eq!(absent.at, SnapshotPredicate::At(two));

        let binding = AuthorityBinding {
            artifact: main.clone(),
            version_pin: VersionPin::Snapshot(one),
            version_range: None,
            identity: None,
        };
        let bound = HyllaServer::new(
            ScopeBinding::unrestricted().with_authority(Some(binding)),
            storage,
        );
        let at_ceiling = bound
            .resolve_authority(main.artifact_id.to_string(), "main".into(), None, None)
            .await
            .expect("an absent pin on a bound spawn reads its ceiling");
        assert_eq!(at_ceiling.at, SnapshotPredicate::At(one));

        let err = match bound
            .resolve_authority(
                main.artifact_id.to_string(),
                "main".into(),
                Some("@LATEST"),
                None,
            )
            .await
        {
            Err(ToolError::Scope(err)) => err,
            other => panic!("an explicit @LATEST past the ceiling must refuse, got {other:?}"),
        };
        assert_eq!(
            err,
            McpError::SnapshotBoundExceeded {
                requested: two.value(),
                ceiling: one.value(),
            }
        );
        assert_tagged_and_leak_free("explicit @LATEST", err, "snapshot-bound-exceeded", &[]);
    }
}

/// How a served session ends, over the pinned rmcp's real service loop and an in-process byte
/// pipe each way, so a client can stop reading while it still holds its write end open.
#[cfg(test)]
mod tests_session_end {
    mod audit_close;
    mod probes;
    mod transport;
    use std::sync::Arc;
    use std::time::Duration;

    use hylla_storage_sqlite::SqliteStorage;
    use rmcp::RoleServer;
    use rmcp::service::{Peer, QuitReason, RunningService, ServiceError};
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader, DuplexStream};

    use super::*;

    /// Only a backstop for a serve that never ends; every verdict is the serve's own result.
    const BACKSTOP: Duration = Duration::from_secs(30);

    /// The client's side: what it writes is the serve's stdin, what it reads is its stdout.
    pub(crate) struct Client {
        pub(crate) init: serde_json::Value,
        writes: Option<DuplexStream>,
        reads: Option<BufReader<DuplexStream>>,
    }

    impl Client {
        pub(crate) async fn send(&mut self, line: &serde_json::Value) {
            let writes = self.writes.as_mut().expect("client still writing");
            writes
                .write_all(format!("{line}\n").as_bytes())
                .await
                .expect("write to the serve");
            writes.flush().await.expect("flush to the serve");
        }

        /// The next line the serve wrote; `None` once it closed its end.
        pub(crate) async fn line(&mut self) -> Option<serde_json::Value> {
            self.frame().await.map(|(_, value)| value)
        }

        pub(crate) async fn frame(&mut self) -> Option<(usize, serde_json::Value)> {
            let mut raw = Vec::new();
            let read = self
                .reads
                .as_mut()
                .expect("client still reading")
                .read_until(b'\n', &mut raw)
                .await
                .expect("read from the serve");
            (read > 0).then(|| {
                assert_eq!(raw.last(), Some(&b'\n'), "incomplete JSON-RPC frame");
                (read, serde_json::from_slice(&raw).expect("a JSON-RPC line"))
            })
        }
    }

    async fn server() -> HyllaServer {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
    }

    /// A served session past its handshake, with the client holding both ends.
    async fn served() -> (RunningService<RoleServer, HyllaServer>, Client) {
        served_through(64 * 1024).await
    }

    /// As [`served`], each byte pipe holding at most `capacity` bytes: a line longer than
    /// that is sent only once the client has read all of it but at most `capacity` bytes.
    pub(crate) async fn served_through(
        capacity: usize,
    ) -> (RunningService<RoleServer, HyllaServer>, Client) {
        serve_fixture(server().await, capacity).await
    }

    pub(crate) async fn serve_fixture(
        server: HyllaServer,
        capacity: usize,
    ) -> (RunningService<RoleServer, HyllaServer>, Client) {
        use rmcp::ServiceExt as _;
        let (client_writes, server_reads) = tokio::io::duplex(capacity);
        let (server_writes, client_reads) = tokio::io::duplex(capacity);
        let mut client = Client {
            init: serde_json::Value::Null,
            writes: Some(client_writes),
            reads: Some(BufReader::new(client_reads)),
        };
        let (running, ()) = tokio::join!(server.serve((server_reads, server_writes)), async {
            client
                .send(&serde_json::json!({
                    "jsonrpc": "2.0", "id": 1, "method": "initialize",
                    "params": {
                        "protocolVersion": "2025-11-25",
                        "capabilities": {},
                        "clientInfo": {"name": "session-end-test", "version": "0.1.0"},
                    },
                }))
                .await;
            let init = client.line().await.expect("initialize answered");
            assert_eq!(init["id"], serde_json::json!(1), "{init}");
            client.init = init["result"].clone();
            client
                .send(&serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
                .await;
        });
        (running.expect("handshake"), client)
    }

    /// Sends until the transport reports itself closed, as the board watcher does.
    async fn watch_until_closed(
        peer: Peer<RoleServer>,
    ) -> Result<(), board_channel::BoardChannelError> {
        loop {
            match peer.notify_tool_list_changed().await {
                Ok(()) => tokio::time::sleep(Duration::from_millis(5)).await,
                Err(ServiceError::TransportClosed) => return Ok(()),
                Err(other) => return Err(board_channel::BoardChannelError::Send(other)),
            }
        }
    }

    /// The pinned rmcp's contract the session's ending rests on: a send reports the transport
    /// closed only once the service loop has ended, whatever ended it. A failed write while the
    /// loop runs is a different error, and the loop goes on.
    #[tokio::test(flavor = "multi_thread")]
    async fn rmcp_reports_a_closed_transport_only_once_its_service_loop_has_ended() {
        // The client stops reading but keeps writing.
        let (running, mut client) = served().await;
        let peer = running.peer().clone();
        drop(client.reads.take());
        for attempt in 0..2 {
            match peer.notify_tool_list_changed().await {
                Err(ServiceError::TransportSend(_)) => {}
                other => panic!("attempt {attempt}: a failed write, not {other:?}"),
            }
            assert!(!peer.is_transport_closed(), "attempt {attempt}");
        }
        // A line the serve must answer, and cannot: the loop ends with the client still writing.
        client.send(&serde_json::json!({"jsonrpc": "2.0"})).await;
        let quit = tokio::time::timeout(BACKSTOP, running.waiting())
            .await
            .expect("the loop ends")
            .expect("join");
        assert!(matches!(quit, QuitReason::Closed), "{quit:?}");
        assert!(client.writes.is_some(), "the client still writes");
        assert!(matches!(
            peer.notify_tool_list_changed().await,
            Err(ServiceError::TransportClosed)
        ));

        // Cancelled, with the client holding both ends.
        let (running, client) = served().await;
        let peer = running.peer().clone();
        running.cancellation_token().cancel();
        let quit = running.waiting().await.expect("join");
        assert!(matches!(quit, QuitReason::Cancelled), "{quit:?}");
        assert!(matches!(
            peer.notify_tool_list_changed().await,
            Err(ServiceError::TransportClosed)
        ));
        drop(client);

        // The client leaves: EOF on the serve's stdin.
        let (running, mut client) = served().await;
        let peer = running.peer().clone();
        drop(client.writes.take());
        let quit = running.waiting().await.expect("join");
        assert!(matches!(quit, QuitReason::Closed), "{quit:?}");
        assert!(matches!(
            peer.notify_tool_list_changed().await,
            Err(ServiceError::TransportClosed)
        ));
    }

    /// A watcher that reports the transport closed while the session still serves ends the serve
    /// loudly, and the session stops answering, though its client still holds stdin open.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_channel_that_stops_while_the_session_serves_ends_the_serve_loudly() {
        let (running, mut client) = served().await;
        client
            .send(&serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}))
            .await;
        let tools = client.line().await.expect("the session serves tools");
        assert_eq!(tools["id"], serde_json::json!(2), "{tools}");
        let ended = tokio::time::timeout(BACKSTOP, supervise(running, async { Ok(()) }))
            .await
            .expect("the serve kept serving with no board channel");
        let err = ended.expect_err("a session with no channel must not end cleanly");
        assert!(matches!(err, ServeStdioError::ChannelStopped), "{err:?}");
        let said = err.to_string();
        assert!(!said.contains('\n'), "one line: {said:?}");
        assert!(said.contains("/mcp"), "names the way back: {said:?}");
        assert_eq!(client.line().await, None, "the session's stdout stays open");
        assert!(client.writes.is_some(), "the client still writes");
    }

    /// The client leaving ends the serve cleanly, whether the loop or the watcher sees it first.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_client_that_leaves_ends_the_serve_cleanly_whoever_sees_it_first() {
        for round in 0..16 {
            let (running, mut client) = served().await;
            let watch = watch_until_closed(running.peer().clone());
            drop(client.writes.take());
            let ended = tokio::time::timeout(BACKSTOP, supervise(running, watch))
                .await
                .unwrap_or_else(|_| panic!("round {round}: the serve outlived its client"));
            assert!(ended.is_ok(), "round {round}: {ended:?}");
        }
    }

    /// Only a closed transport ends a session cleanly.
    #[tokio::test(flavor = "multi_thread")]
    async fn only_a_closed_transport_ends_a_session_cleanly() {
        assert!(session_ended(QuitReason::Closed).is_ok());
        let cancelled = session_ended(QuitReason::Cancelled).expect_err("cancelled is not clean");
        assert!(
            matches!(&cancelled, ServeStdioError::Stopped { reason } if reason == "Cancelled"),
            "{cancelled:?}"
        );
        let panicked = tokio::spawn(async { panic!("a send task panics") })
            .await
            .expect_err("the task panicked");
        let joined =
            session_ended(QuitReason::JoinError(panicked)).expect_err("a panic is not clean");
        assert!(matches!(joined, ServeStdioError::Join(_)), "{joined:?}");
    }

    /// `err` and its causes as the CLI prints them: each cause after the last, joined by ": ".
    fn as_the_cli_prints(err: &(dyn std::error::Error + 'static)) -> String {
        let mut said = vec![err.to_string()];
        let mut cause = err.source();
        while let Some(current) = cause {
            said.push(current.to_string());
            cause = current.source();
        }
        said.join(": ")
    }

    /// A finished answer passes through as it is. One that asks the client for input is refused
    /// under its own `hylla_error` code, naming the tool, so a caller can tell it from any other
    /// internal error.
    #[test]
    fn only_a_finished_tool_answer_is_passed_on() {
        let done =
            rmcp::model::CallToolResult::success(vec![rmcp::model::ContentBlock::text("ok")]);
        assert_eq!(
            super::finished_answer("hylla_query", done.clone().into()).expect("finished"),
            done
        );

        let asks = rmcp::model::CallToolResponse::InputRequired(
            rmcp::model::InputRequiredResult::from_request_state("state"),
        );
        let refused = super::finished_answer("hylla_query", asks).expect_err("refused");
        assert_eq!(refused.code, rmcp::model::ErrorCode::INTERNAL_ERROR);
        assert_eq!(
            refused.data,
            Some(serde_json::json!({ "hylla_error": super::MULTI_STEP_ANSWER }))
        );
        assert!(
            refused.message.contains("`hylla_query`"),
            "{}",
            refused.message
        );
    }

    /// Each way the pinned rmcp fails a start, and a cancelled session task, leaves its own plain
    /// words, once, on one line, nothing chained after them, and the way back at the end.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_start_or_task_says_its_cause_once_in_plain_words() {
        use rmcp::service::ServerInitializeError as Start;
        let wire = |error: Box<dyn std::error::Error + Send + Sync>| Start::TransportError {
            error: rmcp::transport::DynamicTransportError::from_parts(
                "rmcp::transport::async_rw::AsyncRwTransport<Stdin, Stdout>",
                std::any::TypeId::of::<()>(),
                error,
            ),
            context: "sending initialize response".into(),
        };
        let cases = [
            (
                Start::ConnectionClosed("initialize request".to_owned()),
                "the client closed the connection before it asked to start",
            ),
            (
                Start::ExpectedInitializeRequest(None),
                "the client's first message did not ask to start a session",
            ),
            (
                Start::UnexpectedInitializeResponse(rmcp::model::ServerResult::EmptyResult(
                    rmcp::model::EmptyObject {},
                )),
                "the serve answered the start with something other than a session",
            ),
            (
                Start::InitializeFailed(rmcp::ErrorData::internal_error(
                    "could not record\n the name",
                    None,
                )),
                "the serve refused the start: could not record the name",
            ),
            (
                wire(Box::new(std::io::Error::from(
                    std::io::ErrorKind::BrokenPipe,
                ))),
                "the answer to the client could not be written: broken pipe",
            ),
            (
                wire("rmcp::Opaque<T>".into()),
                "the answer to the client could not be written: the client's connection refused \
                 the write",
            ),
            (Start::Cancelled, "the start was cancelled"),
        ];
        for (start, cause) in cases {
            let err = ServeStdioError::Initialize(Box::new(start));
            assert_eq!(
                err.to_string(),
                format!(
                    "mcp stdio server could not start a session: {cause}; the serve ends, so \
                     start it again (/mcp)"
                )
            );
            assert!(std::error::Error::source(&err).is_none(), "{err}");
        }

        let cancelled = tokio::spawn(std::future::pending::<()>());
        cancelled.abort();
        let err = ServeStdioError::from(cancelled.await.expect_err("aborted"));
        assert_eq!(
            err.to_string(),
            "mcp stdio server task failed: a session task was cancelled; the serve ends so the \
             session can reconnect (/mcp)"
        );
        assert!(std::error::Error::source(&err).is_none(), "{err}");
    }

    /// A watcher that panics ends the serve with one plain line. The panic's own report already
    /// names its message and place on stderr, so the line names the panic and not its message.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_watcher_that_panics_ends_the_serve_in_one_plain_line() {
        let (running, _client) = served().await;
        let ended = tokio::time::timeout(
            BACKSTOP,
            supervise(running, async { panic!("the watcher panics") }),
        )
        .await
        .expect("the serve ends");
        let err = ended.expect_err("a panic is not a clean end");
        assert!(matches!(err, ServeStdioError::Join(_)), "{err:?}");
        let line = as_the_cli_prints(&err);
        assert!(!line.contains('\n'), "one line: {line:?}");
        assert!(!line.contains("::"), "no Rust paths: {line}");
        assert!(!line.contains('<'), "no Rust types: {line}");
        assert!(
            !line.contains("the watcher panics"),
            "the panic report says that: {line}"
        );
        assert_eq!(
            line.matches("panicked").count(),
            1,
            "the cause once: {line}"
        );
        assert!(line.ends_with("reconnect (/mcp)"), "the way back: {line}");
    }

    /// A watcher that fails ends the serve with that failure, never as a clean end.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_channel_that_fails_ends_the_serve_with_its_failure() {
        let (running, _client) = served().await;
        let ended = tokio::time::timeout(
            BACKSTOP,
            supervise(running, async {
                Err(board_channel::BoardChannelError::NoWorkGraph)
            }),
        )
        .await
        .expect("the serve ends");
        assert!(
            matches!(
                ended,
                Err(ServeStdioError::BoardChannel(
                    board_channel::BoardChannelError::NoWorkGraph
                ))
            ),
            "{ended:?}"
        );
    }

    /// What a run that did not close is left as, in the words its line uses for each.
    const STILL_OPEN: &str = "it stays open in audit.db";
    const CLOSED_ELSEWHERE: &str = "it was closed elsewhere in audit.db";
    const MISSING: &str = "it is missing from audit.db";
    const NOTHING_WRITTEN: &str = "nothing was written to audit.db";

    /// A live run `run_id` in `audit`, as a serve opens one, started at `started_ms`.
    async fn live_run(audit: &hylla_audit::AuditDb, run_id: &str, started_ms: i64) {
        audit
            .start_live_run(&hylla_audit::LiveRunStart {
                run_id: run_id.to_owned(),
                workflow_id: None,
                agent_id: "client".to_owned(),
                run_kind: "mcp-serve".to_owned(),
                step_key: None,
                harness: "client/0".to_owned(),
                model: String::new(),
                started_ms,
            })
            .await
            .expect("start");
    }

    /// A run the serve cannot close leaves one plain line: its cause once, the run's id once,
    /// nothing chained after it, what the run is left as in true words, and the way back. A
    /// pending call leaves it open; another writer's close leaves it closed elsewhere; a run no
    /// one started is missing. A refused end time, a malformed row that is not the run's own and
    /// a clock that gives no time come before the run's state is read, so they claim nothing
    /// about it.
    #[tokio::test]
    async fn a_run_that_cannot_close_says_its_cause_once_and_the_way_back() {
        // Year 2200: the clock reads earlier, as one set back does.
        const LATER_THAN_NOW_MS: i64 = 7_258_118_400_000;
        let audit = hylla_audit::AuditDb::open_in_memory().await.expect("audit");
        live_run(&audit, "run-pending", 1).await;
        audit
            .start_live_tool_call(
                "run-pending",
                &hylla_audit::LiveToolCallStart {
                    ts_ms: 2,
                    tool_name: "t".to_owned(),
                    args_json: "{}".to_owned(),
                },
            )
            .await
            .expect("pending call");
        let pending = close_live_run(&audit, "run-pending", false)
            .await
            .expect_err("a pending call keeps the run open");
        live_run(&audit, "run-closed", 1).await;
        close_live_run(&audit, "run-closed", true)
            .await
            .expect("another writer closes it first");
        let closed = close_live_run(&audit, "run-closed", false)
            .await
            .expect_err("a closed run does not close again");
        let missing = close_live_run(&audit, "run-missing", false)
            .await
            .expect_err("no one started it");
        live_run(&audit, "run-later", LATER_THAN_NOW_MS).await;
        let refused = close_live_run(&audit, "run-later", false)
            .await
            .expect_err("an end before its start is refused");
        let clock = ServeStdioError::AuditCloseClock {
            run_id: "run-clock".to_owned(),
            detail: "the clock is before 1970".to_owned(),
        };
        let call_row = ServeStdioError::AuditClose {
            run_id: "run-call-row".to_owned(),
            outcome: "failed".to_owned(),
            cause: hylla_audit::AuditError::CorruptRow {
                run_id: None,
                detail: "tool call seq 0 has mixed pending/terminal columns".to_owned(),
            },
        };
        for (err, says, cause, left) in [
            (
                &pending,
                "could not close audit run run-pending as `failed`: ",
                "pending tool call",
                STILL_OPEN,
            ),
            (
                &closed,
                "could not close audit run run-closed as `failed`: ",
                "is not running",
                CLOSED_ELSEWHERE,
            ),
            (
                &missing,
                "could not close audit run run-missing as `failed`: ",
                MISSING,
                MISSING,
            ),
            (
                &refused,
                "could not close audit run run-later as `failed`: ",
                "ended_ms precedes started_ms",
                NOTHING_WRITTEN,
            ),
            (
                &clock,
                "could not close audit run run-clock: ",
                "before 1970",
                NOTHING_WRITTEN,
            ),
            (
                &call_row,
                "could not close audit run run-call-row as `failed`: a row in audit.db is \
                 malformed: ",
                "tool call seq 0 has mixed pending/terminal columns",
                NOTHING_WRITTEN,
            ),
        ] {
            let line = as_the_cli_prints(err);
            assert!(std::error::Error::source(err).is_none(), "{line}");
            assert!(line.starts_with(says), "{line}");
            assert_eq!(line.matches(cause).count(), 1, "the cause once: {line}");
            assert_eq!(line.matches("run-").count(), 1, "the run's id once: {line}");
            for words in [STILL_OPEN, CLOSED_ELSEWHERE, MISSING, NOTHING_WRITTEN] {
                assert_eq!(
                    line.matches(words).count(),
                    usize::from(words == left),
                    "only {left:?}, once: {line}"
                );
            }
            assert!(line.ends_with("reconnect (/mcp)"), "the way back: {line}");
        }
    }
}
