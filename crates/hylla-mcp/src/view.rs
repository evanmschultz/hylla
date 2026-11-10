//! `tools/list` visibility + GENERATED tool docs from the registry
//! (SPEC §1.1.26 / project CLAUDE.md's "GENERATED TOOL DOCS" invariant).
//!
//! Two things live here because they share one input ([`crate::registry`])
//! and must never drift apart: which tools a given [`ScopeBinding`]
//! exposes ([`visible_tools`]), and the markdown doc rendering of the whole
//! committed surface ([`generate_docs`]). Docs are GENERATED rather than
//! hand-maintained specifically so they cannot drift from the registry —
//! the `doc_drift_matches_every_registry_entry` test (a `#[cfg(test)]` item,
//! so it cannot be an intra-doc link target) is the mechanical proof of
//! that, run on every `cargo nextest`.

use std::fmt::Write as _;

use crate::registry::{REGISTRY, ToolCategory};
use crate::scope::ScopeBinding;

/// The `hylla_*` tools visible under `scope`, per SPEC §1.1.7 ("disallowed
/// tools never appear in `tools/list`"). Order matches [`REGISTRY`]
/// declaration order.
pub fn visible_tools(scope: &ScopeBinding) -> Vec<&'static crate::registry::ToolSpec> {
    REGISTRY
        .iter()
        .filter(|tool| scope.allows_tool(tool.wire_name))
        .collect()
}

/// Renders the full committed tool surface as a grouped markdown table,
/// generated directly from [`REGISTRY`] — never hand-edited, so it cannot
/// silently fall behind as tools are added.
pub fn generate_docs() -> String {
    let mut out = String::from("# Hylla MCP tool surface (generated)\n\n");
    for category in [
        ToolCategory::Read,
        ToolCategory::Enrichment,
        ToolCategory::Concept,
        ToolCategory::Skill,
        ToolCategory::Settings,
        ToolCategory::Work,
        ToolCategory::Gdd,
        ToolCategory::Ingest,
    ] {
        let entries: Vec<_> = REGISTRY.iter().filter(|t| t.category == category).collect();
        if entries.is_empty() {
            continue;
        }
        let _ = writeln!(out, "## {}\n", category_heading(category));
        let _ = writeln!(out, "| wire name | status | mutating | summary |");
        let _ = writeln!(out, "|---|---|---|---|");
        for tool in entries {
            // `planned` = SPEC-committed surface with no routed impl yet
            // (§1.1.26): documented here, but flagged so a reader never
            // mistakes it for a callable tool.
            let status = if tool.planned { "planned" } else { "live" };
            let asks = if crate::tools::settings_request::needs_approval(tool.wire_name) {
                format!(" {}", crate::tools::settings_request::WAITS_FOR_APPROVAL)
            } else {
                String::new()
            };
            let summary = crate::tools::card::opened_with_link_rule(tool.wire_name, tool.summary)
                .unwrap_or_else(|| tool.summary.to_owned());
            let _ = writeln!(
                out,
                "| `{}` | {} | {} | {summary}{asks} |",
                tool.wire_name, status, tool.mutating
            );
        }
        out.push('\n');
    }
    out
}

