# Hylla — Project CLAUDE.md (ta cascade substrate)

Primary work checkout at `/Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/`. Real coding/building/testing/committing happens here; the dev launches orchestrators from this directory. Global rules (Section 0 reasoning, output style) live at `~/.claude/CLAUDE.md` — not duplicated here.

Hylla uses **ta** as the coordination substrate: cascade records as TOML under `.ta/cascade/`, edited via `mcp__ta__*`. Multi-backend dispatch via `bin/agent-dispatch.sh` + `.claude/agent-chains.sh`. Project-local personas at `.claude/agents/ta-*.md`. Visual workflow viewer at `web/templates_embed/` (Astro/Solid, port 4347).

## Coordination Model

- **Substrate:** `.ta/cascade/drops/drop_<N>/drop.toml` carries `cascade.drop` + nested `cascade.planner` / `cascade.droplet` / `cascade.qa_proof` / `cascade.qa_falsification` / `cascade.failure`. Schema in `.ta/schema.toml`. Read via `mcp__ta__get`/`search`/`list_sections`; write via `mcp__ta__create`/`update` (batch via `items[]`).
- **Cascade tracking uses `ta`, NEVER `tillsyn` MCP** — only the `tillsyn` repo has Tillsyn MCP wired.
- **Methodology canon (read, do not duplicate):** `CASCADE_METHODOLOGY.md` in this repo (cp'd from `tillsyn/main`). ta-side companions: `ta/main/docs/cascade-reference.md` (substrates, node-shape, benchmarking) + `ta/main/docs/agent-backend-routing.md` (dispatch). This file READS them.
- **All cascade work lands in ta records, not markdown.** `ta` records are the work-tracking source of truth. Built-in `TaskCreate`/`TaskUpdate` are fine for a subagent's granular sub-steps or tiny orch reminders — anything durable goes in a `ta` record (in-session task tools evaporate on compaction). Closed drops DROP_1–DROP_7 are preserved as `cascade.drop` records `state: complete`; git history is the immutable audit.
- **Read project state via ta MCP at session start + after every compaction.** CLAUDE.md auto-loads; ta records don't. First turn: `mcp__ta__list_sections --scope cascade --all` then `mcp__ta__get` on active drops.
- **Edit CLAUDE.md / AGENTS.md via ta**, never `Edit`/`Write`. Sections are `CLAUDE.<slug>` records (`agents_md.section` schema; `list_sections` shows `CLAUDE.section.<slug>`, get/update address as `CLAUDE.<slug>`). Batch via `mcp__ta__update --items[]`. If "index missing", run `ta index rebuild` once.

## Cascade Methodology — Plan Down, Build Up

Canonical contract: [`CASCADE_METHODOLOGY.md`](CASCADE_METHODOLOGY.md) (this repo, cp'd from tillsyn — the SOURCE). The recursive flow, captured here so it's never missed:

1. **PLAN DOWN, BUILD UP.** Plan top-down (a plan node decomposes into child plans + atomic build droplets); build bottom-up (atoms land first, integration/confluence nodes follow once inputs are green). Every plan node auto-gets a plan-QA pair (proof ∥ falsification).
2. **RECURSE ON ATOMICITY — NO CHILD CAP.** A **droplet** (`cascade.droplet`, the atomic build leaf) = **1-2 small code blocks incl. tests, ≤80 LOC, ≤3 files**. A *code block* = one new/changed top-level production symbol OR one cohesive same-purpose edit cluster (a new type + a new helper + a different-function rewrite = SEPARATE blocks). A droplet naming **≥3 distinct production symbols** (tests excluded), >80 LOC, or >3 files is OVER BUDGET → emit a `cascade.planner` sub-plan, never an oversize droplet (and never route to a stronger model). **Plan-QA-falsification MEASURES this per droplet and FAILS the plan on any over-budget droplet — never trusting the planner's label; on any amendment re-measures EVERY droplet.** "One coherent concern" is NOT a budget exception. Tree is multi-level + ASYMMETRIC (depth per-branch). Recursing typically yields ~3-4 droplets per leaf planner — a RESULT, not a cap.
3. **PER-BRANCH PARALLELISM.** Keep every unblocked node of every kind moving at once — sibling sub-planners, plan-QA pairs, builders, build-QA pairs that are code-independent all run concurrently (launch in a single message). QA twins ALWAYS dispatch as a parallel pair (proof=built-in ∥ falsification=codex). The only serializers are `blockers` (shared `paths`/`packages` or must-exist-first symbol) and per-node gates. A shared type/interface sits as a SHALLOW leaf with `blockers` from its deeper consumers.
4. **DESCENT GATE (per branch).** A plan node's plan-QA pair must BOTH PASS before it launches child planners OR build droplets — serializes only that branch's depth; siblings descend in parallel. Plan-QA FAIL → wipe-and-replan that subtree. `blockers` on a plan node gates its BUILDS, not its decomposition (sub-planners launch as soon as the parent's plan-QA is green).
5. **DROPLET-LEVEL QA = the automated `mage` gate (NOT LLM).** Per droplet: builder → `mage checkPkg <pkg>` green → orch closes the build-QA twins against that gate + commits (no push). **Droplets do NOT auto-spawn LLM QA twins** — per `CASCADE_METHODOLOGY.md § "Why No Droplet-Level LLM QA"`, LLM proof/falsification runs at the planner/integration level where integration risk lives. Build-QA twins fire at planner-family close.
6. **ORCH AUTO-ADVANCE.** Drive the cascade to completion; never ask per tick. plan-QA green → launch children; subtree planning green → launch builders → mage-gate-close + build-QA → commit → advance descendants/ancestors. STOP only for: (a) a genuine fork the spec/methodology/memory can't resolve, (b) a hard blocker, (c) a QA-FAIL needing a design ruling, (d) a destructive/outward action (`git push`/PR/Hylla ingest). Per-tick "say go" is an anti-pattern ([[dispatch-without-consent-on-routine]]).

**State machine:** `todo → in_progress → complete | failed`; `outcome: success | failure | blocked | empty`. Always `mcp__ta__update` transitions. Per-drop phase steps (Plan → Plan-QA → Discuss+Cleanup → loop → Build → Build-QA → Verify → Closeout) are canonical in `CASCADE_METHODOLOGY.md` (§4 QA Placement, §5 Nesting, §6 Failure) + `ta/main/docs/cascade-reference.md` — not duplicated here. No skipped phases.

## Orchestrator As Hub

The parent session is the **orchestrator**; every other role (builder, qa-proof, qa-falsification, planning, closeout) is a subagent. **The orchestrator NEVER writes Go code** — every `.go` change goes through a builder. Orch reads code for planning; writes only cascade records (`mcp__ta__update`), CLAUDE.md/AGENTS.md sections (`mcp__ta__update`), and config files (`.mcp.json`, `.gitignore`, `.claude/settings.json`, `.github/workflows/`).

### Dispatch channel split (CRITICAL — pick by the role's primary tier)

- **Channel 1 — `Agent` tool** for `claude-native` roles (haiku/sonnet/opus). `subagent_type=ta-<role>`; the persona's `tools:` frontmatter is the allowlist. Anthropic tokens.
- **Channel 2 — `bin/agent-dispatch.sh`** for `codex-exec` roles. Walks the fallback chain in `.claude/agent-chains.sh`. Dev's ChatGPT subscription.
- **DO NOT cross channels.** Agent-tool for a planning/qa-falsification role bypasses codex + burns Anthropic tokens; the .sh for a builder/qa-proof/closeout role adds dispatcher overhead with no upside.

The .sh + `.claude/agent-chains.sh` are maintained by the ta team. Orch does NOT edit them — sync from `ta/main/{.claude/agent-chains.sh,bin/agent-dispatch.sh}` on demand; surface logic issues via dev message.

### Agent Bindings — project-defined ONLY

Use the project-local `.claude/agents/ta-*.md` personas EXCLUSIVELY (never `~/.claude/agents/*`). Both `ta-go-*` and `ta-fe-*` exist; agent-chains.sh routes both families through per-axis chain functions.

| Role | Persona | Primary Tier | Dispatch Channel | Edits Source? |
|---|---|---|---|---|
| Planner | `ta-{go,fe}-planning` | codex-exec gpt-5.5 (effort=low) | `bin/agent-dispatch.sh` | No |
| Plan QA Proof | `ta-{go,fe}-plan-qa-proof` | claude-native opus | `Agent` tool | No |
| Plan QA Falsification | `ta-{go,fe}-plan-qa-falsification` | codex-exec gpt-5.5 (effort=high) | `bin/agent-dispatch.sh` | No |
| Builder | `ta-{go,fe}-builder` | claude-native haiku | `Agent` tool | **Yes** |
| Build QA Proof | `ta-{go,fe}-build-qa-proof` | claude-native sonnet | `Agent` tool | No |
| Build QA Falsification | `ta-{go,fe}-build-qa-falsification` | codex-exec gpt-5.5 (effort=low) | `bin/agent-dispatch.sh` | No |
| Closeout | `ta-closeout` | claude-native opus | `Agent` tool | No |

Full multi-backend explainer: `ta/main/docs/agent-backend-routing.md`.

- **`claude-native`** — Anthropic via the `Agent` tool on the Claude Code subscription, NEVER `claude -p` subprocess (retired 2026-05-21 to keep billing off `ANTHROPIC_API_KEY`). Primary for builder (haiku), plan-qa-proof + closeout (opus), build-qa-proof (sonnet); also the orch-managed equal-tier fallback (sonnet) when codex exhausts.
- **`codex-exec`** — `codex exec --ephemeral`, `gpt-5.5`, `--sandbox read-only` (codex roles non-editing), dev's ChatGPT subscription. Effort: planning + build-qa-falsif low, plan-qa-falsif high. On failure the dispatcher exits `[disp] CODEX_EXHAUSTED role=<role>` (stderr) → orch re-dispatches via `Agent` tool `model=sonnet` (opus only on repeated plan-qa-falsif failures — judgment call).
- **`ollama-local`** — REMOVED 2026-05-21 (30B VRAM/thermal pressure under concurrency); `dispatch_ollama` remains a config option, no default chain uses it.

Channel 1: `Agent(subagent_type="ta-go-builder", prompt="…")`. Channel 2: `echo "<prompt>" | ./bin/agent-dispatch.sh --role ta-go-planning --cwd "$(pwd)"` (`--prompt-file`/`--prompt`/`--dry-run` available). The persona `tools:` line IS the sandbox spec — both channels read it.

### Pre-dispatch persona allowlist check (MANDATORY, Agent-tool channel)

Before any `Agent` dispatch, audit the spawn prompt against the persona's `tools:` allowlist: enumerate every Bash/MCP/shell call asked for; `mcp__ta__get` the persona; if any missing, EITHER `mcp__ta__update` to add it BEFORE dispatching OR reformulate to allowlisted commands + verify orch-side. The `Agent` tool enforces the allowlist as a hard gate (out-of-list commands bubble to the dev, breaking [[dispatch-without-consent-on-routine]]). Codex-exec dispatches DON'T enforce it at exec time (broader sandbox), so the gap surfaces only on Agent-tool roles. See [[verify-persona-allowlist]].

### Tool-call audit after EVERY dispatch (MANDATORY)

Open the output, verify claims against the actual tool-call stream — claude-native: `tool_use` events in the JSON envelope; codex-exec: `mcp: <server>/<tool> (completed)` + shell invocations. Self-reported "verdict: pass" / "tool X succeeded" is NOT authoritative; if the stream doesn't show the required calls (record updates via `mcp__ta__update`, edits via Edit/Write, tests via Bash mage), the work didn't happen → re-dispatch or finish orch-direct. Flag out-of-scope tool calls. See [[orch-fabrication-self-check]], [[dispatch-7b-fabrication]].

### Persona contract

- **Builders:** edit source via Edit/Write/LSP, ONLY the files in their dispatch `<TA_ALLOWLIST>.edit`. READ-ONLY on cascade records (orch transitions state). **Read-only git.**
- **QA roles:** read, verify, return verdict. READ-ONLY on cascade records (orch records findings). **Read-only git.**
- **Planners + Closeout:** `mcp__ta__create`/`update`. Planners author sub-planner + droplet records; closeout proposes the commit message (orch runs the commit). **Read-only git.**
- **Editing personas:** ta records under `claude_agents.agent` — NEVER `Edit`/`Write` directly; `mcp__ta__update` on the agent record id.

## Orchestrator Role Boundaries

**GIT IS ORCHESTRATOR-ONLY (HARD RULE).** The orchestrator is the SOLE actor that may run any history/remote-mutating git command (`commit`, `push`, `add`/stage, `merge`, `rebase`, `reset`, `checkout -b`, `branch`, `tag`, `stash`, `restore`). NO subagent of any role may EVER mutate git or the remote — subagents get read-only git (`diff`/`status`/`log`/`show`). Unconditional; overrides any spawn instruction. An agent that thinks it needs a commit STOPS and returns control with the reason.

**Enforcement (both channels):** personas carry unrestricted `Bash` (mage/`go doc`/pnpm) and codex roles run a broader sandbox, so git-read-only is NOT a `tools:` gate. Four layers: (1) every persona body carries the prohibition; (2) orch injects the read-only-git clause into EVERY spawn prompt (same orch-injects-the-value discipline as `artifact_ref` + the live-backend URL — hermetic codex agents don't auto-load CLAUDE.md, Agent-tool subagents don't inherit it); (3) the post-dispatch tool-call audit flags any git mutation; (4) the mechanical action gate below.

**Mechanical action gate — `.claude/hooks/ta_action_gate.py` (PreToolUse).** Confines a dispatched agent to an allowlist the orch passes AT CALL TIME, at the tool layer regardless of the prompt. Orch embeds, at the TOP of every scoped spawn prompt:
`<TA_ALLOWLIST>{"edit": ["/abs/file1", "/abs/file2"], "bash_deny": ["git commit", "git push", "git add", "git rebase", "git merge", "git reset", "git checkout", "git branch", "git tag", "git stash", "git restore", "mage install", "go get", "go mod"]}</TA_ALLOWLIST>`
where `edit` is the EXACT 1-2 files this dispatch may edit (`[]` for read-only roles) and `bash_deny` lists forbidden patterns. The hook reads the block from the FIRST user message of the agent's OWN transcript (orch-authored, unforgeable) and DENIES any Edit/Write/MultiEdit/NotebookEdit outside `edit` or any Bash matching `bash_deny`, feeding the reason back so the agent reports the contradiction. **No block ⇒ ungated** (orch's own calls + un-scoped agents run free). Fires for the `Agent` tool + `claude -p`; codex roles instead get `--sandbox read-only` (no per-file gate) — so **per-file-editing builders stay on Claude**. Restart activates hook/settings edits.

Roles: **Orchestrator** plans/routes/dispatches/transitions state/runs the final commit (sole committer); never edits Go; may `mcp__ta__update` records + ta-tracked MD sections + config files; injects `<TA_ALLOWLIST>` into every scoped builder spawn. **Builder** = only role that edits source (only its `edit` files), read-only records + git. **QA** = verdict only, read-only records + git. **Planner** = emits `cascade.planner`+`cascade.droplet` via `--items[]`, may spawn sub-planners, never edits source, read-only git. **Closeout** = marks droplets complete, proposes commit message, read-only git. **Dev** approves design calls in plan-QA discussion + reviews build-QA findings.

## Hylla Self-Ingest Baseline

Hylla ingests committed code as the primary evidence source for builder/QA/planner subagents.

- **Branch artifact:** `github.com/evanmschultz/hylla@polyglot-foundation` (ingested from worktree root) — rebuild-code queries.
- **Reference artifact:** `github.com/evanmschultz/hylla@main` — prior-design / SPEC-cited current behavior.
- **Orch MUST pass the `artifact_ref` into every Hylla-using spawn prompt (LOAD-BEARING).** Personas are GENERIC (they defer to "the project's pinned `artifact_ref`") and hermetic codex agents run `project_doc_max_bytes=0` (no CLAUDE.md auto-load). So when dispatching Hylla-using roles (planning, plan-QA proof+falsif, builder), state it: rebuild → `@polyglot-foundation`; reference → `@main`. **Build-QA roles get NO Hylla — pass no ref.**
- **Ingest is drop-end only**, post-`git push` + CI green, `enrichment_mode=full_enrichment`, orch-only. Subagents never ingest. Invocation: `hylla_ingest(source_url="https://github.com/evanmschultz/hylla.git", ref=<commit-hash>, branch="polyglot-foundation", artifact_id="github.com/evanmschultz/hylla", enrichment_mode="full_enrichment")`. `ref` must be a commit hash (a literal branch name fails resolution).

### Code understanding rules

1. **All Go code:** Hylla MCP (`hylla_search`/`hylla_node_full`/`hylla_search_keyword`/`hylla_refs_find`/`hylla_graph_nav`) as primary for committed code. Exhaust every Hylla mode (vector → keyword → graph-nav → refs) before falling back to `LSP`/`Read`/`Grep`/`Glob`. Any Hylla miss forcing a fallback → record it under `## Hylla Feedback` in the closing comment so orch aggregates at drop-end.
2. **Changed since last ingest:** `git diff` (Hylla is stale for those files).
3. **Non-Go** (markdown, TOML, YAML, magefile, SQL): `Read`/`Grep`/`Glob`/`Bash` — Hylla is Go-only.
4. **External semantics:** Context7 + `go doc` + `LSP`.
5. **`LSP`** (gopls): symbol search, refs, diagnostics, rename safety, live/uncommitted defs. Subagents use `LSP`, not raw `gopls`/`grep`.

**Query hygiene:** query by concept not library (`"TUI component model"`, not `"bubbletea"`); one Hylla shot per axis then fall back; skip Hylla for package/import names + non-Go + changed-since-ingest + known-file spot-checks; narrow `fields` per intent (`docstring` for contracts, `content` for exact code, `summary` for concepts); graph-walk (`hylla_graph_nav`/`hylla_refs_find`) after any foothold. Schema: `hylla_search` takes `field` (singular); `hylla_search_keyword` takes `fields` (plural).

## Evidence Sources

In order: (1) **Hylla** — committed repo-local Go; (2) **`git diff`** — uncommitted / changed-since-ingest; (3) **Context7 + `go doc` + `LSP`** — external/language/tooling semantics.

## Semi-Formal Reasoning

For semantic/high-risk/ambiguous work, render an explicit `# Section 0 — SEMI-FORMAL REASONING` block (Premises / Evidence / Trace or cases / Conclusion / Unknowns). Full spec: `~/.claude/output-styles/tillsyn-flow.md` § "Section 0" — 5 passes for orchestrators (Planner / Builder / QA Proof / QA Falsification / Convergence), 4 for subagents (Proposal / QA Proof / QA Falsification / Convergence). **Section 0 stays in the orchestrator-facing response ONLY** — never inside any cascade record field (`description`/`implementation_notes_*`/`acceptance_criteria`/`completion_notes`/`transition_notes`) or CLAUDE.md/AGENTS.md body.

## QA Discipline

No build droplet is `state: complete` without per-droplet QA passing (gate, not suggestion). Two asymmetric passes, always a parallel pair:

- **QA Proof** (`cascade.qa_proof`, `role: qa-proof`) — evidence completeness, reasoning coherence, trace coverage. *Does the evidence support the claim?*
- **QA Falsification** (`cascade.qa_falsification`, `role: qa-falsification`) — counterexamples, alternate traces, hidden deps, contract mismatches, YAGNI. *Can I construct a case where this is wrong?*

Each QA record's `target_id` points at the item verified/attacked; verdict + findings land in its fields via `mcp__ta__update` from the orch after the QA dispatch returns. Audit retention is mechanism: every QA round is a distinct record; failed rounds keep `state: failed`, new rounds spawn new records. LLM QA fires at planner nodes (package level and above), never below droplet; a droplet passing its package gate (`mage checkPkg`) + the planner-above's build-QA is complete. Failed descendants trigger ancestor re-QA per `CASCADE_METHODOLOGY.md § Blocker-Failure Re-QA`.

## Playwright is Mandatory for UI Work

**Standing rule [[qa-agents-always-run-playwright]]:** Playwright runs are required at every QA + verification gate touching UI surfaces (`ui/` wails app, `web/templates_embed/`, any browser-rendered surface).

- **`ta-fe-{plan,build}-qa-{proof,falsification}`:** MUST run `pnpm test:e2e` (or the Playwright MCP browser tools at build-QA) on every QA pass touching FE artifacts. Verdict cannot be `pass` without a Playwright run in the QA record.
- **`ta-go-{plan,build}-qa-{proof,falsification}`:** MUST run `pnpm test:e2e` when the Go change crosses the wails binding surface (`ui/main.go`, `ui/types.go`) or affects FE-readable data.
- **`ta-closeout`:** verify Playwright is in build-QA evidence before marking a FE-touching drop complete.
- **Orchestrator:** runs Playwright at milestone boundaries, when surfacing build state to dev, and whenever a FE-touching change is committed. Milestone is NOT done if Playwright fails.

**Orch MUST pass the live-backend URL into FE agent spawn prompts (LOAD-BEARING).** FE personas are GENERIC — they never hardcode a port; they expect the orch to provide the URL ("the URL the orchestrator provides"). For ANY FE agent driving Playwright (planning / plan-QA / build-QA / builder), pass hylla's live-backend URL explicitly: **`http://localhost:34917`** — the Wails AssetServer via `mage uiDev`, with `window.go.main.App.*` IPC bindings. NEVER `http://localhost:4348` (bare Astro standalone — binding-less, silently produces false-PASS empty-state). For `web/` viewer work, pass the web binary's URL.

**Live-backend rule (Wails-first):** `playwright.config.ts` `webServer.command` MUST start the real backend — `wails dev` (via `mage uiDev`) for `ui/`; the web binary for `web/`. NEVER `pnpm dev` standalone. SolidJS `createResource` swallows thrown errors — QA personas MUST check `[role="alert"], [data-tone="error"]` element count beyond `console.error`. Caveat: Playwright Chromium ≠ macOS WKWebView; layered defense = manual macOS visual-smoke post-build. FE QA persona `tools:` must allow `Bash` (`pnpm test:e2e`) + Playwright MCP `browser_*` (via `mcp__ta__update`, never Edit/Write the persona). Tight loops: `pnpm test:e2e --grep '<test-name>'`; full suite at QA gates + closeout. Full methodology: `docs/wails-e2e-playwright-best-practices-2026-05-22.md`.

## Project Structure

- `cmd/hylla/` — CLI entrypoint; flag/route wiring, dispatches into internal packages.
- `internal/` — implementation packages, one bounded domain per subdir (ports, adapters, core). No public API.
- `magefile.go` — canonical build/test automation at repo root.
- `docs/` — reference documentation.
- `web/` — Astro/Solid cascade viewer. `ui/` — Wails app.
- `worklogs/` — **gitignored** legacy worklogs (read-only archival).

## Tech Stack

**Dependency policy (load-bearing):** Hylla uses the **absolute latest stable versions** of every dependency. No pinning to old versions as a workaround — if `latest` has a bug, fix the underlying conflict (upgrade siblings, better lib, upstream issue), never downgrade. Applies to every `go.mod`/`package.json`/config. Audit before each drop. `pnpm.overrides`/go.mod `replace` are for security patches or forks, NOT "make latest work" hacks. See [[always-latest-libraries]].

**Go:** Go 1.26+ · Docker (for `mage dev` + testcontainers) · DGraph v25 + `dgo` · `testcontainers-go` (real integration, no mocks) · TOML `github.com/pelletier/go-toml/v2` · Mage · Wails v2 (`ui/`) · CLI `github.com/charmbracelet/fang` (cobra root wrapped via `fang.Execute`; no direct `cobra.Execute()`) · CLI output `github.com/evanmschultz/laslig` (no direct `fmt.Println` for human output) · LLM `charm.land/fantasy` (dev's fork; no direct provider SDK imports) · TUI Bubble Tea / Bubbles / Lip Gloss / Glamour / Iosevka.

**Frontend (wails `ui/`):** Astro + SolidJS (`@astrojs/solid-js`) · Playwright `@playwright/test` · Vitest · pnpm 10+ · output `static` (wails `//go:embed`) · `@hylla/stil` design system (local `file:` dep at `../../../../stil/main`).

## Build Verification

Per-droplet (build-QA): builder runs `mage checkPkg <pkg>` for the touched package. Drop-end: `mage check` from the primary worktree → `git push` → `gh run watch --exit-status` until CI green.

1. All relevant mage targets pass (`mage -l`).
2. **NEVER raw `go test`/`build`/`run`/`vet` or any raw `go` toolchain.** Always `mage <target>`; fix a buggy target, don't bypass. No exceptions, orch or subagent.
3. **NEVER `mage install`** — dev-only ($GOBIN promotion). If a droplet asks for it, stop + return control.
4. **`mage integration` is opt-in** — only when the drop touches live provider/MCP/config behavior, with dev approval.
5. All build-QA rounds closed green.

Key targets: `mage build` · `check` (default, deterministic) · `checkPkg <pkg>` (relative dir form `./internal/<pkg>`, NOT import path) · `fix` (gofumpt) · `dev` · `integration` (opt-in) · `ui:golden` · `ui:vhs` · `inspect`. Run `mage check` before push. Coverage < 70% is a hard failure.

## Go Development Rules

- **Structure/style:** hexagonal, interface-first, dependency inversion; smallest concrete design (no speculative abstraction); TDD-first where practical (Godoc → tests → impl, 90% goal / 70% floor); idiomatic Go (naming, package structure, stdlib/third-party/local import grouping); Godoc on every top-level decl + method, explaining *why*.
- **Errors:** wrap with `fmt.Errorf("…: %w", err)`; sentinels/typed errors for branchable conditions; inspect with `errors.Is`/`As` (never string-match); never swallow (assign `_` with a why-comment if discarding).
- **Concurrency:** bounded goroutines (`errgroup` with a limit, no unbounded fire-and-forget); every goroutine `ctx.Done()`-cancellable; cleanup in `defer`; directional channels at boundaries; race detector always on via mage.
- **Tests:** co-located `*_test.go`, `TestFunc_State_Expected`, table-driven. **Adapters + DGraph-touching paths ALWAYS use testcontainers** (no mocks); mocks ONLY for thin pass-through service units or fast-feedback complements. Live-LLM tests opt-in (`mage integration`). No placeholder test files (≥1 `TestX` per file). Any real `cmd/hylla/` subcommand beyond the DROP_3 help stub MUST add a co-located `*_test.go` with ≥1 `TestX` (falsification-QA verifies). Keep CLI help coverage (`h`/`help`/`-h`/`--help`) on touched paths; verify TUI/graph-explorer + MCP surfaces stay aligned on CLI metadata changes.
- **Build discipline:** plain `mage <target>` from worktree root; no ad-hoc env overrides (`GOCACHE`, `.go-cache-*`). Missing/broken target → add/fix it, never bypass.
- **Dependencies:** orch may run `go get`/`go mod tidy`/`verify` directly (always `@latest`); agents NEVER run `go get`/`go mod` (surface via Hylla Feedback). No checksum bypass (`GOPROXY=direct`, `GOSUMDB=off`, `--no-verify`). Don't pre-add deps speculatively.
- **Reference lookups:** Context7 before any code + after any test failure; `go doc` + `LSP` for language/library questions Hylla can't answer.

## Fixture Repo Workflow

Fixture repos live in separate GitHub repos (e.g. `hylla-fixture-go`), cloned into `.test-fixtures/` (gitignored) on demand by mage targets. Commit/push fixtures via `git -C .test-fixtures/<repo> …` from the local checkout. After fixture changes, `mage check` to confirm the main repo passes + fixtures clean up.

## Skill and Slash Command Routing

| Command | When |
|---|---|
| `/qa-proof` / `/qa-falsification` | proof / falsification QA (inside subagent defs; orch typically just spawns) |
| `/select-checkout` | confirm the active visible checkout |
| `/gopls-sync` | verify gopls targets the active worktree |
| `semi-formal-reasoning` | explicit Section 0 certificate |

## Git Commit Format

Conventional-commit `type(scope): message`. All lowercase except proper nouns/acronyms (HTTP, CLI, JSON, TUI, MCP). **Subject-line only — no body, no bullet lists, no co-authored-by trailers, no trailing period.** Per-file detail belongs in the PR description / drop CLOSEOUT, not `git log`. Types: `feat`, `fix`, `refactor`, `chore`, `docs`, `test`, `ci`, `style`, `perf`, `build`. Keep under ~72 chars — if it won't fit, the change is too bundled (split it).

## Bare-Root and Worktree Discipline

Bare-root + visible-worktree layout: bare repo one level up (orchestration root, not a checkout); primary worktree `main/` (real work); sibling lanes for parallel branches.

- **Always confirm `pwd`** is the intended worktree before edits/tests/commits/LSP. If unclear, `/select-checkout`.
- **gopls targets the active worktree** — after switching/creating/retiring a checkout, `/gopls-sync`.
- **Worktree completion is consent-gated.** Before syncing `main`, merging, pushing, or deleting a worktree/branch, ask for explicit user approval in the current conversation — no `git fetch`/`pull`/`merge`/`rebase`/`push`/`worktree remove`/`branch -d/-D`/remote-delete without it. After consent: sync local `main` with `origin/main`, verify branch/commit state, then remove the finished worktree + branch.
- **Post-PR worktree retirement (LOAD-BEARING):** when `polyglot-foundation` merges into `main`, BEFORE removing the poly worktree, hand-carry ALL machine-local/untracked config + state into the `hylla/main` worktree. Tracked config (`.claude/settings.json`, `.mcp.json`) travels with the merge; local-only artifacts (local-scope MCP servers, machine auth, gitignored / `*.local.json`) do NOT — migrate them first or they're lost.

## Safety

- Never delete files/directories without explicit dev approval.
- Never run commands outside the project's worktree root.
- Never push to any remote without explicit request.
- Keep secrets out of `.hylla/config.toml` — prefer env overrides.
- Ensure Docker is running before `mage dev`/`check`/`integration` (testcontainers).

## Recovery After Session Restart

1. `git status` — uncommitted work. 2. `git log --oneline -20` — recent commits. 3. `mcp__ta__list_sections --scope cascade --all`. 4. `mcp__ta__search --scope cascade --match '{"state": "in_progress"}' --all`. 5. For each active drop: `mcp__ta__get` the drop + children for tree state. 6. For each in_progress `cascade.droplet`: read latest `cascade.qa_proof` + `cascade.qa_falsification` to find next action.

Memory at `~/.claude/projects/<encoded-cwd>/memory/MEMORY.md` (auto-loaded) carries standing rules + handoff state. **ta MCP must be loaded** — confirm via ToolSearch `select:mcp__ta__get`; if missing, check `.mcp.json` + `enabledMcpjsonServers: ["ta"]` in `.claude/settings.json`, then restart.
