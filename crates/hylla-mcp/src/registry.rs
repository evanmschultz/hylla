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
//! primitive is always a **debrief** (`hylla_debrief_*`); `hylla_skill_*` is
//! the deprecated Go-era alias and MUST NOT appear anywhere in this
//! greenfield registry — enforced by the `no_legacy_skill_aliases` test
//! below (a `#[cfg(test)]` item, so it cannot be an intra-doc link target).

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
    /// Deterministic recipe layer.
    Debrief,
    /// GDD graph-edit + shadow lifecycle.
    Gdd,
    /// Privileged ingest lifecycle.
    Ingest,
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
        summary: "Hybrid keyword+vector search over the graph.",
        category: ToolCategory::Read,
        mutating: false,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_node_full",
        summary: "Full detail for a single node.",
        category: ToolCategory::Read,
        mutating: false,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_graph_nav",
        summary: "Multi-hop, cross-artifact graph navigation with scope tunneling.",
        category: ToolCategory::Read,
        mutating: false,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_imports_find",
        summary: "Reverse-lookup: artifacts importing a given import path.",
        category: ToolCategory::Read,
        mutating: false,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_god_nodes",
        summary: "Ranks nodes by total edge degree, scope-filtered, bounded by an explicit limit.",
        category: ToolCategory::Read,
        mutating: false,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_shortest_path",
        summary: "Finds the fewest-hops directed path between two nodes, scope-filtered.",
        category: ToolCategory::Read,
        mutating: false,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_graph_stats",
        summary: "Exhaustive node/edge counts by kind and confidence tier for a scope.",
        category: ToolCategory::Read,
        mutating: false,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_community",
        summary: "Lists corpus concept groups as communities with their member nodes.",
        category: ToolCategory::Read,
        mutating: false,
        planned: false,
    },
    // audit.db read surface (SPEC §1.1.31 / §14.5): read-only projections over
    // the promoted tool-call stream. Grouped under `Read` (a doc-only grouping,
    // no gating semantics) because they are pure reads — no dedicated category
    // is warranted for three tools sharing the Read heading.
    ToolSpec {
        wire_name: "hylla_audit_query_workflow",
        summary: "Lists the audit.db runs promoted under a workflow id, newest first.",
        category: ToolCategory::Read,
        mutating: false,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_audit_query_agent",
        summary: "Lists the audit.db runs promoted for an agent id, newest first.",
        category: ToolCategory::Read,
        mutating: false,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_audit_query_run",
        summary: "Lists one run's ordered tool-call stream from audit.db.",
        category: ToolCategory::Read,
        mutating: false,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_enrichment_context",
        summary: "Returns a node's CONTAINMENT children + their summaries as grounding.",
        category: ToolCategory::Enrichment,
        mutating: false,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_submit_summary",
        summary: "Writes a grounded summary; rejected if any CONTAINMENT child is unsummarized.",
        category: ToolCategory::Enrichment,
        mutating: true,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_enrichment_ready",
        summary: "Returns the current dep-leveled ready-queue frontier for enrichment.",
        category: ToolCategory::Enrichment,
        mutating: false,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_submit_concepts",
        summary: "Submits LLM-judged cross-domain concept links for a node.",
        category: ToolCategory::Concept,
        mutating: true,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_link_corpus",
        summary: "Runs the embeddings-prefilter + LLM-pairwise-verdict analogy pipeline and mints analogous-to edges.",
        category: ToolCategory::Concept,
        mutating: true,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_debrief_run",
        summary: "Runs a named .hylla/debriefs/ recipe.",
        category: ToolCategory::Debrief,
        mutating: false,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_debrief_list",
        summary: "Lists the debrief recipes available to the current spawn.",
        category: ToolCategory::Debrief,
        mutating: false,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_graph_edit",
        summary: "File-first two-phase GDD edit leg (edit_region live; create/delete/move-file legs staged).",
        category: ToolCategory::Gdd,
        mutating: true,
        planned: false,
    },
    // The four §1.1.3-LOCKED Mode-2 `hylla.graph_edit.*` metadata legs +
    // `hylla.shadow.delete` are SPEC-committed surface (§1.1.3, §6.7 shadow
    // discriminator) with no routed `#[tool]` yet — kept `planned` so they
    // document the committed surface WITHOUT being callable (§1.1.26).
    ToolSpec {
        wire_name: "hylla_graph_edit_add_node",
        summary: "Mode-2 shadow-metadata: stage a new node.",
        category: ToolCategory::Gdd,
        mutating: true,
        planned: true,
    },
    ToolSpec {
        wire_name: "hylla_graph_edit_add_edge",
        summary: "Mode-2 shadow-metadata: stage a new edge.",
        category: ToolCategory::Gdd,
        mutating: true,
        planned: true,
    },
    ToolSpec {
        wire_name: "hylla_graph_edit_update_metadata",
        summary: "Mode-2 shadow-metadata: stage a metadata update.",
        category: ToolCategory::Gdd,
        mutating: true,
        planned: true,
    },
    ToolSpec {
        wire_name: "hylla_graph_edit_remove_edge",
        summary: "Mode-2 shadow-metadata: stage an edge removal.",
        category: ToolCategory::Gdd,
        mutating: true,
        planned: true,
    },
    ToolSpec {
        wire_name: "hylla_shadow_copy",
        summary: "Creates a shadow workspace from a live snapshot.",
        category: ToolCategory::Gdd,
        mutating: true,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_shadow_delete",
        summary: "Discards a shadow workspace.",
        category: ToolCategory::Gdd,
        mutating: true,
        planned: true,
    },
    ToolSpec {
        wire_name: "hylla_shadow_diff",
        summary: "Diffs a shadow workspace against its live parent.",
        category: ToolCategory::Gdd,
        mutating: false,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_shadow_merge",
        summary: "Promotes a shadow workspace to live as one new snapshot.",
        category: ToolCategory::Gdd,
        mutating: true,
        planned: false,
    },
    ToolSpec {
        wire_name: "hylla_ingest",
        summary: "Privileged: ingests an artifact into the graph (full tier only).",
        category: ToolCategory::Ingest,
        mutating: true,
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
    fn no_legacy_skill_aliases() {
        // SPEC §1.1.20 / project CLAUDE.md: the greenfield build never ships
        // the Go-era `hylla_skill_*` deprecated alias names.
        for tool in REGISTRY {
            assert!(
                !tool.wire_name.starts_with("hylla_skill_"),
                "{} is a legacy hylla_skill_* alias, not permitted in the greenfield registry",
                tool.wire_name
            );
        }
    }

    #[test]
    fn debrief_category_tools_use_the_debrief_wire_prefix() {
        for tool in REGISTRY {
            if tool.category == ToolCategory::Debrief {
                assert!(
                    tool.wire_name.starts_with("hylla_debrief_"),
                    "{} is categorized Debrief but lacks the hylla_debrief_ prefix",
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
}
