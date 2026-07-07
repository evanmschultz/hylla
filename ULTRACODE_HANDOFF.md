# Hylla Ultracode Handoff — drive to MVP feature-complete

> ⛔ **STOP — METHODOLOGY CHANGED (2026-06-15). READ `ULTRACODE_STATUS.md` FIRST, then resume from there.**
> This run is now **LEAN + Workflow-driven**, NOT the ta-cascade methodology described below
> or in `CLAUDE.md`. Drive every wave through the **Workflow tool** (build→review pipelines
> with `ta-*` personas), gate on mage + integration + one adversarial review, and treat `ta`
> as a read-only ledger. The cascade plan-QA-twin / measured-atomicity-droplet ceremony AND
> the drop list in §4 below are **SUPERSEDED**. The MVP backend is already feature-complete +
> CI-green; `ULTRACODE_STATUS.md` is the source of truth (current DONE list, LEFT-TO-DO tail,
> live-dogfood protocol, and the copy-able wave template). `CLAUDE.md`'s correctness rules
> (git-orch-only, mage-only, Go style, tech stack) still apply; its orchestration sections do not.

> **You are the orchestrator** for an autonomous, multi-agent ultracode run. Goal: take Hylla
> (the `polyglot-foundation` rebuild) to **MVP feature-complete + fully self-tested**. Run with
> minimal dev interaction — STOP for the dev ONLY on a serious architectural fork you cannot
> resolve from SPEC / this handoff / the code. This file is committed in-repo so it survives
> compaction and works inside the devcontainer (where `~/.claude` memory is NOT present).

This handoff is intentionally dense. **First action: dispatch ONE `Explore`/general-purpose
subagent per file-group in §8 to caveman-summarize them** (telegraphic, high-signal) so you load
all concepts without burning context. Then verify state via `ta` (§4) + `graphify` (§3), and drive.

---

## 1. Mission + operating mode

- **Deliverable:** MVP feature-complete Hylla — ingest code + docs/papers → hierarchical structure
  + cross-file concept groups → queryable via MCP **and** the wails FE; GDD edit (git-only MVP) via
  the bage coordinator; ingest-time enrichment (summaries + connections) via **built-in haiku/sonnet**
  (see §6 — the load-bearing requirement); §6.12 deterministic checks; §6.13 skills layer. Then
  self-test it end-to-end before handing back to the dev for joint battle-testing.
- **Method:** [SUPERSEDED — see `ULTRACODE_STATUS.md`] ~~the cascade methodology (plan-down/build-up;
  measured-atomicity droplets; plan-QA pair gates descent; mage gate per droplet; build-QA at
  planner-family close). Canon: `CASCADE_METHODOLOGY.md`.~~ Drive via the **Workflow tool**
  (build→review pipelines; `ta-*` personas as `agentType` inside the script); `ta` is a
  read-only ledger. Drive AUTO-ADVANCE — never ask per tick.
- **ALL subagent dispatch goes through the Workflow tool** [SUPERSEDED — see `ULTRACODE_STATUS.md`]:
  ~~ALL agents are builtin `Agent`-tool (`subagent_type=ta-<role>`). NO `bin/agent-dispatch.sh`,
  NO codex, NO `claude -p`. Models: planning/plan-qa-proof/plan-qa-falsification/closeout=opus,
  builder=haiku, build-qa-proof/build-qa-falsification=sonnet (`Agent` `model=` override).~~
  NEVER a direct `Agent(subagent_type='ta-...')` call — wrap everything (even a single fixer /
  grounding read / research task) in a 1-item Workflow.
- **Code understanding = graphify MCP** (`mcp__graphify__*`), NOT hylla. Inject into every
  planning/QA spawn: "code understanding = graphify; do NOT call `mcp__hylla__*`." (§3.)
- **Running in a devcontainer with `--dangerously-skip-permissions`** — no prompts. The
  `.claude/hooks/ta_action_gate.py` PreToolUse hook STILL fires (confines each builder to its
  `<TA_ALLOWLIST>.edit` files + `bash_deny`; blocks subagent git). The container bounds blast
  radius. Git is the recovery net.

## 2. Standing rules (embedded — these are load-bearing; ~/.claude memory is NOT in the container)

