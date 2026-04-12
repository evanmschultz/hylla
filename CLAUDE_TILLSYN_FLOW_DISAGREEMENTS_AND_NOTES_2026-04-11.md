# Claude Tillsyn Flow — Disagreements, Tillsyn Re-Framing, and Suggestions (2026-04-11)

This file is a Claude-side counterpart to the Codex `tillsyn-flow` rollout. It records:

1. What I had wrong about Tillsyn before this round, and the corrected understanding.
2. Where I think the Codex setup is right, weak, or drifting.
3. Suggestions for both clients (Codex and Claude) so the rollout stays internally consistent.
4. Specific format-adaptation choices I made when mirroring the Codex plugin into Claude surfaces.

The setup itself (skills, subagents, slash commands, hooks, `~/.claude/CLAUDE.md`) is now mirrored from Codex with only format-level changes. This file is opinion only — none of it is a rule.

## 1. What I had wrong about Tillsyn

In my prior CLAUDE.md draft I described Tillsyn as **"the default system of record for planning, work tracking, coordination, handoffs, and completion state."** That is technically accurate but reads like Tillsyn is a passive ledger — a place to *record* things. After reading `till.get_instructions(focus=topic, topic=agents|workflows)` directly, the actual purpose is much more specific:

**Tillsyn is a multi-actor coordination runtime, not a planning ledger.** Specifically:

- **It has a role model.** Orchestrator plans/routes/delegates/cleans up. Builder implements. QA verifies and closes or returns. Research inspects code/runtime state, compiles findings, and may use local MCP tools plus Context7. These roles are a contract, not labels.
- **It has a template + child_rules engine.** A `build-task` from `default-go` can auto-generate one or more required QA subtasks owned by `qa`. This is how the asymmetric `QA PROOF REVIEW` / `QA FALSIFICATION REVIEW` gates actually fire — they are template-generated blockers, not just documentation.
- **It has three distinct coordination surfaces with different semantics:**
  - `till.comment` is the **shared, append-only thread lane** for discussion and status. Routed `@`-mentions (`@human`, `@dev`, `@builder`, `@qa`, `@orchestrator`, `@research`; `@dev` aliases to `builder`) become viewer-scoped inbox comments — they belong in a Comments notifications section, not as Action Required.
  - `till.handoff` is the **structured next-action lane**. Open handoffs are the primary Action Required rows for the addressed viewer.
  - `till.attention_item` is the **durable inbox substrate** underneath comments and handoffs.
- **It has scoped auth.** Global agent sessions are for template/global admin and project creation. In-project mutations should normally use project-scoped sessions. Orchestrators delegate to builder/qa/research via `till.auth_request(operation=create)` with `acting_session_id` and `acting_auth_context_id` — child claim ownership stays bound to the acting session, child scope must remain within the acting approved path.
- **Scoped rules live in concrete places**: project `standards_markdown`, template descriptions, child rules, and branch/phase/task metadata (objective, acceptance criteria, definition of done, validation plan), plus node-contract snapshots. `till.get_instructions` is for *policy context*, not as a replacement for direct runtime state tools.
- **Real prerequisite ordering** is expressed via `depends_on`, `blocked_by`, and `blocked_reason` — not by visual board position.
- **Restart recovery** is `till.capture_state` → `till.attention_item(operation=list, all_scopes=true)` → `till.handoff(operation=list)` → `till.comment(operation=list)` for any thread to resume.

### Why this re-framing matters for the semi-formal reasoning rollout

The arxiv paper (2603.01896, "Agentic Code Reasoning") gives us the **reasoning method** — the certificate with explicit premises, traces, and formal conclusions, structured to prevent agents from skipping cases or making unsupported claims. Hylla gives us the **committed-code evidence substrate** that lets Premises and Evidence be grounded in something the agent didn't make up. Tillsyn is what makes the **Unknowns** line of the certificate load-bearing instead of cosmetic: when an agent says "Unknowns: X, Y", that uncertainty has somewhere to go — a comment thread, a handoff to a different role, an attention item, or a template-generated QA subtask owned by `qa`. Without Tillsyn, "Unknowns" is just a polite way of declaring readiness anyway.

That is the actual point of the integration. The paper + Hylla + Tillsyn aren't three coexisting tools; they're **method + evidence + coordination**, and removing any one collapses the others into optimistic completion.

I will update `~/.claude/CLAUDE.md` to reflect this re-framing rather than leaving it as the passive "system of record" wording.

## 2. The arxiv paper, honestly

I had referenced "arxiv 2603.01896" in prior work without confirming I had actually read it. In this round I fetched it via WebFetch and verified the core thesis:

