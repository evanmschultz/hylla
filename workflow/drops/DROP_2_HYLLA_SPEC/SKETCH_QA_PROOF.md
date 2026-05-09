# DROP_2 — Sketch QA Proof — Round 1

## Verdict

pass-with-revisions

The SKETCH is structurally sound, evidence-grounded, and the §1 → §4 mapping is complete. The pre-MVP no-version-framing rule is violated in five spots that must be fixed before planner spawn. Agent C's tool selection diverges from project rules (`general-purpose` vs `Explore`). The synthesis-droplet ownership model is internally inconsistent (orch-direct authoring vs `BUILDER_WORKLOG.md` builder convention). One acceptance criterion (§7.4) carries fuzzy "load-bearing" judgment that should be sharpened. The drop sizing claim deserves explicit dev judgment given the 800-1500-line target. None of the findings are blockers; all are addressable in a single revision pass.

---

## Findings

### Finding 1: Pre-MVP no-version-framing rule violated in 5 places inside the SKETCH

**Severity:** high

**Summary:** The SKETCH explicitly forbids "v2" / "v1" framing (§2.7, line 34) and the spawn-prompt HARD RULE forbids it project-wide. Five locations inside the SKETCH itself use "v1" as a milestone or generation marker:

- `SKETCH.md:41` — "Sketch v1 covering Drops 1–5 of the MCP arc"
- `SKETCH.md:52` — "the existing `internal/cli/tui_*` is the v1 TUI"
- `SKETCH.md:54` — "unless the planning docs flag them as v1 consumers"
- `SKETCH.md:106` — "unless the planning docs flag them as load-bearing v1 consumers"
- `SKETCH.md:165` — "**Hylla v1 inventory** is the largest single Hylla MCP workout to date"

**Evidence:** Direct read of `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md` lines 41, 52, 54, 106, 165 (verified against the file's own §2.7 prohibition at line 34 and the spawn-prompt HARD RULE).

**Recommendation:** Replace each with the doctrine-approved alternatives from `feedback_no_v2_naming.md` (verified at `/Users/evanschultz/.claude/projects/-Users-evanschultz-Documents-Code-hylla-hylla/memory/feedback_no_v2_naming.md`) — "rebuild" / "redesign" / "current tree" / "the new tree" / "the foundation":

- L41 → "Sketch covering Drops 1–5 of the MCP arc"
- L52 → "the existing `internal/cli/tui_*` is the current-tree TUI" (or "the TUI on the current tree")
- L54 / L106 → "unless the planning docs flag them as load-bearing current-tree consumers"
- L165 → "**Current-tree Hylla inventory**" (or "**Hylla current-tree inventory**")

This is high-severity (not blocker) because the §7.8 acceptance criterion grep-verifies the rule across `main/SPEC.md` + drop dir at drop close — but the SKETCH is *inside* the drop dir, so a stale SKETCH violation would re-fail §7.8 even after `SPEC.md` is clean. Fix before planner spawn.

---

### Finding 2: Agent C tool selection (`general-purpose`) deviates from project agent table

**Severity:** medium

**Summary:** SKETCH §5.3 (line 102) names Agent C's type as "`general-purpose`":

> Agent C — Sibling-repo consumer-contract audit. `general-purpose` (cross-language: Swift, Go, vim, web).

The project CLAUDE.md "Agent Bindings (Cascade Defaults)" table (lines 60-69) lists only six roles for hylla, with research bound to "Claude's built-in `Explore` subagent." The global CLAUDE.md "Cross-Client Named Agents" entry says `research-agent — Claude's built-in Explore subagent`. There is no `general-purpose` entry in `~/.claude/agents/`:

```
~/.claude/agents/:
  fe-builder-agent.md
  fe-planning-agent.md
  fe-qa-falsification-agent.md
  fe-qa-proof-agent.md
  fe-research-agent.md
  go-builder-agent.md
  go-planning-agent.md
  go-qa-falsification-agent.md
  go-qa-proof-agent.md
  go-research-agent.md
```

`general-purpose` is a Claude Code built-in (alongside `Explore`), but the project rule binds research to `Explore` specifically. The SKETCH's choice of `general-purpose` for cross-language audit is *justifiable* (Swift/JS/TS aren't Go-specialized, so neither `go-research-agent` nor `fe-research-agent` cleanly fits), but the name itself isn't grounded in the project's agent table.

