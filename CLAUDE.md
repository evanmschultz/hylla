# Hylla — Project CLAUDE.md (Cascade Workflow, MD-Only)

This file lives in the **primary work checkout** at `/Users/evanschultz/Documents/Code/hylla/hylla/main/`. Real coding, building, testing, and committing happens here. **The dev launches work orchestrators from this directory.** Sessions launched from a bare-root one level up (if any) are **steward-style** orchestrators with cross-worktree scope, not feature work.

Hylla currently runs the cascade workflow with **plain Markdown files only** — no coordination runtime. Tillsyn is the upstream project that will eventually provide the runtime; while it is being built, hylla operates the same cascade discipline using an MD-only adopter pattern. **All operational references in this repo are local** — `WORKFLOW.md`, `_TEMPLATE/`, `AGENT_CASCADE_DESIGN.md`, etc. all live under this checkout.

## Coordination Model — At a Glance

Three documents own the coordination model; they do not duplicate each other:

- **`PLAN.md`** (this directory) — overarching drop tree (level_1 container drops + state + `blocked_by` + per-drop dir link). Updated *after* a drop closes or *after* a planner restructures the tree. Not edited mid-build.
- **`workflow/drops/WORKFLOW.md`** — canonical per-drop lifecycle (planner → plan-QA → discuss → revise → builder → build-QA → verify → closeout). Owns: drop directory shape, file lifecycles, phase order, the **Agent Spawn Contract** (preamble pasted into every subagent spawn), restart recovery.
- **`CLAUDE.md`** (this file) — orchestrator role boundaries, agent bindings, evidence sources, language quality rules, build discipline, commit format, safety. Does not own per-phase mechanics — those live in `workflow/drops/WORKFLOW.md`.

Per-drop work artifacts live under `workflow/drops/DROP_N_<NAME>/`. The directory is stamped from `workflow/drops/_TEMPLATE/` at Phase 1 start and persists through closeout. **Drops are git-tracked** — every QA round and every builder round stays in the tree forever (audit-trail integrity is load-bearing).

**Active aggregation files at project root** (the only two right now): `REFINEMENTS.md` (usage findings worth revisiting) and `HYLLA_FEEDBACK.md` (Hylla self-use ergonomic / search-quality issues — Hylla dogfoods itself). Drop closeout (Phase 7) appends to these. **Ledger and wiki rollups are deferred** — we are running lean while the cascade beds in; closeout writes only refinements + hylla feedback for now.

- **Read `PLAN.md` + `workflow/drops/WORKFLOW.md` at session start and after every compaction.** CLAUDE.md auto-loads; the other two do not — read them deliberately on the first turn after cold-start or compaction before substantive orchestration.
- **Do not use Claude Code's built-in `TaskCreate` / `TaskUpdate` / `TaskList` / `TaskGet` / `TaskStop` / `TaskOutput`.** They evaporate on compaction/restart. Decompose finer procedural granularity into atomic units inside the active drop's `PLAN.md` instead.
- **No new top-level markdown files for work tracking.** Per-drop dirs under `workflow/drops/` are the worklog substrate. The legacy `worklogs/` directory is gitignored and held only for archival reference — do not write new content there.
- **The legacy planning docs** (`LEGACY_PLAN.md` formerly `PLAN.md`, `AGILE_PLAN.md`, `ARCHITECTURE.md`, `COST_TRACKING_PLAN.md`, `roadmap.md`, `REFACTOR.md`, `FINDINGS.md`, etc.) are reference material from before the cascade adoption. They are **read-only** unless explicitly tasked otherwise. New planning lands in cascade drops.

## Drops and Droplets

