# PLATFORM VISION — capture 2026-07-12 (discussion-gated)

> Dev trickle-in session 2026-07-12. Capture + research doc; NOTHING dispatches for build until
> dev GO. Numbering mirrors dev's (N.) items. Supersedes nothing yet — candidate spec-deltas
> flagged inline as **SPEC-Δ**.

## 1. Terax = FE base

- Repo: `github.com/crynta/terax-ai`, Apache-2.0, Tauri 2, FE = React 19 + TS (xterm.js 6,
  CodeMirror 6, Vercel AI SDK v6, Tailwind v4, shadcn/Radix, Zustand). Single Rust crate
  `terax`/`terax_lib` v0.8.5 under `src-tauri/`; not on crates.io; pure git-dep BLOCKED
  (tauri-build build.rs). Churn 122–293 commits/mo, bus-factor ~1.
- Dev stance: terax wholesale as base — terminal + theming kept verbatim; harness-agent side-panel
  wanted (direct agent-on-your-data chat, project-free OK); Hylla graph db = foundation UNDER it;
  our panes (graph/search/artifact) built ON TOP.
- **Tension (open ruling): React 19 (terax) vs locked SolidJS.** Orch rec: hard-fork terax as app
  base, adopt React 19 stack, supersede SolidJS decision — see discussion in session log.
- Apache-2.0 compliance on any fork/vendor: retain LICENSE, attribution, state changes (no NOTICE
  file upstream).
- **SPEC-Δ candidate**: FE stack section (Tauri v2 + SolidJS → Tauri v2 + React 19 terax fork).

## 2. Agent/LLM strategy — harnesses, not infrastructure

- IF terax lacks generic openai-compat endpoint support → we do NOT build one for thinking agents.
  Thinking/summary agents = existing harnesses (codex, claude code, omp). Embeddings = our own
  openai-compat adapter working vs ANY openai-compat endpoint, user-configured in FE.
- Harness config tuple (FE-customizable), dev's draft pattern — research + refine:
  `prefix | cmd | headless-cmd | args | api-info`
  (prefix = env/launcher e.g. omlx/ollama; cmd = codex/claude; headless-cmd = `-p`/`exec`/etc,
  user expected to know their harness; args; api info).
- Execution model: thinking agents run HEADLESS in `~tmp/`-style isolated dirs, each with own
  settings + own **lagom-based MCP servers** → gate-kept, context-limited, no parent MCP
  inheritance. Users burn their own subscriptions/API keys → zero Hylla-side LLM infra.
- Defaults built in: codex + claude-code subscription profiles; omp → OpenRouter w/ reasonable
  good open-source model. Ingestion = mid-tier cheaper model on subscription profiles. GDD agentic
  workflow defaults TBD. **EVERYTHING fully customizable.**
- Settings persistence: settings libsql db file — discuss whether more than one file needed (→ §4).

## 3. Prompts fully customizable

Per node TYPE × ACTION prompt templates (extends E1 ruling) editable from FE AND orch MCP;
persisted in settings location.

## 4. Separate persistence db file(s)

Settings + workflows + anything persisting across sessions / reusable = separate db file(s) from
corpus graph db. Open: one `settings.db` vs split (settings / workflows / prompt-templates);
research best practice.

## 5. Workflows + tillsyn absorbed into Hylla

- `../tillsyn/main` (multi-actor coordination runtime: role model, template child_rules, 3
  coordination surfaces, scoped auth) MERGES INTO hylla/main — no longer separate app consuming
  Hylla for GDD.
- Kanban-style agent work monitoring: agent honesty enforcement + worklog/oversight surface.
- Dynamic custom workflows: orch agent COMPOSES workflow (persistable for reuse, opt-in), system
  auto-triggers typed agents; orch monitors/guides/audits only. Model ≈ Claude Code Workflow tool
  / ultracode.