- **Title direction**: "Agentic Code Reasoning" — investigates whether LLM agents can analyze codebases and understand code semantics without executing the code.
- **Core technique**: "semi-formal reasoning" defined as a structured prompting methodology requiring **explicit premises, execution traces, and formal conclusions**, functioning as a **certificate** that prevents agents from skipping cases or making unsupported claims.
- **Evaluations**: patch equivalence verification (78% → 88%), Defects4J fault localization (+5pp Top-5), RubberDuckBench code QA (87%).
- **Practical applications**: RL training pipelines, code review, static program analysis.

The paper's literal certificate is **premises / traces / conclusions**. The five-line shape used by the rollout — **Premises / Evidence / Trace or cases / Conclusion / Unknowns** — adds two lines that aren't strictly in the paper:

- **Evidence** as a separate line is a Hylla-aware adaptation: it forces the agent to cite committed code (or `git diff`, or a Context7/`go doc`/gopls source) instead of letting "premises" silently smuggle in unverified assumptions.
- **Unknowns** as a first-class output is the Tillsyn-aware adaptation: it converts "I'm not sure" into a routable coordination state instead of erasing it.

I think both additions are correct and worth keeping. They are not in the paper verbatim, but they preserve the paper's intent ("prevent skipping cases, prevent unsupported claims") while making the certificate fit a multi-actor workflow where uncertainty needs to be handed off rather than swallowed.

## 3. Where I disagree with the current Codex setup

These are opinions, not blockers. I am implementing the Claude side as a literal mirror regardless.

### 3.1 The PostToolUse hook is mostly an `echo`

`scripts/post_tooluse_tillsyn_flow_guard.sh` does three things:

1. Warns if `${repo_root}/AGENTS.md` contains the string `it is not a coding checkout` (i.e. the bare-root marker).
2. Warns if `go.mod` exists but `~/.codex/config.toml` has no `cwd = "${repo_root}"` line for any `gopls` MCP entry.
3. Otherwise prints a generic "keep Tillsyn current" reminder.

(1) and (2) are real signals. (3) is wallpaper that fires after every Write/Edit/Bash and adds noise without preventing anything. Each PostToolUse fire also re-prints the same reminder the model already has in CLAUDE.md/AGENTS.md.

**Suggestion (Codex side)**: drop the unconditional reminder branch entirely and only print on the two real signals. The signal-to-noise ratio matters because the model literally re-reads this output every tool call.

**Suggestion (Claude side)**: I implemented the same hook logic at `~/.claude/hooks/post_tooluse_tillsyn_flow_guard.sh` mirroring Codex exactly. If we agree to drop the unconditional branch, both sides should change together.

### 3.2 Skill workflow text duplicates `AGENTS.md` rules

Every skill (`semi-formal-reasoning`, `plan-from-hylla`, `qa-proof-checker`, `qa-falsification-checker`, `qa-sweep-reasoner`, `commit-and-reingest`) re-states the evidence order rule (Hylla → git diff → Context7/`go doc`/gopls) and the certificate shape. The compact `references/operating-rules.md` files restate it again. That's three copies of the same rule per skill, and seven skills, plus the global file. Drift is inevitable.

**Suggestion (both clients)**: keep the rules canonical in **one** place — `AGENTS.md` (Codex) or `CLAUDE.md` (Claude) — and have the skills/subagents reference it by section instead of restating it. The skill files should be about the *specific decision procedure for that step*, not the global contract.

The complication on the Claude side: subagents do **not** inherit `CLAUDE.md`, so any rule that must hold inside a subagent has to be repeated in the subagent file. That's a Claude format constraint I cannot avoid. But skills run in the parent context and can reference CLAUDE.md without restating it.

### 3.3 `qa-pass-1` / `qa-pass-2` are stale names

> **RESOLVED 2026-04-11 by Codex agent.** Codex renamed the plugin agent and command files: `agents/qa-pass-1-agent.md` → `agents/qa-proof-agent.md`, `agents/qa-pass-2-agent.md` → `agents/qa-falsification-agent.md`, `commands/qa-pass-1.md` → `commands/qa-proof.md`, `commands/qa-pass-2.md` → `commands/qa-falsification.md`. Internal next-step references inside the command files were updated to point at the new slash names. The rename surfaced a *new* asymmetry at the slash command layer (Codex landed on `/qa-proof` / `/qa-falsification`, Claude was still on `/qa-proof-review` / `/qa-falsification-review`); that was resolved the same day by Claude moving to match Codex (`~/.claude/commands/qa-proof-review.md` → `qa-proof.md`, `~/.claude/commands/qa-falsification-review.md` → `qa-falsification.md`, with `~/.claude/CLAUDE.md` updated accordingly). Both the agent file names and the slash command names are now coherent across Codex and Claude. Verification details are captured in `CLAUDE_TILLSYN_QA_RENAME_VERIFICATION_AND_FOLLOWUPS_2026-04-11.md`.