**Evidence:**
- `SKETCH.md:102, 115` — "general-purpose" naming for Agent C.
- `CLAUDE.md` Agent Bindings table (lines 60-69) — "Research | Claude's built-in `Explore` subagent".
- `~/.claude/agents/` directory listing — no `general-purpose` agent file.
- Global CLAUDE.md "Cross-Client Named Agents" (loaded into spawn context) — `research-agent → Explore`.

**Recommendation:** One of:

(a) Replace `general-purpose` with `Explore` (matches project + global rule). Agent C's brief stays unchanged; only the agent name shifts.
(b) Keep `general-purpose` but justify in §5.3 with a one-liner explaining why it overrides the project rule for this drop (e.g. "Swift code outside any agent's specialization").
(c) Use `Explore` for B + C (both are markdown / cross-language reading) and `go-research-agent` for A only, simplifying the spawn pattern.

Surface to dev in Phase 3 discuss.

---

### Finding 3: Synthesis-droplet ownership inconsistency — orch-direct vs `BUILDER_WORKLOG.md`

**Severity:** medium

**Summary:** §6 says "Orch is the synthesizer." §6.3 says:

> Orch's authoring is its own droplet (`Droplet 2.4 — synthesize SPEC.md`), with `BUILDER_WORKLOG.md` recording the sources cited.

These conflict with project conventions. Per `WORKFLOW.md` § "File Lifecycle" (line 41): `BUILDER_WORKLOG.md` owner is "builder subagent appends." Per project CLAUDE.md § "Orchestrator Role Boundaries": "Builder subagent — the ONLY role that edits Go code" — but also implies the file lifecycle table assumes a builder owns the worklog. If orch authors directly, the resulting commit / worklog flow is ambiguous:

- Does orch append to `BUILDER_WORKLOG.md`? Then orch is acting as a builder — fine for markdown-only drops, but worth declaring explicitly.
- Or does orch skip the worklog entirely and only write `CLOSEOUT.md`? Then §6.3's "with `BUILDER_WORKLOG.md` recording the sources cited" is wrong.
- Or does §6.3 actually mean a `go-builder-agent` is spawned with markdown-only scope? Then §6 ("Orch is the synthesizer") is wrong.

§8.3 surfaces this as an open decision and recommends "orch-direct" — but §6.3's BUILDER_WORKLOG.md cite contradicts that recommendation in the same SKETCH.

**Evidence:**
- `SKETCH.md:119` — "## 6. Synthesis — orch authors `main/SPEC.md`"
- `SKETCH.md:125` — "Orch's authoring is its own droplet (`Droplet 2.4 — synthesize SPEC.md`), with `BUILDER_WORKLOG.md` recording the sources cited."
- `SKETCH.md:155-156` — "Recommend orchestrator authors directly (orch is allowed to edit markdown per project CLAUDE.md). Alternative: spawn a `go-builder-agent` with markdown-only scope."
- `WORKFLOW.md:41` — `BUILDER_WORKLOG.md` Owner = "builder subagent appends"
- `CLAUDE.md` Orchestrator Role Boundaries — orch may edit markdown.

**Recommendation:** Pick one and make §6 + §6.3 + §8.3 internally consistent:

- **Option A (orch-direct, recommended):** §6.3 records sources in `CLOSEOUT.md` (which is orch-owned per `WORKFLOW.md` File Lifecycle table line 44). Drop the `BUILDER_WORKLOG.md` reference. Adjust §6.3 to "Orch records cited sources in `CLOSEOUT.md` § Sources Synthesized." This may also imply Drop 2 produces no `BUILDER_WORKLOG.md` at all (the three research agents write their own MDs in §5; the synthesis is orch). That's fine — `WORKFLOW.md` already says "files that don't apply are simply not created" (Phase 1 step 4).
- **Option B (builder-spawn):** Spawn a `go-builder-agent` with markdown-only scope for droplet 2.4. Builder appends to `BUILDER_WORKLOG.md` per the standard convention. §6.3's wording becomes consistent. §8.3 recommendation flips to "builder-spawn" instead of "orch-direct."

Either is fine; the pick is the dev's call. Surface in Phase 3.

---

### Finding 4: §7.4 acceptance criterion uses fuzzy "load-bearing" judgment

**Severity:** medium

**Summary:** §7.4 reads:

> Every load-bearing vision claim from Agent B's `RESEARCH_VISION_DISTILLATION.md` appears in `SPEC.md` §4 (cross-artifact graph) or §9 (cloud + auth). No silent drops.