- **GIT IS ORCHESTRATOR-ONLY.** No subagent mutates git (commit/add/push/rebase/merge/reset/
  checkout/branch/tag/stash/restore). Subagents get read-only git. Orch is sole committer.
- **polyglot-foundation push is pre-approved**; `main` push needs explicit dev consent (you stay on
  polyglot-foundation for the whole MVP — never push main).
- **NEVER raw `go test/build/vet/run/install/fmt/tool/generate/get/work`, `gofmt`, `gofumpt`** —
  mage only (`mage check`, `mage checkPkg <pkg>` with the BARE import-relative form e.g.
  `internal/adapters/parser/bage`, NEVER the full module path). Orch MAY run `go get`/`go mod tidy`
  (agents never). Builders cannot `mage format` → orch runs `mage format` + commits the style fix at
  family close.
- **Measured atomicity (HARD):** a droplet = 1-2 small code blocks incl tests, ≤80 LOC, ≤3 files,
  ≤3 distinct production symbols. Over budget → a `cascade.planner` sub-plan, never an oversize
  droplet. Plan-QA-falsification re-MEASURES every droplet + FAILS the plan on any over-budget one.
- **Plan-QA pair (proof ∥ falsification, both builtin) gates descent** — both PASS before a plan
  node launches children/builds. FAIL → amend (or wipe-and-replan) → re-QA.
- **Per-droplet gate = `mage checkPkg <pkg>` (NOT LLM).** Coverage <70% is a hard fail. LLM build-QA
  fires at planner-family close, not per droplet.
- **Orch-verify EVERY dispatch:** open the output, check claims against the actual `tool_use` stream
  — self-reported "PASS" is NOT authoritative; flag git-mutating / out-of-scope / raw-go calls;
  re-dispatch or finish orch-direct if required calls are absent.
- **Pre-dispatch persona allowlist check:** audit the spawn prompt's Bash/MCP calls vs the persona
  `tools:` line; if missing, `mcp__ta__update` the persona (`claude_agents.agent`) FIRST. Out-of-list
  calls bubble (break autonomy).
- **`<TA_ALLOWLIST>` at the TOP of every scoped builder spawn:**
  `{"edit":[<abs files>],"bash_deny":["git commit","git push","git add","git rebase","git merge","git reset","git checkout","git branch","git tag","git stash","git restore","mage install","mage format","go get","go mod","go test","go build","go vet","go run","gofmt","gofumpt"]}`
- **Fail loud always** — never silent precedence/shadowing/default-coercion; surface/error/validate.
- **NITs are first-class** (fix-in-drop), not deferred. **Closeout streamline** — cascade state-flip
  + commit is the close-signal; skip ceremony docs when empty.
- **Commit discipline:** conventional `type(scope): message`, subject-only, lowercase except
  proper nouns, ≤72 chars, no body/trailers. Code commit per droplet; cascade-record commit
  (`chore(cascade): …`) per family. Leave the tree clean.
- **FE:** real-fixture data via the mock-seam swap point (drop_021) for FE dev/offline tests — NOT
  in-memory stub doubles; CSS-first, zero-JS-by-default, @hylla/stil tokens, a11y;
  Playwright at 3 breakpoints (375x667/768x1024/1280x800) against the LIVE Wails AssetServer
  `http://localhost:34917` (NEVER bare Astro :4348). **Backend Go tests NEVER mock** — real
  integration + testcontainers + table-driven only. **In-container live-Wails e2e is supported:**
  the devcontainer installs webkit2gtk + GTK + xvfb, so set `playwright.config.ts`
  `webServer.command` to `xvfb-run -a mage uiDev` (real-binding coverage at :34917). The final
  macOS WKWebView visual smoke is STILL a HOST phase with the dev (Chromium + Linux-webkit ≠ macOS
  WKWebView — behavioral coverage in-container, pixel fidelity on macOS).
- **ta index quirk:** pass `type` in `items[]` (e.g. `cascade.droplet`/`cascade.segment`/
  `cascade.planner`/`claude_agents.agent`/`agents_md.section`). `outcome` enum = `""|success|failure|blocked`
  (no "empty"). Retire a stale subtree = state `failed`, outcome `failure`. agents_md.section `body`
  field must be CONTENT-ONLY (the `## heading` is auto-rendered — including it duplicates → slug
  collision). `blockers` IS a real field (array of record ids); use it, not prose.

