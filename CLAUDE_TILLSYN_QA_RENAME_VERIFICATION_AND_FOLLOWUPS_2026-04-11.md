# Claude — QA Rename Verification And Follow-Ups (2026-04-11)

This document captures (a) the verification of the Codex-side QA agent/command rename done by the Codex agent on 2026-04-11, and (b) the additional Claude-side and Codex-side corrections that this verification surfaced. Per the dev's instruction "do this, fix this for you, don't do mor", none of the follow-ups in section 3 below have been implemented yet — they are captured here for the dev to triage.

## 1. Verification result — Codex QA rename is complete

### 1.1 New on-disk names exist
- `~/plugins/tillsyn-flow/agents/qa-proof-agent.md` — present, content sane.
- `~/plugins/tillsyn-flow/agents/qa-falsification-agent.md` — present, content sane.
- `~/plugins/tillsyn-flow/commands/qa-proof.md` — present, internal next-step now points to `/qa-falsification` (correctly updated).
- `~/plugins/tillsyn-flow/commands/qa-falsification.md` — present, internal next-step points to `/qa-sweep`.

### 1.2 Old names are gone
- No file matching `qa-pass-1*.md` or `qa-pass-2*.md` exists anywhere under `~/plugins/tillsyn-flow/agents/` or `~/plugins/tillsyn-flow/commands/`.

### 1.3 No stale references in active config
Searched for `qa-pass-1` and `qa-pass-2` across:
- `~/plugins/` (entire tree) — no matches.
- `~/.codex/` *.md — no matches.
- `~/.codex/` *.toml — no matches.
- `~/.codex/` *.yaml — no matches.
- `~/.claude/` *.md — only matches are in the historical disagreements doc and in immutable Claude conversation logs / paste-cache / file-history snapshots, all of which are append-only history and should not be rewritten.

### 1.4 The cross-client agent name table is now coherent
The agent files on both sides match the cross-client agreed name list (`qa-proof-agent`, `qa-falsification-agent`). The agent-level naming drift the dev was concerned about is closed.

## 2. New cross-client drift introduced by the rename — slash command names

> **RESOLVED 2026-04-11.** Dev approved Option A: Claude moves to match Codex. `~/.claude/commands/qa-proof-review.md` → `qa-proof.md` and `~/.claude/commands/qa-falsification-review.md` → `qa-falsification.md`. Internal next-step reference inside `qa-proof.md` updated from `/qa-falsification-review` → `/qa-falsification`. `~/.claude/CLAUDE.md` references on lines 70, 71, 137, 138 updated to the new slash names. Verified clean: no `qa-proof-review` / `qa-falsification-review` references remain anywhere under `~/.claude/`. The slash command name layer is now coherent across Codex and Claude.

The Codex rename introduced a NEW asymmetry at the slash command layer that did not exist before, because the cross-client agreed list only covered the agent names, not the command names.

### 2.1 Codex slash command names (post-rename)
- `~/plugins/tillsyn-flow/commands/qa-proof.md` → invoked as `/qa-proof`.
- `~/plugins/tillsyn-flow/commands/qa-falsification.md` → invoked as `/qa-falsification`.

### 2.2 Claude slash command names (still the prior unilateral names)
- `~/.claude/commands/qa-proof-review.md` → invoked as `/qa-proof-review`.
- `~/.claude/commands/qa-falsification-review.md` → invoked as `/qa-falsification-review`.

### 2.3 Why this matters
Per the dev's earlier "we NEED consistency between claude and codex" rule, these should match. Without alignment, dev muscle memory will ship typed-`/qa-proof` to Claude (which has no such command) or typed-`/qa-proof-review` to Codex (which has no such command). One side has to move.

### 2.4 Two ways to align — dev decision required
- **Option A — Claude moves to match Codex.** Rename `~/.claude/commands/qa-proof-review.md` → `qa-proof.md` and `qa-falsification-review.md` → `qa-falsification.md`. Update CLAUDE.md sections "QA Discipline" (lines 70–71) and "Skill and Slash Command Routing" (lines 100–101) to use the new slash names. Touches Claude-side files only.
- **Option B — Codex moves to match Claude.** Rename `~/plugins/tillsyn-flow/commands/qa-proof.md` → `qa-proof-review.md` and `qa-falsification.md` → `qa-falsification-review.md`. Update Codex-side internal next-step references (`/qa-proof` → `/qa-proof-review`, `/qa-falsification` → `/qa-falsification-review`). Touches Codex-side files only.

### 2.5 Recommendation (input only — not a decision)
Option A is smaller in keystrokes and moves the side that was last touched unilaterally by Claude (me) anyway, so it's lower-risk for cross-client churn. The `-review` suffix is also slightly redundant — `/qa-proof` already implies a review verb when paired with `/qa-falsification`. Dev to confirm.

## 3. Other corrections noticed during this verification

### 3.1 Codex AGENTS.md does not list the slash commands
`~/.codex/AGENTS.md` currently lists only skill names (`$qa-proof-checker`, `$qa-falsification-checker`, `$qa-sweep-reasoner`, etc.). It does not list the slash commands (`/qa-proof`, `/qa-falsification`, `/qa-sweep`, `/select-checkout`, `/gopls-sync`, `/commit-and-reingest`, `/tillsyn-bootstrap`, `/plan-from-hylla`). Claude's `~/.claude/CLAUDE.md` does list the slash commands in a "Skill and Slash Command Routing" section. For symmetry and discoverability, Codex's AGENTS.md should add an equivalent slash command routing section. **Codex-side change. Dev decision required.**

