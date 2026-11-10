//! The Hs1 agent-protocol skill body (DL-41: "agent-protocol skill seeded into every spawned
//! RunDir"), rendered from a TOOL SLICE so the tool table is generated rather than restated.
//!
//! Two production callers render the same body from different views of the same inventory:
//! `hylla-mcp` over the static registry filtered by a [`ScopeBinding`](), and `hylla-runtime`
//! over a spawn's PROBED `tools/list`. They cannot share a crate — DL-286 bars `hylla-runtime`
//! an `hylla-mcp` edge — so the body lives below both, depending on neither.
//!
//! SPAWN-FILTERED, fail-closed: a prose SECTION is emitted only when every tool it names is in
//! `tools`, so a rendered skill can never hand an agent a wire name its spawn cannot call. The
//! tool table between [`GEN_OPEN`] and [`GEN_CLOSE`] is machine-rendered and must not be
//! hand-edited.
//!
//! STARVED BY CONSTRUCTION: the body carries the protocol an agent needs to USE its tools and
//! nothing else — no corpus prose, no roadmap, no tool the spawn was denied.

#![forbid(unsafe_code)]

use std::fmt::Write as _;

/// Open marker of the protected GENERATED tool block. Bytes between this and [`GEN_CLOSE`] are
/// machine-rendered from the caller's tool slice.
pub const GEN_OPEN: &str = "<!-- HYLLA:GENERATED:tools -->";
/// Close marker of the protected GENERATED tool block (see [`GEN_OPEN`]).
pub const GEN_CLOSE: &str = "<!-- HYLLA:/GENERATED:tools -->";

/// The developer's linking rule, worded by him. It opens each board write that names cards,
/// comments and files, so an agent reads it before anything else the tool says; a link is what
/// builds the board's graph. It lives in this leaf so every surface that prints these tools —
/// the served list, the generated docs and this skill, rendered by `hylla-mcp` and by
/// `hylla-runtime` — takes it from one place.
pub const LINK_EVERY_REF: &str = "Link every card, comment and file you name: `[label](./ref/<key>)`. To point at one comment, link that comment, not its card.";

/// The board writes whose description opens with [`LINK_EVERY_REF`].
pub const OPENS_WITH_LINK_RULE: [&str; 6] = [
    "hylla_card_create",
    "hylla_card_comment",
    "hylla_question_ask",
    "hylla_card_edit",
    "hylla_card_outcome",
    "hylla_board_batch",
];

/// `said` opened with [`LINK_EVERY_REF`] when `tool` is one of the six board writes above, else
/// `None`. A `said` that already opens with the line is returned unchanged: `hylla-runtime`
/// renders this skill from a served `tools/list`, whose descriptions already carry it, and the
/// line must appear once.
pub fn opened_with_link_rule(tool: &str, said: &str) -> Option<String> {
    OPENS_WITH_LINK_RULE.contains(&tool).then(|| {
        if said.starts_with(LINK_EVERY_REF) {
            said.to_owned()
        } else {
            format!("{LINK_EVERY_REF} {said}")
        }
    })
}

/// One tool as the skill names it: the wire name an agent calls, and the one-line summary the
/// generated block prints. Borrowed so neither caller has to allocate a parallel inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkillTool<'a> {
    /// The wire name an agent calls.
    pub wire_name: &'a str,
    /// One-line agent-facing summary.
    pub summary: &'a str,
}

/// Which harness a rendered skill is destined for.
///
/// Drives two things: codex's lazy MCP loading (DL-83 gate 2 — codex agents MUST be told to
/// `tool_search` because tools are not auto-injected), and the RunDir destination the harness
/// reaches the body through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillHarness {
    /// Claude Code (`claude -p`) — tools auto-injected; the protocol is DELIVERED by flag.
    Claude,
    /// OpenAI Codex CLI (`codex exec`) — lazy MCP loading; reads `AGENTS.md` from cwd.
    Codex,
    /// omp / oh-my-pi — tools auto-injected; reads `AGENTS.md` from cwd.
    Omp,
}

impl SkillHarness {
    /// RunDir-RELATIVE destination the rendered skill is seeded to.
    ///
    /// Under `workspace/` because that is the spawn's cwd: `spawn_one` forces `profile.cwd =
    /// None` and every adapter then resolves cwd to the seeded workspace. A path outside the
    /// agent's cwd would seed a file nothing reaches — the same unreached-capability defect one
    /// layer down.
    ///
    /// Codex and omp auto-read `AGENTS.md` from cwd. Claude's `CLAUDE.md` auto-discovery is
    /// switchable OFF by the same flag that keeps the PARENT's config out, so the claude adapter
    /// delivers this path explicitly instead — and the name stays off `CLAUDE.md` so that a
    /// `CLAUDE.md` in the spawn cwd remains purely a parent-config surface, provably unread.
    pub fn rundir_dest(self) -> &'static str {
        match self {
            Self::Claude => "workspace/.hylla/agent-protocol.md",
            Self::Codex | Self::Omp => "workspace/AGENTS.md",
        }
    }
}

