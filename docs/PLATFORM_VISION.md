# PLATFORM VISION — capture 2026-07-12 — RULINGS RATIFIED; execution live per docs/MVP_EXECUTION_PLAN.md

> Ratified rulings doc of record. Capture sections (§1–§8) = historical context; RULINGS
> sections = authoritative. Superseded tillsyn RESTART decisions 3+11 + the SolidJS ruling.
> Numbering mirrors dev's (N.) items.

## 1. Terax = FE base

- Repo: `github.com/crynta/terax-ai`, Apache-2.0, Tauri 2, FE = React 19 + TS (xterm.js 6,
  CodeMirror 6, Vercel AI SDK v6, Tailwind v4, shadcn/Radix, Zustand). Single Rust crate
  `terax`/`terax_lib` v0.8.5 under `src-tauri/`; not on crates.io; pure git-dep BLOCKED
  (tauri-build build.rs). Churn 122–293 commits/mo, bus-factor ~1.
- Dev stance: terax wholesale as base — terminal + theming kept verbatim; harness-agent side-panel
  wanted (direct agent-on-your-data chat, project-free OK); Hylla graph db = foundation UNDER it;
  our panes (graph/search/artifact) built ON TOP.
- RESOLVED (see RULINGS): React 19 (terax) vs locked SolidJS — hard-fork terax as app base,
  React 19 stack adopted, SolidJS decision superseded.
- Apache-2.0 compliance on any fork/vendor: retain LICENSE, attribution, state changes (no NOTICE
  file upstream).
- **SPEC-Δ candidate**: FE stack section (Tauri v2 + SolidJS → Tauri v2 + React 19 terax fork).

## 2. Agent/LLM strategy — harnesses, not infrastructure

- IF terax lacks generic openai-compat endpoint support → we do NOT build one for thinking agents.
  Thinking/summary agents = existing harnesses (codex, claude code, omp) — **MVP proves Claude Code only; the rest is after MVP (DL-417)**. Embeddings = our own
  openai-compat adapter working vs ANY openai-compat endpoint, user-configured in FE.
- Harness config tuple (FE-customizable), dev's draft pattern — research + refine:
  `prefix | cmd | headless-cmd | args | api-info`
  (prefix = env/launcher e.g. omlx/ollama; cmd = codex/claude; headless-cmd = `-p`/`exec`/etc,
  user expected to know their harness; args; api info).
- Execution model: thinking agents run HEADLESS in `~tmp/`-style isolated dirs, each with own
  settings + own **lagom-based MCP servers** → lagom DUAL PURPOSE (R-F): context minimality
  (everything the agent needs) AND authority gating (structurally nothing more, reads included);
  orchs/users minting policies right IS the authority model — that is the name's meaning.
  Policies pin branch + snapshot/version bounds as fixed tool args per spawn (R-E); no parent
  MCP inheritance. Users burn their own subscriptions/API keys → zero Hylla-side LLM infra.
- Defaults built in: codex + claude-code subscription profiles; omp → OpenRouter w/ reasonable
  good open-source model. Ingestion = mid-tier cheaper model on subscription profiles. GDD agentic
  workflow defaults TBD. **EVERYTHING fully customizable.**
- Settings persistence: settings libsql db file — RESOLVED (→ §4 + RULINGS: settings.db /
  hylla.db / audit.db).

## 3. Prompts fully customizable

Per node TYPE × ACTION prompt templates (extends E1 ruling) editable from FE AND orch MCP;
persisted in settings location.

## 4. Separate persistence db file(s)

Settings + workflows + anything persisting across sessions / reusable = separate db file(s) from
corpus graph db. RESOLVED (see RULINGS): one relational `settings.db` + corpus `hylla.db` +
durable `audit.db`.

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
- **HARD GOAL (R-G)**: hylla-spawned agent profiles deny built-in Read/Edit/Write AND raw git;
  hylla GDD (bage-based) tools = ONLY file surface; `hylla_gdd_commit` MCP tool = ONLY commit
  surface (git commit runs THROUGH Hylla, hash→ordinal recorded). Optional
  `hylla gdd install-hooks` pre-commit guard = roadmap defense-in-depth. Dirty-git-tree ingest =
  typed reject + explicit `allow_dirty` override. Enforced, not advisory.
  [SUPERSEDED by DL-156/DL-157/DL-160/DL-197: this is the shipped DEFAULT declaration, not mandatory
  policy — users MAY declare other file/git surfaces and Hylla enforces and audits exactly what was
  declared. The floor is an ALLOWLIST, not a denylist, and deny-by-name buys context minimality
  rather than a capability boundary; the boundary is the lagom seal plus pinned-argument policy.]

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

