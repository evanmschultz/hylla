# Hylla — Project CLAUDE.md (ta cascade substrate)

This file lives in the **primary work checkout** at `/Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/`. Real coding, building, testing, and committing happens here. **The dev launches work orchestrators from this directory.**

Hylla uses **ta** as the canonical coordination substrate. Cascade records live as TOML files under `.ta/cascade/`, edited via `mcp__ta__*` MCP tools. Multi-backend agent dispatch via `bin/agent-dispatch.sh` + `.claude/agent-chains.sh`. Project-local personas at `.claude/agents/ta-*.md`. Visual workflow viewer at `web/templates_embed/` (Astro/Solid, served on port 4347 by default). See the sections below for the canonical detail.

## Coordination Model At A Glance

Hylla uses **ta** as the canonical coordination substrate. All planning, drop tracking, droplet state, plan-QA, and build-QA live as ta records under `.ta/cascade/`.

**Substrate**: `.ta/cascade/drops/drop_<N>/drop.toml` carries `cascade.drop` + nested `cascade.planner` / `cascade.droplet` / `cascade.qa_proof` / `cascade.qa_falsification` / `cascade.failure` records. Schema declared in `.ta/schema.toml`. Read via `mcp__ta__get` / `mcp__ta__search` / `mcp__ta__list_sections`; write via `mcp__ta__create` / `mcp__ta__update`. Batch creation via `items[]` array — single MCP call lands many records.