- A **drop** is a container unit of work — one row in `PLAN.md`, one directory under `workflow/drops/`. Drops are declared in `PLAN.md` and refined in their own dir.
- A **droplet** is the cascade's atomic build unit — the smallest work a builder can finish in one shot. Target: one source file + its co-located test, a few blocks of change (~80 LOC net typical, ~200 LOC soft ceiling, ≤3 files). Droplets are **sub-package** — many droplets can target files in one Go package, and they serialize with explicit `blocked_by` because a Go package shares one compile.
- **Planner nodes** live at package level and above. **LLM QA** (plan-QA + build-QA) fires at package level and above. **Automated QA** (`mage checkPkg <pkg>` for per-package, `mage check` for repo-wide) runs at package level, once per package, covering every droplet that touched the package.
- Drops nest infinitely. A planner either decomposes a drop into sub-drops or emits droplets at the leaves. Planner-calls-planner is the cascade's recursion primitive.
- **Atomic-granularity rule:** a droplet is "atomic" when a single builder subagent can finish it cleanly, its acceptance criteria are yes/no-verifiable, and its `paths` / `packages` footprint is explicit. If a droplet is too large, **add more droplets inside its parent plan** rather than stretching one droplet.
- Ordering: parent-child nesting (a parent cannot close while any child is incomplete) + `blocked_by` for sibling and cross-node ordering. Each dir with >1 immediate child also carries a `_BLOCKERS.toml` ledger mirroring the `PLAN.md` `Blocked by:` bullets — see `workflow/drops/WORKFLOW.md` § "`_BLOCKERS.toml` — Sibling Blocker Ledger." No `depends_on` field.
- State: per-drop `state` in the drop dir's `PLAN.md` header (`planning` / `building` / `done` / `blocked`); per-droplet `state` in the Planner section's row (`todo` / `in_progress` / `done` / `blocked`); container-level `state` in the project-root `PLAN.md`.

Full per-drop lifecycle is in `workflow/drops/WORKFLOW.md`. Cascade concept source is `AGENT_CASCADE_DESIGN.md` (this directory).

## Orchestrator-as-Hub

The parent Claude Code session launched by the dev from this directory is always **the orchestrator**. Every other role (builder, qa-proof, qa-falsification, planning, research) is a subagent spawned via the `Agent` tool.

**CRITICAL: The orchestrator NEVER writes Go code.** The parent session must not use `Edit`, `Write`, or any other tool to modify `.go` source or test files. Every code change — every single one — goes through a builder subagent. Orchestrator reads code for planning/research and edits markdown only (this file, `PLAN.md`, drop dir mds, `REFINEMENTS.md`, `HYLLA_FEEDBACK.md`, agent `.md` files in `~/.claude/agents/`).

### Agent Bindings (Cascade Defaults)

Hylla is a Go project. Every spawn uses the `go-*` agent variants from `~/.claude/agents/`.

| Role | Agent | Model | Edits Source? |
|---|---|---|---|
| Planner | `go-planning-agent` | sonnet (opus at L1 if budget allows) | No |
| Plan QA Proof | `go-qa-proof-agent` | opus | No |
| Plan QA Falsification | `go-qa-falsification-agent` | opus | No |
| Builder | `go-builder-agent` | sonnet | **Yes** (only role that does) |
| Build QA Proof | `go-qa-proof-agent` | sonnet (opus if droplet is high-risk) | No |
| Build QA Falsification | `go-qa-falsification-agent` | sonnet (opus if droplet is high-risk) | No |
| Research | Claude's built-in `Explore` subagent | sonnet | No |
| Commit (later refinement) | `commit-message-agent` | haiku | No |

The agents are **global** (`~/.claude/agents/`) and some reference coordination-runtime tools (e.g. `till_*`, `capture_state`, `attention_item`, `handoff`, `capability_lease`, `auth_request`) that hylla does not use. **Every spawn from this project's orchestrator carries the override preamble from `workflow/drops/WORKFLOW.md` § "Agent Spawn Contract"** — single canonical source. Do not duplicate it here.

## Build-QA-Commit Loop