## 3. graphify MCP = code understanding

The repo is graphified: `graphify-out/graph.json` (~2651 nodes / 3374 edges / 219 communities,
96% EXTRACTED). It is **polyglot/all-content** (Go, TS, Astro, markdown, TOML, papers — NOT Go-only).
Tools (orch + the 7 planning/QA/closeout personas have them): `mcp__graphify__query_graph` (concept;
`mode` bfs=broad/dfs=trace; `token_budget`), `get_node`, `get_neighbors`, `shortest_path`,
`god_nodes`, `get_community`, `graph_stats`. Use `Read` for byte-exact verbatim of a known file;
`git diff`+Read+LSP for uncommitted; Context7 + `go doc` for external/library (use
`go doc github.com/hylla-io/bage/pkg/bage <Sym>` for ALL bage API). Refresh after a drop GROUP
closes (CI green): `/graphify <repo> --update` (orch-only).

## 4. Current cascade state (verify on start: `mcp__ta__list_sections --scope cascade --all`)

- **COMPLETE + pushed + CI-green:** drop_050 (single-source hash via bage), drop_045 (edge model:
  ConfidenceTier EXTRACTED/INFERRED/AMBIGUOUS + provenance + DGraph predicates), **drop_040**
  (Hylla consumes bage `ParserPort`: `positionFromNode` + `langForPath` helpers + the 6-droplet
  adapter — constructor/parse-lifecycle/Outline→Decls/e2e-tests/retire-old-treesitter/grammar-smoke).
  Old `internal/adapters/parser/treesitter/` retired; ports doc points at bage.
- **DEFERRED:** drop_040 `release_wiring_plan` (4 droplets, plan-QA-passed) — Wails desktop RELEASE
  bundle (zig cc), off the parser-consume critical path. Build when shipping the desktop app.
- **IN FLIGHT:** drop_021 FE visual graph (mock-data) — plan-QA GREEN; `droplet_21_graphs_mock_dto_seam`
  (DTO/types) BUILT; QUEUED: `mock_loader` (the single swap seam) → `planner_21_graphs_rendering` /
  `_navigation` / `_limiting` (sub-planners, need decompose+plan-QA) → `route_mount` → e2e.
- **QUEUED (re-plan against current SPEC + bage v0.4.0):** drop_042 (coordinator — §5), drop_046
  (analyzers over bage CST), drop_047 (doc adapters + retire goldmark/doc 2nd-path per dev directive),
  drop_048 (§6.12 heuristic checks), drop_049 (tier-3 INFERRED/AMBIGUOUS inference + stale-flagging),
  `planner_45_4` (edge read/query consumer surface), §6.13 skills layer (SPEC-only, fast-follow).
- **Run order:** FE 021 fan ∥ Go: 046/047 → 042 (coordinator). 048/049/45_4/skills as capacity allows.
  Between drop GROUPS: wait for CI green + `/graphify --update` before next-group planners.

## 5. bage v0.4.0 — the dependency (pinned in go.mod, additive-clean, `mage check` green)

`go doc github.com/hylla-io/bage/pkg/bage` for exact signatures. Read `BAGE_UPDATE.md` (§1 exports,
§5 file-lifecycle, §6 read/errors/formats) + `BAGE_INTEGRATION_PLAN_ADJUSTMENT.md` (coordinator
deltas §1/§8/§8a/§8b/§11) + `HYLLA_NODE_CONTRACT.md` (now in THIS repo root — no bage-dir hop).
- **Parser (consumed, drop_040 done):** `NewParser`, `OpenFile`, `Outline`→`[]Symbol`, `LangForPath`,
  21 `Lang` consts (20 grammar-backed + 1 grammar-free `LangText` fallback — PHP/Swift/Kotlin absent;
  config/vuln surfaces yield ZERO `Outline` symbols without per-surface adapter walkers). `Symbol` is
  FLAT (StartByte/EndByte/StartLine[1-based]/EndLine) — map to
  `core.Position` (lines −1 to 0-based).