fn category_heading(category: ToolCategory) -> &'static str {
    match category {
        ToolCategory::Read => "Read / search / nav",
        ToolCategory::Enrichment => "Enrichment gate pair",
        ToolCategory::Concept => "Concepts",
        ToolCategory::Skill => "Skills",
        ToolCategory::Settings => "Settings",
        ToolCategory::Work => "Kanban work graph",
        ToolCategory::Gdd => "GDD graph-edit + shadow",
        ToolCategory::Ingest => "Ingest",
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn unrestricted_scope_sees_every_registered_tool() {
        let scope = ScopeBinding::unrestricted();
        let visible: Vec<_> = visible_tools(&scope).iter().map(|t| t.wire_name).collect();
        let all: Vec<_> = REGISTRY.iter().map(|t| t.wire_name).collect();
        assert_eq!(visible, all);
    }

    #[test]
    fn tools_deny_removes_exactly_the_denied_tool_from_the_list() {
        let mut scope = ScopeBinding::unrestricted();
        scope.tools_deny = HashSet::from([String::from("hylla_ingest")]);
        let visible = visible_tools(&scope);
        assert!(!visible.iter().any(|t| t.wire_name == "hylla_ingest"));
        assert_eq!(visible.len(), REGISTRY.len() - 1);
    }

    #[test]
    fn tools_allow_narrows_the_list_to_exactly_the_allowed_set() {
        let mut scope = ScopeBinding::unrestricted();
        scope.tools_allow = Some(HashSet::from([String::from("hylla_search")]));
        let visible = visible_tools(&scope);
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].wire_name, "hylla_search");
    }

    /// The load-bearing doc-drift test: every entry generated into the docs
    /// must correspond to an actual [`REGISTRY`] entry (verbatim wire name
    /// and summary), and every registry entry must appear in the generated
    /// docs — the two can never silently diverge.
    #[test]
    fn doc_drift_matches_every_registry_entry() {
        let docs = generate_docs();
        for tool in REGISTRY {
            assert!(
                docs.contains(&format!("`{}`", tool.wire_name)),
                "generated docs missing wire name {}",
                tool.wire_name
            );
            assert!(
                docs.contains(tool.summary),
                "generated docs missing summary for {}",
                tool.wire_name
            );
        }
        // And the reverse: the docs hold exactly REGISTRY.len() tool rows, so
        // nothing was rendered that ISN'T in the registry (a hand-added stray
        // entry would drift this count). A row is counted by its wire-name
        // cell, since a summary may carry code spans of its own; and each row
        // keeps its four cells, so no summary splits the table.
        let rows: Vec<&str> = docs.lines().filter(|l| l.starts_with("| `")).collect();
        assert_eq!(rows.len(), REGISTRY.len());
        for row in rows {
            assert_eq!(
                row.matches('|').count(),
                5,
                "a summary splits its row: {row}"
            );
        }
    }

    #[test]
    fn generated_docs_describe_node_history_as_read_only_complete_history() {
        let docs = generate_docs();
        let tool = REGISTRY
            .iter()
            .find(|tool| tool.wire_name == "hylla_node_history")
            .expect("history registry entry");
        assert!(!tool.mutating);
        assert_eq!(tool.authority, crate::registry::AuthorityClass::RHistory);
        assert!(docs.contains(tool.summary));
        assert!(tool.summary.contains("persisted UUID"));
        assert!(tool.summary.contains("No implicit cap"));
    }

    #[test]
    fn generated_docs_group_skill_tools_under_their_own_heading() {
        let docs = generate_docs();
        assert!(docs.contains("## Skills"));
        let skill_section_start = docs.find("## Skills").unwrap();
        let after = &docs[skill_section_start..];
        assert!(after.contains("hylla_skill_run"));
    }

    /// W25A-2: the orch-only `hylla_settings_model_*` family renders under its
    /// OWN `## Settings` heading, never misfiled under `## Read / search / nav`
    /// (a config-admin write under a read heading). Asserts BOTH the heading
    /// exists AND all three family members fall inside its section — not merely
    /// somewhere in the doc.
    #[test]
    fn generated_docs_group_settings_tools_under_their_own_heading() {
        let docs = generate_docs();
        let settings_start = docs
            .find("## Settings")
            .expect("a `## Settings` heading exists");
        // Bound the section at the next heading so membership is section-scoped.
        let rest = &docs[settings_start + "## Settings".len()..];
        let section_end = rest.find("\n## ").unwrap_or(rest.len());
        let section = &rest[..section_end];
        for wire in [
            "hylla_settings_model_set",
            "hylla_settings_model_get",
            "hylla_settings_model_list",
        ] {
            assert!(
                section.contains(wire),
                "{wire} must render under the ## Settings heading, got section: {section:?}"
            );
        }
        // And the negative: none of the family leaks into the Read heading's
        // section (the misfiling this fix corrects).
        let read_start = docs
            .find("## Read / search / nav")
            .expect("a Read heading exists");
        let read_rest = &docs[read_start..];
        let read_end = read_rest[1..]
            .find("\n## ")
            .map_or(read_rest.len(), |i| i + 1);
        let read_section = &read_rest[..read_end];
        assert!(
            !read_section.contains("hylla_settings_model_"),
            "settings-admin family must NOT appear under the Read heading: {read_section:?}"
        );
    }
}