Codex's plugin file names were `qa-pass-1.md`, `qa-pass-2.md`, `qa-pass-1-agent.md`, `qa-pass-2-agent.md`. Internal text and the cross-client name table both already used **QA PROOF REVIEW** / **QA FALSIFICATION REVIEW** and **qa-proof-agent** / **qa-falsification-agent**. The pass-numbered file names were a transitional artifact from before the asymmetric-QA rename and have now been renamed on the Codex side.

**Suggestion (Codex side) — DONE**: rename `commands/qa-pass-1.md` → `commands/qa-proof.md`, `commands/qa-pass-2.md` → `commands/qa-falsification.md`, `agents/qa-pass-1-agent.md` → `agents/qa-proof-agent.md`, `agents/qa-pass-2-agent.md` → `agents/qa-falsification-agent.md`.

**Claude side decision (historical)**: I originally used `qa-proof-review.md` / `qa-falsification-review.md` on the Claude side because that was the cross-client name list both clients had agreed to *for the agent name layer*. The slash command layer had no prior cross-client agreement, so when Codex landed on the shorter `/qa-proof` / `/qa-falsification` names during the rename, Claude moved to match. The internal `QA PROOF REVIEW` / `QA FALSIFICATION REVIEW` labels still match Codex verbatim.

### 3.4 `qa-sweep-reasoner` is mostly a router

The `qa-sweep-reasoner` skill reads as "if you're doing one pass, use the dedicated worker; if you're doing both, do them both and keep their outputs distinct." That's a routing rule, not a reasoning skill. The router could live in `AGENTS.md` (or `CLAUDE.md`) or be deleted, with `/qa-sweep` covering the coordinated case via the slash command instead.

**Suggestion (both clients)**: collapse `qa-sweep-reasoner` into the routing section of the global rules file and the `/qa-sweep` command. Skills should encode *decision procedures*, not selection logic.

I am still mirroring `qa-sweep-reasoner` on the Claude side because the user asked for an exact mirror — but it's the most obviously trim-able piece.

### 3.5 `project-agents-bootstrap` writes `AGENTS.md`, which is the wrong file for Claude

Codex's `project-agents-bootstrap` skill creates or updates a project-level `AGENTS.md`. Claude's project-level instruction file is `CLAUDE.md`. I had two choices:

1. Mirror the file name (`project-agents-bootstrap`) and have the Claude version write `CLAUDE.md` despite the name.
2. Rename to `project-claude-bootstrap` so the file name matches the artifact it produces.

I went with **option 1** (kept the skill name `project-agents-bootstrap` for cross-client consistency, but the Claude version writes `CLAUDE.md` instead of `AGENTS.md`). The naming asymmetry is documented in the skill body. This is the cleanest expression of "altered for the format that Claude needs" — the *file produced* is Claude's format, the *skill name* is the cross-client identifier.

**Suggestion (Tillsyn / template side)**: the canonical name is `project-instructions-bootstrap` and both clients pick the right artifact (`AGENTS.md` for Codex, `CLAUDE.md` for Claude) at write time. That makes the skill name accurate on both sides.

### 3.6 `_conventions.md` is good and should be reused

`commands/_conventions.md` lists 7 conventions every slash command should honor. This is a real artifact that prevents drift inside the command set, and Claude should adopt it too. I created `~/.claude/commands/_conventions.md` as a literal mirror.

### 3.7 The `default-go` template binding shows drift

Live `till_template(operation=list)` showed `default-go` with `state: update_available`, same `builtin_version: 2026-04-10.2`, but the file digest (`35e…`) is ahead of the installed binding digest (`7ba…`). This is **not a Claude issue** — it's a Tillsyn-side template-update bookkeeping issue — but anything that relies on `default-go` is currently reading a binding that doesn't match the source-of-truth file.

**Suggestion (Tillsyn side)**: re-bind `default-go` so installed_revision picks up the current file digest, or surface why the digests differ if the difference is intentional.

### 3.8 The `hylla` project is not yet in Tillsyn

`till_project(operation=list)` returned a single project: `TILLSYN` (`a0cfbf87-…`). The repository this Claude session is operating in (`hylla`) is not represented. Per the bootstrap rule, substantive planning on `hylla` should pause and discuss creating the project first. This round's work was research and global Claude setup, so it's noted, not blocking — but the next time `/plan-from-hylla` is invoked against `hylla`, `/tillsyn-bootstrap` should fire first and surface this.

