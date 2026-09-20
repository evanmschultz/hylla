//! GENERATED usage-skill content (units Hs1 + Hs2, SPEC §6.14 / HYLLA.md §1
//! "Hylla ships harness usage skills").
//!
//! Two renderers, one shared input ([`crate::view::visible_tools`] over the
//! [`crate::registry::REGISTRY`]) so the skills can NEVER name a tool that is
//! not in a spawn's `tools/list` view:
//! - [`render_agent_protocol_skill`] — Hs1: the per-spawn agent skill teaching
//!   the Hylla protocol. Its tool list is a PROTECTED GENERATED BLOCK
//!   (delimited by [`GEN_OPEN`]/[`GEN_CLOSE`]) rendered SPAWN-FILTERED from the
//!   lagom-gated visible registry — byte-parity CI-locked by the
//!   `agent_skill_generated_block_is_byte_parity_with_visible_registry` test,
//!   so hand-editing the tool table (a §1.1.26 GENERATED-TOOL-DOCS violation)
//!   drifts the build. The surrounding prose is the editable half, but it too
//!   is SPAWN-FILTERED: every protocol SECTION is gated on `visible_tools`
//!   containing ALL the tools it names (fail-closed — a section that would
//!   reference an uncallable tool drops entirely), so the editable half can
//!   never leak a deniable wire name a lagom-gated spawn lacks either.
//! - [`render_onboarding_skill`] — Hs2: the human onboarding skill (workflow +
//!   customization surfaces); registry-independent, static default content.
//!
//! Both return the DEFAULT content only. The canonical editable store is
//! settings.db and the per-harness RunDir seeding (the [`SkillHarness`]
//! destination matrix wiring, §14.1) are follow-up units — these functions are
//! the generated-content source they project from, kept here because that is
//! where the registry (the byte-parity anchor) lives.

use std::fmt::Write as _;

use crate::scope::ScopeBinding;
use crate::view::visible_tools;

/// Open marker of the protected GENERATED tool block inside the agent skill.
/// The bytes between this and [`GEN_CLOSE`] are machine-rendered from the
/// visible registry and must never be hand-edited (CI byte-parity test).
pub const GEN_OPEN: &str = "<!-- HYLLA:GENERATED:tools -->";
/// Close marker of the protected GENERATED tool block (see [`GEN_OPEN`]).
pub const GEN_CLOSE: &str = "<!-- HYLLA:/GENERATED:tools -->";

/// Which harness a rendered skill is destined for — DES-151's per-harness
/// destination matrix selector. Kept local to avoid a
/// `hylla-harness` dependency (this crate is BELOW the harness layer); the
/// seeding wiring maps its `HarnessKind` onto this. The only behavioral
/// difference today is codex's lazy MCP loading (DL-83 gate 2): codex agents
/// MUST be told to `tool_search` because tools are NOT auto-injected, whereas
/// claude/omp receive the full `tools/list` up front.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillHarness {
    /// Claude Code (`claude -p`) — tools auto-injected.
    Claude,
    /// OpenAI Codex CLI (`codex exec`) — lazy MCP loading, needs `tool_search`.
    Codex,
    /// omp / oh-my-pi — tools auto-injected.
    Omp,
}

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
    // A prose section that names tools is gated on ALL of them being visible;
    // otherwise it would leak a wire name the spawn's `tools/list` excludes.
    let has = |name: &str| visible.iter().any(|t| t.wire_name == name);

    // Header + provider-not-decider: names no tool → always present.
    let mut out = String::from(
        "# Hylla agent protocol (generated)\n\n\
         You are working through Hylla, a grounded knowledge-graph workbench. Follow this\n\
         protocol; it is the contract, not advice.\n\n\
         ## Provider, not decider\n\
         Hylla returns grounded graph context, findings, `suggested_next`, and UNKNOWNS —\n\
         never verdicts. YOU decide; cite the graph nodes you relied on.\n\n",
    );

    if has("hylla_search") {
        out.push_str(
            "## Search-first\n\
             Never guess file layout. Start with `hylla_search`, then drill: scoped query first,\n\
             widen only as needed. Reads are snapshot-pinned to your spawn — you cannot see other\n\
             branches or future snapshots.\n\n",
        );
    }

    if has("hylla_enrichment_context")
        && has("hylla_submit_summary")
        && has("hylla_enrichment_ready")
    {
        out.push_str(
            "## Enrichment trio + ready feed\n\
             Summaries flow bottom-up: pull `hylla_enrichment_context`, submit via\n\
             `hylla_submit_summary`, and take work from `hylla_enrichment_ready` (a ready-NOW\n\
             per-node feed, never level batches). A node is gated until its containment children\n\
             are complete. When other agents share the feed, pass `claim` with your own\n\
             `caller_id` so each unit goes to one agent, and submit with that same `caller_id`.\n\n",
        );
    }

    // Temporal predicates: `as_of` is a query keyword, not a `hylla_*` tool →
    // always present.
    out.push_str(
        "## Temporal predicates\n\
         Query by snapshot/version/ordinal comparisons (`as_of` = sugar). Ingest is\n\
         forward-only; identity triples upsert.\n\n",
    );

    if has("hylla_graph_edit") && has("hylla_gdd_commit") {
        out.push_str(
            "## Editing = GDD only\n\
             NEVER use built-in file tools or raw git. Edit through `hylla_graph_edit`; commit\n\
             through `hylla_gdd_commit` — the only file surface and the only commit surface.\n\n",
        );
    }

    if has("hylla_skill_run") && has("hylla_skill_list") {
        out.push_str(
            "## Skills\n\
             Use `hylla_skill_run` / `hylla_skill_list` for graph-nav primitives that surface\n\
             state and prevent-before-it-happens findings.\n\n",
        );
    }

    if harness == SkillHarness::Codex {
        out.push_str(
            "## Tool discovery (codex)\n\
             Your harness lazy-loads MCP tools: they are NOT auto-injected. Call `tool_search`\n\
             to discover the Hylla tools below BEFORE using them (DL-83).\n\n",
        );
    }

    out.push_str("## Tools available to you\n\n");
    out.push_str(GEN_OPEN);
    out.push('\n');
    for tool in &visible {
        // PROTECTED GENERATED LINE — byte-parity with the visible registry;
        // do not hand-edit (CI-locked).
        let _ = writeln!(out, "- `{}` — {}", tool.wire_name, tool.summary);
    }
    out.push_str(GEN_CLOSE);
    out.push('\n');
    out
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
            assert!(
                block.contains(&format!("- `{}` — {}", tool.wire_name, tool.summary)),
                "generated block missing {}",
                tool.wire_name
            );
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
