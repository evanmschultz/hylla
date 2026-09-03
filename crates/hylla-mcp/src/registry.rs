//! The central tool REGISTRY — the single source of truth for both the
//! generated tool docs (SPEC §1.1.26) and the `tools/list` visibility view.
//!
//! Every `hylla_*` wire name the product commits to (SPEC digest §2) is
//! declared here, once, before its `#[tool]`-tagged implementation exists.
//! Declaring the full surface up front (rather than growing the registry
//! reactively per implementing unit) is what lets [`crate::view`] generate
//! docs and compute scope visibility for tools that later build units still
//! need to wire up — the registry is the contract those units implement
//! against, not a mirror of whatever happens to already be wired.
//!
//! Wire-name discipline (SPEC §1.1.20, project CLAUDE.md): the Hylla-side
//! primitive is always a **skill** (`hylla_skill_*`); the old hylla_debrief_*
//! coinage is dropped and MUST NOT appear anywhere in this registry — enforced
//! by the `no_legacy_debrief_aliases` test below (a `#[cfg(test)]` item, so it
//! cannot be an intra-doc link target).

/// The AUTHORITY class of a tool — which lagom-pinned authority domain it acts
/// in, and therefore which per-spawn pin dimensions its future enforcing
/// handler (G14-B/C) must hold FIXED as tool args (SPEC §3.1.3, HYLLA.md §1/
/// §14.1). Distinct from [`ToolCategory`] (doc grouping only) and `mutating`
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
    /// OTHER authority domain — audit.db queries + skill listing. Not
    /// the corpus graph at all: pinned by workflow/agent/run id (audit) or the
    /// spawn's skill set (skill_list), never by artifact snapshot.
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
    /// its four staged Mode-2 metadata legs, and the shadow-lifecycle tools
    /// (whose read sides ride the same fixed shadow identity). Pins: artifact+
    /// branch + working-band snapshot + a FIXED session/shadow id the agent
    /// cannot forge — writes land only in that session's working band.
    WgS,
    /// PRIVILEGED (`hylla_ingest`): mints new snapshots — the full-tier-only
    /// ingest authority, above every scoped read/write class.
    P,
    /// SETTINGS-ADMIN, ORCH-ONLY (`hylla_settings_model_{set,get,list}`, EM4B/
    /// DL-89): the per-algo model-tiering config family. UNLIKE every other
    /// class, its rule is the INVERSE of a lagom pin — there is NO Sm pin a
    /// policy can mint, so a lagom-BOUND (gated) spawn is STRUCTURALLY refused
    /// (config-mutation-free, §7.7/§5.4) for the WHOLE family, READS included:
    /// only the orchestrator's own UNBOUND serve reaches it. The gate is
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
    /// GDD graph-edit + shadow lifecycle.
    Gdd,
    /// Privileged ingest lifecycle.
    Ingest,
    /// Orch-only settings-admin family (`hylla_settings_model_*`, EM4B/DL-89) —
    /// its OWN doc heading so the generated surface never misfiles a
    /// config-admin write under a read heading. Doc-grouping only; the runtime
    /// authority is [`AuthorityClass::Sm`] (orch-only), independent of this.
    Settings,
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
    /// SPEC-committed surface (§1.1.3) whose `#[tool]` implementation is not
    /// yet wired: documented as part of the committed surface but NEVER
    /// routed/callable. The §1.1.26 bidirectional-parity contract keys on
    /// this — a `planned` entry MUST have no routed impl, a live (`!planned`)
    /// entry MUST have one. Flip to `false` in the same change that lands the
    /// routed `#[tool]` method.
    pub planned: bool,
}