- Per-type agent definitions customizable + easily invocable.
- **Fusion (OpenRouter-fusion-style, but better)**: N agents answer; judge does NOT pick a winner —
  judge uses **bage** to decompose responses and COMPOSE an aggregate of only the best parts;
  gaps → judge fills or re-queries agents. Log per-agent used-percentage per workflow.
- End-of-workflow **audit agent**: reviews every agent's tool calls, fusion contribution %,
  classifies weaknesses (prompting issue vs model issue) → full report to orch. Feeds continual
  optimization.
- **HARD GOAL**: NO agent uses built-in read/edit/create file tools — hylla GDD (bage-based) tools
  ONLY, always. Enforced, not advisory.

## 6. Weighted graph — "brain" dynamics

Veracity/accuracy weights on nodes, edges, concept nodes; re-evaluatable. Downweight
retracted/refuted papers (and propagate). Reinforcement on use, decay/withering on disuse or
refutation; weights bias search ranking + traversal. **SPEC-Δ candidate** (touches §2 edge model,
§4 concept mapping, search).

## 7. Dev mode / prod mode

Two modes only. Dev mode = repo-cloners; switches db save locations, MCP wiring, etc. Best
practices (platform data dirs vs in-repo). **Q (research in flight): where do db files save
TODAY?**

## 8. NebulaGraph capability parity (flip-switch future)

NOT adding nebula now. Requirement NOW: storage trait/capability surface covers everything nebula
offers (graph + vector + …) so future adapter = switch-flip. Research capability matrix vs current
embedded-libsql surface.

## ROADMAP (plan-later, design-before-build)

9. **Drill-down ingestion**: customizable N layers down — code deps ingested (context + vuln
   surface), papers follow references N layers. Needs design phase before build.
10. **Sharding / multi-db files.** Q-future: embeddings + graph-nav indexing across shards.
    **Q-NOW (research in flight): how does indexing (FTS/vector/graph) work today?**
11. Nebula adapter.
12. Concept-mapping + weight refinement — continual.
13. Mobile app; rmux/tmux connectivity over ssh (tailscale).

## Open questions (dev + research)

- Repo separation of concerns: db | server | mcp | fe properly separated? Best Rust patterns,
  least code, small fast binary? (audit in flight)
- Terax openai-compat support present? (determines §2 branch)
- What is `omp` exactly + its headless invocation? (research in flight)
- Harness tuple shape final form; per-harness MCP config injection mechanics.
- One settings db vs several.
- SolidJS → React 19 ruling (§1 tension).

## RESEARCH FINDINGS (workflow `platform-vision-research`, 2026-07-12)

Full synthesis: session scratchpad; per-agent reports in workflow journal. Verdicts:

- **A tillsyn — PREMISE CORRECTION.** Tillsyn = PRE-BUILD: 0 LOC code, 23 doc files (Go impl
  reset 2026-06). Its design-of-record (RESTART/HANDOFF decisions 3+11) = SEPARATE Tauri app
  consuming hylla — merge into hylla/main = NEW decision superseding that + SPEC §1.1.20
  provider-not-harness. Nothing to absorb code-wise; design IP transfers regardless: workflow-graph
  MCP mutation tools, lagom gatekeeper (MintRecord/refire), PTY-daemon audit vantage (verify
  agent-claimed edits vs real hashes), fusion pipeline (panel→judge→bage-splice→attribution),
  workflows-as-directories. RESTART/PLAN_V0.1.0.md (502 ln) still unread.