Per-drop lifecycle is canonical in `workflow/drops/WORKFLOW.md` (Phases 1–7: plan, plan-QA, discuss + cleanup, build, build-QA, verify, closeout). This file does not duplicate the phase steps.

**Follow WORKFLOW.md's phases in order, exactly as written. No skipped phases. No reordered phases. No shortcut paths.** If a phase looks redundant for a particular drop, return the question to the dev — do not unilaterally drop it.

**Code is NEVER committed or pushed without per-droplet QA passing first**, and **Hylla self-reingest is drop-end only** — both rules are enforced inside WORKFLOW.md's phases. Subagents never trigger reingest.

## Branch Context — polyglot-foundation

This worktree is on the **`polyglot-foundation`** branch. The rebuild lives under **`next/`** (see `next/README.md`). The old tree at branch root is **reference-only** — never imported by rebuild code. Rebuild work treats `next/` as the project root for path-relative reasoning; cascade workflow docs (`PLAN.md`, `CLAUDE.md`, `WORKFLOW.md`, `workflow/drops/`, `SPEC.md`) stay at worktree root, not inside `next/`.

## Hylla Self-Ingest Baseline

Hylla ingests committed code as the primary evidence source for builder / QA / planner subagents. The rebuild branch has **two artifacts in play** — one for the rebuild, one for the old tree as reference.

- **Rebuild artifact**: `github.com/evanmschultz/hylla-next@polyglot-foundation` — ingested from the `next/` subdirectory of this worktree (`source_dir` + `artifact_id` override on `hylla_ingest`). Subagent queries about rebuild code use this artifact.
- **Reference artifact**: `github.com/evanmschultz/hylla@main` — ingested from the `main/` worktree (the current tree). Subagent queries about the old surface, prior design rationale, or SPEC-cited current behavior use this artifact.
- **Ingest is drop-end only**, not per-droplet. Only the orchestrator triggers ingest. Always `enrichment_mode=full_enrichment`, never before `git push` + CI green. Subagents never trigger ingest.
- **Ingest invocation hint (rebuild artifact):** `hylla_ingest(source_url="https://github.com/evanmschultz/hylla.git", ref=<commit-hash>, branch="polyglot-foundation", artifact_id="github.com/evanmschultz/hylla-next", source_dir="next", enrichment_mode="full_enrichment")`. Note: `ref` must be a commit hash; `main` / `polyglot-foundation` as a literal ref fails resolution (observed 2026-05-12; tracked in `HYLLA_FEEDBACK.md`).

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
- **Schema gotchas.** `hylla_search` (hybrid / vector) takes `field` (singular). `hylla_search_keyword` takes `fields` (plural). `artifact_ref` is `github.com/evanmschultz/hylla@main`.

## Evidence Sources

In order:

1. **Hylla** — committed repo-local Go code.
2. **`git diff`** — uncommitted local deltas / files changed since last ingest.
3. **Context7 + `go doc` + `LSP`** — external / language / tooling semantics.

## Semi-Formal Reasoning

For semantic, high-risk, or ambiguous work:

- **Premises** — what must be true.
- **Evidence** — grounded in Hylla / `git diff` / Context7 / `go doc` / `LSP`.
- **Trace or cases** — concrete paths through the code.
- **Conclusion** — the claim.
- **Unknowns** — what remains uncertain. Routed to the orchestrator (subagents return Unknowns in their final response; orchestrator surfaces to dev).

Short and inspectable. Full Section 0 spec lives in `~/.claude/output-styles/tillsyn-flow.md` § "Section 0 — SEMI-FORMAL REASONING (Pre-Body Block)" — 5 passes for orchestrators (Planner / Builder / QA Proof / QA Falsification / Convergence), 4 passes for subagents (Proposal / QA Proof / QA Falsification / Convergence). The Agent Spawn Contract preamble (in WORKFLOW.md) requires Section 0 from every subagent — but Section 0 stays in the orchestrator-facing response **only**, never inside `PLAN.md` / `BUILDER_WORKLOG.md` / `BUILDER_QA_*.md` / `PLAN_QA_*.md` / `CLOSEOUT.md`.