**Suggestion (operator action)**: create the `hylla` project in Tillsyn before the next planning cycle, bound to a Go project template, so Hylla's own planning starts living inside its own coordination substrate.

## 4. Suggestions specific to Claude Code's surfaces

These are Claude-only and don't affect Codex.

### 4.1 Subagents must echo the response-format rule

`~/.claude/CLAUDE.md` is loaded into the parent context automatically, but subagents spawned via the `Agent` tool start with a fresh context and **do not inherit it**. So the "clean Markdown structure + short TL;DR for substantive responses, no forced structure on trivial answers" rule has to be repeated inside every subagent file, not just CLAUDE.md. I added this to all six subagent files.

### 4.2 Skills run in parent context — they can reference CLAUDE.md

Unlike subagents, Claude skills run in the parent's context. They can refer to `CLAUDE.md` for the global rules instead of restating them. I kept the skill bodies close to Codex's wording for now (literal mirror), but a future cleanup should trim the duplication on the Claude side.

### 4.3 Hook command paths must be absolute

Codex's `hooks.json` uses `./scripts/post_tooluse_tillsyn_flow_guard.sh` (relative to the plugin directory). Claude's hook commands run from the cwd of the active session, so the same relative path would resolve to the wrong place. I used the absolute path `/Users/evanschultz/.claude/hooks/post_tooluse_tillsyn_flow_guard.sh` in `settings.json` instead. The script content itself is identical to Codex's.

### 4.4 No Claude plugin, by design

Claude has a plugin system, but wrapping `tillsyn-flow` as a Claude plugin would just add packaging and a `~/.claude/plugins/<name>/` directory without changing behavior — the hooks, agents, commands, and skills already work directly under `~/.claude/`. A plugin only earns its keep when it adds enforcement, distribution, or versioning value, none of which currently apply. This stays as a deferred decision; the disagreement is with the idea that "Codex has a plugin so Claude should too." Mirror the *contents*, not the *packaging*.

### 4.5 `select-checkout` and `gopls-sync` have no real Claude analog yet

Codex has per-checkout `gopls` MCP entries (`gopls-hylla-main`, `gopls-tillsyn-main`) bound via `cwd = "<path>"` in `~/.codex/config.toml`. Claude's MCP server config does not have an equivalent per-cwd binding — there is one `gopls` MCP entry and it picks up the active session's cwd when launched. So `/gopls-sync` on the Claude side currently has nothing useful to do other than tell the user to restart Claude from the target checkout.

I mirrored the commands anyway (per "exactly as Codex did it"), but the Claude version of `/gopls-sync` is honest about being a "restart from the target checkout" reminder rather than a config-rewrite step.

**Suggestion (Claude side)**: until Claude grows per-cwd MCP bindings, `/gopls-sync` should continue to advise a session restart, not pretend to edit config.

## 5. What I implemented this round (literal mirror)

