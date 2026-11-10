//! GENERATED usage-skill content (units Hs1 + Hs2, SPEC §6.14 / HYLLA.md §1
//! "Hylla ships harness usage skills").
//!
//! Two renderers over the [`crate::registry::REGISTRY`]:
//! - [`render_agent_protocol_skill`] — Hs1: this crate's REGISTRY-facing projection. It filters
//!   the registry through [`crate::view::visible_tools`] and hands the result to
//!   [`hylla_agent_skill`], which owns the body. Byte-parity CI-locked here by
//!   `agent_skill_generated_block_is_byte_parity_with_visible_registry`, so hand-editing the
//!   tool table (a §1.1.26 GENERATED-TOOL-DOCS violation) drifts the build.
//!   The body lives BELOW this crate because `hylla-runtime` renders the same skill from a
//!   spawn's PROBED `tools/list` when it seeds a RunDir, and DL-286 bars it an `hylla-mcp` edge.
//! - [`render_onboarding_skill`] — Hs2: the human onboarding skill (workflow +
//!   customization surfaces); registry-independent, static default content.
//!
//! Both return the DEFAULT content only; the canonical editable store is settings.db.

use hylla_agent_skill::SkillTool;

use crate::scope::ScopeBinding;
use crate::view::visible_tools;

pub use hylla_agent_skill::{GEN_CLOSE, GEN_OPEN, SkillHarness};

/// Render the Hs1 agent-protocol skill for `scope` + `harness`.
///
/// SPAWN-FILTERED end-to-end: the protected generated block lists ONLY the
/// tools [`visible_tools`] exposes under `scope`, AND each editable prose
/// SECTION is emitted only when every `hylla_*` tool it names is visible under
/// `scope` (fail-closed — the section drops whole rather than mention a tool a
/// lagom-gated spawn cannot call). So the skill never references a denied tool
/// in either half. Codex spawns additionally get the `tool_search` directive
/// (DL-83 gate 2) since codex 0.144.6 lazy-loads MCP tools rather than
/// auto-injecting them.
pub fn render_agent_protocol_skill(scope: &ScopeBinding, harness: SkillHarness) -> String {
    let visible = visible_tools(scope);
    // Raw summaries: the body opens the six board writes with the linking line itself, so the
    // runtime caller gets it too and no caller can add it twice.
    let tools: Vec<SkillTool<'_>> = visible
        .iter()
        .map(|t| SkillTool {
            wire_name: t.wire_name,
            summary: t.summary,
        })
        .collect();
    hylla_agent_skill::render_agent_protocol_skill(&tools, harness)
}