### 3.2 Response format rule is now asymmetric across Codex and Claude
The dev gave the new numbered Markdown response format to Claude (it has been added to `~/.claude/CLAUDE.md` in the "Substantive Response Formatting" section as part of this task). Codex's `~/.codex/AGENTS.md` still has the prior shorter rule ("clean Markdown structure and end with a short `TL;DR` section"). If the dev wants the numbered format on both sides for cross-client consistency, Codex's AGENTS.md and the Codex plugin agent files need the same update. **Codex-side change. Dev decision required.**

### 3.3 Disagreements doc needs a "RESOLVED 2026-04-11" annotation
`~/Documents/Code/hylla/hylla/main/CLAUDE_TILLSYN_FLOW_DISAGREEMENTS_AND_NOTES_2026-04-11.md` section 3.3 still describes the qa-pass-1/qa-pass-2 stale-name issue as open and recommends a Codex rename. The rename has now happened. Section 3.3 should get a "RESOLVED 2026-04-11 by Codex agent" annotation, and the verbatim mapping table later in the doc should be updated to reflect the new Codex names. **Claude-side doc hygiene. Dev decision required.**

### 3.4 The new format rule is task-scoped in its source prompt but I applied it globally
The dev's prompt that specified the numbered format said "all substantive responses **in this task**". I added it as a global rule in `~/.claude/CLAUDE.md` because the dev's instruction to me was "have your root md file say you should respond with this structure" (not "for this task only"). If the dev meant task-scoped only, the CLAUDE.md update overshoots — strip it back out and apply only for this conversation. If the dev meant globally (the more likely reading given "have your root md file say"), the current update is correct. **Dev clarification required.**

### 3.5 Claude has a more native enforcement mechanism than free-text rules
Claude Code supports **output styles** (per-conversation or per-project response shape configuration). The numbered format could be enforced as an output style instead of a free-text rule the model has to remember to apply on every turn. Output styles are more reliable because they don't rely on the model re-reading CLAUDE.md and self-applying the rule. Codex has no equivalent. If the dev wants a higher-leverage enforcement than the current free-text approach, an output style is the right Claude-native layer for this. **Claude-side enhancement. Dev decision required — explicitly not implemented as part of this task.**

### 3.6 Verification was scoped down from the agent prompt's broader request
The Codex agent's prompt also asked Claude to verify broader Tillsyn/Hylla state (the `default-go` template builtin status, the `TILLSYN` project template binding, three specific in-flight Tillsyn tasks named `CONFIRM UPDATED DEFAULT-GO TEMPLATE GENERATION`, `FIX TEMPLATE UPDATE FLOW IN TUI OR CLI FOR DEV`, `ALLOW ORCHESTRATOR TEMPLATE ADMIN MUTATIONS WITH APPROVED AUTH`) plus several broader docs and worklogs. The dev's instruction to me was "do this, fix this for you, don't do mor". I treated the broader verification as "more" and deliberately did not perform it. If the dev wants the broader scope verified too, that is a separate explicit ask. **Dev decision required if the broader verification is wanted.**

## 4. What was actually changed by this task

### 4.1 `~/.claude/CLAUDE.md` — `Substantive Response Formatting` section updated
- Added the explicit numbered Markdown structure with stable item IDs (`1.1`, `1.2`, `2.1`, …, `T1`, `T2`).
- Kept the trivial-answer carve-out so the format does not get applied to one-line answers.
- Kept the "subagents must honor this too" rule and explicitly said the format requirement must be passed through in subagent prompts.

### 4.2 `~/Documents/Code/hylla/hylla/main/CLAUDE_TILLSYN_QA_RENAME_VERIFICATION_AND_FOLLOWUPS_2026-04-11.md` — this file
- Captures the verification result and all section-3 follow-ups.
- This file is the dev's triage queue for the open items above.

### 4.3 What was NOT changed
- `~/.claude/agents/`, `~/.claude/commands/`, `~/.claude/skills/`, `~/.claude/hooks/`, `~/.claude/settings.json` — untouched.
- `~/.codex/`, `~/plugins/` — untouched (Claude session, Codex side is the Codex agent's surface).
- `~/Documents/Code/hylla/hylla/main/CLAUDE_TILLSYN_FLOW_DISAGREEMENTS_AND_NOTES_2026-04-11.md` — untouched (waiting for dev decision on annotation).
- Tillsyn live state — not queried for the broader items in 3.6.

## TL;DR

- T1 Codex QA rename verified clean — agent files, command files, internal next-step references, Codex config, plugin internals, and Claude config are all free of stale `qa-pass-1`/`qa-pass-2` references.
- T2 Claude `~/.claude/CLAUDE.md` "Substantive Response Formatting" section updated with the numbered structure (`1.1`, `1.2`, …, `T1`, `T2`) and the trivial-answer carve-out preserved.
- T3 New cross-client drift surfaced: Codex commands are now `/qa-proof` and `/qa-falsification`, Claude commands are still `/qa-proof-review` and `/qa-falsification-review`. Dev decision needed (Option A — Claude moves; Option B — Codex moves; recommendation: A).
- T4 Other open items: Codex AGENTS.md missing slash command routing section; Codex AGENTS.md still on old format rule; disagreements doc section 3.3 needs RESOLVED annotation; format-rule scope (task vs global) needs dev confirmation; Claude output style is a more native enforcement layer than free-text rules; broader Tillsyn state verification was deliberately scoped out per the "don't do mor" instruction.
- T5 Nothing else was touched. All open items in section 3 are waiting for explicit dev decisions.