| Codex artifact | Claude artifact | Notes |
|---|---|---|
| `~/.codex/AGENTS.md` | `~/.claude/CLAUDE.md` | Re-framed Tillsyn purpose; same routing list |
| `~/.codex/skills/semi-formal-reasoning/` | `~/.claude/skills/semi-formal-reasoning/` | Verbatim with `$skill` → bare name |
| `~/.codex/skills/plan-from-hylla/` | `~/.claude/skills/plan-from-hylla/` | Verbatim |
| `~/.codex/skills/qa-proof-checker/` | `~/.claude/skills/qa-proof-checker/` | Verbatim |
| `~/.codex/skills/qa-falsification-checker/` | `~/.claude/skills/qa-falsification-checker/` | Verbatim |
| `~/.codex/skills/qa-sweep-reasoner/` | `~/.claude/skills/qa-sweep-reasoner/` | Verbatim |
| `~/.codex/skills/commit-and-reingest/` | `~/.claude/skills/commit-and-reingest/` | Verbatim |
| `~/.codex/skills/project-agents-bootstrap/` | `~/.claude/skills/project-agents-bootstrap/` | Writes `CLAUDE.md` instead of `AGENTS.md` |
| `plugins/tillsyn-flow/agents/orchestration-agent.md` | `~/.claude/agents/orchestration-agent.md` | Subagent frontmatter added |
| `plugins/tillsyn-flow/agents/planning-agent.md` | `~/.claude/agents/planning-agent.md` | Subagent frontmatter added |
| `plugins/tillsyn-flow/agents/qa-proof-agent.md` | `~/.claude/agents/qa-proof-agent.md` | Cross-client name (Codex renamed from `qa-pass-1-agent.md` 2026-04-11) |
| `plugins/tillsyn-flow/agents/qa-falsification-agent.md` | `~/.claude/agents/qa-falsification-agent.md` | Cross-client name (Codex renamed from `qa-pass-2-agent.md` 2026-04-11) |
| `plugins/tillsyn-flow/agents/closeout-agent.md` | `~/.claude/agents/closeout-agent.md` | Subagent frontmatter added |
| `plugins/tillsyn-flow/agents/gopls-worktree-agent.md` | `~/.claude/agents/gopls-worktree-agent.md` | Subagent frontmatter added |
| `plugins/tillsyn-flow/commands/_conventions.md` | `~/.claude/commands/_conventions.md` | Verbatim |
| `plugins/tillsyn-flow/commands/tillsyn-bootstrap.md` | `~/.claude/commands/tillsyn-bootstrap.md` | Verbatim |
| `plugins/tillsyn-flow/commands/plan-from-hylla.md` | `~/.claude/commands/plan-from-hylla.md` | Verbatim |
| `plugins/tillsyn-flow/commands/qa-proof.md` | `~/.claude/commands/qa-proof.md` | Cross-client slash name (Codex renamed from `qa-pass-1.md` 2026-04-11; Claude moved from `qa-proof-review.md` to match same day) |
| `plugins/tillsyn-flow/commands/qa-falsification.md` | `~/.claude/commands/qa-falsification.md` | Cross-client slash name (Codex renamed from `qa-pass-2.md` 2026-04-11; Claude moved from `qa-falsification-review.md` to match same day) |
| `plugins/tillsyn-flow/commands/qa-sweep.md` | `~/.claude/commands/qa-sweep.md` | Verbatim |
| `plugins/tillsyn-flow/commands/commit-and-reingest.md` | `~/.claude/commands/commit-and-reingest.md` | Verbatim |
| `plugins/tillsyn-flow/commands/select-checkout.md` | `~/.claude/commands/select-checkout.md` | Verbatim |
| `plugins/tillsyn-flow/commands/gopls-sync.md` | `~/.claude/commands/gopls-sync.md` | Adapted: no per-cwd MCP yet |
| `plugins/tillsyn-flow/hooks.json` | `~/.claude/settings.json` (`hooks` section) | Same matchers, absolute script path |
| `plugins/tillsyn-flow/scripts/post_tooluse_tillsyn_flow_guard.sh` | `~/.claude/hooks/post_tooluse_tillsyn_flow_guard.sh` | Verbatim |

## TL;DR

- **Tillsyn re-framing**: not a passive "system of record" — it is a multi-actor coordination runtime with a role model (orchestrator/builder/qa/research), template-driven child_rules that auto-generate QA blockers, three coordination surfaces (`till.comment` / `till.handoff` / `till.attention_item`), scoped auth with delegated child sessions, and explicit prerequisite tools (`depends_on` / `blocked_by`). The "Unknowns" line of the semi-formal certificate only matters because Tillsyn gives uncertainty somewhere to go.
- **Paper, honestly**: arxiv 2603.01896 ("Agentic Code Reasoning") gives us premises/traces/conclusions as a certificate. The rollout adds **Evidence** (Hylla-aware) and **Unknowns** (Tillsyn-aware) as separate lines. Both additions are worth keeping.
- **Codex disagreements**: PostToolUse hook's unconditional branch is wallpaper; skill files duplicate `AGENTS.md` rules three ways; ~~`qa-pass-1`/`qa-pass-2` file names are stale relative to the cross-client `qa-proof-agent`/`qa-falsification-agent` names~~ **(RESOLVED 2026-04-11 — Codex renamed; Claude slash commands also moved from `/qa-proof-review` / `/qa-falsification-review` to `/qa-proof` / `/qa-falsification` to match Codex)**; `qa-sweep-reasoner` is a router masquerading as a skill; `default-go` binding is in `update_available` drift; the `hylla` project itself isn't in Tillsyn yet.
- **Claude implementation**: literal mirror of all 7 skills, 6 subagents, 8 slash commands, the PostToolUse hook script, and a re-framed `~/.claude/CLAUDE.md`. The deliberate divergences from Codex are the use of `CLAUDE.md` instead of `AGENTS.md` as the project bootstrap target, and absolute hook command paths in `settings.json`. (The earlier file-name divergence on the QA agents/commands has now collapsed — both sides use `qa-proof-agent` / `qa-falsification-agent` and `/qa-proof` / `/qa-falsification` after the 2026-04-11 rename.)