"Load-bearing" is not yes/no-verifiable without judgment — two reviewers could disagree on which claims are load-bearing. Compare §7.3 ("verifiable: grep for surface-name strings in both files") and §7.5 (every consumer in Agent C's audit appears in §8 — checkable by listing consumers and grepping). §7.4 has no such concrete check.

**Evidence:** `SKETCH.md:138` — verbatim quote above.

**Recommendation:** Tighten §7.4 with one of:

(a) "Every section heading in `RESEARCH_VISION_DISTILLATION.md` has a matching cite in `SPEC.md` §4 or §9." Heading-level coverage is grep-verifiable.
(b) "Agent B's research-MD includes a `## Vision Claims for SPEC` checklist; every checked item appears in `SPEC.md` §4 or §9 (verifiable by string match)." Move the load-bearing judgment to Agent B's brief — the agent's job is to *mark* which claims are load-bearing — and §7.4 just verifies the marked set lands in the SPEC.
(c) Keep "load-bearing" but explicitly accept the judgment-call nature in §7.4 by adding "verified by build-QA falsification, not grep" — promotes it to LLM-judged rather than mechanically-verified.

(b) is cleanest. Adopt for Phase 3.

---

### Finding 5: Drop sizing claim — 800-1500-line synthesis as one droplet — needs explicit dev judgment

**Severity:** medium

**Summary:** §9.4 says "SPEC.md will likely be 800–1500 lines." §6.3 says synthesis is "its own droplet (`Droplet 2.4 — synthesize SPEC.md`)." This appears to violate `AGENT_CASCADE_DESIGN.md` droplet sizing:

- §2.1 — "Target: one source file + its co-located test file. A few blocks of real change. Typically ≤ ~80 LOC net."
- §2.1 — "Soft ceiling: ~200 LOC net change and ~3 files."
- §5.3 — "if a planner node's output contains more than one Go package OR more than one distinct domain concern OR more than ~10 droplets, it must decompose into child planners."

A 12-section, 800-1500-line markdown synthesis crosses the LOC ceiling by 4-7x and arguably crosses "more than one distinct domain concern" (sections §4 cross-artifact graph, §5 dynamic stdio MCP, §6 polyglot tree-sitter, §8 consumer contracts, §9 cloud auth — each is a substantively distinct domain).

**Counter-argument:** The cascade design rules are framed around code droplets (Go source + tests). Markdown synthesis under orch ownership isn't constrained by builder droplet sizing — the orch already writes long markdown directly without per-section droplets. SKETCH §6.3's "droplet 2.4" framing imports the cascade vocabulary but the work isn't a builder droplet. If §6.3 truly means orch-direct authoring, the sizing rules don't apply (per Finding 3).

**Evidence:**
- `SKETCH.md:168` — "**Synthesis droplet is large** — SPEC.md will likely be 800–1500 lines."
- `SKETCH.md:125` — "Orch's authoring is its own droplet (`Droplet 2.4 — synthesize SPEC.md`)"
- `AGENT_CASCADE_DESIGN.md:31` — "Target: one source file + its co-located test file. A few blocks of real change. Typically ≤ ~80 LOC net"
- `AGENT_CASCADE_DESIGN.md:32` — "Soft ceiling: ~200 LOC net change and ~3 files."
- `AGENT_CASCADE_DESIGN.md:144` — "if a planner node's output contains more than one Go package OR more than one distinct domain concern OR more than ~10 droplets, it must decompose"

**Recommendation:** Either:

(a) Resolve by linkage to Finding 3: if orch authors directly, drop the "droplet" framing entirely. SPEC.md authoring is an orch synthesis pass producing a single MD output; §6.3 records "Orch synthesis" not "Droplet 2.4." The sizing rules don't apply.
(b) Keep droplet framing but pre-decompose at planner time into per-section sub-droplets (e.g. `2.4.1 — §1+§2 mission + inventory`, `2.4.2 — §3 invariants + §4 cross-artifact graph`, etc.). This makes the cascade vocabulary apply but adds bookkeeping. Justifies a sub-drop instead of one droplet — `AGENT_CASCADE_DESIGN.md §5.3` mandate.
(c) Keep one droplet, mark `irreducible: true` per `AGENT_CASCADE_DESIGN.md §2.3`, and document the irreducibility justification in the planner output.

(a) is consistent with §6 ("Orch is the synthesizer") and Finding 3 Option A. Pick (a) for the cleanest cascade-vocabulary alignment.

---

### Finding 6: §3.4 third-tier FE consumer ordering tension with hylla-project.md

**Severity:** low

**Summary:** SKETCH §3.4 lists "`solid/astro electron + web` — listed as third-tier FE consumer ('after Swift app, bubbletea TUI')." The hylla-project.md planning doc (line 146) says:

> Electron desktop app — primary UI. Designed for non-developers... This is where most users will encounter the product.

and (line 152):

> TUI — eventually, for power users and SSH workflows. Nice-to-have, not v1.

This is a contradiction — the planning corpus treats Electron-Astro-Solid as the **primary** UI and TUI as deferred; the dev's stated FE order in the SKETCH treats Swift app as primary, then bubbletea TUI, then Electron. Agent C's brief should be aware that the planning corpus and the dev's stated order disagree.

**Evidence:**
- `SKETCH.md:53` — "solid/astro electron + web — listed as third-tier FE consumer ('after Swift app, bubbletea TUI')"
- `hylla-planning/hylla-project.md:146` — "Electron desktop app — primary UI"
- `hylla-planning/hylla-project.md:152` — "TUI — eventually, for power users and SSH workflows. Nice-to-have, not v1."

**Recommendation:** Two options:

(a) Add an §8 open-decision in the SKETCH: "Consumer priority order — dev statement (Swift → bubbletea → Electron) vs planning-corpus statement (Electron primary). Resolve at Phase 3 discuss." This makes Agent C's brief honest about the conflict.
(b) Add a one-liner to §3.4 acknowledging the tension and tasking Agent C with surfacing it: "Agent C reports any contradiction between dev's stated order and planning-corpus assertions back to orch for Phase 3 discuss."

Low-severity because Agent C will likely find this regardless; making it explicit just guarantees it.

---

### Finding 7: Minor naming drift on DROP_1's "capability" axis

**Severity:** low

**Summary:** SKETCH §3.2 + §4.5 name DROP_1's five orthogonal axes as "transport / tool list / scope binding / **capability tier** / shadow." DROP_1's own SKETCH (§2.2 line 56, §5 line 116) names the axis "**Capability**" — `--tier=` is the *shorthand flag* introduced in Drop 5, not the axis name itself. "Capability tier" conflates axis-name with shorthand.

**Evidence:**
- `SKETCH.md:41` — "five orthogonal axes (transport / tool list / scope binding / capability tier / shadow)"
- `SKETCH.md:74` — "the five axes (transport / tool list / scope binding / capability tier / shadow)"
- `DROP_1_MCP_SERVICE_LAYER/SKETCH.md:56` — "Capability — `read` (default) / `mutation` / `ingest`"
- `DROP_1_MCP_SERVICE_LAYER/SKETCH.md:120` — table row "Capability gating"

**Recommendation:** Replace "capability tier" with "capability" in §3.2 + §4.5 to match DROP_1's axis name. Trivial one-word fix.

---

### Finding 8: §3.4 sibling repo list cites `stil-mobile-chrome` in skip-list but path not verified

**Severity:** low

**Summary:** SKETCH §3.4 + §5.3 (line 106) name `stil-mobile-chrome` as a per-consumer planning file:

> Per-consumer planning files (`stil-project.md`, `lykta-project.md`, `ro-project.md`, `tillsyn-project.md`, `lykta-project.md`, `ro-email-project.md`, `stil-mobile-chrome.md`)

I verified the planning dir (`/Users/evanschultz/Documents/Code/hylla/hylla-planning/`) — `stil-mobile-chrome.md` exists. **Note:** the SKETCH lists `lykta-project.md` twice (typo).

**Evidence:**
- `SKETCH.md:47` — `lykta-project.md` repeated.
- Bash ls of `hylla-planning/` confirms `stil-mobile-chrome.md` (11k), `lykta-project.md` (14k) — single file, the SKETCH lists it twice.

**Recommendation:** Drop the duplicate `lykta-project.md`. Trivial fix.

---

## Hylla Feedback

None — Hylla answered everything needed. (More precisely: Hylla was **not consulted** during this proof review because the verification targets — markdown SKETCH content, filesystem path existence, planning-doc text, agent definition tooling — are entirely non-Go and outside Hylla's indexing scope per project CLAUDE.md § "Code Understanding Rules" rule 3 — "Non-Go code: use Read, Grep, Glob, Bash directly." This is the expected zero-Hylla-query scenario for a sketch QA pass on a markdown-authoring drop.)