NOT adding nebula now. SUPERSEDED by finding F: NO ACTION — trait already seam-proof; hold the
seam guard only. [SUPERSEDED by DL-161: the vector-less tolerance is SEAM-ONLY — every PRODUCTION
corpus adapter MUST expose vector capability, and ingest REJECTS a vector-less one before mutation.]

## ROADMAP (plan-later, design-before-build)

9. **Drill-down ingestion**: customizable N layers down — code deps ingested (context + vuln
   surface), papers follow references N layers. Needs design phase before build.
10. **Sharding / multi-db files.** Q-future: embeddings + graph-nav indexing across shards.
    **Q-NOW (research in flight): how does indexing (FTS/vector/graph) work today?**
11. Nebula adapter.
12. Concept-mapping + weight refinement — continual.
13. Mobile app; rmux/tmux connectivity over ssh (tailscale).

## Open questions

None — all 2026-07-12 items resolved by findings A–H + RULINGS below.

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
  path = `--bare -p --settings --mcp-config` (bare skips OAuth → needs API key) **[SUPERSEDED BY
  DL-155, 2026-08-07: the parenthetical was CORRECT and the code contradicted it. `--bare` is NOT
  our clean path — it forces API-key auth, and Hylla's default is OAuth/subscription. `--bare`
  removed from `default_claude()`; users may still opt into it via the tuple. What the adapter
  ACTUALLY appends is `--settings --mcp-config --strict-mcp-config` (`adapters/claude.rs:90-101`)
  and a RunDir cwd — that is config ROUTING, NOT zero-inheritance: `--settings` is "additional"
  settings, so omitted keys still inherit, and a RunDir gives cwd but NOT confinement.
  `--safe-mode` (auth-preserving) and the settings sandbox (`denyRead`/`denyWrite`, OS-enforced,
  currently unused by Hylla) are the candidate replacements; composition UNVERIFIED. Named
  follow-up, needs a real-binary canary]**; omp OMP_PROFILE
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
  FTS5 + triggers HEAD-only; libsql native ANN (dim from config — R3 landed; was hardcoded 8 at capture), embeddings table
  version-less; traversal = app-level batched BFS. as_of_version = node/edge streams ONLY
  (renamed to typed comparison predicates per R-D; as_of = sugar).
  Sharding breaks all four → future cross-cutting redesign (roadmap §10), not adapter tweak.
- **F nebula — NO ACTION.** Trait already seam-proof (Option<VectorIndex> probe, opaque Cursor,
  adapter-blended search). Nebula community = v3.8.0, FTS needs external ES, zero native vector
  (vector/FTS = v5 ENTERPRISE-only), server-only cluster, nGQL no transactions, stale Rust
  clients. Hold one guard: no caller assumes libsql-FTS5/transaction semantics. [SUPERSEDED by
  DL-161: "tolerate vector-less adapters" applies to the ABSTRACT seam ONLY — every PRODUCTION
  corpus adapter MUST expose vector capability; ingest REJECTS a vector-less one before mutation.]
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
  tuples + prompt templates + workflow definitions). Corpus `hylla.db` separate. THIRD db:
  durable `audit.db` (SPEC §1.1.31) — every hylla-spawned agent's full tool-call stream,
  settable retention, queryable per workflow/agent/run; rundir transcript promotes to audit.db
  on completion before GC.
- **RATIFIED: omp = omp.sh** (Pi fork) — an EXAMPLE harness, not special; generic tuple covers
  any harness. Isolation wrapper must defeat its .claude/.codex MCP auto-inherit.
- **RATIFIED: fusion = BOTH paths, user-selectable** — OpenRouter-style naive backbone AND bage
  unit-level fusion; full customizability, lock-in nothing. Users can design their own
  fusion/judge compositions.
- **RATIFIED: workflow format = hybrid** — declarative typed DAG skeleton (serde JSON in
  settings.db, statically validated, FE-renderable, auto-triggers typed agents) + rquickjs
  (no-JIT QuickJS) sandboxed JS hooks for conditionals/dynamic fan-out/custom fusion-judge
  reducers; hooks capability-scoped to injected hylla ops only (no fs/net/env), ops/memory/timeout
  caps. RUSTSEC/GHSA sweep before the pin lands in `Cargo.toml`. Fallbacks noted: deno_core (TS-first),
  wasmtime (guest-lang-agnostic).
