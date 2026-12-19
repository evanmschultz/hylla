//! The central tool REGISTRY — the single source of truth for both the
//! generated tool docs and the `tools/list` visibility view.
//!
//! Every `hylla_*` wire name the product commits to is
//! declared here, once, before its `#[tool]`-tagged implementation exists.
//! Declaring the full surface up front (rather than growing the registry
//! reactively per implementing unit) is what lets [`crate::view`] generate
//! docs and compute scope visibility for tools that later build units still
//! need to wire up — the registry is the contract those units implement
//! against, not a mirror of whatever happens to already be wired.
//!
//! Wire-name discipline (project CLAUDE.md): the Hylla-side
//! primitive is always a **skill** (`hylla_skill_*`); the old hylla_debrief_*
//! coinage is dropped and MUST NOT appear anywhere in this registry — enforced
//! by the `no_legacy_debrief_aliases` test below (a `#[cfg(test)]` item, so it
//! cannot be an intra-doc link target).

use std::collections::{BTreeMap, BTreeSet};

/// The AUTHORITY class of a tool — which lagom-pinned authority domain it acts
/// in, and therefore which per-spawn pin dimensions its future enforcing
/// handler (G14-B/C) must hold FIXED as tool args. Distinct from [`ToolCategory`] (doc grouping only) and `mutating`
/// (read-vs-write only): this is the AUTHORITY model. Every entry is classified
/// here BEFORE any tool-behavior change so the classification is the substrate
/// the enforcing units build on — not something inferred per handler.
///
/// Non-defaultable BY DESIGN: [`ToolSpec`] has no `Default`, so a new wire name
/// cannot be added without a human choosing its class (and the
/// `every_entry_has_the_expected_authority_class` test fails on any entry not
/// listed there) — fail-loud against an accidentally-unclassified tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorityClass {
    /// Graph READ. Pins: `artifact_allow` + `branch` + a resolved snapshot
    /// CEILING (`version_pin` → concrete snapshot at bind time). Agent reads
    /// only at/below the pinned snapshot of the pinned artifact+branch.
    R,
    /// Graph-read PROJECTION at corpus scope (`hylla_concept_group`): reads the
    /// corpus-global concept-group projection, so it is snapshot-ceilinged like
    /// [`Self::R`] but its unit of scope is the corpus, not one artifact subtree.
    RProjection,
    /// OTHER authority domain — audit.db queries, skill listing, and the
    /// work.db card read. Not the corpus graph at all: pinned by
    /// workflow/agent/run id (audit), the spawn's skill set (skill_list), or the
    /// pinned card (card read), never by artifact snapshot.
    O,
    /// Graph METADATA write via `apply()` (`hylla_submit_summary`,
    /// `hylla_submit_concepts`). Same read pins as [`Self::R`] PLUS the write is
    /// symmetrically scope-gated by kind; mints at the pinned snapshot only.
    Wm,
    /// CORPUS-ADMIN (`hylla_link_corpus`): runs the corpus-wide analogy pipeline
    /// and mints cross-artifact edges — an authority strictly above per-artifact
    /// [`Self::Wm`], gated as a corpus-scope privilege.
    C,
    /// GDD WORKING-BAND write + fixed SESSION/SHADOW identity: `hylla_graph_edit`,
    /// its four staged Mode-2 metadata legs, and the `hylla_gdd_*` session legs
    /// (`hylla_gdd_read` reads on the same fixed identity). Pins: artifact+
    /// branch + working-band snapshot + a FIXED session/shadow id the agent
    /// cannot forge — writes land only in that session's working band.
    WgS,
    /// WORK-CARD write (`hylla_card_{comment,ask,outcome}`): lands in work.db,
    /// never the corpus. Pins: the card + author pair the serve carries; a call
    /// naming any other card or author is refused, so an agent writes only onto
    /// its own card and only as itself. The orchestrator's serve carries no
    /// such pair, so a comment or outcome from it names its card and writer and
    /// is held to the cards the orchestrator reaches. The queue's writes
    /// (`hylla_board_available`, `hylla_assignment_report`) name no card and no
    /// writer: they act as the serve's channel name alone, on whichever card
    /// holds that name's assignment, and any line they cause is written as the
    /// name `board.queue` declares. A serve pinned to a card has no queue, so it
    /// is refused them.
    Wc,
    /// PRIVILEGED (`hylla_ingest`): mints new snapshots — the full-tier-only
    /// ingest authority, above every scoped read/write class.
    P,
    /// SETTINGS-ADMIN, ORCH-ONLY (`hylla_settings_model_*` and
    /// `hylla_admin_*`). UNLIKE every other class, its rule is the INVERSE of
    /// a lagom pin — there is NO Sm pin a policy can mint, so a lagom-BOUND
    /// (gated) spawn is STRUCTURALLY refused for the WHOLE family, READS
    /// included: only the orchestrator's own UNBOUND serve reaches it. The gate is
    /// [`crate::authority_gate::enforce_orch_only`] (bound = deny). It spans a
    /// mutating `set` AND the non-mutating `get`/`list` reads because the
    /// authority is the orch-only DOMAIN, not the read/write axis — a read here
    /// is as privileged as the write, so it can never be the gated-readable
    /// [`Self::R`].
    Sm,
}

/// Which subsystem a tool belongs to — used only to group the generated
/// docs; carries no gating semantics of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCategory {
    /// Read-only search/nav/analytics.
    Read,
    /// The child-completeness-gated enrichment tool pair.
    Enrichment,
    /// Concept submission.
    Concept,
    /// Deterministic skill layer.
    Skill,
    /// GDD graph-edit and its session lifecycle.
    Gdd,
    /// Privileged ingest lifecycle.
    Ingest,
    /// Orch-only settings/admin families (`hylla_settings_model_*` and
    /// `hylla_admin_*`) — their OWN doc heading so the generated surface never
    /// misfiles a config-admin write under a read heading. Doc-grouping only;
    /// runtime authority is [`AuthorityClass::Sm`], independent of this.
    Settings,
    /// Kanban work graph: card tools and the board.
    Work,
}

/// One entry in the tool registry: everything needed to both generate a doc
/// line and decide `tools/list` visibility for a wire name, independent of
/// whether the `#[tool]`-tagged method implementing it exists yet.
#[derive(Debug, Clone, Copy)]
pub struct ToolSpec {
    /// The `hylla_*` wire name, exactly as it appears in `tools/list`.
    pub wire_name: &'static str,
    /// One-line purpose, source for the generated docs.
    pub summary: &'static str,
    /// Doc grouping.
    pub category: ToolCategory,
    /// True if this tool can mutate graph/config state (vs. a pure read) —
    /// mutating tools are the ones `ScopeBinding::check_write` gates.
    pub mutating: bool,
    /// The AUTHORITY class — the lagom pin-dimension domain this tool acts in
    /// ([`AuthorityClass`]). Non-defaultable: every entry MUST assign one, and
    /// the enforcing handler (G14-B/C) reads it to know which per-spawn pins to
    /// hold fixed. This unit adds the CLASSIFICATION only; no tool behavior
    /// changes on it yet.
    pub authority: AuthorityClass,
    /// Committed surface whose `#[tool]` implementation is not
    /// yet wired: documented as part of the committed surface but NEVER
    /// routed/callable. The generated-docs bidirectional-parity contract keys on
    /// this — a `planned` entry MUST have no routed impl, a live (`!planned`)
    /// entry MUST have one. Flip to `false` in the same change that lands the
    /// routed `#[tool]` method.
    pub planned: bool,
}