/// Render the Hs2 user onboarding skill: the human workflow + the customization
/// surfaces. Registry-independent (teaches the pipeline, not the tool wire
/// surface), so it takes no scope; the canonical editable copy lives in
/// settings.db and is installed via the Hs1 emit op (follow-up unit).
pub fn render_onboarding_skill() -> String {
    String::from(
        "# Getting started with Hylla (generated)\n\n\
         Hylla turns code, docs, and papers into a versioned knowledge graph you and your\n\
         agents navigate. The workflow:\n\n\
         1. **Ingest** — point Hylla at a repo/PDF; structural ingest builds the graph.\n\
         2. **Enrich** — agents write grounded bottom-up summaries (containment-gated).\n\
         3. **Concept-map** — cross-domain concept groups form via embedding prefilter +\n\
            LLM pairwise verdict.\n\
         4. **Navigate** — search, skills, and temporal queries surface grounded context.\n\
         5. **Edit (GDD)** — agents edit through Hylla's graph-edit tools, then\n\
            `hylla_gdd_commit`.\n\
         6. **Workflows** — orchestrate multi-agent build/review pipelines with audit.\n\n\
         ## Customization surfaces\n\
         Everything is tunable from the FE settings panes or the orch surface (never a\n\
         gated agent):\n\
         - **Tiering** — per-algorithm model + reasoning effort.\n\
         - **Caps** — per-model `max_input_tokens` + tokenizer for the embedding guard.\n\
         - **Split policy** — node-split behavior when content exceeds the effective cap.\n\
         - **Prompts** — per node-type × action templates (no generic fallback).\n",
    )
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::registry::REGISTRY;

    /// The load-bearing §1.1.26 lock: the protected generated block contains
    /// EXACTLY one line per visible tool, verbatim wire name + summary, and
    /// nothing else — so the tool table can never be hand-edited or drift.
    #[test]
    fn agent_skill_generated_block_is_byte_parity_with_visible_registry() {
        let scope = ScopeBinding::unrestricted();
        let skill = render_agent_protocol_skill(&scope, SkillHarness::Claude);
        let open = skill.find(GEN_OPEN).expect("open marker") + GEN_OPEN.len();
        let close = skill.find(GEN_CLOSE).expect("close marker");
        let block = skill[open..close].trim();
        let lines: Vec<&str> = block.lines().collect();
        assert_eq!(lines.len(), REGISTRY.len(), "one line per visible tool");
        for tool in REGISTRY {
            let summary = crate::tools::card::opened_with_link_rule(tool.wire_name, tool.summary)
                .unwrap_or_else(|| tool.summary.to_owned());
            assert!(
                block.contains(&format!("- `{}` — {summary}", tool.wire_name)),
                "generated block missing {}",
                tool.wire_name
            );
        }
    }

    /// The developer's linking line opens each board write's line in the skill this crate
    /// renders, for every harness, word for word and once. The line is written out here, not
    /// taken from the const, so a change to the const reds this test.
    #[test]
    fn every_board_text_write_opens_with_the_link_line_in_the_agent_skill() {
        const LINE: &str = "Link every card, comment and file you name: `[label](./ref/<key>)`. To point at one comment, link that comment, not its card.";
        let scope = ScopeBinding::unrestricted();
        for harness in [SkillHarness::Claude, SkillHarness::Codex, SkillHarness::Omp] {
            let skill = render_agent_protocol_skill(&scope, harness);
            let mut checked = 0;
            for name in [
                "hylla_card_create",
                "hylla_card_comment",
                "hylla_question_ask",
                "hylla_card_edit",
                "hylla_card_outcome",
                "hylla_board_batch",
            ] {
                let row = skill
                    .lines()
                    .find(|l| l.starts_with(&format!("- `{name}` — ")))
                    .unwrap_or_else(|| panic!("{name} has no skill line"));
                assert!(
                    row.starts_with(&format!("- `{name}` — {LINE} ")),
                    "{harness:?} {row}"
                );
                checked += 1;
            }
            assert_eq!(checked, 6);
            assert_eq!(skill.matches(LINE).count(), 6, "{harness:?}");
        }
    }

    /// Spawn-filter proof for the EDITABLE PROSE half (the generated block is
    /// separately proven byte-parity above). Denying ANY tool the prose can
    /// name must remove it from the prose region entirely — the section drops
    /// fail-closed rather than mention an uncallable tool. Regression guard:
    /// the prior version denied only `hylla_ingest` (a tool the prose never
    /// mentions), so it passed green while the invariant was broken for every
    /// prose-named tool. We deny each prose-named tool and check the prose
    /// region (everything before [`GEN_OPEN`]) — the generated block is scoped
    /// by [`visible_tools`] and proven elsewhere, and its `*_add_*` wire names
    /// are substrings of the batch names so must not confuse this assertion.
    #[test]
    fn agent_skill_prose_never_names_a_denied_tool() {
        for denied in [
            "hylla_search",
            "hylla_enrichment_context",
            "hylla_submit_summary",
            "hylla_enrichment_ready",
            "hylla_graph_edit",
            "hylla_gdd_commit",
            "hylla_skill_run",
            "hylla_skill_list",
        ] {
            let mut scope = ScopeBinding::unrestricted();
            scope.tools_deny = HashSet::from([String::from(denied)]);
            let skill = render_agent_protocol_skill(&scope, SkillHarness::Claude);
            let prose = &skill[..skill.find(GEN_OPEN).expect("open marker")];
            assert!(
                !prose.contains(denied),
                "denied prose tool {denied} leaked into the editable prose"
            );
        }
    }

    /// Positive companion: under an unrestricted scope every prose section is
    /// present, so each prose-named tool DOES appear (proves the gate is a
    /// filter, not a blanket omission).
    #[test]
    fn agent_skill_prose_names_every_tool_when_all_visible() {
        let skill =
            render_agent_protocol_skill(&ScopeBinding::unrestricted(), SkillHarness::Claude);
        let prose = &skill[..skill.find(GEN_OPEN).expect("open marker")];
        for name in [
            "hylla_search",
            "hylla_enrichment_context",
            "hylla_submit_summary",
            "hylla_enrichment_ready",
            "hylla_graph_edit",
            "hylla_gdd_commit",
            "hylla_skill_run",
            "hylla_skill_list",
        ] {
            assert!(
                prose.contains(name),
                "prose missing {name} under full scope"
            );
        }
    }

    /// DL-83 gate 2: codex gets the `tool_search` directive; claude/omp do not
    /// (their tools are auto-injected).
    #[test]
    fn codex_render_instructs_tool_search_others_do_not() {
        let scope = ScopeBinding::unrestricted();
        assert!(
            render_agent_protocol_skill(&scope, SkillHarness::Codex).contains("tool_search"),
            "codex must be told to tool_search"
        );
        assert!(
            !render_agent_protocol_skill(&scope, SkillHarness::Claude).contains("tool_search"),
            "claude auto-injects; no tool_search"
        );
        assert!(
            !render_agent_protocol_skill(&scope, SkillHarness::Omp).contains("tool_search"),
            "omp auto-injects; no tool_search"
        );
    }

    /// Hs1 protocol prose covers the mandated topics (search-first, enrichment
    /// trio, GDD-only edit → commit, temporal predicates, provider-not-decider).
    #[test]
    fn agent_skill_covers_the_mandated_protocol_topics() {
        let skill = render_agent_protocol_skill(&ScopeBinding::unrestricted(), SkillHarness::Omp);
        for needle in [
            "hylla_search",
            "hylla_enrichment_ready",
            "hylla_gdd_commit",
            "hylla_skill_run",
            "as_of",
            "never verdicts",
        ] {
            assert!(skill.contains(needle), "protocol missing {needle}");
        }
    }

    /// Hs2 onboarding covers the human pipeline + all four customization
    /// surfaces (tiering, caps, split, prompts).
    #[test]
    fn onboarding_skill_covers_pipeline_and_customization_surfaces() {
        let skill = render_onboarding_skill();
        for needle in [
            "Ingest",
            "Enrich",
            "Concept-map",
            "Navigate",
            "GDD",
            "Workflows",
            "Tiering",
            "Caps",
            "Split policy",
            "Prompts",
        ] {
            assert!(skill.contains(needle), "onboarding missing {needle}");
        }
    }
}
