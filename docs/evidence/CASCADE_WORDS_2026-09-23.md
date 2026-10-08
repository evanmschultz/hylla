# CASCADE_WORDS_2026-09-23.md — PROPOSAL ONLY, nothing else changed

Two deliverables, in the order the developer asked for them:

- **PART 1 (current ask, primary).** Strip agent/workflow ORCHESTRATION DIRECTIVES out of the docs
  loaded at session start and anything a subagent inherits — dispatch procedure, brief structure,
  review choreography, audit ritual, verdict vocabulary, parallelism mandates, persona/role
  scaffolding. What survives, nearly alone: model and effort are chosen per agent by task,
  complexity and risk (DL-364, DL-367). Claude Code's own workflow best practices now govern HOW a
  workflow is designed; our docs should not restate or contradict them.
- **PART 2 (original ask).** The cascade-VOCABULARY word hunt (falsifiable/falsifier/lens/droplet/
  seal/BLOCKING/twin/verdict token/etc.) across the same docs plus shipped product text in
  `crates/**`. Kept below for reference — the shipped-product-text half is explicitly still in scope
  per the developer's follow-up and is unaffected by Part 1.

Nothing in this repo was changed to produce this file beyond the file itself.

---

# PART 1 — Directive removal audit

## Method

Read `CLAUDE.md` (root and `main/` are byte-identical — confirmed via `git show HEAD:CLAUDE.md`),
`HYLLA.md` in full with line numbers, and the first ~90 lines of `docs/HANDOFF.md` (its "0-START"
and "1. How work runs" sections — the parts that describe HOW we work, as opposed to the landed-
work log that follows, which is state, not process, and which I spot-checked but did not walk
line-by-line given the size of this pass). Checked `.claude/settings.json` and confirmed
`.claude/agents/` does not exist (already deleted). For each block: `file:line`, one-line summary,
judgement (**REMOVE** / **KEEP** / **ASK**), and — for REMOVE/ASK inside HARD rules — what I'd
replace it with or the question I'd put to the developer.

## CLAUDE.md (repo root + `main/`, identical — 47 lines total)