/// The full committed `hylla_*` tool surface (SPEC digest §2), grouped by
/// category. Order matches [`ToolCategory`] declaration order so the
/// generated docs read in a stable, reviewable sequence.
pub const REGISTRY: &[ToolSpec] = &[
    ToolSpec {
        wire_name: "hylla_search",
        summary: "Keyword search over the graph, or vector nearest-neighbour when mode is set.",
        category: ToolCategory::Read,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_node_full",
        summary: "Full detail for a single node.",
        category: ToolCategory::Read,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_graph_nav",
        summary: "Multi-hop, cross-artifact graph navigation with scope tunneling.",
        category: ToolCategory::Read,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_imports_find",
        summary: "Reverse-lookup: artifacts importing a given import path.",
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
        summary: "Finds the fewest-hops directed path between two nodes, scope-filtered.",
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
        summary: "Lists corpus concept groups with their member nodes.",
        category: ToolCategory::Read,
        mutating: false,
        authority: AuthorityClass::RProjection,
        planned: false,
    },
    // audit.db read surface (SPEC §1.1.31 / §14.5): read-only projections over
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
    // Orch-only settings-admin family (EM4B/DL-89): per-algo model tiering.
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
        wire_name: "hylla_enrichment_context",
        summary: "Returns a node's CONTAINMENT children + their summaries as grounding.",
        category: ToolCategory::Enrichment,
        mutating: false,
        authority: AuthorityClass::R,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_submit_summary",
        summary: "Writes a grounded summary; rejected if any CONTAINMENT child is unsummarized.",
        category: ToolCategory::Enrichment,
        mutating: true,
        authority: AuthorityClass::Wm,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_enrichment_ready",
        summary: "Returns the current dep-leveled ready-queue frontier for enrichment.",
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
        summary: "Runs the embeddings-prefilter + LLM-pairwise-verdict analogy pipeline and mints analogous-to edges.",
        category: ToolCategory::Concept,
        mutating: true,
        authority: AuthorityClass::C,
        planned: false,
    },
    // E6 concept EXTRACT phase (SPEC §4.11.1 phase 1). `_ready` is a bounded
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
        summary: "File-first two-phase GDD edit leg (edit_region/create/delete/move-file all live, authority-gated). After the trust gate, edit_region and create/move-destination refuse (lsp-unavailable) on CODE-language targets with no configured LSP; doc-class files (.txt/LICENSE/.env/Dockerfile/Cargo.lock/.md — bage whole-file/markdown mode) are exempt, and delete/move-source (whole-file, hash-gated) are unaffected.",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    // The four §1.1.3-LOCKED Mode-2 `hylla_graph_edit_*` metadata legs are LIVE
    // (D3): each routes a `#[tool]` handler over the D3s working-band substrate.
    // `hylla_shadow_delete` (below) is the only remaining SPEC-committed surface
    // (§1.1.3, §6.7 shadow discriminator) kept `planned` — documented WITHOUT
    // being callable (§1.1.26).
    ToolSpec {
        wire_name: "hylla_graph_edit_add_node",
        summary: "Mode-2 metadata: mints a working-band node (graph-only, no file leg).",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_graph_edit_add_edge",
        summary: "Mode-2 metadata: mints a working-band edge between two existing nodes in ONE resolved scope (same-scope only; cross-scope shapes mint via concept submit).",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_graph_edit_update_metadata",
        summary: "Mode-2 metadata: in-place update of a node's name/content.",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_graph_edit_remove_edge",
        summary: "Mode-2 metadata: closes an edge staged this session (working-band).",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_gdd_commit",
        summary: "Promotes the session's GDD working band to a committed snapshot: gix-commits the session-touched paths (explicit signature) then atomically promotes, recording the commit hash->ordinal mapping. A mode-2-only session (no file legs) promotes graph-only with a null commit.",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_gdd_abandon",
        summary: "Discards a GDD edit session: restores session-touched worktree paths to committed HEAD (session-created files deleted) then deletes the working-band rows. Drift-refuses an externally-edited path unless force; graph abandon runs last so a restore failure never strands a wiped band.",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_gdd_resume",
        summary: "Resumes a crashed GDD edit session: adopts the artifact's stranded working band so editing continues at max_seq+1 and the next commit promotes the whole band. The resume remedy for a stale_working_band refusal (the other is hylla_gdd_abandon); fails loud (no_working_band) if nothing is stranded.",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    // WgS and NON-mutating, like hylla_shadow_diff: a read riding the same fixed
    // session identity as the write legs, so it stays out of the F2 gated-write
    // inventory while keeping the write family's pins.
    ToolSpec {
        wire_name: "hylla_gdd_read",
        summary: "Reads what a GDD edit will target: a located node's live region bytes plus the region_hash an edit_region CASes against, or a whole-file node's full source. Trust-gated and session-pinned exactly like the write legs.",
        category: ToolCategory::Gdd,
        mutating: false,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_shadow_copy",
        summary: "Creates a shadow workspace from a live snapshot.",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_shadow_delete",
        summary: "Discards a shadow workspace.",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: true,
    },
    ToolSpec {
        wire_name: "hylla_shadow_diff",
        summary: "Diffs a shadow workspace against its live parent.",
        category: ToolCategory::Gdd,
        mutating: false,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_shadow_merge",
        summary: "Promotes a shadow workspace to live as one new snapshot.",
        category: ToolCategory::Gdd,
        mutating: true,
        authority: AuthorityClass::WgS,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_ingest",
        summary: "Privileged: ingests an artifact into the graph (full tier only). \
                  WARNING: ingestion runs language servers, which EXECUTE code from the \
                  ingested source. Ingest only trusted code.",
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
        // SPEC §1.1.20 / project CLAUDE.md: the debrief→skill rename is atomic —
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
    /// closing the silent-authority-bypass class the shadow legs slipped through.
    /// `hylla_shadow_diff` is WgS but NON-mutating (a read riding the shadow
    /// identity), `hylla_shadow_delete` is `planned` (not callable) — both
    /// correctly OUT of the gated write surface.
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
            "hylla_shadow_copy",
            "hylla_shadow_merge",
        ]
        .into_iter()
        .collect();
        assert_eq!(
            gated, expected,
            "WgS mutating write surface drifted — every entry MUST call \
             enforce_write_authority (F2 gate-bypass lock)"
        );
    }

    /// EM4B INVENTORY LOCK: the set of `AuthorityClass::Sm` (orch-only
    /// settings-admin) tools IS exactly the `hylla_settings_model_*` family —
    /// every entry MUST route [`crate::authority_gate::enforce_orch_only`] before
    /// touching settings.db. Derived FROM the registry class then pinned against
    /// the expected set: a NEW Sm tool added without wiring the orch-only gate
    /// (or an existing tool mis-classed Sm) fails this LOUD, closing the
    /// gated-agent-can-mint-config bypass class (the WgS-lock analog for Sm).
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
        ]
        .into_iter()
        .collect();
        assert_eq!(
            sm, expected,
            "Sm orch-only surface drifted — every entry MUST call enforce_orch_only \
             (EM4B gate-bypass lock)"
        );
    }

    /// Wm INVENTORY LOCK (the WgS/Sm-lock analog for the graph-METADATA write
    /// class): the set of `AuthorityClass::Wm` MUTATING, CALLABLE (unplanned)
    /// tools IS exactly the authority-funneled submit set — every entry MUST route
    /// the shared `resolve_authority` read gate AND (where it mints at a
    /// caller-chosen band) `enforce_write_band_ceiling` before any `apply()`.
    /// Derived FROM the registry class then pinned against the expected set: a NEW
    /// Wm write tool added without wiring the funnel fails this LOUD (name/count
    /// mismatch), closing the bare-`ArtifactRef::new` bypass class (§1.1.30).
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
        ]
        .into_iter()
        .collect();
        assert_eq!(
            wm, expected,
            "Wm mutating write surface drifted — every entry MUST funnel \
             resolve_authority (+ enforce_write_band_ceiling on a caller-chosen band)"
        );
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
        use AuthorityClass::{C, O, P, R, RProjection, Sm, WgS, Wm};
        let expected: &[(&str, AuthorityClass)] = &[
            ("hylla_search", R),
            ("hylla_node_full", R),
            ("hylla_graph_nav", R),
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
            ("hylla_enrichment_context", R),
            ("hylla_submit_summary", Wm),
            ("hylla_enrichment_ready", R),
            ("hylla_submit_concepts", Wm),
            ("hylla_link_corpus", C),
            ("hylla_concept_extract_ready", R),
            ("hylla_concept_extract_mark_done", Wm),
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
            ("hylla_shadow_copy", WgS),
            ("hylla_shadow_delete", WgS),
            ("hylla_shadow_diff", WgS),
            ("hylla_shadow_merge", WgS),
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
}