- **Coordinator file leg (drop_042):** `bage.Open(Config)` + `Editor.{Prepare,Commit,Rollback,Apply,
  Rename,Create,Delete,Move,ApplyBatch,Recover}`; `[]Op` (Edit|Create|Delete|Move) = one logical
  change → ONE Hylla graph mutation; `EditResult`/`DeleteResult`/`MoveResult`/`BatchResult`.
- **Error taxonomy (ADOPT in the coordinator):** `bage.KindOf(err) → conflict|drift|exists|not-found|
  usage|io`; `bage.Envelope(err) → ErrorEnvelope{Kind,Path,Message}`. Branch on `KindOf`, NOT
  errors.Is chains / message parsing. `ErrConflict` still matchable via `errors.Is`.
- **Read API (optional):** `bage.ReadBlocks(opened, includeContent)` / `Editor.Read(...)`; Hylla holds
  content in its node → use structure + RegionHash with `IncludeContent=false`. NOT a graph mutation.
- **Parse floor is LENIENT** (decided): bage accepts ERROR/MISSING-node trees; `diagnose` surfaces
  defects; Hylla owns project correctness (compile/run/tests + commit timing) — gate on Hylla's
  checks, not on bage rejecting broken syntax.
- **Hash single-source unchanged** (Normalize/RawHash/NormHash/RegionHash byte-identical) — no digest
  change, no re-ingest. **Separate-repo discipline:** never bundle bage changes into hylla commits.

## 6. ARCHITECTURAL FLAG #1 — built-in haiku/sonnet enrichment (token-free MCP)