## QA Discipline

**No build droplet is `done` without per-droplet QA passing.** This is a gate, not a suggestion. Two asymmetric passes, not duplicates:

- **QA Proof** — evidence completeness, reasoning coherence, trace coverage. Asks: *"does the evidence support the claim?"*
- **QA Falsification** — counterexamples, alternate traces, hidden dependencies, contract mismatches, YAGNI pressure. Asks: *"can I construct a case where this is wrong?"*

Plan-QA and build-QA both run as parallel proof + falsification spawns. Plan-QA writes round-suffixed files (`PLAN_QA_PROOF.md` for round 1, `PLAN_QA_PROOF_R2.md` for round 2, etc.; same pattern for falsification). Build-QA appends rounds to single durable files (`BUILDER_QA_PROOF.md`, `BUILDER_QA_FALSIFICATION.md`) using `## Droplet N.M — Round K` headings. **Never `git rm` QA files between rounds — every round stays in tree for audit.** Full file-lifecycle table in `workflow/drops/WORKFLOW.md`.

**Planner-level LLM QA.** LLM QA fires at planner nodes (package level and above), not below. A droplet that passes its package's automated gate AND passes the planner-above's build-QA is `done`. If a planner's descendants fail their gates, the planner is re-QA'd (ancestor re-QA — see `AGENT_CASCADE_DESIGN.md` § 7).

## Orchestrator Role Boundaries

- **Orchestrator** (this parent Claude Code session) — plans, routes, delegates, cleans up. **Never edits Go code.** May edit markdown docs (this file, `PLAN.md`, drop dir mds, `REFINEMENTS.md`, `HYLLA_FEEDBACK.md`, agent `.md` files in `~/.claude/agents/`).
- **Builder subagent** — the ONLY role that edits Go code. Spawned via the `Agent` tool with the spawn contract preamble + builder appendix.
- **QA subagents** (proof + falsification) — gated to QA roles. Read, verify, write to their own `*_QA_*.md` file, return verdict to orch, die. Never edit code.
- **Planner subagent** — fills the drop's `PLAN.md` Planner section (Phase 1) and revises it across plan-QA rounds (Phase 3). May spawn sub-planners (cascade recursion). Never edits code.
- **Dev / human** — approves design calls during plan-QA discussion (Phase 3), reviews build-QA findings (Phase 5).

## Project Structure

- `cmd/hylla/` — CLI entrypoint for the Hylla binary. All flag / route wiring here; dispatches into internal packages.
- `internal/` — implementation packages. Each subdirectory is one bounded domain (config, ingest, enrichment, graph, runtime, tui, etc.). Nothing here is a public API.
- `resources/` — example corpora / assets (`resources/arxiv/...`).
- `magefile.go` — canonical build/test automation at repo root.
- `docs/` — reference documentation.
- `worklogs/` — **gitignored**, legacy worklogs from before the cascade adoption. Read-only / archival.

## Tech Stack