**Methodology source (read, do not duplicate)**: `CASCADE_METHODOLOGY.md` in this repo is the canonical methodology contract (cp'd from `tillsyn/main`; describes Plan-Down-Build-Up, the asymmetric QA pair, and the per-branch parallelism model). `ta/main/docs/cascade-methodology.md` + `ta/main/docs/agent-backend-routing.md` are the ta-side companions. This project READS them; it does not duplicate them.

**Visual workflow management**: The Astro/Solid web app at `web/` renders `.ta/cascade/` records as HTML for browser-based viewing + managing the cascade tree. Part of the broader astro/solid/wails stack.

**Rules**:

- **All cascade work lands in ta records**, not markdown files. `workflow/drops/`, `WORKFLOW.md`, `_TEMPLATE/`, `AGENT_CASCADE_DESIGN.md`, the root `PLAN.md` table — all removed. Closed drops DROP_1 through DROP_7 are preserved as `cascade.drop` records with `state: complete`. Git history carries the immutable audit beyond what the records summarize.
- **Plan top-down, build bottom-up.** Planning decomposes recursively from the drop root down into sub-planners until every build leaf is an atomic 1-2-block droplet; building inverts — atomic droplets land first, integration/confluence nodes follow as their inputs go green. Recursion bottoms out on ATOMICITY, with no cap on children per planner (see Drops And Droplets).
- **Parallelism is per-branch, not per-phase — keep every unblocked node of every kind moving simultaneously (LOAD-BEARING).** QA twins ALWAYS dispatch as a parallel pair (proof=built-in + falsification=codex, together — never sequentially); sibling nodes with no shared `blockers` dispatch concurrently; a node's children/builders fire as soon as THAT node's gate is green, not on a global “all planning done” barrier. The ONLY serializers are `blockers` (shared `paths`/`packages` or must-exist-first symbols) and the per-node gates (plan-QA pair before that node's children; `mage` + build-QA before that node completes). Launch concurrent dispatches in a single message; sequential single-dispatch is a discipline violation absent a real `blockers` edge.
- **Read project state via ta MCP at session start and after every compaction.** CLAUDE.md auto-loads; ta records do not. First-turn protocol: `mcp__ta__list_sections --scope cascade --all` then `mcp__ta__get` on active drops to anchor.
- **Do NOT use Claude Code's `TaskCreate` / `TaskUpdate` / `TaskList` / `TaskGet` / `TaskStop` / `TaskOutput`.** Cascade state lives in ta records (durable, queryable, MCP-addressable); in-session task tools evaporate on compaction.
- **No markdown files for work tracking, planning, or coordination.** ta cascade records are the substrate.
- **Edit CLAUDE.md / AGENTS.md via ta**, never via `Edit`/`Write`. Sections are addressable as `CLAUDE.<slug>` records (`agents_md.section` schema; list_sections returns `CLAUDE.section.<slug>` display form, but get/update address as `CLAUDE.<slug>`). Use `mcp__ta__update --items[]` for batch edits.
## Drops And Droplets

- A **drop** is a `cascade.drop` record at `.ta/cascade/drops/drop_<N>/drop.toml`. The L1 root of one self-contained unit of work. Carries `drop_number`, `state`, `outcome`, `paths`, `packages`, `acceptance_criteria`, `comments`, blockers.
- A **droplet** is a `cascade.droplet` record — the atomic build unit. **Target: 1-2 small code blocks INCLUDING tests** (≤80 LOC incl. tests; cascade methodology hard rule). Touches one file (or tight cluster). The builder model (claude-native haiku via `Agent` tool, sonnet fallback) executes droplet-scope work concretely. If a droplet feels too big, the SUB-GOAL is non-atomic — emit a `cascade.planner` sub-plan child and let a sub-planner decompose it recursively; do NOT stretch it into a 3-block droplet, and do NOT route to a stronger model. **A code block is COUNTABLE — one new/changed top-level production symbol (type/function/method) OR one cohesive same-purpose edit cluster; a new type + a new helper + a different-function rewrite are SEPARATE blocks.** A droplet naming ≥3 distinct production symbols (tests excluded), or >80 LOC, or >3 production files, is OVER BUDGET → sub-plan, never an oversize droplet. **Plan-QA-falsification MEASURES this per droplet and FAILS the plan on any over-budget droplet — never accepting the planner's label — and re-measures EVERY droplet on any plan amendment** (`CASCADE_METHODOLOGY.md` §"Plan Down, Build Up"). **"One coherent concern" / "a single non-separable unit" is NOT an exception to the budget** — a droplet adding a new symbol plus its full test suite is almost always over-budget and splits (twice-observed failure: drop_014, drop_018-D4).
- **Planner nodes** (`cascade.planner` records; `structural_type: segment` for splits, `confluence` for gates) live at package level and above. LLM QA (plan-QA + build-QA) fires at planner nodes, never below droplet.
- **Automated QA** (`mage checkPkg <pkg>` per package, `mage check` full module) runs at package level. Per-droplet QA twins auto-spawn via `cascade.droplet.auto_spawn` (F23 schema rule).
- **Atomic-granularity + recursion rule** (canonical `CASCADE_METHODOLOGY.md` “Plan Down, Build Up”): a droplet is “atomic” when one builder dispatch finishes it cleanly in 1-2 small blocks. **There is NO cap on the number of droplets a planner may emit — recurse on ATOMICITY, not on count.** When a sub-goal exceeds the atomic budget, emit a `cascade.planner` sub-plan child (which gets its own plan-QA twin and recurses) rather than an oversize droplet. Multi-level decomposition is the NORM; a flat list of fat droplets is the anti-pattern. The tree is ASYMMETRIC — depth is per-branch, bottoming out where each branch's atomicity actually lands. Default to recursion when uncertain. (Recursing to atomicity typically yields ~3-4 build droplets per leaf planner, but that is the RESULT, not a hard cap.)
- **Ordering**: `blockers` array on each cascade record names ancestor/sibling node ids that must reach `state: complete` before this node starts. Sibling droplets sharing a `paths` or `packages` entry MUST carry an explicit `blockers` edge; disjoint siblings carry NO blocker edge so they run in parallel.
- **State machine**: `todo → in_progress → complete | failed`. `outcome: success | failure | blocked | empty`. Always `mcp__ta__update` to record transitions.

**Methodology source**: `CASCADE_METHODOLOGY.md` (this repo — canonical, cp'd from `tillsyn/main`) plus `ta/main/docs/cascade-methodology.md`. This file does not duplicate them.
## Orchestrator As Hub

The parent Claude Code session launched by the dev from this directory is **the orchestrator**. Every other role (builder, qa-proof, qa-falsification, planning, closeout) is a subagent. **Dispatch channel is determined by the role's primary backend tier** — see Agent Bindings table below.

**CRITICAL: The orchestrator NEVER writes Go code.** Every `.go` change goes through a builder subagent. The orchestrator reads code for planning/research; writes only to cascade records (via `mcp__ta__update`), CLAUDE.md/AGENTS.md sections (via `mcp__ta__update`), and configuration files (`.mcp.json`, `.gitignore`, `.claude/settings.json`, `.github/workflows/`, etc.).

### Dispatch Channel Split (CRITICAL)

Two non-overlapping dispatch channels, picked by the role's primary tier in `.claude/agent-chains.sh`:

- **Channel 1 — `Agent` tool** for roles whose primary tier is `claude-native` (haiku / sonnet / opus). Call Claude Code's built-in `Agent` tool with `subagent_type=ta-<role>`. The persona's `tools:` YAML frontmatter is read as the allowed-tool list. Consumes Anthropic tokens.
- **Channel 2 — `bin/agent-dispatch.sh`** for roles whose primary tier is `codex-exec`. The .sh walks the fallback chain in `.claude/agent-chains.sh`. Codex uses the dev's ChatGPT subscription.

**DO NOT cross channels.** Using the Agent tool for a planning / qa-falsification role implicitly forces claude-native, bypasses the codex tier, and burns Anthropic tokens where codex would have sufficed. Using the .sh for a builder / qa-proof / closeout role re-routes the primary tier through Bash + dispatcher overhead with no upside — those roles' primary IS Claude.

The .sh dispatcher + chain definitions in `.claude/agent-chains.sh` are maintained by the ta team. The orchestrator does NOT edit those files directly — sync from `/Users/evanschultz/Documents/Code/hylla/ta/main/{.claude/agent-chains.sh,bin/agent-dispatch.sh}` on demand and surface logic issues via dev message.

### Agent Bindings — Project-Defined ONLY

Hylla uses the project-local `.claude/agents/ta-*.md` personas EXCLUSIVELY. Do NOT use `~/.claude/agents/go-*-agent.md` or any other global persona for any role under this checkout. Project personas are tracked via the `.gitignore` whitelist (`!.claude/agents/ta-*.md`) and are ta records under the `claude_agents.agent` schema. Both `ta-go-*` and `ta-fe-*` personas exist; agent-chains.sh routes both language families through per-axis chain functions (plan-QA vs build-QA split).

| Role | Persona | Primary Tier | Dispatch Channel | Edits Source? |
|---|---|---|---|---|
| Planner | `ta-{go,fe}-planning` | codex-exec gpt-5.5 (effort=low) | `bin/agent-dispatch.sh` | No |
| Plan QA Proof | `ta-{go,fe}-plan-qa-proof` | claude-native opus | `Agent` tool | No |
| Plan QA Falsification | `ta-{go,fe}-plan-qa-falsification` | codex-exec gpt-5.5 (effort=high) | `bin/agent-dispatch.sh` | No |
| Builder | `ta-{go,fe}-builder` | claude-native haiku | `Agent` tool | **Yes** |
| Build QA Proof | `ta-{go,fe}-build-qa-proof` | claude-native sonnet | `Agent` tool | No |
| Build QA Falsification | `ta-{go,fe}-build-qa-falsification` | codex-exec gpt-5.5 (effort=low) | `bin/agent-dispatch.sh` | No |
| Closeout | `ta-closeout` | claude-native opus | `Agent` tool | No |

Chain definitions: `.claude/agent-chains.sh` (maintained by ta team). Dispatcher: `bin/agent-dispatch.sh` (maintained by ta team). Full multi-backend explainer: `ta/main/docs/agent-backend-routing.md`.

Chain principle: **codex-only chain for bash-dispatched roles; equal-tier Anthropic fallback is orchestrator-managed via Agent tool**. On codex rate-limit or failure, the dispatcher exits with `[disp] CODEX_EXHAUSTED role=<role>` on stderr. The orchestrator catches that signal and re-dispatches via the native `Agent` tool with `model=sonnet` (equal-tier substitute for planner / build-QA-falsif). Escalation to opus is a JUDGMENT call by the orchestrator on REPEATED sonnet failures for plan-QA-falsif slices — not automatic. The `claude -p` subprocess fallback was retired 2026-05-21 to keep claude-native billing on the Claude Code subscription, never `ANTHROPIC_API_KEY`.

### Backend Reference

- **`claude-native`** — Anthropic backend. Invoked via the native `Agent` tool (Channel 1) — runs on the Claude Code subscription, NEVER `claude -p` subprocess (retired 2026-05-21 to keep billing on subscription, not on `ANTHROPIC_API_KEY`). Primary for builder (haiku), plan-qa-proof (opus), build-qa-proof (sonnet), closeout (opus). Also the orchestrator-managed equal-tier fallback (sonnet) when codex exhausts for planning / qa-falsification.
- **`codex-exec`** — `codex exec --ephemeral` headless. Model: `gpt-5.5` with per-role reasoning effort (planning + build-qa-falsification = low; plan-qa-falsification = high). The dispatcher adds `-c approval_policy="never"` (codex `--sandbox` is inert in exec without it) and runs every codex role `--sandbox read-only` (planning + all QA-falsification are non-editing). Uses the dev's ChatGPT subscription. The .sh-only channel. Primary for planning and qa-falsification. On rate-limit or other failure, the dispatcher exits with CODEX_EXHAUSTED and the orchestrator falls back via the Agent tool.
- **`ollama-local`** — REMOVED 2026-05-21 from the default chains. Local 30B builder model created VRAM/thermal pressure when running multiple agents in parallel, slowing iteration loops. Replaced by claude-native haiku for speed + concurrency. The `claude -p --bare` ollama tier remains available as a config-driven flexibility option (`dispatch_ollama`, per-file `--allowedTools "Edit(//abs)"` gated), but no default chain uses it.

Dispatch examples:

```
# Channel 1 (Agent tool) — builder, qa-proof, closeout
Agent(subagent_type="ta-go-builder", description="...", prompt="...")

# Channel 2 (.sh dispatcher) — planning, qa-falsification
echo "<prompt>" | ./bin/agent-dispatch.sh --role ta-go-planning --cwd "$(pwd)"
```

Long prompts to the .sh dispatcher: `--prompt-file ./task.md` (or `--prompt "..."`). Dry-run: `--dry-run`.

Persona `tools:` YAML frontmatter line IS the sandbox spec — both channels read it (Agent tool as the allowed-tool list, .sh dispatcher as `--allowedTools` passed to the spawned `claude -p` session).

### Pre-dispatch persona allowlist check (MANDATORY)

BEFORE any `Agent` tool dispatch (claude-native channel), audit the spawn prompt against the target persona's `tools:` YAML allowlist:

1. Enumerate every Bash command, MCP tool, and shell invocation the spawn prompt explicitly asks the agent to run.
2. Fetch the persona record via `mcp__ta__get` (e.g. id `ta-go-qa-proof`) and verify each is present in `tools:`.
3. If any is missing, EITHER:
   - Update the persona via `mcp__ta__update` to add the missing entry to `tools:` BEFORE dispatching, OR
   - Reformulate the spawn prompt to use only allowlisted commands and have orch verify anything else independently after the agent returns.

The `Agent` tool enforces the persona allowlist as a hard gate — commands outside it bubble to the dev for per-call approval, breaking the [[dispatch-without-consent-on-routine]] pattern.

Most common gap (observed 2026-05-21): personas allow `Bash(mage testFunc *)` + `Bash(mage testPkg *)` + `Bash(mage check)` but NOT `Bash(mage checkPkg *)`. For coverage-gate verification, either add `Bash(mage checkPkg *)` to the persona OR ask the agent to run `mage testPkg` and verify coverage orch-side via `mage checkPkg`. Both `ta-go-qa-proof` and `ta-go-qa-falsification` were patched 2026-05-21 to include `Bash(mage checkPkg *)`.

Codex-exec dispatches (`bin/agent-dispatch.sh`) DON'T enforce the persona allowlist at exec time — codex's `--sandbox workspace-write` is broader. So the gap surfaces only on Agent-tool roles (claude-native: builder, qa-proof, closeout), NOT on bash-dispatched roles (codex-exec: planning, qa-falsification). Don't assume "it worked on falsification, it'll work on proof".

See memory [[verify-persona-allowlist]].

### Tool-call audit after every dispatch (MANDATORY)

After every dispatch (Agent tool OR .sh), open the output and verify the agent's claims against the actual tool-call stream:

- **Claude-native dispatches (Agent tool or .sh claude-native tier)**: look for `tool_use` events in the JSON envelope.
- **Codex-exec dispatches (.sh codex tier)**: look for `mcp: <server>/<tool> (completed)` lines + shell tool invocations.
- **Ollama dispatches (currently none in default chains, but for completeness)**: same JSON envelope as claude-native.

Self-reported "verdict: pass" / "tool X succeeded" / "file Y updated" is NOT authoritative. If the stream doesn't show the required tool calls (record updates via `mcp__ta__update`, file edits via Edit/Write, tests via Bash mage), the work didn't happen — re-dispatch or finish orchestrator-direct. Out-of-scope tool calls (anything outside the persona's `tools:` allowlist) are a discipline violation; surface those too.

This rule supersedes any agent's self-report and applies to every dispatch in every cascade phase. See memories [[orch-fabrication-self-check]] and [[dispatch-7b-fabrication]].

### Persona contract

- **Builders**: READ-ONLY on cascade records. Edit source code via Edit/Write/LSP; CANNOT `mcp__ta__update` cascade records. Orchestrator transitions state after dispatch returns.
- **QA roles**: READ-ONLY on cascade records. QA output is the verdict; orchestrator records findings via `mcp__ta__update`.
- **Planners + Closeout**: Have `mcp__ta__update` + `mcp__ta__create`. Planners author sub-planner + droplet records. Closeout proposes commit messages; orchestrator runs the actual commit.

### Editing personas

Personas are ta records under `claude_agents.agent` schema. **NEVER use `Edit` or `Write` on `.claude/agents/ta-*.md` directly** — update via `mcp__ta__update` on the agent record id.
## Build Qa Commit Loop

Per-drop lifecycle is canonical in `CASCADE_METHODOLOGY.md` (this repo, cp'd from tillsyn) + `ta/main/docs/cascade-methodology.md` (§ 4 QA Placement + § 5 Nesting Model + § 6 Failure Handling). This file does not duplicate the phase steps.

**Follow the methodology phases in order.** Plan → Plan-QA → Discuss + Cleanup → (loop until plan good) → Build (per droplet) → Build-QA (per planner-family close) → Verify → Closeout → next drop. No skipped phases.

**Code is NEVER committed without per-droplet build-QA twins passing.** Per-droplet QA twins auto-spawn via the `cascade.droplet.auto_spawn` schema rule (F23). Build-QA twins at planner-family close integrate the sub-tree.

**Hylla self-reingest is drop-end only**, post-`git push`. Only the orchestrator triggers `mcp__hylla__hylla_ingest`. Subagents never trigger reingest.

State transitions on cascade records flow via `mcp__ta__update`. The orchestrator does the transition after a builder/QA returns; builders and QA records are READ-ONLY on cascade records per the persona contract.

### Orchestrator-Driven Autonomy (LOAD-BEARING — per `CASCADE_METHODOLOGY.md` “Plan Down, Build Up”)

The orchestrator drives the cascade group to completion AUTONOMOUSLY. It does NOT ask the dev for permission per tick.

- **Descent gate (per branch, not per tree).** A plan node's plan-QA PAIR (proof ∥ falsification) must BOTH pass before that node launches its child planners OR its build droplets. This serializes only THAT branch's depth — sibling branches descend / build / QA fully in parallel. A plan-QA FAIL → wipe-and-replan that subtree.
- **`blocked_by` on a plan node gates its BUILDS, not its decomposition.** Decomposition is read-only design — a planner decomposes against a dependency's spec'd shape and marks its build droplets `blocked_by`; only the BUILDERS wait on the built symbol. So sibling sub-planners launch as soon as their parent's plan-QA is green, NOT after upstream leaves finish building.
- **Droplet-level QA = the automated `mage` gate (NOT LLM).** Per droplet: builder builds → `mage checkPkg` green → orch closes the auto-created build-QA twins against that gate + commits the droplet (no push). LLM proof/falsification QA runs at the planner / integration level (where integration risk lives), never per trivial droplet.
- **Auto-advance — drive to completion, don't ask per-tick.** plan-QA green → immediately launch children. All planning in a subtree green → immediately launch builders → mage-gate-close + build-QA → commit → advance descendants/ancestors (integration, ancestor re-QA). Loop until the cascade group is done. STOP and ask the dev ONLY for: (a) a genuine fork the spec / methodology / memory can't resolve, (b) a hard blocker, (c) a QA FAIL needing a design ruling, or (d) a destructive / outward action (`git push` / PR / Hylla ingest). **NEVER stop to ask “should I fire the next level / the builders” — that's always yes; just do it.** Per-tick “say go” check-ins are an anti-pattern (see memory [[dispatch-without-consent-on-routine]]).
- **QA twins are ALWAYS a parallel pair** (proof=built-in ∥ falsification=codex), dispatched together — never sequentially. Code-independent siblings (planners, builders, QA) all run concurrently. See “Coordination Model At A Glance” (per-branch parallelism) + “Drops And Droplets” (recurse-on-atomicity, no child cap).
## Branch Context Polyglot Foundation

## Branch Context Polyglot Foundation

This worktree is on the **`polyglot-foundation`** branch — the Hylla rebuild's working trunk. The rebuild is the only tree; Go source lives at worktree root (`cmd/`, `internal/`, `magefile.go`). The old tree was removed in DROP_6.5 (2026-05-18).

Cascade substrate: `.ta/cascade/` (ta records). Visual workflow viewer: `web/` (Astro/Solid). Multi-backend dispatcher: `bin/agent-dispatch.sh` + `.claude/agent-chains.sh`. Project-local personas: `.claude/agents/ta-*.md`.

**Post-PR worktree retirement (LOAD-BEARING).** When `polyglot-foundation` merges into `main` via its PR, BEFORE cleaning/removing the poly worktree from the system: hand-carry ALL machine-local / untracked config + state from the poly worktree into the `hylla/main` worktree. Tracked config (`.claude/settings.json`, `.mcp.json`) travels with the merge; local-only artifacts do NOT — local-scope MCP servers, machine auth, anything gitignored or `*.local.json` — so migrate those into `main` first or they are lost when the poly dir is deleted.
## Hylla Self-Ingest Baseline

Hylla ingests committed code as the primary evidence source for builder / QA / planner subagents. Post-DROP_6.5 collapse, there is one artifact for this branch.

- **Branch artifact**: `github.com/evanmschultz/hylla@polyglot-foundation` — ingested from the worktree root. Subagent queries about rebuild code use this artifact.
- **Reference artifact**: `github.com/evanmschultz/hylla@main` — ingested from the `main/` worktree. Subagent queries about prior design rationale or SPEC-cited current behavior use this artifact.
- **Orchestrator MUST pass the `artifact_ref` into every Hylla-using agent's spawn prompt (LOAD-BEARING).** Personas are GENERIC — they defer to "the project's pinned `artifact_ref` (see project CLAUDE.md)", and hermetic codex agents run with `project_doc_max_bytes=0` so CLAUDE.md is NOT auto-loaded for them. So when dispatching the Hylla-using roles — planning, plan-QA (proof + falsification), builder — the orchestrator states it explicitly in the spawn prompt: rebuild code → `github.com/evanmschultz/hylla@polyglot-foundation`; prior-design / SPEC-cited reference → `github.com/evanmschultz/hylla@main`. **Build-QA roles get NO Hylla — pass no ref.** Same orchestrator-passes-the-value discipline as the live-backend-URL rule for FE Playwright agents.
- **Ingest is drop-end only**, not per-droplet. Only the orchestrator triggers ingest. Always `enrichment_mode=full_enrichment`, never before `git push` + CI green. Subagents never trigger ingest.
- **Ingest invocation hint (branch artifact):** `hylla_ingest(source_url="https://github.com/evanmschultz/hylla.git", ref=<commit-hash>, branch="polyglot-foundation", artifact_id="github.com/evanmschultz/hylla", enrichment_mode="full_enrichment")`. Note: `ref` must be a commit hash; `main` / `polyglot-foundation` as a literal ref fails resolution (observed 2026-05-12; tracked in `HYLLA_FEEDBACK.md`).

### Code Understanding Rules

1. **All Go code**: use Hylla MCP (`hylla_search`, `hylla_node_full`, `hylla_search_keyword`, `hylla_refs_find`, `hylla_graph_nav`) as the primary source for committed-code understanding. If Hylla does not return the expected result on the first search, exhaust every Hylla search mode — vector (`hylla_search` with `search_types: ["vector"]`), keyword (`hylla_search_keyword`), graph-nav (`hylla_graph_nav`), refs (`hylla_refs_find`) — before falling back to `LSP`, `Read`, `Grep`, `Glob`. **Whenever a Hylla miss forces a fallback, the subagent must record the miss in its closing comment** under a `## Hylla Feedback` heading inside the drop's `BUILDER_WORKLOG.md`, `BUILDER_QA_PROOF.md`, or `BUILDER_QA_FALSIFICATION.md` so the orchestrator can aggregate it at drop end.
2. **Changed since last ingest**: use `git diff` for files touched after the last Hylla ingest. Hylla is stale for those files until reingest.
3. **Non-Go code** (markdown, TOML, YAML, magefile, SQL, etc.): use `Read`, `Grep`, `Glob`, `Bash` directly. Hylla doesn't cover non-Go files.
4. **External semantics**: Context7 + `go doc` + `LSP` for library and language questions the repo can't answer itself.
5. **`LSP` tool** (gopls-backed): symbol search, references, diagnostics, rename safety, definitions for live / uncommitted code. Auto-targets the active checkout. Subagents: use `LSP` rather than shelling out to `gopls` or scraping with `grep`/`rg`.

### Hylla Query Hygiene (current best practice)

Hylla currently misses some axes (notably bare library-name / import-name keyword queries). Live best practices:

- **Query by concept, not by library.** Don't first-try `"bubbletea"` / `"cobra"` / `"glamour"` as keyword queries — use `"TUI component model"` / `"CLI command registration"` / `"terminal markdown rendering"` instead.
- **One Hylla shot per axis, then fall back.** If the first call misses, switch search mode (vector → keyword → graph) **once**, then fall back to `LSP` / `Grep` / `Read`. Do not grind on the same call.
- **Skip Hylla entirely for**: package / import names (Grep), non-Go files (Read / Grep / Glob), files changed since last ingest (`git diff`), qualified-ident spot-checks where the file is already known (Read).
- **Narrow `fields` per intent.** Contract / interface doc → `fields=["docstring"]`; behavior block / exact code string → `fields=["content"]`; broad concept / cross-file theme → `fields=["summary"]`.
- **Graph-walk after any foothold.** Once any Hylla call returns a related node, pivot to `hylla_graph_nav` and `hylla_refs_find` to expand. Re-running keyword search rarely improves; graph walk almost always does.
- **Schema gotchas.** `hylla_search` (hybrid / vector) takes `field` (singular). `hylla_search_keyword` takes `fields` (plural). `artifact_ref` is `github.com/evanmschultz/hylla@polyglot-foundation` (rebuild) or `github.com/evanmschultz/hylla@main` (old-tree reference).
## Evidence Sources

In order:

1. **Hylla** — committed repo-local Go code.
2. **`git diff`** — uncommitted local deltas / files changed since last ingest.
3. **Context7 + `go doc` + `LSP`** — external / language / tooling semantics.

## Semi Formal Reasoning

For semantic, high-risk, or ambiguous work, render an explicit `# Section 0 — SEMI-FORMAL REASONING` block:

- **Premises** — what must be true.
- **Evidence** — grounded in Hylla / `git diff` / Context7 / `go doc` / `LSP` / ta records.
- **Trace or cases** — concrete paths through the code.
- **Conclusion** — the claim.
- **Unknowns** — what remains uncertain. Routed to the orchestrator (subagents return Unknowns in their final response; orchestrator surfaces to dev).

Short and inspectable. Full Section 0 spec lives in `~/.claude/output-styles/tillsyn-flow.md` § "Section 0 — SEMI-FORMAL REASONING (Pre-Body Block)" — 5 passes for orchestrators (Planner / Builder / QA Proof / QA Falsification / Convergence), 4 passes for subagents (Proposal / QA Proof / QA Falsification / Convergence).

**Section 0 stays in the orchestrator-facing response only** — never inside any cascade record's `description` / `implementation_notes_*` / `acceptance_criteria` / `completion_notes` / `transition_notes` fields, and never inside `CLAUDE.md` / `AGENTS.md` section bodies. The certificate is reasoning context for that turn, not durable substrate content.
## Qa Discipline

**No build droplet is `state: complete` without per-droplet QA passing.** Gate, not suggestion. Two asymmetric passes:

- **QA Proof** (`cascade.qa_proof` record, `role: qa-proof`) — evidence completeness, reasoning coherence, trace coverage. Asks: *does the evidence support the claim?*
- **QA Falsification** (`cascade.qa_falsification` record, `role: qa-falsification`) — counterexamples, alternate traces, hidden dependencies, contract mismatches, YAGNI pressure. Asks: *can I construct a case where this is wrong?*

Plan-QA and build-QA both run as parallel proof + falsification dispatches. Each QA record's `target_id` field points at the action item being verified/attacked. Verdict + findings land in the QA record's `implementation_notes_agent` / `completion_evidence` / `acceptance_criteria` fields via `mcp__ta__update` from the orchestrator after the QA dispatch returns.

**Audit retention is mechanism, not policy.** Every QA round is a distinct cascade record. Failed rounds keep `state: failed`; new rounds spawn as new records. `mcp__ta__search --scope cascade --match '{"role": "qa-proof"}'` enumerates all proof QA across the project.

**Planner-level LLM QA.** LLM QA fires at planner nodes (package level and above), never below droplet. A droplet that passes its package's automated gate (`mage checkPkg`) AND passes the planner-above's build-QA is complete. Failed descendants trigger ancestor re-QA per `cascade-methodology.md` § 7.

## Playwright is mandatory for UI work

**Standing rule [[qa-agents-always-run-playwright]]**: Playwright runs are required at every QA + verification gate that touches UI surfaces (`ui/` wails app, `web/templates_embed/`, any future browser-rendered surface).

- **`ta-fe-plan-qa-proof` + `ta-fe-plan-qa-falsification` + `ta-fe-build-qa-proof` + `ta-fe-build-qa-falsification`**: MUST run `pnpm test:e2e` (or the Playwright MCP browser tools at build-QA) on every plan-QA + build-QA pass touching FE artifacts. Verdict cannot be `pass` without a playwright run reported in the QA record.
- **`ta-go-{plan,build}-qa-{proof,falsification}`**: MUST run `pnpm test:e2e` when the Go change crosses the wails binding surface (`ui/main.go`, `ui/types.go`) or affects FE-readable data.
- **`ta-closeout`**: MUST verify playwright is part of build-QA evidence before marking a FE-touching drop complete.
- **Orchestrator**: runs playwright at milestone boundaries (e.g. wails milestone 1/2/3), when surfacing build state to dev, and any time a FE-touching change is committed. Milestone is NOT done if playwright fails.

**Orchestrator MUST pass the live-backend URL into FE agent spawn prompts (LOAD-BEARING).** FE personas are GENERIC — they never hardcode a port; they expect the orchestrator to provide the live-backend URL in the spawn prompt (the persona body says "the URL the orchestrator provides"). When dispatching ANY FE agent that drives Playwright (planning / plan-QA / build-QA / builder), the orchestrator MUST pass hylla's live-backend URL explicitly: **`http://localhost:34917`** — the Wails AssetServer via `mage uiDev`, with `window.go.main.App.*` IPC bindings. NEVER pass `http://localhost:4348` (the bare Astro standalone dev server — binding-less, silently produces false-PASS empty-state). For `web/` viewer work, pass the web binary's URL instead. This CLAUDE.md is the source of truth for hylla's endpoints; the sand + tillsyn docs reference this pattern and each project hardcodes its own endpoint here.

For tight builder iteration loops, `pnpm test:e2e --grep '<test-name>'` targets a single test (cost-aware). Full suite at QA gates + closeout only.

Persona `tools:` lines for FE QA must allow `Bash` (for `pnpm test:e2e`) + the Playwright MCP `browser_*` tools — update via `mcp__ta__update` on the agent record, NEVER Edit/Write the persona file directly.

**Live-backend rule (canonical methodology, Wails-first)**: `playwright.config.ts` `webServer.command` MUST start the real backend — `wails dev` (via `mage uiDev`) for `ui/` work; the project's web binary (e.g. `hylla web serve`) for `web/` work. NEVER `pnpm dev` standalone. Canonical hylla Wails Playwright target is `http://localhost:34917` (Wails AssetServer with `window.go.main.App.*` IPC bindings injected against the live Go backend). `http://localhost:4348` is the bare Astro standalone dev server WITHOUT bindings and silently produces false-PASS empty-state coverage. SolidJS `createResource` swallows thrown errors silently — QA personas MUST check `[role="alert"], [data-tone="error"]` element count beyond console.error. Rendering-engine fidelity caveat: Playwright bundled Chromium ≠ macOS WKWebView in production; layered defense = manual macOS visual-smoke post-build (no automated WKWebView driver exists for macOS as of late 2025). Full methodology + sources at `docs/wails-e2e-playwright-best-practices-2026-05-22.md`.
## Orchestrator Role Boundaries

**GIT IS ORCHESTRATOR-ONLY (HARD RULE).** The orchestrator (this parent session) is the SOLE actor that may run any history- or remote-mutating git command — `git commit`, `git push`, `git add` / staging, `git merge`, `git rebase`, `git reset`, `git checkout -b`, `git branch`, `git tag`, `git stash`, `git restore`. **NO subagent of any role (builder, planner, plan-QA, build-QA, closeout) may EVER commit, push, stage, or otherwise mutate git or the remote.** Subagents get **read-only git only** — `git diff`, `git status`, `git log`, `git show` — to inspect local state. This is unconditional and overrides any droplet/spawn instruction; an agent that believes its task needs a commit MUST stop and return control to the orchestrator with the reason.

- **Enforcement (both dispatch channels).** Personas carry unrestricted `Bash` (needed for mage / `go doc` / pnpm), and codex-exec roles run `--sandbox workspace-write` which ignores the persona allowlist — so the git-read-only rule is NOT a `tools:`-level hard gate. It is enforced four ways: (1) every persona body carries the read-only-git prohibition; (2) the orchestrator injects the read-only-git clause into EVERY spawn prompt (same orch-injects-the-value discipline as `artifact_ref` and the live-backend URL — hermetic codex agents do not auto-load CLAUDE.md, and Agent-tool subagents do not inherit it either); (3) the mandatory post-dispatch tool-call audit flags ANY agent git-mutation as a discipline violation and the orchestrator rejects/redoes that work; (4) the mechanical action gate below.

- **Mechanical action gate — `.claude/hooks/ta_action_gate.py` (PreToolUse).** Beyond the prompt-level rules, a PreToolUse hook MECHANICALLY confines a dispatched agent to an allowlist the orchestrator passes AT CALL TIME — enforced at the tool layer regardless of what the spawn prompt says. The orchestrator embeds, at the TOP of every scoped spawn prompt, a block:
  `<TA_ALLOWLIST>{"edit": ["/abs/file1", "/abs/file2"], "bash_deny": ["git commit", "git push", "git add", "git rebase", "git merge", "git reset", "git checkout", "git branch", "git tag", "git stash", "git restore", "mage install", "go get", "go mod"]}</TA_ALLOWLIST>`
  where `edit` is the EXACT 1-2 files this dispatch may edit (builders; `[]` for read-only roles → no edits at all) and `bash_deny` lists forbidden command patterns. The hook reads the block from the FIRST user message of the agent's OWN transcript (orchestrator-authored before the agent runs — the agent cannot forge or mutate it) and DENIES, with the reason fed back so the agent reports the contradiction, any Edit/Write/MultiEdit/NotebookEdit outside `edit` or any Bash matching `bash_deny`. **No block ⇒ ungated** (the orchestrator's own calls + un-scoped agents run free). Channel coverage: the hook fires for the built-in Agent tool AND `claude -p`; codex roles instead get `--sandbox read-only` (codex has NO per-file gate), so **per-file-editing builders stay on Claude**. Hooks load at session start → a restart activates hook/settings edits for the built-in path. Verdict-vs-prompt contradiction (allowlist=[A] + prompt says edit B / commit → gate denies + agent reports) is the canonical smoke test.

- **Orchestrator** (this parent Claude Code session) — plans, routes, dispatches, transitions cascade state, runs the final commit/push (the ONLY committer). **Never edits Go code.** May `mcp__ta__update` cascade records, ta-tracked markdown sections (CLAUDE.md, AGENTS.md via `agents_md.section`), and configuration files (`.mcp.json`, `.gitignore`, `.claude/settings.json`). Injects the `<TA_ALLOWLIST>` block into every scoped builder spawn prompt.
- **Builder subagent** (`ta-{go,fe}-builder`) — the ONLY role that edits source code, and ONLY the files in its dispatch `<TA_ALLOWLIST>.edit`. READ-ONLY on cascade records. **Read-only git.**
- **QA subagents** (`ta-{go,fe}-{plan,build}-qa-{proof,falsification}`) — gated to QA roles. Read, verify, return verdict text. READ-ONLY on cascade records. **Read-only git.**
- **Planner subagent** (`ta-{go,fe}-planning`) — emits `cascade.planner` + `cascade.droplet` children via `mcp__ta__create --items[]`. May spawn sub-planners (cascade recursion). Never edits source code. **Read-only git.**
- **Closeout subagent** (`ta-closeout`) — final coordinator before commit. Marks droplets complete via `mcp__ta__update`; proposes the commit message; the orchestrator runs the actual commit. **Read-only git — proposes, never commits.**
- **Dev / human** — approves design calls during plan-QA discussion phase, reviews build-QA findings.
## Project Structure

- `cmd/hylla/` — CLI entrypoint for the Hylla binary. All flag / route wiring here; dispatches into internal packages.
- `internal/` — implementation packages. Each subdirectory is one bounded domain (ports, adapters, core, etc.). Nothing here is a public API.
- `magefile.go` — canonical build/test automation at repo root.
- `docs/` — reference documentation.
- `worklogs/` — **gitignored**, legacy worklogs from before the cascade adoption. Read-only / archival.

## Tech Stack

**Dependency policy (load-bearing)**: Hylla uses the **absolute latest stable versions** of every library/dependency. No pinning to old versions as a workaround. If `latest` has a bug, fix the underlying conflict (upgrade siblings, find a better lib, file upstream issue) — never downgrade just to make the build pass. Applies to every `go.mod`, every `package.json`, every config that references a versioned dep. Audit before each new drop kicks off. `pnpm.overrides` / go.mod `replace` directives are reserved for security patches or forks, NOT "make latest work" downgrade hacks. See memory [[always-latest-libraries]] for full discipline.

**Go**:
- **Go 1.26+** (latest stable Go toolchain)
- **Docker** (required for `mage dev` and tests using `testcontainers-go`)
- **DGraph v25** with `dgo` client
- **`testcontainers-go`** for real-integration tests (no mocks)
- **TOML** config via `github.com/pelletier/go-toml/v2` (latest)
- **Mage** via `github.com/magefile/mage` (latest) — build automation
- **Wails v2** via `github.com/wailsapp/wails/v2` (latest) — desktop app shell at `ui/`
- **CLI framework**: `github.com/charmbracelet/fang` (latest) for ALL CLI command wiring — cobra root + subcommands wrapped via `fang.Execute(ctx, root, opts...)`. No direct `cobra.Command.Execute()` calls; no alternative CLI parsers.
- **CLI output rendering**: `github.com/evanmschultz/laslig` (latest) for ALL non-TUI CLI human-facing output — sections, notices, records, KV blocks, tables, panels, markdown, code blocks, log blocks, transient spinners. Three Policy surfaces: human terminal, plain text non-terminal, JSON machine-readable. No direct `fmt.Println` / `os.Stdout.Write` for human-facing output (only error fallbacks).
- **LLM abstraction**: `charm.land/fantasy` (latest) for ALL provider-agnostic LLM calls — chat, embeddings, streaming, structured-output, tool-calling. Hylla pins to dev's fork; canonical polyglot LLM abstraction layer. No direct OpenAI / Anthropic / Gemini SDK imports.
- **TUI**: Bubble Tea / Bubbles / Lip Gloss / Glamour / Iosevka (all latest).

**Frontend (wails ui/ app)**:
- **Astro** (latest) + **SolidJS** via `@astrojs/solid-js` (latest)
- **Playwright** `@playwright/test` (latest) for E2E
- **Vitest** (latest) for unit/integration
- **pnpm 10+** as package manager
- Output: `static` so wails `//go:embed`s the dist tree
- `@hylla/stil` design system (local file: dep at `../../../../stil/main`)
## Build Verification

Per-droplet verification (during build-QA, Phase 5 of WORKFLOW.md): builder runs `mage checkPkg <pkg>` for the touched Go package. Drop-end verification (after all droplets pass build-QA, Phase 6 of WORKFLOW.md): `mage check` from the primary worktree, then `git push`, then `gh run watch --exit-status` until CI green.

1. All relevant mage targets pass (discover via `mage -l`).
2. **NEVER run `go test`, `go build`, `go run`, `go vet`, or any raw `go` toolchain command.** Always `mage <target>`. If a mage target has a bug, fix the target — don't bypass. No exceptions, orchestrator or subagent.
3. **NEVER run `mage install`.** This is a **dev-only** target that promotes the built binary to `$GOBIN`. Orchestrator and every subagent (builder, QA, research, planning) must not invoke it under any circumstance. If a droplet description asks you to run `mage install`, stop and return control to the orchestrator — the dev runs this manually.
4. **`mage integration` is opt-in** — only run when the drop's scope explicitly touches live provider / MCP enrichment / config behavior, and only with dev approval. It is not part of the default verification path.
5. All build-QA rounds for every droplet have closed green.

Key targets: `mage build`, `mage check` (default — deterministic verification), `mage checkPkg <pkg>`, `mage fix` (gofumpt formatting), `mage dev`, `mage integration` (opt-in live), `mage ui:golden`, `mage ui:vhs`, `mage inspect`. Run `mage check` before push. Coverage below 70% is a hard failure — stop and fix coverage before continuing work.

## Go Development Rules

### Structure + Style

- **Hexagonal architecture, interface-first boundaries, dependency inversion** with injected deps.
- **Smallest concrete design.** No abstraction for hypothetical future variation.
- **TDD-first** where practical: Godoc → tests → implementation, with a 90% coverage goal (70% hard floor).
- **Idiomatic Go** — naming, package structure, import grouping (stdlib / third-party / local).
- **Godoc comments** on every top-level declaration and method, production and test. Explain *why*, not *how*.

### Errors

- **Wrap** with `fmt.Errorf("context: %w", err)`. Never flatten an error to a string when callers need to inspect.
- **Sentinels** / typed errors for expected conditions callers want to branch on.
- **Inspect** with `errors.Is` / `errors.As` — never string-match error messages.
- **Never swallow.** If you genuinely want to discard an error, assign to `_` with a one-line comment explaining why.

### Concurrency

- **Goroutines are bounded.** No unbounded fire-and-forget. Use an `errgroup` with a concurrency limit.
- **Every goroutine is context-cancellable.** Long-running loops check `ctx.Done()`.
- **Cleanup in `defer`.** File closers, mutex unlocks, cancel funcs — always on the line after the resource acquisition.
- **Directional channels** at API boundaries. Document what each mutex protects.
- **Race detector always on** in tests via mage targets.

### Tests

- Tests **co-located** as `*_test.go`. Naming: `TestFunc_State_Expected`.
- **Table-driven** for anything with input variants. Behavior-oriented assertions.
- **Always do integration tests with testcontainers** for adapters + end-to-end paths. **Mocks (FakeStorage / FakeAlgorithmRegistry / etc.) ONLY when absolutely best practice** — e.g. thin pass-through service-layer unit tests where the service is a 1-line delegate to a port, OR fast-feedback unit tests that complement (not replace) real integration tests. Adapters + DGraph-touching code paths ALWAYS use testcontainers per dev directive 2026-05-21.
- **Live LLM tests are opt-in** — use `mage integration` when provider/config/enrichment/MCP live behavior changed. Default verification path is `mage check`.
- **For UI inspection**, use `mage inspect`.
- **CLI help coverage** — every command path you touch must keep complete help through `h`, `help`, `-h`, and `--help`, with realistic examples and no runtime boot/log noise on help-only invocations.
- **Cross-surface alignment** — when CLI changes expose metadata or cost state, verify the matching TUI/graph-explorer and MCP surfaces stay aligned too.
- **No placeholder test files.** A `*_test.go` file must contain at least one `TestX` function. Empty / skeleton test files game the coverage gate (a tested package with zero test functions reports 0% coverage but technically passes Go's "package has tests" check). If you don't have a test yet, don't write the file.
- **CLI-subcommand test gate (polyglot-foundation branch).** When a future drop adds a real CLI subcommand to `cmd/hylla/` (anything beyond the help stub from DROP_3), it MUST add a co-located `*_test.go` for that subcommand. DROP_3's `cmd/hylla` testless carve-out applies only to the help stub itself; later drops do not inherit the carve-out. Falsification-QA on any CLI drop verifies a `cmd/hylla/<subcommand>_test.go` exists with at least one `TestX` function before clearing build-QA.

### Build Discipline

- Plain `mage <target>` from the worktree root. **No ad-hoc env overrides** (no `GOCACHE=...`, no workspace-local cache dirs like `.go-cache-*`).
- If a target is missing or broken, **add/fix the target** — never bypass with raw `go` commands.
- `mage checkPkg` accepts the relative directory form (`./internal/<pkg>`), NOT the full Go import path — builders/QA must use the relative form per the magefile's normalization.

### After Touching Go Code

- Run `mage check` before handoff at drop-end (Phase 6 of WORKFLOW.md). After pushing: `gh run watch --exit-status` until green.

### Dependencies

- **Orchestrator** may run `go get`, `go mod tidy`, `go mod verify` directly to add/update module dependencies. Always use `@latest` versions (per Hylla policy: latest stable for every dep).
- **Agents** (builders, QA, planners) NEVER run `go get` or any `go mod` mutation. If a builder needs a new dependency that's not in go.mod, the builder surfaces it via Hylla Feedback and the orchestrator runs the `go get`.
- **No checksum bypass flags** (`GOPROXY=direct`, `GOSUMDB=off`, `--no-verify`). Never weaken module verification.
- **`go mod tidy` removes any dep not imported in source** — don't pre-add deps speculatively. Only `go get` what current droplets actually import; defer e.g. testcontainers / errgroup additions until the droplets that import them land.

### Reference Lookups

- **Context7** before any code, after any test failure or error. If unavailable, record the fallback source in the closing comment.
- **`go doc` + `LSP`** for language / library questions Hylla can't answer.

### Markdown Authoring

- Drop dir mds are markdown-first. Use fenced code blocks for snippets, tables for structured data, headings per `workflow/drops/WORKFLOW.md`. No HTML.
## Fixture Repo Workflow

- Fixture repos live in **separate GitHub repositories** (e.g. `hylla-fixture-go`).
- Cloned into `.test-fixtures/` (gitignored) on demand by mage verification targets.
- Commit/push fixtures with ordinary `git -C .test-fixtures/<repo> ...` from the local checkout when needed.
- After fixture changes, run `mage check` to ensure the main repo still passes and fixtures are cleaned up.

## Skill and Slash Command Routing

| Command | When to Use |
|---|---|
| `/qa-proof` | Proof-oriented QA (used inside subagent definitions; orchestrator typically just spawns the agent) |
| `/qa-falsification` | Falsification-oriented QA (same) |
| `/select-checkout` | Confirm the active visible checkout |
| `/gopls-sync` | Verify gopls targets the active worktree |
| `semi-formal-reasoning` | Explicit reasoning certificate (Section 0 shape) |

## Git Commit Format

Conventional-commit: `type(scope): message`. All lowercase except proper nouns and acronyms (HTTP, CLI, JSON, TUI, MCP). Concise — describe what changed, not how.

**Subject-line only. No body. No bullet lists in the commit message.** The diff records what changed file-by-file; the subject line carries the human summary. Do not enumerate per-file changes in a body — that content belongs in the PR description or the drop's `CLOSEOUT.md`, not in `git log`.

Types: `feat`, `fix`, `refactor`, `chore`, `docs`, `test`, `ci`, `style`, `perf`, `build`.

Examples:
- `feat(<scope>): <short description>`
- `fix(<scope>): <what broke + the verb that fixed it>`
- `chore(deps): add <library>`
- `docs(drop-N): planner decompose into K droplets`
- `docs(drop-N): clear plan qa round K, route to planner`

No co-authored-by trailers. No period at end. No capitalized first word after the colon unless proper noun/acronym. Keep the subject under ~72 chars when possible — if it won't fit, the change is probably too bundled and should be two commits.

## Bare-Root and Worktree Discipline

Hylla uses a **bare-root + visible-worktree** layout:

- **Bare repo** at one level up — orchestration root. Not a coding checkout. Cross-worktree oversight only.
- **Primary worktree** `main/` (this directory) — real coding / building / testing / committing happens here.
- **Sibling lanes** like `<lane>/` may exist for parallel branch work.

Rules:

- **Always confirm `pwd` is the intended worktree** before edits, tests, commits, or LSP work.
- **If checkout context is unclear**, use `/select-checkout`.
- **gopls must target the active worktree.** After switching, creating, or retiring a checkout/lane, use `/gopls-sync`.
- **Worktree completion is consent-gated.** Before syncing `main`, merging into `main`, pushing, deleting a worktree, or deleting a branch, ask for explicit user approval in the current conversation. Without explicit consent, do **not** run `git fetch`, `git pull`, `git merge`, `git rebase`, `git push`, `git worktree remove`, `git branch -d/-D`, or remote branch deletion.
- **After consent**, complete worktree closeout in this order: sync local `main` with `origin/main`, verify branch/commit state, then remove the finished worktree and branch.

## Safety

- Never delete files or directories without explicit dev approval.
- Never run commands outside the project's worktree root.
- Never push to any remote without explicit request.
- **Keep secrets out of `.hylla/config.toml`.** Prefer env overrides.
- **Ensure Docker is running** before `mage dev` / `mage check` / `mage integration` — they rely on Docker / testcontainers.

## Recovery After Session Restart

Recovery is ta-substrate + git. Quick protocol:

1. `git status` — uncommitted work.
2. `git log --oneline -20` — recent commits.
3. `mcp__ta__list_sections --scope cascade --all` — every cascade record id in the project.
4. `mcp__ta__search --scope cascade --match '{"state": "in_progress"}' --all` — active records.
5. For each active drop: `mcp__ta__get` on the drop record + every child to determine cascade tree state.
6. For each `cascade.droplet` in_progress: read latest associated `cascade.qa_proof` + `cascade.qa_falsification` records to find next action (build round / QA round / discussion).

Memory files at `~/.claude/projects/<encoded-cwd>/memory/MEMORY.md` (auto-loaded) carry session-spanning context. Read them for standing rules + handoff state.

**ta MCP must be loaded** for full recovery. Confirm via ToolSearch query `select:mcp__ta__get`. If missing, check `.mcp.json` exists + `enabledMcpjsonServers: ["ta"]` is in `.claude/settings.json`, then restart Claude Code.