- **RATIFIED: terax = vendor snapshot of v0.8.5 into `app/`** (LICENSE + attribution + changes
  statement; upstream = local git remote for selective cherry-picks; hard fork, no
  upstream-chasing). Current `app/` deletion APPROVED.
- **RATIFIED: weighted graph = layers 1+3 in MVP** (veracity+retraction ingest via apply();
  activation reinforce/decay + rerank); TrustRank propagation = eval-gated, per-model calibration
  before it biases traversal.
- **RATIFIED (bundle):** D data-dir rec (app_data_dir → hylla-config, hylla.db/settings.db split,
  `-dev` suffix, HYLLA_DATA_DIR, Tauri persistent) · harness tuple 10-field expansion (cwd =
  RunDir-relative only, cwd-escape designed out per SPEC §1.1.30) · R8 fence ⟪HYLLA_DATA⟫ · R9
  defer stands.

## RULINGS (2026-07-12/13 versioning session — R-A..R-K)

- **R-A Snapshot/Version split**: code `Version(i64)` → `Snapshot`; NEW `Version` = release
  identity i64 (semver bit-pack `major<<42|minor<<21|patch`, fail-loud overflow, prerelease
  label-only; git-hash → first-parent commit ordinal per (artifact,branch), raw hash =
  provenance; fail-loud shallow clone). Persisted snapshot↔version mapping table.
- **R-B GDD workspace**: the GDD design is DL-322 — edits on a PAIRED COPY (graph branch + git
  worktree for code, graph branch + temp file copies for non-code), files-first merge, then ingest
  of the merged commit; normative home SPEC DES-160. The scaled-snapshot working band
  (`N*SCALE+seq`, in-place working-row updates, `hylla_gdd_commit` promotion recording git-hash
  provenance only) is implementation state, not a settled requirement, and DL-323 item 4 ruled it OUT
  of the copy: the copy uses ordinary versioned close/insert, while the edit-safety primitives —
  bage anchor parity, the file-first coordinator (only with its cleanup and partial-write
  reporting corrected), reingest classification and CAS validation — are kept and extracted. Ingest MUST refuse on working rows (DL-234).
  External-commit detection = roadmap. Path change = new id + close old; old id persists ONLY if it
  reached a committed snapshot.
- **R-C**: snapshots are never minted per edit on a live branch; contained-arm ambiguity = typed
  fail-loud (SPEC INV-179). A live-graph edit leg is a conformance defect against DL-322, not an
  authorized interim design.
- **R-D Query semantics**: `as_of_version` → typed comparison predicates (snapshot
  =/&lt;=/&gt;=/&lt;/&gt;, version ranges, git-hash-range → ordinal range); `as_of` = sugar. Named
  scenario: time-travel deps context (query the dep version your project actually uses).
- **R-E Branches**: `ArtifactRef{artifact_id,branch}` mandatory non-empty; ONE db, branch =
  filterable, NEVER artifact-copy-per-branch. Lagom pins branch + snapshot/version bounds as
  fixed tool args per spawn. Graph/GDD tools expose these filter params uniformly.
- **R-F Lagom dual purpose**: context minimality AND authority gating (reads included); minting
  policies right = the authority model.
- **R-G Enforcement** (DL-156/DL-157/DL-160/DL-197): the shipped DEFAULT declaration — an ALLOWLIST
  floor with GDD MCP as the only file surface and `hylla_gdd_commit` as the only commit surface — is a
  default users may replace by declaration, and Hylla enforces and audits exactly what was declared.
  Deny-by-name buys context minimality, never the capability boundary; the boundary is the lagom seal
  plus pinned-argument policy. install-hooks guard = roadmap; dirty-tree ingest = typed reject +
  `allow_dirty`.
- **R-H Crash recovery universal**: GDD = WAL + stale-seq detect → resume/abandon; structural
  ingest = atomic apply + run journal → wipe+redo; enrichment = per-node durable completion →
  ready feed re-emits ONLY incomplete nodes (never re-spend tokens) + crash-recovery test locks
  this.
- **R-I Roadmap adds**: fuller semver-ordering algo (community input invited) · back-in-time
  ingest of older versions · external-commit detection/reconcile.
- **R-J**: CLI snapshots use ingest-count semantics, never a Unix timestamp.
- Execution: `docs/MVP_EXECUTION_PLAN.md` (worktree lanes + waves + Track V). R2–R5 settled at
  Wave 0; Wave-1 lanes green (92.33/93.02/93.08, orch-verified), 4-lane merge + push
  consent-gated.