- **Go 1.26+**
- **Docker** (required for `mage dev` and tests using `testcontainers-go`)
- **DGraph v25** with `dgo` client
- **`testcontainers-go`** for real-integration tests (no mocks)
- **TOML** config via `github.com/pelletier/go-toml/v2`
- **CLI framework**: `github.com/charmbracelet/fang` for ALL CLI command wiring — cobra root + subcommands wrapped via `fang.Execute(ctx, root, opts...)`. No direct `cobra.Command.Execute()` calls; no alternative CLI parsers (kong / urfave / huh / etc.).
- **CLI output rendering**: `github.com/evanmschultz/laslig` for ALL non-TUI CLI human-facing output — sections, notices, records, KV blocks, tables, panels, markdown, code blocks, log blocks, transient spinners. Three Policy surfaces: human terminal, plain text non-terminal, JSON machine-readable. Mage targets use laslig's `gotestout` specialist for `go test -json` rendering. **Anything CLI-output-related goes through laslig** — no direct `fmt.Println` / `os.Stdout.Write` for human-facing output (only error fallbacks).
- **LLM abstraction**: `charm.land/fantasy` for ALL provider-agnostic LLM calls — chat, embeddings, streaming, structured-output (`ObjectCall` + `ObjectResult[T any]`), tool-calling (`Agent` + `NewAgentTool[TInput any]`). Hylla pins to dev's fork; canonical polyglot LLM abstraction layer. No direct OpenAI / Anthropic / Gemini SDK imports; no langchaingo / openai-go / sashabaranov/go-openai. Builder Phase 4 verifies current API surface via Context7 before authoring code.
- **TUI**: Bubble Tea / Bubbles / Lip Gloss. TUI surfaces do NOT use laslig (TUI has its own rendering stack).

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
- **Real integrations via `testcontainers-go`** — no mocks. Fixture repos clone into `.test-fixtures/` (gitignored) on demand by mage targets.
- **Live LLM tests are opt-in** — use `mage integration` when provider/config/enrichment/MCP live behavior changed. Default verification path is `mage check`.
- **For UI inspection**, use `mage inspect`.
- **CLI help coverage** — every command path you touch must keep complete help through `h`, `help`, `-h`, and `--help`, with realistic examples and no runtime boot/log noise on help-only invocations.
- **Cross-surface alignment** — when CLI changes expose metadata or cost state, verify the matching TUI/graph-explorer and MCP surfaces stay aligned too.
- **No placeholder test files.** A `*_test.go` file must contain at least one `TestX` function. Empty / skeleton test files game the coverage gate (a tested package with zero test functions reports 0% coverage but technically passes Go's "package has tests" check). If you don't have a test yet, don't write the file.
- **CLI-subcommand test gate (polyglot-foundation branch).** When a future drop adds a real CLI subcommand to `next/cmd/hylla/` (anything beyond the help stub from DROP_3), it MUST add a co-located `*_test.go` for that subcommand. DROP_3's `cmd/hylla` testless carve-out applies only to the help stub itself; later drops do not inherit the carve-out. Falsification-QA on any CLI drop verifies a `next/cmd/hylla/<subcommand>_test.go` exists with at least one `TestX` function before clearing build-QA.

### Build Discipline

- Plain `mage <target>` from the worktree root. **No ad-hoc env overrides** (no `GOCACHE=...`, no workspace-local cache dirs like `.go-cache-*`).
- If a target is missing or broken, **add/fix the target** — never bypass with raw `go` commands.

### After Touching Go Code

- Run `mage check` before handoff at drop-end (Phase 6 of WORKFLOW.md). After pushing: `gh run watch --exit-status` until green.

### Dependencies

- Ask the dev to run `go get` / module updates in their own shell. **No checksum bypass flags** (`GOPROXY=direct`, `GOSUMDB=off`, `--no-verify`).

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

Filesystem + git, no coordination-runtime calls. Full procedure in `workflow/drops/WORKFLOW.md` § "Recovery After Restart". Quick form:

1. `git status` — uncommitted work.
2. `git log --oneline -20` — recent commits.
3. Read `PLAN.md` — container states.
4. List `workflow/drops/*/PLAN.md` headers — per-drop phase state.
5. Per active drop: presence of `PLAN_QA_*.md` = mid-plan-QA loop; absence + `BUILDER_WORKLOG.md` exists = mid-build; `CLOSEOUT.md` with `state: done` = drop closed.
6. Per active droplet: scan latest `## Droplet N.M — Round K` heading in `BUILDER_WORKLOG.md` + both `BUILDER_QA_*.md` to figure out next step.