/// Render the agent-protocol skill for `tools` + `harness`.
///
/// Every section naming `hylla_*` tools is gated on ALL of them being present in `tools`; the
/// generated block lists exactly `tools`, in the caller's order.
pub fn render_agent_protocol_skill(tools: &[SkillTool<'_>], harness: SkillHarness) -> String {
    let has = |name: &str| tools.iter().any(|t| t.wire_name == name);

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

    // Temporal predicates: `as_of` is a query keyword, not a `hylla_*` tool → always present.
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
    for tool in tools {
        // PROTECTED GENERATED LINE — byte-parity with the caller's inventory; do not hand-edit.
        // The six board writes open with the linking line here, so both callers get it.
        match opened_with_link_rule(tool.wire_name, tool.summary) {
            Some(opened) => {
                let _ = writeln!(out, "- `{}` — {opened}", tool.wire_name);
            }
            None => {
                let _ = writeln!(out, "- `{}` — {}", tool.wire_name, tool.summary);
            }
        }
    }
    out.push_str(GEN_CLOSE);
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool<'a>(wire_name: &'a str) -> SkillTool<'a> {
        SkillTool {
            wire_name,
            summary: "a summary",
        }
    }

    /// The generated block is EXACTLY one line per supplied tool, in order — the §1.1.26
    /// generated-tool-docs lock at this layer.
    #[test]
    fn generated_block_is_one_line_per_supplied_tool_in_order() {
        let tools = [tool("hylla_search"), tool("hylla_node_full")];
        let skill = render_agent_protocol_skill(&tools, SkillHarness::Claude);
        let block = skill
            .split_once(GEN_OPEN)
            .expect("open marker")
            .1
            .split_once(GEN_CLOSE)
            .expect("close marker")
            .0;
        let lines: Vec<&str> = block.lines().filter(|l| !l.is_empty()).collect();
        assert_eq!(
            lines,
            vec![
                "- `hylla_search` — a summary",
                "- `hylla_node_full` — a summary"
            ]
        );
    }

    /// The developer's linking line opens each board write's line in the generated block, word
    /// for word, exactly once, also when the caller's summary already carries it (a served
    /// `tools/list`). The line is written out here, not taken from the const, so a change to the
    /// const reds this test. The control: a tool outside the six keeps its summary as given.
    #[test]
    fn every_board_text_write_opens_with_the_link_line_in_the_skill() {
        const LINE: &str = "Link every card, comment and file you name: `[label](./ref/<key>)`. To point at one comment, link that comment, not its card.";
        let names = [
            "hylla_card_create",
            "hylla_card_comment",
            "hylla_question_ask",
            "hylla_card_edit",
            "hylla_card_outcome",
            "hylla_board_batch",
        ];
        let served = format!("{LINE} a summary");
        for summary in ["a summary", served.as_str()] {
            let mut tools: Vec<SkillTool<'_>> = names
                .iter()
                .map(|&wire_name| SkillTool { wire_name, summary })
                .collect();
            tools.push(tool("hylla_search"));
            let skill = render_agent_protocol_skill(&tools, SkillHarness::Claude);
            let mut checked = 0;
            for name in names {
                let expected = format!("- `{name}` — {LINE} a summary\n");
                assert!(skill.contains(&expected), "{name}: {skill}");
                checked += 1;
            }
            assert_eq!(checked, 6);
            assert_eq!(skill.matches(LINE).count(), 6, "{skill}");
            assert!(
                skill.contains("- `hylla_search` — a summary\n"),
                "a tool outside the six changed: {skill}"
            );
        }
    }

    /// FAIL-CLOSED: a section drops whole rather than name a tool the spawn lacks. The control is
    /// the same render WITH the tools — without it, an always-absent section would pass too.
    #[test]
    fn a_section_drops_when_any_tool_it_names_is_absent() {
        let partial = [tool("hylla_graph_edit")];
        assert!(
            !render_agent_protocol_skill(&partial, SkillHarness::Claude).contains("Editing = GDD"),
            "the editing section leaked with hylla_gdd_commit absent"
        );
        let full = [tool("hylla_graph_edit"), tool("hylla_gdd_commit")];
        assert!(
            render_agent_protocol_skill(&full, SkillHarness::Claude).contains("Editing = GDD"),
            "the editing section is unreachable even with both tools present"
        );
    }

    /// No wire name may appear anywhere in the body unless it is in the supplied inventory.
    #[test]
    fn an_absent_wire_name_appears_nowhere_in_the_rendered_body() {
        let skill = render_agent_protocol_skill(&[tool("hylla_search")], SkillHarness::Claude);
        for absent in [
            "hylla_gdd_commit",
            "hylla_graph_edit",
            "hylla_skill_run",
            "hylla_submit_summary",
        ] {
            assert!(
                !skill.contains(absent),
                "{absent} leaked into a spawn that cannot call it"
            );
        }
        assert!(skill.contains("hylla_search"), "the visible tool is absent");
    }

    /// Codex alone gets the lazy-loading directive (DL-83 gate 2).
    #[test]
    fn only_codex_is_told_to_tool_search() {
        let tools = [tool("hylla_search")];
        assert!(render_agent_protocol_skill(&tools, SkillHarness::Codex).contains("tool_search"));
        assert!(!render_agent_protocol_skill(&tools, SkillHarness::Claude).contains("tool_search"));
        assert!(!render_agent_protocol_skill(&tools, SkillHarness::Omp).contains("tool_search"));
    }

    /// Each harness is seeded where that harness actually reaches the body from.
    #[test]
    fn rundir_dest_is_the_harness_auto_read_file_under_the_spawn_cwd() {
        assert_eq!(
            SkillHarness::Claude.rundir_dest(),
            "workspace/.hylla/agent-protocol.md"
        );
        assert_eq!(SkillHarness::Codex.rundir_dest(), "workspace/AGENTS.md");
        assert_eq!(SkillHarness::Omp.rundir_dest(), "workspace/AGENTS.md");
    }

    /// An empty inventory still renders the untooled protocol, with an EMPTY generated block —
    /// never a body claiming tools the spawn does not have.
    #[test]
    fn an_empty_inventory_renders_an_empty_generated_block() {
        let skill = render_agent_protocol_skill(&[], SkillHarness::Claude);
        assert!(skill.contains("Provider, not decider"));
        assert!(skill.contains(&format!("{GEN_OPEN}\n{GEN_CLOSE}")));
    }
}