- **B terax LLM surface (re-run, verified from code).** Terax SUPPORTS arbitrary user
  openai-compat endpoints: 13-provider registry (`src/modules/ai/config.ts:4-122`) + named
  `CustomEndpoint{id,name,baseURL,modelId,contextLimit}` list, per-endpoint keys in OS keychain
  (service `terax-ai`), all LLM HTTP proxied through Rust (`ai_http_stream` Tauri channel).
  openrouter/deepseek/mistral via createOpenAICompatible hard-coded baseURLs; lmstudio/mlx/ollama
  local defaults. **NO embeddings anywhere** (rg-verified) → we still build the embeddings
  openai-compat adapter (§2). Harness integration = (a) OSC-777 notify hooks written idempotently
  into ~/.claude ~/.codex ~/.gemini (agent.rs, tmp-file+rename, preserves foreign hooks) + PTY
  byte-scanner lifecycle detection; (b) claude auto-spawned INTERACTIVE in PTY tab (writes
  `claude\r`, waits TUI, bracketed-paste prompt) — NOT headless. Our headless tmp-dir isolated
  model = net-new, complementary; terax PTY detection/notify = reusable observability layer.
- **C harness matrix.** omp = omp.sh (Pi fork over can1357/oh-my-pi Rust core; CONFIRM vs oh-omp
  collision). Headless: `claude -p` / `codex exec` / `omp -p`. Isolation: Codex `CODEX_HOME` clean
  single-root (best); Claude `CLAUDE_CONFIG_DIR` undocumented + leaks local .claude (#3833), clean
  path = `--bare -p --settings --mcp-config` (bare skips OAuth → needs API key); omp OMP_PROFILE
  only, AUTO-INHERITS .claude/.codex MCP on first run = isolation hazard. Output: claude json /
  codex JSONL (broken w/ MCP active #15451) / omp text (flag unknown). **Tuple must grow 5→~10
  fields:** + env{}, cwd, config_dir + MCP-seed step, output_mode, timeout_ms; api-info →
  {auth_mode, key_env_var, base_url}. Claude+OpenRouter = unsupported/unknown.
- **D settings/data-dirs.** TODAY: single db `storage.db_path` default `.hylla/db.sqlite3`
  RELATIVE TO CWD (hylla-cli cmd/common.rs:29-31; env `HYLLA_STORAGE__DB_PATH`); writes land
  in-repo (dogfood.db 138MB). Tauri app = `open_in_memory()` — ZERO persistence. No
  settings/workflow/template persistence exists. REC: `app_data_dir()` fed INTO hylla-config
  (sole path authority); `hylla.db` corpus + separate `settings.db` (settings+workflows+templates,
  relational); dev/prod = `-dev` suffix via `cfg!(debug_assertions)` + `HYLLA_DATA_DIR` escape
  hatch (VS Code portable pattern).
- **E SoC + indexing.** 20 crates, ports/adapters clean; ONE leak: hylla-fe-api pins the storage adapter in
  prod deps (fix: move to devserver bin). Fat single bin, no [features] gating. Indexing TODAY:
  FTS5 + triggers HEAD-only; libsql native ANN w/ HARDCODED dim=8, embeddings table
  version-less; traversal = app-level batched BFS. as_of_version = node/edge streams ONLY.
  Sharding breaks all four → future cross-cutting redesign (roadmap §10), not adapter tweak.
- **F nebula — NO ACTION.** Trait already seam-proof (Option<VectorIndex> probe, opaque Cursor,
  adapter-blended search). Nebula community = v3.8.0, FTS needs external ES, zero native vector
  (vector/FTS = v5 ENTERPRISE-only), server-only cluster, nGQL no transactions, stale Rust
  clients. Hold one guard: no caller assumes libsql-FTS5/transaction semantics; tolerate
  vector-less adapters.
- **G fusion/judge.** OpenRouter Fusion = panel → temp-0 judge emits structured
  {consensus/conflicts/coverage-gaps/unique-insights/blind-spots} JSON BEFORE composing — adopt as
  backbone (fits findings+UNKNOWNS-never-verdict). Prior art: MoA, LLM-Blender
  PairRanker→GenFuser. **bage unit-level fusion (decompose→align by region-anchor→score
  per-unit→recompose→gap re-query) = genuine novelty, NO prior art → eval-gated research slice.**
  Contribution-% via xxHash64 region-anchor provenance. Audit agent: MAST 14-mode taxonomy.
  Guards: correlated-error majority, deceptive proposer, judge merge-hallucination.
- **H weighted graph — 3-layer split (rec).** (1) `veracity: f32` on NodeCore+Edge = durable
  external fact via apply() (free time-travel); sourced Crossref/Retraction-Watch primary,
  OpenAlex secondary (7.5% false-neg); KEEP orthogonal to existing confidence/confidence_tier
  (provenance trust ≠ truth status). (2) trust = derived TrustRank w/ negative seeds, incremental
  Monte-Carlo, side-table, NEVER via ChangeSet. (3) reinforcement/decay = NON-VERSIONED activation
  side-table updated by hylla-search out-of-band (per-read writes through apply() would explode
  history + break version monotonicity). Rerank = score·g(veracity)·h(trust)·r(activation) + UCB
  exploration bonus (anti rich-get-richer). Poisoning defense: veracity/trust from DOI-keyed
  external facts ONLY, never LLM/agent assertion. NOTE: code today = Edge.kind only —
  edge_family/relation_kind is ratified SPEC §2.10 not yet implemented; H's schema-delta lands on
  top of that unit.

## RULINGS (2026-07-12 session)

- **RATIFIED: React 19 terax hard-fork as app base; SolidJS dropped.** Snapshot at v0.8.5 tag,
  upstream remote for selective cherry-picks, no upstream-chasing. Terax fork = `app/`; hylla
  crates consumed by fork's src-tauri as path deps (sidesteps tauri-build git-dep blocker).
  Apache-2.0: LICENSE + attribution + changes statement.
- **RATIFIED: tillsyn MERGES as harness layer.** New hylla crates (workflow/harness/lagom
  gating/audit) on top of provider-pure core; SPEC §1.1.20 amended — provider invariant survives
  at the CORE crate boundary; supersedes tillsyn RESTART decisions 3+11.
- **RATIFIED: persistence = relational `settings.db`** (separate libsql file: settings + harness
  tuples + prompt templates + workflow definitions). Corpus `hylla.db` separate.
- **RATIFIED: omp = omp.sh** (Pi fork) — an EXAMPLE harness, not special; generic tuple covers
  any harness. Isolation wrapper must defeat its .claude/.codex MCP auto-inherit.
- **RATIFIED: fusion = BOTH paths, user-selectable** — OpenRouter-style naive backbone AND bage
  unit-level fusion; full customizability, lock-in nothing. Users can design their own
  fusion/judge compositions.
- **RATIFIED: workflow format = hybrid** — declarative typed DAG skeleton (serde JSON in
  settings.db, statically validated, FE-renderable, auto-triggers typed agents) + rquickjs
  (no-JIT QuickJS) sandboxed JS hooks for conditionals/dynamic fan-out/custom fusion-judge
  reducers; hooks capability-scoped to injected hylla ops only (no fs/net/env), ops/memory/timeout
  caps. RUSTSEC/GHSA sweep before docs/DEPENDENCIES.md pin. Fallbacks noted: deno_core (TS-first),
  wasmtime (guest-lang-agnostic).
- **RATIFIED: terax = vendor snapshot of v0.8.5 into `app/`** (LICENSE + attribution + changes
  statement; upstream = local git remote for selective cherry-picks; hard fork, no
  upstream-chasing). Current `app/` deletion APPROVED.
- **RATIFIED: weighted graph = layers 1+3 in MVP** (veracity+retraction ingest via apply();
  activation reinforce/decay + rerank); TrustRank propagation = eval-gated, per-model calibration
  before it biases traversal.
- **RATIFIED (bundle):** D data-dir rec (app_data_dir → hylla-config, hylla.db/settings.db split,
  `-dev` suffix, HYLLA_DATA_DIR, Tauri persistent) · harness tuple 10-field expansion · R8 fence
  ⟪HYLLA_DATA⟫ · R9 defer stands.
- Execution: `docs/MVP_EXECUTION_PLAN.md` (worktree lanes + waves). R2–R5 settle at Wave 0.