| lines | what it directs | judgement |
|---|---|---|
| 1 | `⏳ TEMPORARY — STANDING ORDER` banner | **REMOVE** — wrapper for the block below; moot once the block is gone. |
| 3-9 | "DO NOT STOP until Hylla is done… keep dispatching, auditing, fixing, gating," a status-summary-with-no-tool-call is a stop, named stop conditions | **REMOVE** — this is a workflow persistence/stop-condition mandate for an autonomous dispatch loop, exactly the "method for orchestrating agents" the scope change names. Claude Code's own auto-mode/plan-mode behavior governs turn-ending now. |
| 11 | "WORK RUNS AS CLAUDE CODE WORKFLOWS, CASCADE IS RETIRED" header | **REMOVE** — the retirement itself is a fact (already true), but restating it as a live instruction is process framing with nothing left to instruct once the rest of the block goes. |
| 12-15 | `cas_*` personas deleted, no lenses/twins/tokens/grades/node-records, "ask in plain words… say what evidence you expect back" | **REMOVE** — brief-phrasing / vocabulary-in-briefs guidance. Once nothing here talks in cascade vocabulary there is nothing to warn against; this is dispatch-procedure instruction about HOW to phrase a brief. |
| 16-17a | "every mutating agent gets its own git worktree lane and its own build dir" | **KEEP** — exactly the lanes-and-worktrees example the developer named. This is a correctness/isolation rule about Hylla's own repo (concurrent agents corrupt shared state otherwise), not a method for orchestrating agents. |
| 17b-18 | "the work is reviewed by a second agent that tries to break it" · "the orchestrator audits the real tool-call stream and real bytes, never a self-report" | **REMOVE** — review choreography and audit ritual, both named explicitly in the goes-list. |
| 19 | ".claude/tools/ holds the living tooling — land.py, reap.py, worktrees.py, all gated in CI" | **KEEP** — a factual inventory of what tools exist, not an instruction about how to use them in a multi-agent method. Useful, non-directive. |
| 20 | "The cascade skill is DELETED; its history stays in git…" | **REMOVE** — historical footnote to the paragraph above; moot once that paragraph goes. |
| 22-33 | "PARALLELIZE EVERYTHING… HARD EXPECTATION… 30+ SIMULTANEOUS AGENTS is a normal working state… PLANNING DEFECT… launch every independent agent in ONE message" + named serializers | **REMOVE**, with one carve-out below — this is the parallelism mandate by name, the clearest case in the file. |
| 28-30 (inside the block above) | "never co-schedule a builder MUTATING a crate with an agent RUNNING that crate's suite" | **ASK** — this one clause is a genuine test-isolation correctness rule (a concurrent mutation poisons a sibling's suite run on the same tree), not parallelism cheerleading. Worth asking whether it survives as a short standalone caution even though its home paragraph goes, or whether it's implied strongly enough by the worktree-lane rule already kept. |
| 35-36 | "This block comes out when the orchestrator declares MVP complete AND the developer confirms" | **REMOVE** — self-referential, moot once the block is gone. |
| 38 | `@HYLLA.md` | **KEEP** — structural include, not a directive. |
| 40-47 | `.hylla/MACHINE.md` pointer + why it's untracked | **KEEP** — host disk hygiene, unrelated to agent-orchestration method. Out of scope for this ask. |

### CLAUDE.md AFTER (proposed shape, ~8-10 lines instead of 47)

```
> Model and effort are chosen per agent by task, complexity and risk (DL-364, DL-367): Opus 5.5 is
> the only Opus, used for anything that builds, reviews, plans, or has to dig and think; Sonnet for
> read-only work that does not need to dig; never haiku or luna.

@HYLLA.md

> **THIS MACHINE'S BUILD SCRATCH AND ITS CLEANUP TOOLS: `.hylla/MACHINE.md`, loaded below.**
> Untracked by design (`.gitignore:28`) — paths and volume sizes are per-host and never belong in a
> tracked doc, so a clone without one simply loads nothing.
> **READ IT BEFORE ASKING ANYONE TO FREE DISK.** `cargo clean` on a finished lane and `reap.py sweep`
> both need no approval and recover tens of GiB; asking the developer to run `rm` is the wrong move
> and he has said so.

@.hylla/MACHINE.md
```

**ASK: where does the model/effort rule live — here, or only in HYLLA.md §5, with CLAUDE.md just
pointing at it?** `docs/HANDOFF.md:40` already says "Model policy: HYLLA §5 only" — duplicating the
rule in both session-start docs risks the two drifting. I'd recommend HYLLA.md §5 as the one home
and CLAUDE.md carrying only the machine-scratch pointer plus a one-line "model/effort policy:
HYLLA.md §5" — but that's a judgement call, not mine to make unilaterally.

## HYLLA.md (1491 lines) — section by section

**Preamble, lines 1-61.** RULE ZERO (3-28) and the doc-precedence block (30-61: which record wins
on conflict, `AGENTS.md` deleted, read-first set, dependency-state authority). **KEEP, both.** RULE
ZERO is a product/accessibility rule; the precedence block governs which DOCUMENT wins on a
conflict, not how agents should be orchestrated — it applies exactly the same whether one person or
thirty agents are reading these files.

**§1 "What Hylla is," 63-478.** **KEEP in full.** This is Hylla's own product architecture and
constraints (hardcodes-nothing, LSP-first ingest, versioning, GDD, the workflow engine as a PRODUCT
FEATURE Hylla ships to users, harness isolation, embeddings, trust boundary). None of it is about how
WE run our OWN dev-time agents — it is the spec of what Hylla builds, including a workflow engine
users will run their OWN agents through. Out of scope for this ask by definition.

**§2 "Stack + check commands," 479-811.** **KEEP in full.** Build/test/CI mechanics (`cargo xtask
ci`, the pre-push gate recipe, hosted CI job list). This runs identically whether a human or an agent
invokes it; it is not agent-orchestration method.

**§3 "Quality bar," 812-906.** **KEEP in full.** Product acceptance criteria (G12 dogfood
preflight, correctness/performance/hardening/size bars, the "test the edge" engineering practice,
architecture rule). Engineering standards, not dispatch procedure.

**§4 "Comms protocol," 907-911.** **REMOVE in full**, one open question. "Extremely concise…
Applies to every spawn prompt AND every report/verdict/closing comment" is explicitly an
agent-to-agent communication-style mandate — dispatch procedure by definition, and it uses banned
vocabulary (`verdict tokens`) on top. **ASK:** does the developer want ANY trimmed, agent-agnostic
version kept — e.g. "be concise, cite `file:line` and exact commands, no filler" as a general
communication-quality preference for THIS agent's own output, independent of spawning anyone? That
reading is defensible (it is about output quality, not orchestration method), but the section as
written is scoped to "every spawn prompt," which is squarely in the goes-list.

**§5 "Coordination model," 913-1016.** Mixed — the biggest single block of process in the file.

| lines | what it directs | judgement |
|---|---|---|
| 915-921 + 923-926 (toon) + 928-929 | "MODEL CHOICE BELONGS TO THE WORKFLOW… DL-355," the `banned: haiku or luna` table, "VARY THINKING LEVEL/EFFORT… DL-148" | **KEEP, trimmed and re-sourced.** This is the surviving rule itself. Proposed replacement: cite DL-364/DL-367 directly (Opus 5.5 only Opus for build/review/plan/dig; Sonnet for read-only non-digging work; effort chosen per task; never haiku/luna) instead of restating DL-355's now-superseded "no role table" framing. |
| 931-937 | "BEFORE writing off a model, exhaust FLAGS, SETTINGS, PROMPT STRUCTURE" + the DL-152 cautionary tale | **ASK** — a genuine "don't blame the tool before checking the config" caution, arguably still useful and not specific to multi-agent choreography, but it IS advice about how to run a model-evaluation review, which brushes against "method for orchestrating agents." |
| 939-944 | "WHY A SECOND AGENT REVIEWS, now that the lens pairing is gone" — asymmetry justification, "a reviewer is asked, in plain words, to try to break the work" | **REMOVE** — review-choreography narrative/justification. Redundant once CLAUDE.md's parallel text goes; Claude Code's own review practices cover this now. |
| 945-947 | "Orchestrator NEVER writes production Rust/TS. Plans, routes, dispatches, audits… Writes ONLY governance/docs" | **REMOVE** — persona/role scaffolding (defines an "orchestrator" role and its boundaries), the exact shape named in the goes-list. |
| 948 | "Work tracking = the active runtime's native task/plan tools" | **REMOVE** — trivial tooling preference, redundant with default harness behavior. |
| 949-961 | "For §0-START's PENDING WORK chain, batch bounded units into coherent… waves… Run ONE full quiet-tree gate, ONE documentation refresh, ONE push… Stop earlier ONLY for…" + fork-ruling authority | **REMOVE** — wave/dispatch cadence and stop-condition procedure, choreography by any reading. |
| 962-965 | "Adversarial review = parallel pair (proof ∥ falsification) after EVERY dispatch… Builders return plain text; do NOT give them output schemas" | **REMOVE** — explicit lens-pair choreography plus banned vocabulary. |
| 966-973 | "A REVIEWER MUTATES PRODUCTION CODE AND WATCHES A TEST GO RED — NEVER ON A TREE ANYONE ELSE IS USING" | **ASK, split candidate.** The review METHOD ("mutate and watch red") is choreography → REMOVE reading. The isolation clause ("never the live tree and never a lane another agent holds… a mutation poisons every suite run against that tree") is a real correctness/safety rule matching the kept lanes-and-worktrees example. Recommend: drop the method framing, keep one sentence — "a reviewer that mutates code to test it does so only in its own worktree lane, never the live tree or a lane another agent holds." |
| 974-985 | "ORCHESTRATOR DOC OUTPUT GETS THE SAME ADVERSARIAL QA AS A BUILDER DIFF… dispatch a read-only QA pass" | **REMOVE** — dispatch/QA ritual for governance-doc edits. |
| 986-997 | "ORCHESTRATOR FULL TOOL-CALL AUDIT (HARD RULE)… reconcile the actual stream against the dispatch's exact available/allowed/denied tools…" | **REMOVE** — audit ritual, named explicitly in the goes-list. (The underlying caution — self-reports can be wrong, verify before trusting — is real, but the developer named "audit ritual" specifically, so I'm not carving an exception here without him seeing it named.) |
| 998-1002 | "Audit evidence is runtime-specific; the invariant is not…" | **REMOVE** — more audit-ritual detail, same reasoning. |
| 1003-1007 | "RISKY work gets a SECOND AGENT that tries to break it, plus an EXECUTED PROBE… byte-verify it before acting" | **ASK** — closest wording to the developer's OWN stated simplified philosophy ("ask a second one to try to break it, and say what evidence you expect back"), but the scope change explicitly lists "review choreography" as a goes-category. Flagging the tension rather than resolving it myself. |
| 1008-1009 | "Research spawns at every tier include tool-call-per-claim / quote-actual / verify-existence / block-not-invent / self-audit clauses" | **REMOVE** — brief-structure specifics for a research-agent persona. |
| 1010-1015 | "MCP/profile ergonomics = acceptance telemetry: record tool count, serialized definition bytes… Token waste or confusing contracts become named findings" | **ASK** — this measures Hylla's OWN MCP surface ergonomics, which real users' agents will hit — arguably a product-quality concern rather than our dev-time orchestration procedure. Could go either way. |

**§6 "Git — orchestrator-only," 1017-1064.** **KEEP in full.** The developer's own example
("git being orchestrator-only," "never pushing over a red gate"). Push authorization, branch
hygiene, the two documented gate-bypasses, the effect-level compare — all of it is a safety/
correctness rule about Hylla's own repository, independent of any agent-orchestration method.

**§7 "Code understanding — GRAPHIFY-FIRST," 1066-1104.** **KEEP, near-full**, one wording note.
This is tool-usage instruction ("use graphify then read real bytes, prefer `rg`") — the same
category as "use `rg` not `grep`," not a workflow-design method. Minor: "Freshness: orch runs
`graphify update .`" (1077) frames the actor as "orch" — low-priority reword to drop the role
framing while keeping the instruction (refresh after commit / before dispatching into a unit) if the
developer wants role language scrubbed even from tool-usage rules; not a removal candidate on its
own.

**§8 "Rust development rules," 1105-1154.** **KEEP in full.** Coding standards (error handling,
concurrency, comment hygiene, Context7 use). Applies to whoever writes the code.

**§9 "FE rules," 1155-1210.** **KEEP in full.** FE/Playwright testing standards, product UX rules.

**§10 "Architecture map," 1211-1264.** **KEEP in full.** Per-crate boundaries and invariants — pure
product architecture, explicitly stateless by its own header ("holds no state").

**§11 "Known gotchas," 1265-1443.** **KEEP nearly all**, one clean removal:
- **1371-1383, "THE COLLISION CHECK MUST ASK WHO EXECUTES A FILE, NOT ONLY WHO WRITES IT."** **REMOVE**
  — the entire gotcha is about concurrent cascade PLANNERS writing `node.py` while other planners
  read it; that scenario cannot recur once `cas_*` planners don't exist. Dead content specific to
  retired orchestration mechanics, not a generic lesson worth keeping in isolation.
- Everything else in §11 (nextest zero-select filters, standing gate dirs, unbounded `target/`
  growth, the `sqlite3 count(*)` vector-index hazard, `cargo check`'s blindness to trait-default
  runtime failures, the poisoned-standing-gate-dir risk, Homebrew `rustc` shadowing rustup, the
  Claude-Code shell-injection/heredoc notice, `grep`-is-`ugrep` here, `/clear` not restarting MCP
  servers) is a genuine tooling/host-behavior fact independent of agent-orchestration method. **KEEP
  all of it.**

**§12 "Safety + bare-root discipline," 1443-1485.** **KEEP in full.** Every bullet here governs
THIS agent's own operating discipline (file I/O through tools not the shell, delete confirmation,
the dogfood-DB preflight, capability-absence rigor, line-number skepticism, worktree/root
boundaries, consent-gating for outward actions, the codex-headless carve-out) — not a method for
orchestrating a fleet of subagents. Matches the developer's own examples ("never pushing over a red
gate," "secrets never stored") in spirit even where the literal text lives in §1/§6 instead.

**§13 "Recovery after session restart," 1486-1491.** **KEEP.** Four short, practical steps; not a
process description.

### HYLLA.md AFTER (shape, not a diff)

Unchanged: preamble, §1, §2, §3, §6, §7 (near-verbatim), §8, §9, §10, §11 (minus one gotcha), §12,
§13. §4 deleted or reduced to a one-line output-quality note (ASK). §5 shrinks from ~104 lines to
roughly 10-15: the DL-364/DL-367 model-and-effort rule, the banned-model table, and — if the
developer takes the ASK-item split above — one line on reviewer worktree isolation. Everything else
in current §5 (orchestrator role definition, wave cadence, adversarial-review ritual, doc-QA ritual,
tool-call-audit ritual, research-brief structure, MCP-ergonomics telemetry) goes or is asked about
above.

## docs/HANDOFF.md — spot-checked, not walked line-by-line past line ~90

**Lines 1-14 (file charter: "holds only what nothing else holds," rot warning).** **KEEP.** Describes
what the FILE is for, not an agent-orchestration method.

**Lines 15-40 ("0-START — READ FIRST," pointers to `docs/evidence/*` and DL numbers).** **KEEP.**
Pure state-navigation ("read these three before planning anything"), not a dispatch procedure.

**Lines 42-57 ("1. How work runs").**
- **44-51** (cascade retirement recap, `cas_*`/vocabulary ban restated, "ask in plain words," "target
  tracker = Hylla's own kanban, built but not yet driving the process"): **REMOVE the vocabulary-ban
  restatement** (redundant with CLAUDE.md's copy, itself a REMOVE candidate above) but **KEEP the
  state fact** — `docs/cascades/` is not the tracker, the real tracker is Hylla's own kanban, built
  but not live yet. That's current state HANDOFF exists to hold.
- **52-57** ("NEAR-TERM MVP GOAL: orchestration runs THROUGH Hylla… until then one orchestrating
  session running Claude Code workflows, one lane per workflow; agents inside a workflow share its
  checkout and test target, and are sequenced so they never edit the same files at once. **No
  temporary tooling is built to imitate Hylla's orchestration**"). **KEEP.** This describes the actual
  interim architecture and its file-collision-avoidance constraint (a correctness fact, same family
  as the lanes/worktrees keep-example) and explicitly forbids inventing throwaway orchestration
  tooling — which lines up with DL-364 item 7 ("NO HOME-GROWN ORCHESTRATION FRAMEWORK"). This is
  state plus a safety constraint, not choreography.

**Lines 58-88** (`land.py` / `worktrees.py` / scratch-root / gate descriptions, foundation verdict
format). **KEEP.** Factual tool/process-state descriptions, not orchestration method.

**Lines 89-431 (landed-work log, evidence pointers).** Spot-checked, not walked exhaustively given
this pass's size — this is "what landed since `<sha>`," which is exactly what HANDOFF's own charter
says belongs there (state, not process). No additional dispatch-procedure/choreography/audit-ritual
blocks of the kind found above turned up in the spot check. If the developer wants a full
line-by-line pass of this range too, it's a separate, bounded follow-up.

## .claude/** — what a subagent actually inherits

`.claude/agents/` does not exist (confirmed, already deleted per HANDOFF's own claim).
`.claude/settings.json`'s `env` block sets `CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS: "40"` — a
concurrency CEILING, not prose a subagent reads; it doesn't force wide fan-out, it only permits up
to 40 concurrent. **No action needed** even if the CLAUDE.md parallelism paragraph goes — a
permissive ceiling isn't a mandate. `.claude/hooks/*` (subagent_gate.py, cascade_records_guard.py,
commit_fmt_guard.py, agent_record.sh, agent_audit.py) are enforcement CODE that runs silently on
tool calls — they don't inject prose into a subagent's context, so they're a different kind of
artifact than "docs read at session load." Flagged separately in Part 2 below (`subagent_gate.py`'s
dead `cas_*` persona allowlist) as a code-cleanup item, not a doc-directive item. `.claude/skills/`
holds only `compress-docs` — unrelated to agent-orchestration process.

---

# PART 2 — Cascade vocabulary word hunt (original ask, kept for reference)

Scope: HYLLA.md, CLAUDE.md (root and main/, identical), SPEC.md, docs/HANDOFF.md, docs/DEFERRED.md,
CONTRIBUTING.md, README.md, `.claude/**`, `crates/**` shipped text, docs/MVP_DECISIONS_LOG.md DL-355+
only. Excludes the archive folder (deleted under DL-540) and pre-DL-355 decisions-log history (append-only by design, DL-203).

**Note on overlap with Part 1:** several of the vocabulary hits below (verdict tokens, BLOCKING,
lens, twin) live inside blocks Part 1 already marks REMOVE as whole paragraphs — once those go, the
vocabulary goes with them for free. This part covers what's LEFT: hits inside blocks Part 1 keeps
(HYLLA.md's `Falsifiable:` clauses, DEFERRED.md, SPEC.md, decisions log, and shipped product text in
`crates/**`, which is explicitly still in scope per the developer's follow-up regardless of Part 1).

## 1. Coined vocabulary, quoted from source

Source: `git show 1c407d0b^:docs/CASCADE_METHODOLOGY.md` (1519 lines, deleted at `1c407d0b`) +
`git show 8988a494^:.claude/skills/cascade/SKILL.md` (479 lines, deleted at `8988a494`).

| term | source quote |
|---|---|
| **lens** (proof lens / falsification lens / lens family) | "Two structurally different passes, **not duplicate reviewers**, run in **separate parallel contexts**" (§6); "FAMILY IS FIXED BY ROLE: falsification OpenAI, proof Anthropic" (§6) |
| **twin** (proof twin / falsification twin) | "every dispatch gets proof ∥ falsification. Planner nodes, droplets, routine or RISKY — all of them" (§5); "A QA TWIN IS A SIBLING OF ITS TARGET, NEVER ITS CHILD" (§5.3) |
| **verdict token** | "`BLOCKED-by-sibling-WIP` — the verdict token for a red file you do not own" (§5.1) |
| **BLOCKING grade** (severity: BLOCKING/MAJOR/MINOR) | "BLOCKING → REFUTED. Terminal, earns a fix, no discretion." / "MAJOR → the verdict is REFUTED *UNLESS EVERY MAJOR IS DISPOSITIONED AS OWED*" / "MINOR → recorded, never blocking" (§5.3b) |
| **droplet** | "`droplet` \| atomic unit, finishes in one shot \| MUST have zero children" (§4.1); "A droplet is ONE OBSERVABLE CLAIM about ONE SEAM" (§3) |
| **seal** | "**THE SEAL.** Planning completes tree-wide; §5.5's whole-tree sweep runs; both its lenses pass. Until that happens **zero builders dispatch**" (§2); `structural_type: "confluence"`, exactly one per cascade (§4.2) |
| **node record** / child record | "A planner does not emit a task list. It emits a **record per child**" (§4.5); fields `paths`, `crates`, `acceptance`, `context_blocks[]`, `sizing`, `unknowns[]`, `require_children_complete` |
| **sizing** (measured, never a veto) | "Planners declare `prod_symbols`, `prod_loc`, `test_loc`, `prod_files`; plan-QA and build-QA RE-DERIVE them; the builder never authors its own authoritative size" (§3) |
| **Sol dispatch** (`gpt-5.6-sol` via `codex exec`) | "The builder is `gpt-5.6-sol` via `codex exec`" (SKILL.md:113); "`-c sandbox_workspace_write.network_access=true` IS MANDATORY ON EVERY SOL DISPATCH" (SKILL.md:256) |
| **plan-QA / build-QA** (qa-proof, qa-falsification, per phase) | "THE ID MUST CARRY THE PHASE… `<target-id>-plan-qa-proof` / `-plan-qa-falsification` / `-build-qa-proof` / `-build-qa-falsification`" (§4.6) |
| **`cas_*` personas** | "Agents carry the `cas_` prefix and live in `main/.claude/agents/` (DL-144). Per-agent `tools:` allowlists enforce role separation" (§10) |
| **"falsifiable" acceptance clauses** | "`acceptance` — FALSIFIABLE or it is not acceptance. If you cannot name the failing case, the clause is decoration" (§4.5); every INV/DL/deferred-item convention of a closing *Falsifiable:* line traces to this |
| **structural_type vocabulary** | `cascade` / `drop` / `segment` / `confluence` / `droplet` (§4.1) |
| **kind vocabulary** | `plan · build · probe · research · qa-proof · qa-falsification · audit · retro · closeout · human-verify · seal` (§4.2) |
| **multiplicity + fusion strategy** | "How many independent attempts a node gets. **FIXED AT 1 for Hylla development**" (§4.4) |
| **confluence / retro** | "`confluence` \| a merge point where streams rejoin \| MUST have non-empty `blocked_by`" (§4.1); "`retro` is a cascade-end pass reading the **audit data**" (§4.2) |
| **lens certificate fields** | `EVIDENCE`, `UNRESOLVED`, `CONFIDENCE`, `ALTERNATIVE HYPOTHESIS CHECK` resolving to REFUTED/SUPPORTED — credited to Ugare & Chandra, arXiv 2603.01896v2 (§13) |
| **cross_cascade.py / worktree lanes** | "no cascade's seal passes until `cross_cascade.py` has been run against EVERY live cascade" (§2.1b) |

## 2. Live hits, per file

**HYLLA.md — 18 "falsifi\*" hits, all `*Falsifiable: …*` closing clauses** (L26,142,416,437,514,538,
560,892,900,1038,1101,1131,1151), plus L468 "falsifiers do NOT hunt untrusted-repo exec vulns" and
L1318 "Sol transcripts." **Judgement: replace the 18 clauses** — swap `Falsifiable:` for a
plain-word header (`Broken if:`) with the sentence unchanged; **replace** `falsifiers` → `reviewers`
at L468; **replace** the stale `Sol transcripts` reference at L1318 (no `Sol` builder exists
anymore) with `agent transcripts`. Other hits (`seal`, `BLOCKING`, `verdict`, `lens`, `droplet`) at
L146,150,151,326,415,588,650,662,693-694,745,762,797,873,910-911,956,980,996,1145,1152,1161,1231,
1233,1235,1250 are **keep — homonyms or unrelated product terms**: `lagom seal` (INV-201 authority
mechanism), `compile_fail seal` (doctest term), `GATE_RESULT` described as "the verdict" (gate
vocabulary, unrelated), `LLM pairwise VERDICT` (SPEC INV-122 concept-mapping term),
`findings-NEVER-verdicts` (§1 provider-not-decider). **Note: several of these `Falsifiable:` clauses
sit inside §5 blocks Part 1 marks REMOVE (e.g. L892, L900 are in §3's engineering-practice rules,
which Part 1 keeps — so those two specifically remain live replace-candidates even after Part 1
lands.)**

**CLAUDE.md — 8 hits, all inside the block Part 1 recommends removing wholesale** (L8,11-20,23,28).
**No separate action needed** — they go with their paragraphs in Part 1.

**SPEC.md — 2 "falsifiable" hits + a 169/167-site structural convention.** L5 defines the `F:`/`G:`
invariant format ("each carries a statement, a `F:` falsifier, and a named `G:` gate"), used 169
times (`*F:*`) and 167 times (`*G:*`) across the file. **Flag for the developer's call, do not
auto-rename** — the concept (name the failing case, name the gate) is exactly what he wants kept;
only the label is cascade-flavored, and renaming 169+167 sites is a large mechanical job distinct
from wording one definition. L743, `INV-216 — Not-yet-falsifiable clauses may not be cited as shipped
properties` — **replace**: "A claim that cannot yet be checked may not be cited as a shipped
property." Everything else (`verdict`, `cascade` as ordinary-English chain-of-effects, `lagom seal`)
is **keep — different meaning**, predates and is unrelated to the retired methodology.

**docs/HANDOFF.md — explicit retirement statements + live `docs/cascades/` state.** Same lines Part
1 already addresses (44-50: the vocabulary-ban restatement Part 1 recommends dropping as redundant).
`LLM pairwise VERDICT` / `Foundation verdict` are product terms — keep. `Held cascade records` /
`Cascades 31-62` describe a real, still-open, gitignored directory awaiting a keep/hold/re-cut/close
ruling — current state, not vocabulary creep — keep.

**docs/DEFERRED.md — 31 "falsifi\*" hits.** ~25 are the standard closing clause `**Falsifiable:**
…` on individual deferred items. **Judgement: replace**, same reasoning as HYLLA.md — swap the
header word, sentence unchanged. This is the single largest block of live, repeated cascade-word
usage outside the decisions log. A handful (L146,153: `falsifier-surfaced`/`falsifier-routed` dated
provenance tags; L247,576-577,590,641: named past cascade incidents — `Sol falsification lens`,
`qa-falsification twins`) are **keep-as-history** — they're the evidentiary record for why the
deferred item exists, the same carve-out DL-203/HYLLA.md grant the decisions log. L193 "adversarial
sandbox falsification" is a security-testing term (pen-test sense), unrelated — keep.

**CONTRIBUTING.md, README.md — 0 real hits.** `blocking` (CI-tier sense), `CASCADE_SCRATCH_ROOT`
(env var name, not prose), `verdict` (README L39, skill-contract product term) are non-issues.

**docs/MVP_DECISIONS_LOG.md, DL-355 and later only — ~20 hits, virtually all `Falsifiable:`.** DL-355
itself (L13802-13840) correctly narrates the retirement using the words it bans — keep-as-history, it
is the ruling. Every DL entry after it (356-367) still closes with its OWN `*Falsifiable: …*` clause
(L13873,13909,13928,13953,14059,14099,14106,14123,14129,14149,14179,14216,14218,14239,14258) — **this
is the developer's own continuing habit, not a leftover.** Flag for him directly; propose `Broken
if:` wording; don't silently change a convention he keeps actively choosing.

**`.claude/**` — 462 total hits; two categories.**
- **`.claude/hooks/subagent_gate.py` (89 hits) + `_test.py` (299 hits): dead `cas_*` persona
  allowlist.** `WRITE_CONFINED_AGENTS` / `KNOWN_UNCONFINED_AGENTS` (subagent_gate.py:695-726) hardcode
  13 dead persona names (`cas_rs_plan`, `cas_fe_qa_falsification`, etc.), plus a
  `startswith("cas_")` branch at :2547. **This is not prose drift — it is dead enforcement CODE**:
  DL-355 forbids ever naming a `cas_*` agentType again, so these branches can now match nothing,
  ever, and the confinement logic they gate is permanently unreachable. **Highest-value fix in this
  whole audit** because it's live code whose dead branches could mask a real gap if someone assumes
  `cas_*` confinement still does something. Out of my write scope (code, not a doc I'm authorized to
  touch) — reporting only, for whoever owns `.claude/hooks/`.
- **`.claude/hooks/cascade_records_guard*.py` (35+29+20+15 hits), `.claude/tools/reap.py`/
  `worktrees.py`/`land.py` (15+6+3 hits):** validate or operate the still-open, gitignored
  `docs/cascades/` directory and the surviving lane tooling. **Keep** — live, HYLLA-referenced
  infrastructure (`docs/HANDOFF.md`'s "Held cascade records," "the commit-time hook"), not
  vocabulary creep; it's the record format itself, which is data, not prose.

**`crates/**` shipped text — small, mostly legitimate; two real hits.**
- `crates/hylla-cli/src/cmd/capability.rs:171` — comment: "THE NO-DEFAULT LOCK, and the reason this
  droplet exists." **Replace** — a shipped production comment narrating a build-unit identity rather
  than the code's own technical WHY; also a HYLLA §8 comment-hygiene defect independent of the
  vocabulary question. Proposed: state the actual invariant the line protects, drop "droplet"
  entirely.
- `crates/hylla-config/src/prompts.rs:639` — comment: "Same property over a kind this droplet
  ADDED, so the layering is…" **Replace**, same reasoning.
- `crates/hylla-findings/**`, `crates/hylla-checks/**`, `crates/hylla-deps/**`,
  `crates/hylla-skill/src/lib.rs`, `crates/hylla-mcp/src/tools/skill.rs`: `falsifiable`/
  `falsifiability` describing the SARIF `Finding` contract (`reasons` + `source_location` make a
  finding checkable, never a bare verdict). **Keep** — core, independent PRODUCT vocabulary matching
  SPEC INV-004's provider-not-decider rule and the `Finding`-never-verdict design on its own terms,
  not cascade-process jargon riding along.
- A handful of dated test comments citing past cascade QA rounds by code name (`S3b falsifier`, `S4
  falsifier`, `G14-B3`) in `hylla-mcp/src/tools/skill.rs` and `hylla-mcp/src/tools/gdd.rs:10734`.
  **Keep-as-history, low priority** — explains why a specific regression test exists; if touched,
  cite the technical scenario instead of the finding's code name.
- `cas_drift_*` test names, `cas_expectation`, `cas_retries`, `.seal()?` — **false positives**: `cas_`
  here is Compare-And-Swap, `.seal()` an unrelated error-mapping trait method, `twin` in storage/GDD
  code means "paired read/write-side counterpart." No action.

## 3. Ranked order of work (Part 2 items only — Part 1's removals are the real priority)

1. **`.claude/hooks/subagent_gate.py`'s dead `cas_*` persona allowlist** (~89 live-code hits + a
   299-hit test file exercising it) — highest value, it's enforcement code, not prose.
2. **`docs/DEFERRED.md`'s ~25 + `docs/MVP_DECISIONS_LOG.md`'s ~19 post-DL-355 `Falsifiable:`
   clauses** — the developer's own currently-active habit; worth naming directly to him.
3. **HYLLA.md's 18 `*Falsifiable: …*` clauses + 1 stale `Sol transcripts` reference** — loaded every
   session by every agent, mechanical find-replace.
4. **SPEC.md's `F:`/`G:` convention (169+167 sites) + INV-216 wording** — high blast radius if
   renamed; flag for explicit developer call before any mechanical rename.
5. **`crates/hylla-cli/src/cmd/capability.rs:171` and `crates/hylla-config/src/prompts.rs:639`** —
   smallest fix, shipped comments using "droplet" for a build unit instead of the code's real reason.

Everything else found (CLAUDE.md's self-referential ban text — now itself a Part 1 REMOVE target,
HANDOFF's retirement notice and live `docs/cascades/` state, the surviving lane tooling, the
`Finding`-contract "falsifiable" vocabulary, and every homonym: `.seal()`, `cas_` as
compare-and-swap, `twin` as paired-side, `verdict` as an LLM/gate/skill product term, `cascade` as
ordinary-English chain-of-effects) is either correct history, correct current state, or an unrelated
legitimate term, and needs no change.