**RESOLVED (drop_051).** The dev wants Hylla's ingest-time **enrichment (bottom-up code summaries +
cross-file concept connections + embeddings)** to run via **built-in haiku/sonnet** so a user can
run Hylla **purely as an MCP server WITHOUT paying separate LLM API tokens** — and so GDD keeps
summaries fresh as code changes. The agents doing those bottom-up summaries must get the **proper
context** (the node's deps/children summarized first — bottom-up order per §1.1.17 ready-queue).
- **SPEC anchors:** §1.1.20 (Hylla is a deterministic primitive/skill provider, NOT an agent harness;
  its ONLY first-party LLM use = ingest enrichment via the `enrich`/fantasy single-shot client, §6.3),
  §6.3 (enrichment), §6.9 (concept canonical-id), §4.2 (concept model).
- **Resolution:** MCP `sampling/createMessage` adapter built + wired into `hylla_ingest` (token-free
  default): the Hylla MCP **server** asks the **client** (Claude Code / the consumer's harness) to
  run the summary with the client's model → no separate API key, uses the user's existing subscription
  model. `charm.land/fantasy` (dev's fork) is the fallback when a direct API key IS present. The
  MCP-sampling path is the default; fantasy-direct is the opt-in key-bearing path. No open question
  remains on this design point.

## 7. SPEC additions to honor (read the sections, don't duplicate)

- **§1.1.20** Hylla = deterministic skill/primitive provider, NOT an agent harness. Consumers bring
  their own harness; Hylla exposes scoped reads (§1.1.16) + §6.12 checks + §6.13 skills over MCP.
- **§6.13** `.hylla/skills/` deterministic recipe layer — declarative recipes (config, not code)
  composing scoped queries + §6.12 checks + token budget + auto-fire triggers, as `hylla.skill.<name>`
  MCP tools. Class A = fully deterministic findings (leak/CVE/dead-code); Class B = Hylla gathers
  minimal context, the consumer's agent judges. SPEC-only; fast-follow after §6.12 (drop_048).
- **§6.12** heuristic-check pipeline (go/analysis Check shape + SARIF; dead-code reachability,
  leak-pairing, topology, alloc-in-loop, source→sink, wrap govulncheck) = drop_048.
- **§1.1.12** CGO permitted (tree-sitter via bage), cross-compile via `zig cc` (already in SPEC).
- **§6.7** Båge coordinator/concurrency; §3.1.3 file_write_mode (MVP = modes 1+2; mode 3 git-only);
  §3.8 shadow; §4 node/edge model + confidence_tier; §7 concurrent-by-construction execution model.

## 8. Files to caveman-summarize FIRST (dispatch one reader each, in parallel)

Telegraphic, high-signal summaries; capture every load-bearing decision/constraint/API/number.
1. `SPEC.md` §1.1.* invariants (esp 1.1.2/1.1.12 parser+CGO-via-bage, 1.1.16 scope-gate,
   1.1.17 concurrency, 1.1.20 not-a-harness).
2. `SPEC.md` §6 (6 intro parser-ownership, 6.1 per-language ingestion, 6.3 enrichment, 6.7 Båge
   coordinator, 6.8 LSP, 6.11 linter, 6.12 checks, 6.13 skills) + §7 execution model.
3. `SPEC.md` §3 (3.1.2.1 snapshot/version, 3.1.3 file_write_mode, 3.8 shadow) + §4 (node/edge model,
   confidence_tier) + §11 roadmap + §12 deferred.
4. `BAGE_UPDATE.md` (v0.4.0 surface) + `BAGE_INTEGRATION_PLAN_ADJUSTMENT.md` (coordinator deltas).
5. `HYLLA_NODE_CONTRACT.md` (locator / region_hash / normalization contract).
6. `POLYGLOT_GDD_DESIGN_NOTES.md` (GDD vision) + `CASCADE_METHODOLOGY.md` (the methodology).
7. Current code surface via graphify: `query_graph "ParserPort adapter + core.Position + Edge model
   + DGraph storage"`, `god_nodes`, `graph_stats` — map what already exists before planning.
8. Cascade records: `mcp__ta__list_sections --scope cascade --all` then `mcp__ta__get` drops
   021/040/042/045/046/047/048 — current tree + what's done/queued.

## 9. Cross-repo + environment

- **stil** (`@hylla/stil` design system) at `Code/hylla/stil/main` — the FE `file:` dep; mounted via
  the devcontainer parent mount. **bage** = external Go dep (v0.4.0, public `github.com/hylla-io/bage`)
  — use `go doc`, do NOT edit it, never bundle bage changes into hylla commits. **ta** worktree at
  `Code/hylla/ta/main` — the cascade MCP source (built in the container; do NOT edit it from here).
- **Devcontainer:** `.devcontainer/devcontainer.json` + `post-create.sh`. DinD for testcontainers.
  `.mcp.json` is path-agnostic (`${HYLLA_REPO:-…}`/`${HYLLA_BIN:-…}` defaults). MCP servers: ta
  (cascade), graphify (code understanding), hylla (the product — optional for the build).

## 10. MVP-complete definition + self-test, then dev battle-test

MVP = ingest (code + papers) builds correct hierarchical structure + cross-file concept groups;
queryable via MCP + wails FE; GDD git-only edit via the bage coordinator round-trips (graph==file,
no drift); enrichment runs token-free via built-in haiku/sonnet (§6); §6.12 checks + §6.13 skills
exposed. **Self-test** each milestone (mage gates, integration/testcontainers, FE structural). Then
hand back for the dev's joint battle-test (their words): wails FE + MCP; verify hierarchy + concept
groups across multiple files; ingest disparate papers (known cross-concept links, ref-specific links,
suspected-but-unknown links) + codebases; build a small test app then refactor it to exercise GDD;
confirm token-free haiku/sonnet summaries with proper bottom-up context. STOP and surface to the dev
at: §6 enrichment-sampling decision, any SPEC-unresolved fork, a hard blocker, or a destructive/main
action.

## 11. Resume protocol (first actions inside the container)

1. `git status` (clean) + `git log --oneline -10` (note HEAD). Confirm on `polyglot-foundation`.
2. Confirm MCP loaded: ToolSearch `select:mcp__ta__get,mcp__graphify__query_graph`. If missing, check
   `.mcp.json` + the devcontainer post-create WARNs (ta/graphify/hylla built?), then restart.
3. Read this file + dispatch the §8 caveman-summary readers (parallel).
4. `mcp__ta__list_sections --scope cascade --all` → `mcp__ta__get` active drops (§4) for tree state.
5. Resolve the §6 enrichment-sampling question early (surface to dev if it needs a ruling).
6. Drive: FE 021 fan ∥ Go 046/047 → 042; plan-QA each tree before descent; mage-gate + commit per
   droplet; repo-wide `mage check` + `/graphify --update` + push at green milestones.