/// The full committed `hylla_*` tool surface, grouped by
/// category. Order matches [`ToolCategory`] declaration order so the
/// generated docs read in a stable, reviewable sequence.
pub const REGISTRY: &[ToolSpec] = &[
    ToolSpec {
        wire_name: "hylla_search",
        summary: "Scope-filtered search over the graph. `mode` is `keyword` (the default), `vector` or `mixed`, \
                  as on the board's search. Keyword retrieval reads the requested snapshot pin and pages with \
                  `cursor`. `vector` ranks nearest neighbours over persisted embeddings; `mixed` runs keyword and \
                  vector side by side and fuses them into one ranked page, each hit's `reasons` saying which half \
                  found it (`via` keyword or vector). Both need `k`, the number of hits; the older \
                  `\"mode\": {\"k\": n}` still means vector. Vector search is exact unless the operator declared the \
                  approximate index; then output `approximate` is true, and the hits may miss true neighbours and \
                  are never complete. When the meaning search cannot run, vector and mixed answer with keyword hits \
                  for the same text, with no cursor, and set output `limited`: its `kind` is `model-unreachable`, \
                  `declaration-broken` or `no-vectors` (the store holds no embeddings; `not_embedded_yet` then \
                  counts the nodes), beside the cause in words. Vector and mixed fail loud on an artifact ingested \
                  structural-only (no embeddings, no summaries). They also refuse, rather than discard, every \
                  request input an unpaged HEAD-only top-k cannot carry: `fields`, `imports`, `language`, `kind`, \
                  `version_range`, `cursor`, and a `version_pin` behind HEAD.",
        category: ToolCategory::Read,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_node_full",
        summary: "Full detail for a single node by exact id, scope-filtered.",
        category: ToolCategory::Read,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_graph_nav",
        summary: "Returns the neighbourhood of a start node in one call: nodes AND the edges \
                  between them, out to max_hops. direction: out (default), in or both. \
                  edge_kinds filters edges. No version_pin = latest. Every cut is reported in \
                  truncation: the hop limit, max_nodes (default from settings), and nodes the \
                  scope hides; capped_hubs lists sides stopped by an edge or scan limit. \
                  A null more means the number of further links is unknown. Visible nodes \
                  reached through hidden ones appear with a tunnel entry.",
        category: ToolCategory::Read,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_query",
        summary: "One query mixing keyword, vector and graph parts; ask for any of them. Every \
                  asked part is returned: ranked items, plus the graph part's nodes AND edges. \
                  weights (0..1 per part) rank the fused result; each item also carries every \
                  part's own score so you can re-weight. Omitted weights, k and graph bounds use \
                  declared settings, listed in `declared` — defaults, not tuned values. No \
                  version_pin = latest; a vector part needs the latest, and is refused over an \
                  artifact ingested structural-only (no embeddings, no summaries). When the \
                  vector part cannot run (the model server is down, no usable embedding \
                  declaration, or the store holds no embeddings), the query runs without it and \
                  sets `limited` with its `kind` and cause; with no keyword part, its text runs \
                  as one. Vector search \
                  is exact unless the operator declared the approximate index. Every cut is \
                  counted in `cuts` and in each part's `truncated`. The graph part seeds from the \
                  top text hits unless `seeds` is given; direction defaults to out. The graph \
                  part leaves the background kinds (package and lock file nodes) out unless \
                  graph.include_packages is true, and counts them in cuts.packages_left_out. \
                  Records no activation.",
        category: ToolCategory::Read,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_imports_find",
        summary: "Finds every node with an imports edge targeting the given import name, \
                  scope-filtered.",
        category: ToolCategory::Read,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_god_nodes",
        summary: "Ranks nodes by total edge degree, scope-filtered, bounded by an explicit limit.",
        category: ToolCategory::Read,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_shortest_path",
        summary: "Finds the shortest directed path at the snapshot. If path is null, reason says whether the search finished or hit a limit.",
        category: ToolCategory::Read,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_graph_stats",
        summary: "Exhaustive node/edge counts by kind and confidence tier for a scope.",
        category: ToolCategory::Read,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_concept_group",
        summary: "Lists corpus concept groups; membership pinned to the bound \
                  artifact/branch/snapshot.",
        category: ToolCategory::Read,
        mutating: false,
        authority: AuthorityClass::RProjection,
        planned: false,
    },
    // audit.db read surface: read-only projections over
    // the promoted tool-call stream. Grouped under `Read` (a doc-only grouping,
    // no gating semantics) because they are pure reads — no dedicated category
    // is warranted for three tools sharing the Read heading. Authority = `O`:
    // pinned by workflow/agent/run id, NOT by corpus-graph snapshot.
    ToolSpec {
        wire_name: "hylla_audit_query_workflow",
        summary: "Lists the audit.db runs promoted under a workflow id, newest first.",
        category: ToolCategory::Read,
        mutating: false,
        authority: AuthorityClass::O,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_audit_query_agent",
        summary: "Lists the audit.db runs promoted for an agent id, newest first.",
        category: ToolCategory::Read,
        mutating: false,
        authority: AuthorityClass::O,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_audit_query_run",
        summary: "Lists one run's ordered tool-call stream from audit.db.",
        category: ToolCategory::Read,
        mutating: false,
        authority: AuthorityClass::O,
        planned: false,
    },
    // Orch-only settings-admin family (EM4B): per-algo model tiering.
    // Grouped under its OWN `Settings` doc heading (doc-grouping only, no gating
    // semantics — `hylla-mcp/src/view.rs` renders a fixed category set); the
    // runtime gate is `AuthorityClass::Sm` (orch-only), NOT the category. `set`
    // is mutating; `get`/`list` are reads — all three share the Sm orch-only
    // domain and belong together under `Settings`, never misfiled under `Read`.
    ToolSpec {
        wire_name: "hylla_settings_model_set",
        summary: "Orch-only: validates and persists a per-algo model-tiering setting to settings.db.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_model_get",
        summary: "Orch-only: fetches one algo's model-tiering setting from settings.db.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_model_list",
        summary: "Orch-only: lists every persisted per-algo model-tiering setting from settings.db.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_enrichment_claim_policy_set",
        summary: "Orch-only: declares the enrichment claim lease (lease_ms > 0) and whether another caller may submit a held node.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_enrichment_claim_policy_get",
        summary: "Orch-only: reads the declared enrichment claim policy; absent means claims refuse.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_attachment_limits_set",
        summary: "Orch-only: declares the largest file, in bytes (max_bytes > 0), a board card may attach or read back.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_attachment_limits_get",
        summary: "Orch-only: reads the declared board attachment size limit; absent means every attach and read refuses.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_notice_read_sync_set",
        summary: "Orch-only: declares notices.read_sync. When sync is true, opening an item clears its bubbles on all devices; false keeps reads per device. Waits for the person's approval.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_notice_read_sync_get",
        summary: "Orch-only: reads the declared notices.read_sync preference; absence is explicit.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_board_sync_set",
        summary: "Orch-only: declares board.sync, how an open board view (desktop or phone) \
                  keeps up: mark_poll_ms, how often it asks whether the board moved (> 0), and \
                  archived_page_bytes, the most bytes of cards one Archived lane page carries \
                  (> 0).",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_board_sync_get",
        summary: "Orch-only: reads board.sync, how often an open board view asks whether the \
                  board moved and how large an Archived lane page is; absent means board views \
                  refuse to keep up.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_board_sessions_set",
        summary: "Orch-only: declares how many whole days (shown_days >= 1) a session stays in the board's recipient picker after it last connected.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_board_sessions_get",
        summary: "Orch-only: reads how many days a session stays in the board's recipient picker; absent means the picker refuses to list sessions.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_board_fresh_or_kept_set",
        summary: "Orch-only: declares the board's switch for an agent whose work is done: agents fresh lets Hylla end it so new work gets a new agent; kept keeps it. An agent type's own value wins over the switch.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_board_fresh_or_kept_get",
        summary: "Orch-only: reads the board's switch for an agent whose work is done, fresh or kept; absent means Hylla refuses to tell which.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_board_queue_set",
        summary: "Orch-only: replaces the whole board.queue declaration: states, eligible_columns, released_columns, moves_into, quiet_seconds, owed_check_seconds, triggers, writes_as and holds_by. moves_into is the column a card enters once a release leaves one of its rows waiting on nothing open, as in \"cards that were blocked move into running the moment the blocking card is moved to done\"; when given, it must be one of eligible_columns and none of released_columns; absent: the queue moves no card. Only a serve started with --board-channel under a name the current holds_by matches may ask; the person still decides. holds_by is one name, or a list of name patterns such as orch{n}, where {n} stands for a whole number from 1 with no leading zero. owed_check_seconds is also how soon a column turning public is heard of, since that settings write sends nothing: a serve's next look tells a row it brought into sight, when that row has no offer. A row told before its column went private keeps its offer and is not told again.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_board_queue_get",
        summary: "Orch-only: reads board.queue; found=false means queue operations refuse until a declaration is stored.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_concept_analogy_policy_get",
        summary: "Orch-only: reads concepts.analogy_policy, the per-model embed and judge \
                  thresholds (each 0 to 1) and the pair budget hylla_link_corpus runs under; \
                  absent means every link run refuses. Set it in Settings > Models > Concept \
                  link thresholds or with `hylla settings set concepts.analogy_policy '<row>' \
                  --expected '<row as read>'`, where the row as read is what `hylla settings \
                  get concepts.analogy_policy` prints (null when none is set).",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_query_get",
        summary: "Orch-only: lists every hylla_query setting (weights, k, graph bounds) with its \
                  value and whether it is the shipped default or changed.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_query_set",
        summary: "Orch-only: sets one hylla_query setting (a `query.*` key) to a value in its \
                  domain; `value: null` resets it to the shipped default. Refuses an unknown key \
                  or an out-of-domain value before writing.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    // Several settings changes as one request the person approves or denies
    // in the app; every other mutating Settings tool asks the same way.
    ToolSpec {
        wire_name: "hylla_settings_request",
        summary: "Orch-only: asks the person to approve several settings changes as ONE request. \
                  calls lists each change as {tool, arguments}, exactly as that settings tool \
                  takes them, in order; reason says why, for the person. Every call is checked \
                  as its own tool checks it, then the person sees every setting from and to in \
                  the app, on the desktop and the phone, and approves or denies it all. Nothing \
                  changes before they approve; an approval applies everything in one write, a \
                  denial nothing, and their answer, with their words on a denial, comes back on \
                  the board. A single settings tool call asks the same way, as a request of one.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    // The administrative declaration surface, over real `settings.db` rows. Sm
    // is enforced by the shared ServerHandler dispatcher, while this inventory
    // records classification only.
    ToolSpec {
        wire_name: "hylla_admin_prompt_upsert",
        summary: "Orch-only: declares or replaces one keyed prompt template.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_prompt_get",
        summary: "Orch-only: fetches one prompt template by group, node type, and action.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_prompt_list",
        summary: "Orch-only: lists prompt templates, optionally within one declared group, with \
                  explicit truncation only.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_prompt_delete",
        summary: "Orch-only: deletes one prompt template by group, node type, and action.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_node_type_upsert",
        summary: "Orch-only: declares or replaces one raw node kind's stored prompt taxonomy entry.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_node_type_list",
        summary: "Orch-only: lists the stored node-type declarations, which are the operator's \
                  overrides and not the resolved taxonomy.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_node_type_delete",
        summary: "Orch-only: removes one raw node kind's stored prompt taxonomy entry, returning \
                  it to the file or shipped layer.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_group_create",
        summary: "Orch-only: creates one prompt component with a required description. A name that already exists is refused.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_group_update",
        summary: "Orch-only: changes the description of one existing prompt component.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_group_get",
        summary: "Orch-only: fetches one declared prompt group.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_group_list",
        summary: "Orch-only: lists declared prompt groups with explicit truncation only.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_group_delete",
        summary: "Orch-only: deletes one prompt group when no template or saved profile still references it.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_artifact_type_list",
        summary: "Orch-only: lists every artifact type an ingest may declare, with what each covers and the user's prompt set for it.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_artifact_type_get",
        summary: "Orch-only: fetches one artifact type.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_artifact_type_create",
        summary: "Orch-only: declares a new artifact type with a description, the languages and formats it covers, and its splitter and split size.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_artifact_type_update",
        summary: "Orch-only: replaces one artifact type's description, what it covers, and its splitter and split size.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_artifact_type_delete",
        summary: "Orch-only: deletes one artifact type when no prompt set serves it.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_prompt_set_types_set",
        summary: "Orch-only: declares which artifact types one prompt set serves, replacing the list.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_artifact_type_default_set",
        summary: "Orch-only: declares the prompt set the app shows pre-filled for one artifact type, or clears it. No ingest reads it.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_workflow_upsert",
        summary: "Orch-only: upserts a caller-supplied workflow declaration, keyed by the id, \
                  name and schema_version its body carries.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_workflow_get",
        summary: "Orch-only: fetches one validated workflow declaration by id.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_workflow_list",
        summary: "Orch-only: lists declared workflow identities with explicit truncation only. \
                  Fetch a definition body with hylla_admin_workflow_get.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_harness_upsert",
        summary: "Orch-only: validates and upserts one caller-supplied harness profile. A \
                  declared env VALUE is refused by name; values are read from the environment at \
                  spawn time.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_harness_list",
        summary: "Orch-only: lists harness profiles with explicit truncation only.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_harness_delete",
        summary: "Orch-only: deletes one harness profile by name.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_routes_set",
        summary: "Orch-only: validates and sets one caller-supplied agent route. \
                  upstream_env_names holds variable NAMES; a pasted value is refused.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_routes_list",
        summary: "Orch-only: lists agent routes with explicit truncation only.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_agent_type_upsert",
        summary: "Orch-only: creates one agent type, or replaces the one its id names. \
                  lagom_limit must name a declared lagom ceiling. \
                  when_cut_off is bring_back or offer; left out on create means \
                  bring_back, and an update must give it. \
                  fresh_or_kept is fresh, kept or follow_board; left out on create \
                  means follow_board, and an update must give it. \
                  model is the model an agent of the type runs on, such as \
                  claude-fable-5-2, and fills --model on its start line; empty names \
                  none, a claude-code type needs one to start, and a model that starts \
                  with a sign, holds anything but ASCII letters, digits and ._:/@[]-, or is \
                  over 128 bytes is refused. Left out on create means \
                  empty, and an update must give it.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_agent_type_get",
        summary: "Orch-only: fetches one agent type by its id or by its name.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_agent_type_list",
        summary: "Orch-only: lists agent types with explicit truncation only.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_agent_type_delete",
        summary: "Orch-only: deletes one agent type by its id.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_agent_type_start_line",
        summary: "Orch-only, reads only: fills the start profile of one agent type, named by \
                  its id or its name, with the example values given, and shows the start line \
                  word by word, each word with the saved component it came from, or before for \
                  the text before the program. line joins the words by single spaces for \
                  reading; it is not quoted shell text. type and type_id come from the type \
                  read; values given for them are ignored. Starts nothing and writes nothing.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_declared_run_upsert",
        summary: "Orch-only: creates one declared run, or replaces the one its id names. \
                  argv is the program, then its arguments, never split by a shell; \
                  it is not empty and the program is not blank. \
                  folder_rule is stored as written. Nothing runs yet.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_declared_run_get",
        summary: "Orch-only: fetches one declared run by its id or by its name.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_declared_run_list",
        summary: "Orch-only: lists declared runs with explicit truncation only.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_declared_run_delete",
        summary: "Orch-only: deletes one declared run by its id.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    // The phone link's settings.db row: the same declaration the desktop app's
    // Settings > Pairing writes, through the same validated write.
    ToolSpec {
        wire_name: "hylla_admin_phone_link_get",
        summary: "Orch-only: reads the Pairing settings: on/off, listen address, commands the \
                  phone may start, and its bounds.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_phone_link_set",
        summary: "Orch-only: validates and saves the Pairing settings. A listen address meaning \
                  every network (0.0.0.0, ::) is refused. An empty commands list gives the phone \
                  no shell. A running desktop applies the change within \
                  tuning.settings_recheck_ms, without a relaunch.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_phone_link_network_check_get",
        summary: "Orch-only: reads phone_link_network_check, how often the desktop looks whether \
                  its Wi-Fi or Tailscale changed, in milliseconds. Absent means a network change \
                  is seen only at the next expiry recheck.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_admin_phone_link_network_check_set",
        summary: "Orch-only: sets phone_link_network_check, how often the desktop looks whether \
                  its Wi-Fi or Tailscale changed, in milliseconds (every_ms >= 1; 0 is refused \
                  and nothing is written).",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    // The desktop's terminals, as its Settings and the phone list and close
    // them. `Sm`: a terminal runs anything its user can, so no bound or
    // card-pinned serve sees or ends one. The tool itself also refuses a serve
    // whose board name no agent record of a type that keeps it holds.
    ToolSpec {
        wire_name: "hylla_terminal_list",
        summary: "Lists the desktop's terminals: number, name, the program in the foreground \
                  and its folder, age, idle time and whether it ended. Only a session Hylla \
                  started from an agent type whose limit keeps this tool may call it: an agent \
                  record of that type holds the board name the session holds by its live lock. \
                  terminal-not-allowed means no such record holds this session's name.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_terminal_start",
        summary: "Starts a command in a named desktop terminal in an absolute folder. The log \
                  retains the command; do not include literal secrets. Returns its number and \
                  the numbers of other terminals with that name. Only a session whose locked \
                  board name belongs to an agent of a type that keeps this tool may call it.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_terminal_close",
        summary: "Ends one of the desktop's terminals by its number. Its shell and everything \
                  running in it are hung up, as when its window closes, and whatever ignores the \
                  hang-up (a nohup job) is killed after the declared grace; unsaved work in it is \
                  lost. Only a session Hylla started from an agent type whose limit keeps this \
                  tool may call it: an agent record of that type holds the board name the \
                  session holds by its live lock. terminal-not-allowed means no such record \
                  holds this session's name.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    // Launching an agent in a new tab. `Sm`: a bound or card-pinned serve never launches. The
    // tool itself also refuses a serve whose board name no agent record of a type that keeps it
    // holds, before the core is asked.
    ToolSpec {
        wire_name: "hylla_agent_launch",
        summary: "Launches an agent of the named type in a new tab of the desktop, under a free \
                  board name, in an absolute folder, and tells it the prompt first. Only a \
                  session Hylla started from an agent type whose limit keeps this tool may call \
                  it: an agent record of that type holds the board name the session holds by \
                  its live lock. terminal-not-allowed means no such record holds this session's \
                  name. launch-unknown means it may have started: hylla_terminal_list shows a \
                  terminal named for it if it did. Never launch again under a new name. It may \
                  pick a start profile and a model, and nothing else: a board launch may pick a profile \
                  and a model only, and a change to a word, a component or a variable stays with \
                  a person, through hylla launch or its launch screen. The core checks both and \
                  the whole line, and refuses one that does not fit with the reason.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    // Kanban card surface over work.db. card_id and agent_id are pinned per
    // spawn and checked against the serve's own pin: the read is `O`, the three
    // writes `Wc`. The read, a comment and an outcome also answer the
    // orchestrator's unpinned serve, for a card it names. The board is `Sm`:
    // only the orchestrator's unpinned serve reads it.
    ToolSpec {
        wire_name: "hylla_card_get",
        summary: "Reads one kanban card: its own text, parent_card_id and the counts of its comments, questions (and answers) and outcomes. The comments, questions and outcomes themselves are left out unless include_threads is true, and threads_omitted says so; read one entry with hylla_board_entry_get. The lines recording a move, pin, style, archive, edit, re-parent or recipients change are its history, not its thread: the orchestrator reads them with hylla_card_history. A card-pinned agent reads only its pinned card: the reply's card_id is your own card's key, the one a link to your card names. The orchestrator reads any card, by its whole key or the start of exactly one key; a start several keys share is refused naming them. include_position true also gives the card's position, its place in its column counted from 0; counting it reads every card in that column. Without it, pinned, saved_order_index and updated_seq still order the column, as saved_order_index says. duties lists the card's duties: who answers for each, who holds it, its state and what it waits on; a blocker you cannot see is only counted, and duties_unreadable counts duty rows that could not be read.",
        category: ToolCategory::Work,
        mutating: false,
        authority: AuthorityClass::O,
        planned: false,
    },
    // The narrow reads: one entry, or a card's children by
    // key, so reading a part never carries the whole card. Both answer an
    // agent for its own card and the orchestrator for any card it reaches.
    ToolSpec {
        wire_name: "hylla_board_entry_get",
        summary: "Reads one comment, question, answer, outcome or board-change line: give its id as entry_id (the node_id a board search reason, a card read or a card's history names, or a channel event's item_id). Returns its kind, author, text, when it was sent, and the key of the card it is on. Related entries (a question's answers, an answer's question, follow-ups) come as node ids only, never their text. An entry on a card you cannot read is refused exactly as an id that names nothing; a card-pinned agent reads only entries on its own card.",
        category: ToolCategory::Work,
        mutating: false,
        authority: AuthorityClass::O,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_card_children",
        summary: "Lists the child cards of one card by key, title and column, never their text, in the order they came under it: read one with hylla_card_get. The orchestrator names any card with card_key, by its whole key or the start of exactly one key; a card-pinned agent names its own card and sees no child it cannot read. Only children you can read are listed or counted in total. limit pages the list: a cut is reported as truncated with next_cursor, which cursor takes for the next page.",
        category: ToolCategory::Work,
        mutating: false,
        authority: AuthorityClass::O,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_card_comment",
        summary: "Adds a comment to a kanban card and notifies the developer as a question does, unless he wrote it or the card is archived, when notify says archived. A card-pinned agent writes on its pinned card as itself and can name no other card. The orchestrator names the card with card_key and the writer with author, and with escalate true sends it as an escalation, which also puts the card back on top of its column; an escalation on an archived card, or written as developer, is refused. The orchestrator may address it with to, e.g. [\"planner\"]: each named session gets it over its board channel, and the developer's phone is told only when to is omitted or names developer (notify says elsewhere). The body is Markdown, shown rendered. links ties the text to cards, comments, files and people: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends); a card may link itself, by the card_id hylla_card_get returns. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Wc,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_card_ask",
        summary: "Raises a question on the pinned kanban card as the pinned agent. The body is Markdown, shown rendered. links ties the text to cards, comments, files and people: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends); a card may link itself, by the card_id hylla_card_get returns. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Wc,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_card_outcome",
        summary: "Records an outcome on a kanban card. A card-pinned agent writes on its pinned card as itself and can name no other card. The orchestrator names the card with card_key and the writer with author. The body is Markdown, shown rendered. links ties the text to cards, comments, files and people: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends); a card may link itself, by the card_id hylla_card_get returns. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Wc,
        planned: false,
    },
    // A receipt is a work-card write held to the serve's own channel author and,
    // on a pinned serve, its own card; it names the card `card_key` so the
    // orchestrator's unpinned ceiling can keep it.
    ToolSpec {
        wire_name: "hylla_card_ack",
        summary: "Records that you read one board item a channel event brought you: pass the event's card_id as card_key and its item_id. Only a serve started with --board-channel can, only for an item on that card addressed to its author, and a pinned serve only on its own card. Once recorded the item is never offered to a session again; a second call writes nothing and returns the first receipt.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Wc,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_board_pending",
        summary: "Lists this channel author's unreceived board items without writing receipts. Includes card and item ids and delivery state. Optional limit and cursor page the full visible pending set; truncated and next_cursor report omitted items. total is null unless the whole set was scanned from the beginning. A pinned channel sees only its own card.",
        category: ToolCategory::Work,
        mutating: false,
        authority: AuthorityClass::O,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_card_ack_batch",
        summary: "Records receipt of named board items for this channel author in one atomic write. Every card and item is validated before any receipt is written. A pinned channel can acknowledge only its own card; repeated items are returned once and already received items write nothing.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Wc,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_board_get",
        summary: "Orch-only: lists kanban cards with the counts of their comments, questions and outcomes. The comments, questions and outcomes themselves are left out unless include_threads is true, and filtered.threads_omitted says so; read one entry with hylla_board_entry_get. The lines recording each card's moves and other changes are in hylla_card_history. Archived cards are left out unless include_archived is true. Optional filters keep only cards in given columns, given cards (card_ids), or changed after an updated_seq (changed_since). The filtered field counts what each filter left out; under card_ids it holds no on_board or archived count, because no other card is read, and naming an archived card without include_archived refuses the read. include_position true also gives each card's position, its place in its column counted from 0; counting it reads every card in those columns. Without it, pinned, saved_order_index and updated_seq still order each column, as saved_order_index says.",
        category: ToolCategory::Work,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    // One search over the board, and the setting that turns board embeddings
    // on. `Sm` like the board read: the board is the orchestrator's. The search
    // is mutating because a vector or mixed search first embeds what is missing.
    ToolSpec {
        wire_name: "hylla_board_search",
        summary: "Orch-only: searches the board in one call. Filters keep cards in any of the \
                  given columns and any of the given states (active, archived, waiting); omit \
                  both for every card. A query matches by keyword (any word in a card's title, \
                  text, comments, questions, answers, outcomes or file names, never in the \
                  lines of its history such as a move, ranked by relevance; a query of one word, \
                  with nothing after it, also matches words it begins, while every word of a \
                  longer query matches whole), vector (nearest meaning, only \
                  cards at or above the model's declared similarity threshold) or mixed (both, \
                  fused by the declared keyword and vector weights). Each card says why it \
                  matched: its 3 best-scoring reasons, with more_reasons counting the rest; \
                  all_reasons true returns every reason. Every match is returned unless limit \
                  pages them. A keyword search with a limit reads its hits best first and stops \
                  once its page is sure, so matched is then at_least n with more to follow, and \
                  not_matched counts only the cards whose every hit it read; otherwise matched \
                  is exactly n. filtered counts what was left out, except a keyword hit only on \
                  a row's stored metadata (such as its author, recipients or ids), which is \
                  neither returned nor counted.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    // The board text the embed worker failed, and putting it back in its
    // queue. `Sm` like the board read: the board is the orchestrator's.
    ToolSpec {
        wire_name: "hylla_board_embed_failed",
        summary: "Orch-only: lists board text the embed worker failed to embed after all its tries, so a search by meaning cannot find it. Each piece gives card_key, kind (card, comment, or entry for a question, answer or outcome), node_id, reason (the class of its last failure), tries and failed_at_ms. Oldest failure first. card_key keeps one card's pieces. limit is 50 when omitted and at most 200. A piece on a card in a private or undeclared column, or a card a pending decision moves into one, or whose card is gone, is neither listed nor counted. The worker tries each failed piece once more by itself after its declared wait, a day as shipped; hylla_board_embed_retry puts pieces back now.",
        category: ToolCategory::Work,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_board_embed_retry",
        summary: "Orch-only: puts failed board text back in the embed worker's queue with no tries counted, so the worker embeds it on a coming turn. Give card_key for one card's failed pieces, or all true for every one; not both. Only the pieces hylla_board_embed_failed would list go back: a card in a private or undeclared column stays as it is. Returns put_back, how many pieces went back. This call embeds nothing itself.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_board_search_get",
        summary: "Orch-only: reads whether board embeddings are on, which model makes them, its \
                  similarity threshold, mixed search's keyword and vector weights, and whether \
                  comments are embedded.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_board_search_set",
        summary: "Orch-only: turns board embeddings on or off. On needs embedding_model naming a \
                  declared models.<id> embedding row and similarity_threshold, the least cosine \
                  similarity a card must reach for that model. The model is checked when asked; \
                  the board's vector index is made when the person approves, before the setting \
                  is applied, and a model gone by then applies nothing. Off by default. \
                  embed_comments also embeds comments for vector and mixed search; omitted, it \
                  keeps the stored value (off when none is stored). The board's embed worker \
                  embeds any comment not embedded yet; a search embeds only its query.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_board_catchup_get",
        summary: "Orch-only: reads the declared board catch-up lease, renewal, rescan, recovery page bounds and shutdown budget. Reports absence without defaults.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_board_catchup_set",
        summary: "Orch-only: declares board catch-up bounds. Every field must be positive and renew_ms must be less than lease_ms. The shipped values are editable policy, not measured optimal bounds.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_board_delivery_get",
        summary: "Orch-only: reads declared board delivery exclusions. Items on matching card states or columns are not delivered and need no acknowledgement. Reports absence without defaults.",
        category: ToolCategory::Settings,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_settings_board_delivery_set",
        summary: "Orch-only: declares board delivery exclusions through settings approval. Either a matching state or declared column suppresses delivery without receipts; moving out restores unreceived items. Empty lists exclude nothing.",
        category: ToolCategory::Settings,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    // The orchestrator's own board writes. `Sm`: an unpinned serve only, since
    // the author is a free argument rather than a pin.
    ToolSpec {
        wire_name: "hylla_card_create",
        summary: "Orch-only: posts a kanban card to a declared column, with a title, full text, optional refs to corpus nodes and work nodes, and an optional parent card. The text is Markdown, shown rendered. A column declared needs_human makes the card ask the developer once: a question from its title and text, pushed like any question; ask false makes the card there without asking him. to, e.g. [\"planner\"], sends the card to each named session over its board channel. links ties the text to cards, comments, files and people: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends), and on a new card whoever to names is on it; a card may link itself only once it is made, by the card_id hylla_card_get returns. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    // Board state writes. `Sm` like create: they take the card as a free
    // argument, so an agent's card-pinned serve reaches none of them, not even
    // for its own card.
    ToolSpec {
        wire_name: "hylla_card_move",
        summary: "Moves a board card to a declared column, or to another place in its own column with position (0 is the top of the column's order). A serve that holds a corpus authority, or that is pinned to one card, cannot call it. A move with position, by a person or an agent, saves the column's whole order: each card keeps that place until its next activity. To get the places, first read with include_position true. Without position a card entering a column arrives on top. Refuses an undeclared column and a column private to the person. Records who moved it in the card's history (hylla_card_history), never in its thread. Entering a column declared needs_human makes the card ask the developer, once: a card whose own question is open or answered asks nothing again; ask false enters such a column without asking him. Ask a new question with hylla_question_ask. A move to Done, or another releasing column, by a serve with a board channel finishes that serve's own started duties on the card in the same write, frees the work that waited on them, and lists them in finished. It finishes nothing when the board's queue cannot be read or its names do not agree, or when the serve's name is one the queue holds and the serve is not the holder's own. When the serve has unfinished duties on the card, one that was never started, is on hold, or still waits on a blocker refuses the move, and so does an author other than the serve's own name. A move by anyone else stops the duties on the card, and the work that waited on them is freed. Moving any card with sub-cards into the queue's moves_into column, such as Running, starts every free card under it, at any depth, in the same write, and lists them by id in entered.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_card_pin",
        summary: "Orch-only: pins a board card to the top of its column, or unpins it. Pinned cards stay on top in every sort. Records who did it in the card's history (hylla_card_history).",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_card_edit",
        summary: "Orch-only: changes a board card's title, its text, or both; the text is Markdown, shown rendered. The maker, a named editor or a session of type orch writing under the name it holds may edit an agent's card. Only the person may edit their own cards. Only the person or an orch writing under its live name claim may edit a system card. Anyone else is refused as not-the-author and adds a comment instead. editors, on its own, sets who besides the author may edit, by name, [] for no one: only the author names editors, and an editor cannot name more. On system cards only clearing old names is allowed. make_project_owned: true on its own permanently gives an agent's card to the project, clears editors and shows system as maker. Only an orch writing under its live name claim can do this here. The earlier text stays in the card's history, beside a line saying who changed what (hylla_card_history). to, on its own, changes who the card goes to: each name added is told once, by the card, and each name removed hears nothing more. A version from the caller's last read refuses a card changed since as drift. links replaces the card's links, and omitted keeps them: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends); a card may link itself, by the card_id hylla_card_get returns. links that leave out a link to a card whose work is still open, neither archived nor in a column board.settled declares, are refused as link-drop-open naming it: drop such a link by its key with hylla_card_patch links_remove. To change one part of a long text, or one link, use hylla_card_outline and hylla_card_patch. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_card_outline",
        summary: "Reads one board card's Markdown text as the units hylla_card_patch changes: each unit's kind (heading, paragraph, list_item, pipe_table_row and so on), its first and last line, its bytes and its region_hash, with the card's version. Read this instead of the whole text, then change one unit with hylla_card_patch, passing that version. A unit inside another, as a paragraph in a list item, comes after it. The orchestrator names any card with card_key; a card-pinned agent reads only its own card.",
        category: ToolCategory::Work,
        mutating: false,
        authority: AuthorityClass::O,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_card_patch",
        summary: "Orch-only: changes a board card's Markdown text by unit, and its links by key, in one write, so the whole text and every link need not be sent again. version, from hylla_card_outline or hylla_card_get, is required: a card changed since, even only moved, is refused as drift. Each op names a unit hylla_card_outline gave by unit.region_hash, with unit.lines when two units hold the same text: replace puts text in place of its bytes, insert_after and insert_before put text on new lines beside it, remove takes it out. All ops apply to the text as read. A unit whose text changed is refused as unit-conflict, a hash several units hold without lines as unit-ambiguous. links_add adds links by key, each as hylla_card_edit's links takes it, and refuses a key the card keeps as link-key-taken. links_remove takes out the keys named, refusing one the card does not hold as link-key-unknown; it is the way to drop a link to a card whose work is still open. Every other link stays exactly as stored: a file keeps its pin, a person their id. title, given, renames the card. The maker, a named editor or a session of type orch writing under the name it holds may edit an agent's card. Only the person may edit their own cards. Only the person or an orch writing under its live name claim may edit a system card. Any refusal writes nothing. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_card_style",
        summary: "Orch-only: sets a board card's kind or colour, each one the board declares; an empty string clears it. Records the change in the card's history (hylla_card_history).",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_card_reparent",
        summary: "Orch-only: puts a board card under another card, or takes it out from under its parent with parent_card_key \"\". Only the parent link changes: the card keeps its id, text, thread, column and sub-cards, and moving a parent moves no sub-card, except that a move into the queue's moves_into column starts its free sub-cards (hylla_card_move). A card under itself, or under one of its own sub-cards, is refused. A version from the caller's last read refuses a card changed since as drift. Records the change in the card's history (hylla_card_history).",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_card_history",
        summary: "Orch-only: a board card's stored versions, oldest first, with who wrote each and the write it was made at; and board_changes, the lines recording each move, pin, style, archive or restore, edit, re-parent and recipients change, oldest first, with who made it, its words and its change, which no card or board read carries in the thread. A version whose column is private is left out whole, and withheld counts what this read left out. Privacy is the column's flag read now: a column made public later shows its old versions, and withheld 0 does not mean nothing private was ever written. A line reads as hylla_board_entry_get reads it, so what a private column hid stays hidden.",
        category: ToolCategory::Work,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_board_columns",
        summary: "Orch-only: the board's declarations, all the person's: columns in order with their words and whether each is hidden, private or asks the developer; the card kinds, entry labels and colours on offer; and whether the Archived lane shows.",
        category: ToolCategory::Work,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_board_column_change",
        summary: "Orch-only: adds, renames, reorders, hides, shows, colours or removes one of the person's board columns, only with their yes: approved_by is the node_id of the person's answer, beginning with \"yes\", to a question (hylla_question_ask) whose text names the action and then each column and new value, in order. One answer approves one change; the change is a line in that question's card's thread. Anything less is refused naming what is missing, with the person's reason when they said no.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_card_archive",
        summary: "Orch-only: archives a board card. It leaves the default board read; the card, its history and its thread stay stored and readable with include_archived.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_card_unarchive",
        summary: "Orch-only: returns an archived board card to the default board read.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_card_attach",
        summary: "Orch-only: attaches files on this machine to a board card, or to a comment, question, answer or outcome on it. Each file is recorded by absolute path, size, SHA-256 and media type: a file inside the project where it lies, any other as a copy saved in the project's attachments folder. A missing or unreadable file, or a copy that fails, refuses the call before anything is written.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_card_delete",
        summary: "Orch-only: deletes a board card with its comments, questions, answers and outcomes. No board read returns them afterwards; their history stays readable at earlier snapshots. Refused while another card or node points at the card or its thread. Refused as drift when the card changed since the caller read it, or the thread leaves out an entry. Refused by its own code for a version the card never had, or a thread naming an entry twice, naming one not on the card, or empty while the card has entries. The card's board-change lines are no part of its thread: they go with it, named or not. When the board declares a queue, the card's duties are kept, each ended in the queue's finished state, and named in duties_ended.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_board_purge_archived",
        summary: "Orch-only: plans or atomically closes archived board cards and their threads. Explicit keep_authors preserve current or historical card authors; optional keep_commenters preserve thread authors. keep_keys preserve named cards and every target reachable from kept or live cards. dry_run true returns selection and kept reasons without writes. Execution preserves temporal history and journals reversible attachment quarantine moves; it never unlinks file bytes. Retained-file reasons are reported for retry.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_board_name_remove",
        summary: "Orch-only: takes one session's name off the board. It is then offered to no picker, and a new message to it is refused: as an unknown name, or, on a card the session wrote on or while the name is a declared default recipient, as a session not running now, unless Hylla cannot read who runs: then it is stored and the writer is told. Refused while a living session or an agent Hylla started holds it, for a name not on the board, for an alias, for a name aliases stand for, and for the person's name. What the session wrote keeps its text.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    // Who runs now. `Sm`: a spawn bound to an authority tuple is refused it, as it is
    // `hylla_board_get` and `hylla_board_queue`. Which unpinned sessions reach it is their limit's
    // choice: the shipped board-agent, builder, planner, researcher and orchestrator limits keep
    // it, so its summary does not say orch-only. A serve cannot read its caller's limit, so it
    // gives no caller the terminal or a row's assignment id, state and rank: the queue's holders
    // read rows with hylla_board_queue.
    ToolSpec {
        wire_name: "hylla_board_agents",
        summary: "Lists the agents running now, sorted by name, and writes nothing. An agent is listed while a running program holds its board name's lock, under any name it goes by. A record alone, an agent that ran and runs no more, and a name that never ran here are not listed, and no one is shown as gone. An agent pinned to a card takes no lock, so it is never listed; it is reached on its card, as pinned says. Each entry gives the name, the agent record that holds it (short_id, type_name, state) when one does, and the queue row it is on now (card_key, card_title, duty), as the queue's read of the next work answers it for that name. A row on a card you may not see is not named. No caller gets terminal, or a row's assignment_id, state or rank, here: withheld names those four, which are null in every entry. The queue's holders read rows with hylla_board_queue, and your own row is whole in the read of your next work. The person's command line gives every field. When a lock cannot be read, unread says the list may be short. A serve pinned to a card is refused.",
        category: ToolCategory::Work,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_assignment_set",
        summary: "Orch-only: writes who answers for and who does one duty on a card, its place in the queue, its declared state and what must finish first. A new row requires scope. Every field but scope is replaced by what the write sends; on takeover send owner, assignee, rank and blocked_by again. Omitting blocked_by clears visible blockers. The row alone touches nothing of the card. If the write hands work over, it adds one addressed line, and that line raises the card in its column as any comment does. A new assignee must be a bound session, a person or a writer on the card, and any other name is refused; it is stored as its current name. A blocker still on the board that you cannot see stays, whatever you name; one no longer on the board clears when you leave it out, and the answer counts those. A write that names a stopping state makes the stop yours, so its assignee cannot clear it: an approval is such a hold, and only a name the queue's holds_by matches lifts it, by a later write, and any other writer is refused. A write as a name holds_by matches needs a serve started with --board-channel under that name, and any other serve is refused as holder-not-bound. A question blocker means only wait until answered: any answer ends that wait, approves nothing and lifts no hold. A duty on a card no longer on the board takes only a write that finishes it, by the card's key while you may see the column it last stood in. Where you may not, that key is refused as a key naming nothing, and the queue's holder closes the row by close_handle. A row that cannot be read stops the queue tools until the queue's holder repairs it by repair_row, which can blank a row only a newer build can read. A write over a version that is not the one there is refused as drift. Reassigning started work is your own explicit act: the old assignee's late report is refused and, when the queue declares the assigned event, a line tells them to stop, but nothing proves they stopped.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_board_next",
        summary: "What you do next, by your channel name: the assignment you are on, else the next you may start, else why nothing can be handed to you. A row on a card deleted from a column you may not see is left out, for the queue's holder to close. It reserves nothing, and asking again answers the same until something changes. A line from the queue only points here; this answer is the truth. The board pushes your work to you; call hylla_board_available when you doubt that, or when you have no line yet. A serve pinned to a card has no queue.",
        category: ToolCategory::Work,
        mutating: false,
        authority: AuthorityClass::O,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_board_available",
        summary: "Says you are free, by your channel name. Answers as hylla_board_next does, leaving out the same rows, and hands your next work over: one addressed line on its card, recorded with the assignment in one write, unless it was handed over already or the board's queue does not declare this event. The board pushes your work to you; call this when you doubt that, or when you have no line yet.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Wc,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_assignment_report",
        summary: "Says where your assignment stands: a state the board's queue declares, over the version hylla_board_next gave you. Only its current assignee may say, and a row on a card deleted from a column you may not see is refused as one you do not hold. A serve's look or any other write makes a new version, and a report over the old one is refused as drift: read hylla_board_next again. Report the start before the finish: you may start only work that could be handed over now, and finish only work you started with nothing still blocking it. A state that stops the work needs its reason in note, and you can clear only a stop you set yourself. A finishing or stopping state hands your next work over in the same write, and a finish hands over what it released, as the queue declares.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Wc,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_board_holes",
        summary: "Orch-only: reads every queue defect the board's declarations and stored facts show, without a cap, and writes nothing to the board. Each row is one named state: unassigned, unowned, unstaffed, no_rank, rank_tied, card_gone, undeclared_state, gone, quiet, no_signal, not_started or queue_name, with its source and who to escalate to. queue_name is a row whose assignee means the name the queue writes as: no line can reach that session, and it blocks no one else, so fix the assignee or the alias; hylla_board_queue shows that name as the row's assignee and does not flag it. What could not be observed goes in unknown_evidence and is never assumed either way: a lock that cannot be read, a platform with no lock read, and activity with no fresh signal all stay unknown. gone, quiet, no_signal, not_started and unknown_evidence speak only of duties on cards in an eligible column. A delivered item is not a received one. A holder is read, never claimed, and a session is gone only when every name it goes by is free. A card in a private column gives no row and no count, nor does a card deleted from a column since removed, though snapshot, the board's write number, moves with every write to either. The one exception is hidden_rows, for the queue's holder on a serve holding that name, and for any other serve empty with hidden_rows_withheld true: one entry for each unfinished row on a deleted card it may not see, with its kind, card_gone_out_of_sight, and a close_handle, and no key, duty, assignee, note or title. Give that handle to hylla_assignment_set to finish the row. Quiet permits escalation only.",
        category: ToolCategory::Work,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_board_queue",
        summary: "Orch-only: reads the whole queue as you may see it, one row per duty, and writes nothing to the board. Two duties on one card are two rows. Set include_scope to true to include each visible row's scope. Each row carries the assignment's id and version, the card's key and exact version as its source pin, duty, owner, assignee, rank, state, the blockers you can see with a count of those you cannot, note, held_by and started_by. card_on_board false means card_version is the last version of a card now gone. Hidden work is neither named nor counted, so even a full read is bounded by your sight and says nothing of duties on private cards or on cards deleted from a column since removed. limit pages the rows: a cut is reported as truncated with next_cursor, which cursor takes for the next page. Every page of one drain reads the board as the first page did, with the same snapshot, so what is written since shows on a new read; a cursor no page gave is refused.",
        category: ToolCategory::Work,
        mutating: false,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_question_ask",
        summary: "Orch-only: asks a question on a card, with a one-line title for notifications, a full explanation, and optional refs to corpus nodes and work nodes. Title and explanation are Markdown, shown rendered. Omitted to asks the developer and pushes to his phone; to, e.g. [\"planner\"], asks each named session over its board channel instead, pushing to his phone only when it names developer too. links ties the text to cards, comments, files and people: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends); a card may link itself, by the card_id hylla_card_get returns. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    // Batches do each item's single-tool work under that tool's checks. The
    // board batch carries board-state writes, so it is `Sm` like them; the card
    // batch writes only onto the pinned card as the pinned agent, so it is `Wc`.
    ToolSpec {
        wire_name: "hylla_board_batch",
        summary: "Orch-only: applies many board writes in order (create, move, archive, unarchive, ask, comment, outcome, attach, edit, ack), each with its single tool's arguments and checks; edit is hylla_card_patch's (version, title, patch, links_add, links_remove) and ack is hylla_card_ack's; a comment notifies the developer as a question does unless its card is archived or its to names other sessions and not him, and escalate true also puts its card back on top of its column. Every item is checked before any is written, so one bad item writes nothing; an edit of a card an earlier item in the batch names is refused as edit-after-batch-item, so put the edit first. Each item gets its own audit row and outcome; a write that fails midway stops the batch and the error lists which items landed. Card text in every item is Markdown, shown rendered. Each item that writes text (create, ask, comment, outcome) takes links, which tie the text to cards, comments, files and people: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends); a card may link itself, by the card_id hylla_card_get returns. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_card_batch",
        summary: "Adds many comments, questions and outcomes to the pinned kanban card as the pinned agent, in order. Every item is checked before any is written; each gets its own audit row and outcome, and a write that fails midway stops the batch and the error lists which items landed. Card text in every item is Markdown, shown rendered. Each item takes links, which tie the text to cards, comments, files and people: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends); a card may link itself, by the card_id hylla_card_get returns. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Wc,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_question_answer",
        summary: "Orch-only: answers a question (one answer each), or with follow_up records a clarifying question linked to it by caused_by; the original stays open. The reply is Markdown, shown rendered. links ties the text to cards, comments, files and people: give each a key and write [label](./ref/<key>) in the text; a file link attaches the file to the card, pinned to the commit HEAD is at in its folder, so it always shows the lines linked, and whoever opens it in Hylla is asked first whether they trust the file; a person link mentions someone on the card or named in to, by the name they write under, and sends nothing (only to sends); a card may link itself, by the card_id hylla_card_get returns. Every link in the list must be named in the text. Every ./ref/ link in the text must have a key in the list. A write that breaks either rule is refused.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    // Workflow control. `Sm`: a run spawns agents under the capability it presents, so only the
    // orchestrator's unpinned serve may start or answer one.
    ToolSpec {
        wire_name: "hylla_workflow_run",
        summary: "Orch-only: admits the capability, runs the declared workflow projected onto the board, and returns the run id and status; a run suspended at a declared gate names it.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_workflow_resume",
        summary: "Orch-only: answers the waiting gate of a suspended run and continues it from its durable state, in any process; returns the new status. Refuses a gate that is absent, already settled, or expired.",
        category: ToolCategory::Work,
        mutating: true,
        authority: AuthorityClass::Sm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_enrichment_context",
        summary: "Returns a node's immediate CONTAINMENT children AND its direct dependencies, with their summaries, as grounding.",
        category: ToolCategory::Enrichment,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_submit_summary",
        summary: "Writes a grounded summary; rejected if any CONTAINMENT child is unsummarized, or if another caller_id holds the node's claim; an accepted write releases the claim.",
        category: ToolCategory::Enrichment,
        mutating: true,
        authority: AuthorityClass::Wm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_enrichment_ready",
        summary: "Returns the nodes ready to summarize now: every containment child and every import target of each is already satisfied. With claim, takes up to max_units for caller_id under the declared lease; no other caller is offered them until submitted, released, or expired.",
        category: ToolCategory::Enrichment,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_submit_concepts",
        summary: "Submits concepts with auto, exact, or caller-keyed new sense selection and returns each canonical exact sense id.",
        category: ToolCategory::Concept,
        mutating: true,
        authority: AuthorityClass::Wm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_link_corpus",
        summary: "Runs the embeddings-prefilter + LLM-pairwise-verdict analogy pipeline and mints analogous-to edges, using the models, providers, per-model thresholds and pair budget the user declared in settings.",
        category: ToolCategory::Concept,
        mutating: true,
        authority: AuthorityClass::C,
        planned: false,
    },
    // E6 concept EXTRACT phase (phase 1). `_ready` is a bounded
    // READ (per-artifact frontier gate, funnels `resolve_authority` like every
    // R tool). `_mark_done` mints the durable per-artifact extract-done marker —
    // a corpus metadata write, so `Wm` like its sibling `hylla_submit_concepts`.
    ToolSpec {
        wire_name: "hylla_concept_extract_ready",
        summary: "Reports whether an artifact is ready for the concept extract phase: its summary frontier is empty and it is not already marked done.",
        category: ToolCategory::Concept,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_concept_extract_mark_done",
        summary: "Writes an artifact's durable extract-done marker so the extract-ready feed stops re-emitting it (idempotent).",
        category: ToolCategory::Concept,
        mutating: true,
        authority: AuthorityClass::Wm,
        planned: false,
    },
    // The concept workflow: per-container extract and per-pair verdict feeds
    // in the ready-feed shape a declared `for_each` step drives. The feeds and
    // contexts are bounded READS; the
    // verdict is a corpus metadata write funnelled through the same authority
    // gate as `hylla_submit_concepts`. The refine crosses artifacts, so it is
    // corpus-admin.
    ToolSpec {
        wire_name: "hylla_concept_extract_feed",
        summary: "Lists the containers (modules, packages, files and up) of an artifact that are owed a concept-extract agent: none while a visible node still needs a summary that enrichment can produce at the pin. Work blocked by a dangling dependency does not hold the feed. A completed container is omitted until its grounding changes. It refuses and lists nothing when no concept analogy policy is set, or the policy has no thresholds for the embedding model in use. claim bounds the count; items are not leased.",
        category: ToolCategory::Concept,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_concept_extract_context",
        summary: "Renders the concept-extract prompt for one container: the declared extract body, then the container's summary and its children's summaries fenced as untrusted data.",
        category: ToolCategory::Concept,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_concept_verdict_ready",
        summary: "Lists the analogy pairs the embeddings prefilter queued that still await a verdict, where the artifact expresses either concept, highest score first. claim bounds the count; items are not leased.",
        category: ToolCategory::Concept,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_concept_verdict_context",
        summary: "Renders the pairwise judge prompt for one queued analogy pair: the declared judge body with both concepts' grounded summaries fenced as untrusted data.",
        category: ToolCategory::Concept,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_submit_concept_verdict",
        summary: "Records a judge's verdict on ONE queued analogy pair: analogous yes/no plus a 0-1 confidence. Kept as analogous-to only at or above the declared per-model threshold; anything else is recorded as a rejection. One verdict per pair.",
        category: ToolCategory::Concept,
        mutating: true,
        authority: AuthorityClass::Wm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_concept_refine",
        summary: "Orch-only: merges, splits, repoints or prunes exact concept senses against the live registry, committing the corpus and every artifact scope it touches as ONE transaction or nothing.",
        category: ToolCategory::Concept,
        mutating: true,
        authority: AuthorityClass::C,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_skill_run",
        summary: "Runs a named skill: a bounded graph pull plus its composed check-pack findings.",
        category: ToolCategory::Skill,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_skill_list",
        summary: "Lists the skills available to the current spawn.",
        category: ToolCategory::Skill,
        mutating: false,
        authority: AuthorityClass::O,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_graph_edit",
        summary: "File-first GDD edit leg: edit_region lands a region-anchored edit; \
                  create_file/delete_file/move_file drive bage's whole-file lifecycle ops. Every \
                  path is relative to the artifact root; absolute paths and escapes are refused. \
                  Every leg reflects its change in the graph in the same call. After the trust \
                  gate, edit_region and create_file/move_file DESTINATION refuse \
                  (lsp-unavailable) when the target's language has no unit rule, or its unit \
                  rule says it needs a language server and none is configured; whatever \
                  ingest reads with no server (prose, data and build files such as a \
                  Dockerfile, and languages such as bash or Ruby) proceeds, and \
                  delete_file/move_file SOURCE are unaffected.",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    // The four LOCKED Mode-2 `hylla_graph_edit_*` metadata legs are LIVE
    // (D3): each routes a `#[tool]` handler over the D3s working-band substrate.
    ToolSpec {
        wire_name: "hylla_graph_edit_add_node",
        summary: "Mode-2 metadata: mints a working-band node (graph-only, no file leg). locator \
                  is always absent; opens at working(head_band, seq), uncommitted until \
                  hylla_gdd_commit.",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_graph_edit_add_edge",
        summary: "Mode-2 metadata: mints a working-band edge between two existing nodes in ONE \
                  resolved scope (graph-only; cross-scope shapes mint via concept submit). \
                  Endpoints must exist. Opens at working(head_band, seq), uncommitted until \
                  hylla_gdd_commit.",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_graph_edit_update_metadata",
        summary: "Mode-2 metadata: in-place update of a node's name/content (working-band \
                  advance, content-hash CAS). At least one of name/content required.",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_graph_edit_remove_edge",
        summary: "Mode-2 metadata: closes an edge staged this session (working-band). \
                  Committed-edge removal is not supported this phase (mint-only lifecycle); it \
                  lands with promote/reconcile.",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_gdd_commit",
        summary: "Commits the GDD session's working band: gix-commits the session-touched paths \
                  with an explicit signature (never gitconfig) then atomically promotes the \
                  working band to a committed snapshot, recording the commit hash->ordinal \
                  mapping. A mode-2-only session (add_node/add_edge/remove_edge/update_metadata, \
                  no file legs) promotes graph-only: no git commit is minted and `commit` is \
                  null. Rejects a tree dirty outside the session set unless allow_dirty (which \
                  still stages only session paths).",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_gdd_abandon",
        summary: "Discards a GDD edit session: restores session-touched worktree paths to committed HEAD (session-created files deleted) then deletes the working-band rows, atomically per leg. Graph abandon runs LAST so a restore failure never strands a wiped band. WARNING: this DESTROYS the session's uncommitted edits, and it refuses (drift) when a touched path's live bytes match neither the hash the session recorded for it nor committed HEAD. Pass force:true only to discard that divergence too.",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_gdd_resume",
        summary: "Resumes a crashed GDD edit session: adopts the artifact's stranded working \
                  band (from a prior process that died mid-session) so editing continues where \
                  it left off — the next edit lands at max_seq+1 and hylla_gdd_commit later \
                  promotes the whole band. The RESUME remedy for a stale_working_band refusal \
                  (the other is hylla_gdd_abandon). Fails loud (no_working_band) if there is \
                  nothing to resume.",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    // `hylla_gdd_read` is WgS and NON-mutating: a read riding the same fixed
    // session identity as the write legs, so it stays out of the gated-write
    // inventory while keeping the write family's pins.
    ToolSpec {
        wire_name: "hylla_gdd_read",
        summary: "Reads what a GDD edit will target: a located node returns its REGION bytes \
                  from the live worktree (with the region_hash a follow-up edit_region CASes \
                  against); a locator-less whole-file node returns its full stored source. \
                  Trust-gated exactly like the write legs, and pinned to the same \
                  artifact/branch/session identity — never a path-addressed read of arbitrary \
                  disk.",
        category: ToolCategory::Gdd,
        mutating: false,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_ingest",
        summary: "Privileged: ingests an artifact into the graph (full tier only). \
                  WARNING: ingestion runs language servers, which EXECUTE code from the \
                  ingested source. Ingest only trusted code. \
                  Every call names artifact_type and prompt_profile. The branch is always \
                  the one the checkout at repo has checked out (main for a folder \
                  outside git); no argument names it. A text file Hylla has \
                  no parser for is split as plain text, at blank lines then line breaks, \
                  and named in plain_text. A file that is not UTF-8, a private key or a \
                  certificate is not read and is named in not_read. Any other file Hylla \
                  cannot parse refuses the whole ingest before any write; leave it out \
                  with ignore. \
                  Mode structural writes NO embeddings and NO summaries: vector search \
                  cannot find its nodes, and every node and the artifact say \
                  structural_only: true. Hylla does not check language project-config files \
                  such as tsconfig.json: a malformed one neither fails this call nor appears in \
                  its result, and the language server's own complaint about it is not relayed.",
        category: ToolCategory::Ingest,
        mutating: true,
        authority: AuthorityClass::P,
        planned: false,
    },
];

/// Every wire name declared in [`REGISTRY`], for callers that just need the
/// name list (e.g. [`crate::view`]'s doc-drift test).
pub fn wire_names() -> impl Iterator<Item = &'static str> {
    REGISTRY.iter().map(|t| t.wire_name)
}

/// Convenience lookup by wire name.
pub fn find(wire_name: &str) -> Option<&'static ToolSpec> {
    REGISTRY.iter().find(|t| t.wire_name == wire_name)
}

/// Opens the span of a wire description that is a SAFETY CONTROL rather than a
/// convenience — prose the caller must still be holding when the call goes out,
/// so the span has to reach the point of use intact.
///
/// Two things put a span here. A leg that LOSES irrecoverably: GDD abandon
/// destroys the session's uncommitted edits, and a caller who CLEARS the gate is
/// exactly the caller who cannot get them back. And a leg the trust ruling
/// leaves ungated: ingestion assumes its input is trusted and builds no
/// machinery to establish that, so the warning IS the entire control and the
/// ruling mandates it at the point of use. A tool that only ADDS a version sits
/// outside both — the addition is permanent, but nothing is lost.
///
/// The marked set is NOT the hazard set. Other legs can lose content — a delete
/// reaching bytes that are in no committed HEAD, an unversioned settings
/// overwrite — and none of them carries the marker, nor is it decided whether
/// they should.
pub const WARNING_MARKER: &str = "WARNING:";

/// The routed tools whose DESCRIPTION carries the [`WARNING_MARKER`] and whose
/// catalogue summary drops part of that warning, each mapped to the span that
/// went missing.
///
/// The marker gates the population, so the covered set is exactly the routed
/// descriptions carrying it — the set the report itself computes, never a count
/// written here. A hazard sentence written without the marker is invisible to
/// this report, and NO test checks the routed surface against
/// [`WARNING_MARKER`]'s criterion: the enumeration
/// `the_marked_routed_surface_is_exactly_ingest_and_gdd_abandon_and_is_in_parity`
/// pins WHICH descriptions carry the marker, never whether an unmarked one
/// should.
///
/// An empty [`Self::missing_warning`] is the only healthy value: the summary is
/// what the generated agent-facing docs render, so a warning that survives on
/// the wire and not in the catalogue is a control that stops reaching half its
/// readers.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ParityReport {
    /// Wire name -> the complete warning span its summary fails to carry.
    pub missing_warning: BTreeMap<String, String>,
    /// The wire names whose enumerated description carried the marker — the
    /// population that was actually examined. Reported because an empty
    /// [`Self::missing_warning`] alone cannot distinguish a surface in parity
    /// from a rule that matched nothing at all.
    pub marker_carrying: BTreeSet<String>,
}

/// Reports each routed tool whose description carries the [`WARNING_MARKER`]
/// and whose registry summary fails to carry that warning COMPLETE.
///
/// The marker is the population gate, not a formatting detail: a routed tool
/// carrying no description at all is passed over, as is one whose description
/// lacks the marker, so the set examined here is exactly the routed
/// descriptions carrying [`WARNING_MARKER`] — the set this report computes and
/// reports, never a list written down anywhere. Unmarked hazard prose is NOT
/// locked here, nor anywhere else: the criterion for carrying the marker is
/// stated on [`WARNING_MARKER`] itself, and no test checks the routed surface
/// against it — the sibling enumeration
/// `the_marked_routed_surface_is_exactly_ingest_and_gdd_abandon_and_is_in_parity`
/// pins WHICH descriptions carry the marker and stops there.
///
/// Takes the ROUTER rather than a tool list because the enumeration stage is
/// where coverage is lost: a check fed an already-enumerated set cannot observe
/// a tool the enumeration itself never yielded, so it would pass for a tool it
/// has never seen. Takes the registry as a SLICE so a caller can present an
/// extended surface without this body knowing.
///
/// A wire name that resolves to no entry is passed over here rather than
/// reported; the loud-failure path for an unresolved name is a separate
/// property with its own control.
pub fn tool_doc_parity(
    router: &rmcp::handler::server::router::tool::ToolRouter<crate::HyllaServer>,
    registry: &[ToolSpec],
) -> ParityReport {
    let mut missing_warning = BTreeMap::new();
    let mut marker_carrying = BTreeSet::new();

    for tool in router.list_all() {
        let Some(description) = tool.description.as_deref() else {
            continue;
        };
        let Some(marker_at) = description.find(WARNING_MARKER) else {
            continue;
        };
        marker_carrying.insert(tool.name.to_string());
        let warning = description[marker_at..].trim();
        let Some(spec) = registry.iter().find(|s| s.wire_name == tool.name.as_ref()) else {
            continue;
        };
        if !spec.summary.contains(warning) {
            missing_warning.insert(tool.name.to_string(), warning.to_string());
        }
    }

    ParityReport {
        missing_warning,
        marker_carrying,
    }
}

// HYLLA_DOC_SCAN_END — lib.rs checks this file's wire-name prose against the
// registry down to here; inferring the stop from the module below is inexact.

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn every_wire_name_uses_the_hylla_prefix() {
        for tool in REGISTRY {
            assert!(
                tool.wire_name.starts_with("hylla_"),
                "{} missing the hylla_ prefix",
                tool.wire_name
            );
        }
    }

    #[test]
    fn no_legacy_debrief_aliases() {
        // The debrief→skill rename is atomic:
        // the dropped `hylla_debrief_*` coinage never appears on the wire.
        for tool in REGISTRY {
            assert!(
                !tool.wire_name.starts_with("hylla_debrief_"),
                "{} is a dropped hylla_debrief_* name, not permitted after the skill rename",
                tool.wire_name
            );
        }
    }

    #[test]
    fn skill_category_tools_use_the_skill_wire_prefix() {
        for tool in REGISTRY {
            if tool.category == ToolCategory::Skill {
                assert!(
                    tool.wire_name.starts_with("hylla_skill_"),
                    "{} is categorized Skill but lacks the hylla_skill_ prefix",
                    tool.wire_name
                );
            }
        }
    }

    #[test]
    fn wire_names_are_unique() {
        let names: Vec<_> = wire_names().collect();
        let unique: HashSet<_> = names.iter().copied().collect();
        assert_eq!(names.len(), unique.len(), "duplicate wire name in REGISTRY");
    }

    /// F2 (D4b MAJOR) INVENTORY LOCK, structural: the set of WgS-class MUTATING,
    /// CALLABLE (unplanned) tools IS the authority-write surface — every entry
    /// MUST route [`crate::authority_gate::enforce_write_authority`] before any
    /// disk/graph mutation. Derived FROM the registry class (not a hand-list of
    /// gated call sites), then pinned against the expected set: a NEW WgS write
    /// tool added without wiring the gate fails this LOUD (name/count mismatch),
    /// closing the silent-authority-bypass class.
    /// `hylla_gdd_read` is WgS but NON-mutating (a read riding the session
    /// identity), so it is correctly OUT of the gated write surface.
    #[test]
    fn wgs_mutating_write_surface_is_exactly_the_authority_gated_set() {
        let gated: std::collections::BTreeSet<&str> = REGISTRY
            .iter()
            .filter(|t| t.authority == AuthorityClass::WgS && t.mutating && !t.planned)
            .map(|t| t.wire_name)
            .collect();
        let expected: std::collections::BTreeSet<&str> = [
            "hylla_graph_edit",
            "hylla_graph_edit_add_node",
            "hylla_graph_edit_add_edge",
            "hylla_graph_edit_update_metadata",
            "hylla_graph_edit_remove_edge",
            "hylla_gdd_commit",
            "hylla_gdd_abandon",
            "hylla_gdd_resume",
        ]
        .into_iter()
        .collect();
        assert_eq!(
            gated, expected,
            "WgS mutating write surface drifted — every entry MUST call \
             enforce_write_authority (F2 gate-bypass lock)"
        );
    }

    /// Sm INVENTORY LOCK: the set of `AuthorityClass::Sm` (orch-only
    /// settings-admin) tools is exactly the model-settings and declaration-
    /// administration families.
    /// The shared dispatcher enforces Sm; this expected-name list detects
    /// inventory/classification drift only and deliberately does NOT prove
    /// dispatch wiring or handler placement.
    #[test]
    fn sm_family_is_exactly_the_orch_only_settings_admin_set() {
        let sm: std::collections::BTreeSet<&str> = REGISTRY
            .iter()
            .filter(|t| t.authority == AuthorityClass::Sm && !t.planned)
            .map(|t| t.wire_name)
            .collect();
        let expected: std::collections::BTreeSet<&str> = [
            "hylla_settings_model_set",
            "hylla_settings_model_get",
            "hylla_settings_model_list",
            "hylla_settings_enrichment_claim_policy_set",
            "hylla_settings_enrichment_claim_policy_get",
            "hylla_settings_attachment_limits_set",
            "hylla_settings_attachment_limits_get",
            "hylla_settings_notice_read_sync_set",
            "hylla_settings_notice_read_sync_get",
            "hylla_settings_board_sync_set",
            "hylla_settings_board_sync_get",
            "hylla_settings_board_sessions_set",
            "hylla_settings_board_sessions_get",
            "hylla_settings_board_fresh_or_kept_set",
            "hylla_settings_board_fresh_or_kept_get",
            "hylla_settings_board_queue_set",
            "hylla_settings_board_queue_get",
            "hylla_settings_concept_analogy_policy_get",
            "hylla_settings_query_get",
            "hylla_settings_query_set",
            "hylla_settings_request",
            "hylla_admin_prompt_upsert",
            "hylla_admin_prompt_get",
            "hylla_admin_prompt_list",
            "hylla_admin_prompt_delete",
            "hylla_admin_node_type_upsert",
            "hylla_admin_node_type_list",
            "hylla_admin_node_type_delete",
            "hylla_admin_group_create",
            "hylla_admin_group_update",
            "hylla_admin_group_get",
            "hylla_admin_group_list",
            "hylla_admin_group_delete",
            "hylla_admin_artifact_type_list",
            "hylla_admin_artifact_type_get",
            "hylla_admin_artifact_type_create",
            "hylla_admin_artifact_type_update",
            "hylla_admin_artifact_type_delete",
            "hylla_admin_prompt_set_types_set",
            "hylla_admin_artifact_type_default_set",
            "hylla_admin_workflow_upsert",
            "hylla_admin_workflow_get",
            "hylla_admin_workflow_list",
            "hylla_admin_harness_upsert",
            "hylla_admin_harness_list",
            "hylla_admin_harness_delete",
            "hylla_admin_routes_set",
            "hylla_admin_routes_list",
            "hylla_admin_agent_type_upsert",
            "hylla_admin_agent_type_get",
            "hylla_admin_agent_type_list",
            "hylla_admin_agent_type_delete",
            "hylla_admin_agent_type_start_line",
            "hylla_admin_declared_run_upsert",
            "hylla_admin_declared_run_get",
            "hylla_admin_declared_run_list",
            "hylla_admin_declared_run_delete",
            "hylla_admin_phone_link_get",
            "hylla_admin_phone_link_set",
            "hylla_admin_phone_link_network_check_get",
            "hylla_admin_phone_link_network_check_set",
            "hylla_terminal_list",
            "hylla_terminal_start",
            "hylla_terminal_close",
            "hylla_agent_launch",
            "hylla_board_get",
            "hylla_board_search",
            "hylla_board_embed_failed",
            "hylla_board_embed_retry",
            "hylla_settings_board_search_get",
            "hylla_settings_board_search_set",
            "hylla_settings_board_catchup_get",
            "hylla_settings_board_catchup_set",
            "hylla_settings_board_delivery_get",
            "hylla_settings_board_delivery_set",
            "hylla_card_create",
            "hylla_card_move",
            "hylla_card_pin",
            "hylla_card_edit",
            "hylla_card_patch",
            "hylla_card_style",
            "hylla_card_reparent",
            "hylla_card_history",
            "hylla_board_columns",
            "hylla_board_column_change",
            "hylla_card_archive",
            "hylla_card_unarchive",
            "hylla_card_attach",
            "hylla_card_delete",
            "hylla_board_purge_archived",
            "hylla_board_name_remove",
            "hylla_board_agents",
            "hylla_assignment_set",
            "hylla_board_holes",
            "hylla_board_queue",
            "hylla_question_ask",
            "hylla_board_batch",
            "hylla_question_answer",
            "hylla_workflow_run",
            "hylla_workflow_resume",
        ]
        .into_iter()
        .collect();
        assert_eq!(
            sm, expected,
            "Sm orch-only inventory drifted — update the expected-name lock only when the \
             registry's non-widenable settings-admin surface intentionally changes"
        );
    }

    /// Wm INVENTORY LOCK (the WgS/Sm-lock analog for the graph-METADATA write
    /// class): the set of `AuthorityClass::Wm` MUTATING, CALLABLE (unplanned)
    /// tools IS exactly the authority-funneled submit set — every entry MUST route
    /// the shared `resolve_authority` read gate AND (where it mints at a
    /// caller-chosen band) `enforce_write_band_ceiling` before any `apply()`.
    /// Derived FROM the registry class then pinned against the expected set: a NEW
    /// Wm write tool added without wiring the funnel fails this LOUD (name/count
    /// mismatch), closing the bare-`ArtifactRef::new` bypass class.
    #[test]
    fn wm_family_is_exactly_the_authority_funneled_submit_set() {
        let wm: std::collections::BTreeSet<&str> = REGISTRY
            .iter()
            .filter(|t| t.authority == AuthorityClass::Wm && t.mutating && !t.planned)
            .map(|t| t.wire_name)
            .collect();
        let expected: std::collections::BTreeSet<&str> = [
            "hylla_submit_summary",
            "hylla_submit_concepts",
            "hylla_concept_extract_mark_done",
            "hylla_submit_concept_verdict",
        ]
        .into_iter()
        .collect();
        assert_eq!(
            wm, expected,
            "Wm mutating write surface drifted — every entry MUST funnel \
             resolve_authority (+ enforce_write_band_ceiling on a caller-chosen band)"
        );
    }

    /// Wc INVENTORY LOCK: every work-card write must hold a pinned serve to its
    /// card before it creates a node; a new Wc tool fails this until it is
    /// named here.
    #[test]
    fn wc_family_is_exactly_the_card_pinned_write_set() {
        let wc: std::collections::BTreeSet<&str> = REGISTRY
            .iter()
            .filter(|t| t.authority == AuthorityClass::Wc && !t.planned)
            .map(|t| t.wire_name)
            .collect();
        let expected: std::collections::BTreeSet<&str> = [
            "hylla_card_comment",
            "hylla_card_ask",
            "hylla_card_outcome",
            "hylla_card_batch",
            "hylla_card_ack",
            "hylla_card_ack_batch",
            "hylla_board_available",
            "hylla_assignment_report",
        ]
        .into_iter()
        .collect();
        assert_eq!(wc, expected, "Wc card-write surface drifted");
    }

    #[test]
    fn find_locates_a_known_tool_and_misses_an_unknown_one() {
        assert!(find("hylla_search").is_some());
        assert!(find("hylla_does_not_exist").is_none());
    }

    #[test]
    fn wire_name_round_trips_through_string_unchanged() {
        // Sanity check: ScopeBinding sets (scope.rs) are keyed by `String`,
        // so a wire name must round-trip through it unchanged.
        for tool in REGISTRY {
            let s = String::from(tool.wire_name);
            assert_eq!(s.as_str(), tool.wire_name);
        }
    }

    /// AC1 substrate gate: EVERY registry entry carries its explicit
    /// [`AuthorityClass`], and the classification is pinned against a
    /// hand-maintained expected map. A NEW wire name added without a class here
    /// fails LOUD (unknown-entry panic + length mismatch), so the authority
    /// vocabulary can never silently drift out of sync with the tool surface —
    /// the whole point of classifying BEFORE any enforcing handler lands.
    #[test]
    fn every_entry_has_the_expected_authority_class() {
        use AuthorityClass::{C, O, P, R, RProjection, Sm, Wc, WgS, Wm};
        let expected: &[(&str, AuthorityClass)] = &[
            ("hylla_search", R),
            ("hylla_node_full", R),
            ("hylla_graph_nav", R),
            ("hylla_query", R),
            ("hylla_imports_find", R),
            ("hylla_god_nodes", R),
            ("hylla_shortest_path", R),
            ("hylla_graph_stats", R),
            ("hylla_concept_group", RProjection),
            ("hylla_audit_query_workflow", O),
            ("hylla_audit_query_agent", O),
            ("hylla_audit_query_run", O),
            ("hylla_settings_model_set", Sm),
            ("hylla_settings_model_get", Sm),
            ("hylla_settings_model_list", Sm),
            ("hylla_settings_enrichment_claim_policy_set", Sm),
            ("hylla_settings_enrichment_claim_policy_get", Sm),
            ("hylla_settings_attachment_limits_set", Sm),
            ("hylla_settings_attachment_limits_get", Sm),
            ("hylla_settings_notice_read_sync_set", Sm),
            ("hylla_settings_notice_read_sync_get", Sm),
            ("hylla_settings_board_sync_set", Sm),
            ("hylla_settings_board_sync_get", Sm),
            ("hylla_settings_board_sessions_set", Sm),
            ("hylla_settings_board_sessions_get", Sm),
            ("hylla_settings_board_fresh_or_kept_set", Sm),
            ("hylla_settings_board_fresh_or_kept_get", Sm),
            ("hylla_settings_board_queue_set", Sm),
            ("hylla_settings_board_queue_get", Sm),
            ("hylla_settings_concept_analogy_policy_get", Sm),
            ("hylla_settings_query_get", Sm),
            ("hylla_settings_query_set", Sm),
            ("hylla_settings_request", Sm),
            ("hylla_admin_prompt_upsert", Sm),
            ("hylla_admin_prompt_get", Sm),
            ("hylla_admin_prompt_list", Sm),
            ("hylla_admin_prompt_delete", Sm),
            ("hylla_admin_node_type_upsert", Sm),
            ("hylla_admin_node_type_list", Sm),
            ("hylla_admin_node_type_delete", Sm),
            ("hylla_admin_group_create", Sm),
            ("hylla_admin_group_update", Sm),
            ("hylla_admin_group_get", Sm),
            ("hylla_admin_group_list", Sm),
            ("hylla_admin_group_delete", Sm),
            ("hylla_admin_artifact_type_list", Sm),
            ("hylla_admin_artifact_type_get", Sm),
            ("hylla_admin_artifact_type_create", Sm),
            ("hylla_admin_artifact_type_update", Sm),
            ("hylla_admin_artifact_type_delete", Sm),
            ("hylla_admin_prompt_set_types_set", Sm),
            ("hylla_admin_artifact_type_default_set", Sm),
            ("hylla_admin_workflow_upsert", Sm),
            ("hylla_admin_workflow_get", Sm),
            ("hylla_admin_workflow_list", Sm),
            ("hylla_admin_harness_upsert", Sm),
            ("hylla_admin_harness_list", Sm),
            ("hylla_admin_harness_delete", Sm),
            ("hylla_admin_routes_set", Sm),
            ("hylla_admin_routes_list", Sm),
            ("hylla_admin_agent_type_upsert", Sm),
            ("hylla_admin_agent_type_get", Sm),
            ("hylla_admin_agent_type_list", Sm),
            ("hylla_admin_agent_type_delete", Sm),
            ("hylla_admin_agent_type_start_line", Sm),
            ("hylla_admin_declared_run_upsert", Sm),
            ("hylla_admin_declared_run_get", Sm),
            ("hylla_admin_declared_run_list", Sm),
            ("hylla_admin_declared_run_delete", Sm),
            ("hylla_admin_phone_link_get", Sm),
            ("hylla_admin_phone_link_set", Sm),
            ("hylla_admin_phone_link_network_check_get", Sm),
            ("hylla_admin_phone_link_network_check_set", Sm),
            ("hylla_terminal_list", Sm),
            ("hylla_terminal_start", Sm),
            ("hylla_terminal_close", Sm),
            ("hylla_agent_launch", Sm),
            ("hylla_card_get", O),
            ("hylla_board_entry_get", O),
            ("hylla_card_children", O),
            ("hylla_card_comment", Wc),
            ("hylla_card_ask", Wc),
            ("hylla_card_outcome", Wc),
            ("hylla_card_ack", Wc),
            ("hylla_card_ack_batch", Wc),
            ("hylla_board_pending", O),
            ("hylla_board_next", O),
            ("hylla_board_available", Wc),
            ("hylla_assignment_report", Wc),
            ("hylla_board_get", Sm),
            ("hylla_board_search", Sm),
            ("hylla_board_embed_failed", Sm),
            ("hylla_board_embed_retry", Sm),
            ("hylla_settings_board_search_get", Sm),
            ("hylla_settings_board_search_set", Sm),
            ("hylla_settings_board_catchup_get", Sm),
            ("hylla_settings_board_catchup_set", Sm),
            ("hylla_settings_board_delivery_get", Sm),
            ("hylla_settings_board_delivery_set", Sm),
            ("hylla_card_create", Sm),
            ("hylla_card_move", Sm),
            ("hylla_card_pin", Sm),
            ("hylla_card_edit", Sm),
            ("hylla_card_outline", O),
            ("hylla_card_patch", Sm),
            ("hylla_card_style", Sm),
            ("hylla_assignment_set", Sm),
            ("hylla_board_holes", Sm),
            ("hylla_board_queue", Sm),
            ("hylla_card_reparent", Sm),
            ("hylla_card_history", Sm),
            ("hylla_board_columns", Sm),
            ("hylla_board_column_change", Sm),
            ("hylla_card_archive", Sm),
            ("hylla_card_unarchive", Sm),
            ("hylla_card_attach", Sm),
            ("hylla_card_delete", Sm),
            ("hylla_board_purge_archived", Sm),
            ("hylla_board_name_remove", Sm),
            ("hylla_board_agents", Sm),
            ("hylla_question_ask", Sm),
            ("hylla_board_batch", Sm),
            ("hylla_card_batch", Wc),
            ("hylla_question_answer", Sm),
            ("hylla_workflow_run", Sm),
            ("hylla_workflow_resume", Sm),
            ("hylla_enrichment_context", R),
            ("hylla_submit_summary", Wm),
            ("hylla_enrichment_ready", R),
            ("hylla_submit_concepts", Wm),
            ("hylla_link_corpus", C),
            ("hylla_concept_extract_ready", R),
            ("hylla_concept_extract_mark_done", Wm),
            ("hylla_concept_extract_feed", R),
            ("hylla_concept_extract_context", R),
            ("hylla_concept_verdict_ready", R),
            ("hylla_concept_verdict_context", R),
            ("hylla_submit_concept_verdict", Wm),
            ("hylla_concept_refine", C),
            ("hylla_skill_run", R),
            ("hylla_skill_list", O),
            ("hylla_graph_edit", WgS),
            ("hylla_graph_edit_add_node", WgS),
            ("hylla_graph_edit_add_edge", WgS),
            ("hylla_graph_edit_update_metadata", WgS),
            ("hylla_graph_edit_remove_edge", WgS),
            ("hylla_gdd_commit", WgS),
            ("hylla_gdd_abandon", WgS),
            ("hylla_gdd_resume", WgS),
            ("hylla_gdd_read", WgS),
            ("hylla_ingest", P),
        ];
        assert_eq!(
            REGISTRY.len(),
            expected.len(),
            "a registry entry is missing its AuthorityClass classification in the expected map"
        );
        for spec in REGISTRY {
            let want = expected
                .iter()
                .find(|(name, _)| *name == spec.wire_name)
                .unwrap_or_else(|| {
                    panic!(
                        "{} is unclassified — add its AuthorityClass to the expected map",
                        spec.wire_name
                    )
                })
                .1;
            assert_eq!(
                spec.authority, want,
                "{} has the wrong AuthorityClass",
                spec.wire_name
            );
        }
    }

    /// Mutating tools live only in the write-bearing authority classes; a read
    /// class (`R`/`RProjection`/`O`) is never `mutating`. Locks the two axes
    /// (read-vs-write vs authority-domain) from drifting into contradiction.
    #[test]
    fn mutating_flag_agrees_with_authority_class() {
        for spec in REGISTRY {
            let write_class = matches!(
                spec.authority,
                AuthorityClass::Wm
                    | AuthorityClass::C
                    | AuthorityClass::WgS
                    | AuthorityClass::Wc
                    | AuthorityClass::P
                    // Sm is a may-mutate domain (`set` writes); its `get`/`list`
                    // are non-mutating members — allowed (the gate below only
                    // requires mutating ⇒ write-class, never the converse).
                    | AuthorityClass::Sm
            );
            if spec.mutating {
                assert!(
                    write_class,
                    "{} is mutating but classified as a read authority",
                    spec.wire_name
                );
            }
            if matches!(
                spec.authority,
                AuthorityClass::R | AuthorityClass::RProjection | AuthorityClass::O
            ) {
                assert!(
                    !spec.mutating,
                    "{} is a read authority but flagged mutating",
                    spec.wire_name
                );
            }
        }
    }

    /// A wire name no registry ships and no router routes, so nothing that
    /// enumerates today's surface can hold an entry for it.
    const SYNTHETIC_WIRE_NAME: &str = "hylla_synthetic_control_tool";

    /// The whole warning, both sentences: the marked sentence states the
    /// hazard and the imperative sentence is what a reader is meant to DO, so a
    /// summary keeping only the first has dropped the operative half.
    const SYNTHETIC_WARNING: &str = "WARNING: this tool runs code from its input. \
                                     Feed it only trusted input.";

    /// The routed side of the control: carries the marker and BOTH sentences.
    const SYNTHETIC_DESCRIPTION: &str = "Synthetic control tool. \
                                         WARNING: this tool runs code from its input. \
                                         Feed it only trusted input.";

    /// The catalogue side of the control: identical up to and including the
    /// marked sentence, dropping ONLY the imperative one.
    const SYNTHETIC_SUMMARY: &str =
        "Synthetic control tool. WARNING: this tool runs code from its input.";

    /// A routed tool whose description carries the marker must carry that
    /// warning COMPLETE into its catalogue summary, and a marker-carrying tool
    /// the check has never seen must be judged the moment it is routed.
    ///
    /// The marker gates the population, so the accept arm examines exactly the
    /// routed descriptions carrying [`WARNING_MARKER`] — the set the report
    /// computes, pinned by name in its sibling test rather than counted here.
    /// Unmarked hazard prose is outside this lock and outside every other one:
    /// no test checks the routed surface against [`WARNING_MARKER`]'s
    /// criterion, and the sibling
    /// [`the_marked_routed_surface_is_exactly_ingest_and_gdd_abandon_and_is_in_parity`]
    /// pins only WHICH descriptions carry the marker.
    ///
    /// EXTRACTION RULE: find the warning marker IN THE DESCRIPTION, take
    /// everything from it to the end of the description, and require the
    /// summary to CONTAIN that span. The anchor is therefore the claim itself,
    /// carried by the text under test, and never a position.
    ///
    /// WHY NOT A LEADING SUBSTRING: an anchor that only requires the summary to
    /// open with some prefix of the description lets the trailing imperative
    /// sentence be deleted from the summary alone while this stays green — the
    /// exact loss the lock exists to catch, since that summary is what the
    /// generated agent-facing docs render.
    ///
    /// WHY NOT BYTE EQUALITY: a summary is a catalogue line and a description
    /// is the full wire contract, so they differ by design for most tools;
    /// equality would be green only where the two happen to coincide and would
    /// force real contract text out of the wire to stay green.
    ///
    /// WHY THE CONTROL IS A ROUTE INJECTED INTO THE REAL ROUTER: any construct
    /// whose length grows per tool — a phrase table, a name array, a match arm,
    /// an expected count — has no entry for a route it has never seen, examines
    /// nothing, and reports no violation, so the control arm reds. The same
    /// arm reds for a marker-only or leading-sentence rule, because the
    /// synthetic summary drops exactly the imperative sentence.
    #[test]
    fn tool_doc_parity_carries_each_routed_warning_whole_into_its_summary() {
        use std::sync::Arc;

        use rmcp::handler::server::router::tool::ToolRoute;
        use rmcp::model::{CallToolResult, JsonObject, Tool};

        let mut router = crate::HyllaServer::combined_tool_router();

        assert_eq!(
            tool_doc_parity(&router, REGISTRY).missing_warning,
            BTreeMap::new(),
            "a routed tool's warning is missing from its registry summary"
        );

        router.add_route(ToolRoute::new_dyn(
            Tool::new(
                SYNTHETIC_WIRE_NAME,
                SYNTHETIC_DESCRIPTION,
                Arc::new(JsonObject::default()),
            ),
            |_ctx| Box::pin(async { Ok(CallToolResult::default().into()) }),
        ));

        let mut extended = REGISTRY.to_vec();
        extended.push(ToolSpec {
            wire_name: SYNTHETIC_WIRE_NAME,
            summary: SYNTHETIC_SUMMARY,
            category: ToolCategory::Ingest,
            mutating: true,
            authority: AuthorityClass::P,
            planned: false,
        });

        let report = tool_doc_parity(&router, &extended);

        assert_eq!(
            report.missing_warning.keys().cloned().collect::<Vec<_>>(),
            vec![SYNTHETIC_WIRE_NAME.to_string()],
            "the injected route's dropped warning is the only violation expected"
        );
        assert_eq!(
            report
                .missing_warning
                .get(SYNTHETIC_WIRE_NAME)
                .map(String::as_str),
            Some(SYNTHETIC_WARNING),
            "the reported span must be the COMPLETE warning, not the marked sentence alone"
        );
    }

    /// Names the marked surface itself, because an empty violation map is also
    /// what a rule matching NOTHING produces: the population is asserted whole,
    /// so losing the marker from a description reds here instead of passing.
    #[test]
    fn the_marked_routed_surface_is_exactly_ingest_and_gdd_abandon_and_is_in_parity() {
        let report = tool_doc_parity(&crate::HyllaServer::combined_tool_router(), REGISTRY);

        assert_eq!(
            report.marker_carrying,
            BTreeSet::from(["hylla_gdd_abandon".to_string(), "hylla_ingest".to_string()]),
            "the routed descriptions carrying the marker are not the hazards this lock covers"
        );
        assert_eq!(
            report.missing_warning,
            BTreeMap::new(),
            "a marked warning is missing from its registry summary"
        );
    }

    /// Whether a JSON schema names a property `body` anywhere in it,
    /// including the item shapes a batch refers to.
    fn names_a_body(schema: &serde_json::Value) -> bool {
        match schema {
            serde_json::Value::Object(map) => {
                map.get("properties")
                    .and_then(serde_json::Value::as_object)
                    .is_some_and(|p| p.contains_key("body"))
                    || map.values().any(names_a_body)
            }
            serde_json::Value::Array(items) => items.iter().any(names_a_body),
            _ => false,
        }
    }

    /// An agent knows only what a tool's words say, so the ruled limits of an
    /// approval and of a question blocker stand in both places they are read.
    #[test]
    fn assignment_set_says_who_lifts_a_hold_in_both_places() {
        let router = crate::HyllaServer::combined_tool_router();
        let tool = router
            .list_all()
            .into_iter()
            .find(|tool| tool.name == "hylla_assignment_set")
            .expect("routed");
        let description = tool.description.as_deref().unwrap_or_default().to_owned();
        let summary = find("hylla_assignment_set").expect("listed").summary;
        for ruled in [
            "an approval is such a hold, and only a name the queue's holds_by matches lifts it",
            "any other writer is refused",
            "A write as a name holds_by matches needs a serve started with --board-channel",
            "A question blocker means only wait until answered",
            "approves nothing and lifts no hold",
        ] {
            assert!(description.contains(ruled), "description: {ruled}");
            assert!(summary.contains(ruled), "summary: {ruled}");
        }
        // The orchestrator's ceiling replaces the description its session reads.
        let ceiling = include_str!("../../hylla-settings/seed/lagom_policies.json");
        assert!(
            ceiling.contains(
                "A write as a name holds_by matches needs a serve started with --board-channel"
            ),
            "the shipped ceiling says who may write as the holder"
        );
    }

    /// An agent reporting its start learns where the state's word comes from, and the
    /// `state` description names no word the setting could change.
    #[test]
    fn assignment_report_state_says_where_its_words_come_from() {
        let router = crate::HyllaServer::combined_tool_router();
        let tool = router
            .list_all()
            .into_iter()
            .find(|tool| tool.name == "hylla_assignment_report")
            .expect("routed");
        let schema = serde_json::Value::Object((*tool.input_schema).clone());
        // The doc comment's line breaks stay in the schema; a reader reflows them.
        let state = schema["properties"]["state"]["description"]
            .as_str()
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        for said in [
            "`board.queue` setting declares",
            "a start with the state it declares as active",
            "the refusal lists them",
        ] {
            assert!(state.contains(said), "{said}: {state}");
        }
        let shipped = hylla_settings::shipped_board_queue().expect("the seed");
        for word in state.split(|c: char| !c.is_alphanumeric() && c != '_') {
            assert!(
                shipped.state(word).is_none(),
                "names the declared word {word:?}: {state}"
            );
        }
    }

    /// What the description of `hylla_assignment_set` hands to its parameters still
    /// reaches the agent, and the rules no session may miss stay in the description
    /// itself, since a client can show one and not the other.
    #[test]
    fn assignment_set_keeps_its_ruled_words_and_hands_the_rest_to_its_parameters() {
        let router = crate::HyllaServer::combined_tool_router();
        let tool = router
            .list_all()
            .into_iter()
            .find(|tool| tool.name == "hylla_assignment_set")
            .expect("routed");
        let description = tool.description.as_deref().unwrap_or_default();
        let summary = find("hylla_assignment_set").expect("listed").summary;
        for ruled in [
            "refused as drift",
            "the old assignee's late report is refused",
            "nothing proves they stopped",
            "close_handle",
            "repair_row",
            "can blank a row only a newer build can read",
        ] {
            assert!(description.contains(ruled), "description: {ruled}");
            assert!(summary.contains(ruled), "summary: {ruled}");
        }
        let schema = serde_json::Value::Object((*tool.input_schema).clone());
        let parameter = |name: &str| schema["properties"][name].to_string();
        for moved in [
            "hidden_rows",
            "no other argument",
            "released as by any finish",
            "changes with every write",
            "says nothing of what it named",
        ] {
            assert!(parameter("close_handle").contains(moved), "close: {moved}");
        }
        for moved in [
            "keeps the old version as history",
            "tells no one who held it",
            "no other argument",
            "queue_push_failed",
            "no tool restores them",
        ] {
            assert!(parameter("repair_row").contains(moved), "repair: {moved}");
        }
    }

    /// A client before Claude Code 2.1.296 cut a tool's description at this many
    /// characters, so what lay past it reached no agent on that client.
    const OLDER_CLIENT_DESCRIPTION_CHARS: usize = 2_048;

    /// Every summary and routed description fits. An offender is named with its length,
    /// and the fix is shorter text, never a higher limit.
    #[test]
    fn every_tool_text_fits_what_an_older_client_keeps() {
        let too_long = |text: &str| text.chars().count() > OLDER_CLIENT_DESCRIPTION_CHARS;
        assert!(
            too_long(&"x".repeat(OLDER_CLIENT_DESCRIPTION_CHARS + 1))
                && !too_long(&"x".repeat(OLDER_CLIENT_DESCRIPTION_CHARS)),
            "control: the limit itself fits and one more does not"
        );
        let router = crate::HyllaServer::combined_tool_router();
        let routed = router.list_all();
        assert!(
            !REGISTRY.is_empty() && !routed.is_empty(),
            "the range must hold something"
        );
        let over: BTreeMap<String, usize> = REGISTRY
            .iter()
            .map(|spec| (spec.wire_name.to_owned(), spec.summary))
            .chain(routed.iter().map(|tool| {
                (
                    tool.name.to_string(),
                    tool.description.as_deref().unwrap_or_default(),
                )
            }))
            .filter(|(_, text)| too_long(text))
            .map(|(name, text)| (name, text.chars().count()))
            .collect();
        assert_eq!(over, BTreeMap::new(), "past what an older client keeps");
    }

    /// Card text is Markdown, and agents write it so. An agent knows
    /// only what a tool's description and its catalogue summary say, so every
    /// routed board write that takes text says it is Markdown in both. Ranges
    /// over the router: a new board write that takes a body is checked the
    /// moment it is routed.
    #[test]
    fn every_board_write_that_takes_text_says_it_is_markdown() {
        let router = crate::HyllaServer::combined_tool_router();
        let mut writes_text = BTreeSet::new();
        let mut silent = BTreeMap::new();
        for tool in router.list_all() {
            let spec = find(&tool.name).unwrap_or_else(|| panic!("{} is routed", tool.name));
            let schema = serde_json::Value::Object((*tool.input_schema).clone());
            if spec.category != ToolCategory::Work || !spec.mutating || !names_a_body(&schema) {
                continue;
            }
            writes_text.insert(tool.name.to_string());
            let description = tool.description.as_deref().unwrap_or_default();
            if !description.contains("Markdown") || !spec.summary.contains("Markdown") {
                silent.insert(tool.name.to_string(), spec.summary);
            }
        }
        // The population, so a range that matched nothing cannot pass.
        for write in [
            "hylla_card_comment",
            "hylla_card_ask",
            "hylla_card_outcome",
            "hylla_card_create",
            "hylla_question_ask",
            "hylla_question_answer",
            "hylla_board_batch",
            "hylla_card_batch",
        ] {
            assert!(writes_text.contains(write), "{write} takes card text");
        }
        assert_eq!(
            silent,
            BTreeMap::new(),
            "these take card text and never say it is Markdown"
        );
    }

    /// Whether a JSON schema names a property `links` anywhere in it.
    fn names_links(schema: &serde_json::Value) -> bool {
        match schema {
            serde_json::Value::Object(map) => {
                map.get("properties")
                    .and_then(serde_json::Value::as_object)
                    .is_some_and(|p| p.contains_key("links"))
                    || map.values().any(names_links)
            }
            serde_json::Value::Array(items) => items.iter().any(names_links),
            _ => false,
        }
    }

    /// The description of every `links` argument anywhere in a JSON schema, batch items included;
    /// an argument with none counts as an empty one, so it fails every check.
    fn links_descriptions(schema: &serde_json::Value, out: &mut Vec<String>) {
        match schema {
            serde_json::Value::Object(map) => {
                if let Some(links) = map
                    .get("properties")
                    .and_then(serde_json::Value::as_object)
                    .and_then(|p| p.get("links"))
                {
                    out.push(links["description"].as_str().unwrap_or_default().to_owned());
                }
                for value in map.values() {
                    links_descriptions(value, out);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    links_descriptions(item, out);
                }
            }
            _ => {}
        }
    }

    /// What a tool that takes links must say, since an agent knows only its description: how to
    /// write one in the text, that a file link attaches the file pinned to the commit HEAD is at
    /// (never another), who is asked before a linked file is shown and what, that a tag sends
    /// nothing, and that a card may link itself by the key `hylla_card_get` returns, which a
    /// card-pinned agent could not guess: it has no `hylla_board_get`.
    const LINK_DOC: [&str; 8] = [
        "Every link in the list must be named in the text",
        "[label](./ref/<key>)",
        "attaches the file",
        "pinned to the commit HEAD is at",
        "whoever opens it in Hylla is asked first whether they trust the file",
        "sends nothing",
        "a card may link itself",
        "the card_id hylla_card_get returns",
    ];

    /// What `hylla_card_get` must say so a card-pinned agent learns its own card's key, the one
    /// a link to its card names.
    const CARD_GET_DOC: &str = "card_id is your own card's key";

    /// `hylla_card_get`'s description and summary tell a card-pinned agent its reply's `card_id`
    /// is its own card's key.
    #[test]
    fn card_get_says_its_card_id_is_your_own_cards_key() {
        let router = crate::HyllaServer::combined_tool_router();
        let tool = router
            .list_all()
            .into_iter()
            .find(|t| t.name == "hylla_card_get")
            .expect("hylla_card_get is routed");
        let description = tool.description.as_deref().unwrap_or_default();
        assert!(description.contains(CARD_GET_DOC), "{description}");
        let spec = find("hylla_card_get").expect("registered");
        assert!(spec.summary.contains(CARD_GET_DOC), "{}", spec.summary);
    }

    /// The tool descriptions explain linking. Ranges over the router: a board
    /// write that comes to take links is checked the moment it is routed, in its description and
    /// in its catalogue summary.
    #[test]
    fn every_board_write_that_takes_links_says_how_to_link() {
        let router = crate::HyllaServer::combined_tool_router();
        let mut takes_links = BTreeSet::new();
        let mut silent = BTreeMap::new();
        for tool in router.list_all() {
            let spec = find(&tool.name).unwrap_or_else(|| panic!("{} is routed", tool.name));
            let schema = serde_json::Value::Object((*tool.input_schema).clone());
            if !names_links(&schema) {
                continue;
            }
            takes_links.insert(tool.name.to_string());
            let description = tool.description.as_deref().unwrap_or_default();
            let mut arguments = Vec::new();
            links_descriptions(&schema, &mut arguments);
            let missing: Vec<&str> = LINK_DOC
                .into_iter()
                .filter(|said| {
                    !description.contains(said)
                        || !spec.summary.contains(said)
                        || arguments.iter().any(|arg| !arg.contains(said))
                })
                .collect();
            if !missing.is_empty() {
                silent.insert(tool.name.to_string(), missing);
            }
        }
        // The population, so a range that matched nothing cannot pass.
        for write in [
            "hylla_card_comment",
            "hylla_card_ask",
            "hylla_card_outcome",
            "hylla_card_create",
            "hylla_card_edit",
            "hylla_question_ask",
            "hylla_question_answer",
            "hylla_board_batch",
            "hylla_card_batch",
        ] {
            assert!(takes_links.contains(write), "{write} takes links");
        }
        assert_eq!(
            silent,
            BTreeMap::new(),
            "these take links and do not say how to link"
        );
    }

    /// Both ways of editing teach the same rule, even under a shipped description override.
    #[test]
    fn the_card_edit_summary_says_who_may_change_a_cards_words() {
        let seed: serde_json::Value = serde_json::from_str(include_str!(
            "../../hylla-settings/seed/lagom_policies.json"
        ))
        .expect("policies");
        for tool in ["hylla_card_edit", "hylla_card_patch"] {
            let rule = "The maker, a named editor or a session of type orch writing under the name it holds may edit an agent's card. Only the person may edit their own cards. Only the person or an orch writing under its live name claim may edit a system card.";
            assert!(
                find(tool).expect("registered").summary.contains(rule),
                "{tool}"
            );
            let descriptions = seed
                .as_array()
                .expect("policies")
                .iter()
                .filter_map(|p| p["policy"]["tools"][tool]["description"]["override"].as_str());
            for description in descriptions {
                assert!(description.contains(rule), "{tool}: {description}");
            }
        }
        let spec = find("hylla_card_edit").expect("hylla_card_edit is registered");
        for said in [
            "only the author names editors, and an editor cannot name more",
            "not-the-author",
        ] {
            assert!(
                spec.summary.contains(said),
                "missing {said:?}: {}",
                spec.summary
            );
        }
    }

    /// GENERATED TOOL DOCS: the description an agent's `tools/list`
    /// receives is the registry summary the generated docs are built from,
    /// byte for byte. Ranges over the whole routed surface, so a tool is
    /// checked the moment it is routed, and every drift is named at once.
    #[test]
    fn every_tool_description_matches_its_registry_summary() {
        let tools = crate::HyllaServer::combined_tool_router().list_all();
        let live = REGISTRY.iter().filter(|s| !s.planned).count();
        // The population, so a range that matched nothing cannot pass.
        assert_eq!(tools.len(), live, "every live registry entry is routed");
        let mut drift = BTreeMap::new();
        for tool in &tools {
            let spec = find(&tool.name).unwrap_or_else(|| panic!("{} is routed", tool.name));
            let description = tool.description.as_deref().unwrap_or_default();
            if description != spec.summary {
                drift.insert(
                    tool.name.to_string(),
                    (description.to_string(), spec.summary),
                );
            }
        }
        assert_eq!(
            drift,
            BTreeMap::new(),
            "wire description (left) drifts from registry summary (right)"
        );
    }
}
