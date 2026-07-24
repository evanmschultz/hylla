# HYLLA.md — the constitution

> Loaded as agent memory from the workspace root by ANY harness (`CLAUDE.md` / `AGENTS.md` are
> one-line pointer stubs to this file). Also the project's living architecture doc — read it
> before making changes. **If anything conflicts, HYLLA.md wins.**
> Read-first set: `docs/HANDOFF_NEXT_SESSION.md` (ACTIVE sequencing — Groups A–F) ·
> `docs/MVP_EXECUTION_PLAN.md` (unit specs/tracks; wave framing superseded by handoff groups) ·
> `docs/PLATFORM_VISION.md` (ratified rulings) · `docs/DEFERRED.md` (everything postponed +
> why) · `docs/RUST_REWRITE_LESSONS.md` · `docs/DEPENDENCIES.md` (verified pins).

## 1. What Hylla is

Local-first knowledge-graph workbench: ingest code/docs/papers into a versioned graph
(embedded libsql), enrich bottom-up with grounded summaries, map cross-domain concepts, serve
grounded context to AI agents over MCP — plus an agent-orchestration layer (workflows, fusion,
audit) and a Tauri desktop app (terax fork). Users bring their own harnesses (Claude Code,
Codex, omp, …) and API keys; Hylla builds no LLM infrastructure.

Decided, load-bearing every wave:

- **Provider-not-decider CORE (SPEC §1.1.20, amended 2026-07-12).** The core crates supply
  grounded graph context; skills return graph-group + findings + `suggested_next` + UNKNOWNS —
  never verdicts. The HARNESS LAYER (workflow engine, harness runner, fusion, audit) sits in
  separate crates ON TOP; provider purity is a core-crate-boundary invariant, not a repo-wide
  ban.
- **Skill = graph-pull/graph-nav primitive** (RENAME LANDED, ratified 2026-07-13 DL-45: standard
  language; the old "debrief" coinage is dropped, clean break — no aliases). Wire names
  `hylla_skill_run` / `hylla_skill_list`, crate `hylla-skill`, types `SkillDef`/`SkillResult`,
  CLI `hylla skill`. Atomic sweep (docs + code) = plan unit Sk1, landed. Skills traverse the
  static graph (tier-1 + tier-2 nodes, §6.2) to surface state
  and prevent-before-it-happens findings (e.g. resource opened, never released), never verdicts.
- **Concept mapping = cross-domain concept groups**: embeddings PREFILTER + LLM pairwise
  VERDICT (both, never slug-match) over ENFORCED bottom-up summaries grounded in ALL containment
  children. ONE global concept node per slug at corpus scope. Per-model thresholds, never
  universal constants.
- **Summary enforcement**: `hylla_enrichment_context` + `hylla_submit_summary` +
  `hylla_enrichment_ready` (ready-NOW per-node feed, never level batches), containment-scoped
  child-completeness gate. Enrichment agent-driven by default (§1.1.24); MCP sampling = optional
  fast path only.
- **Storage = ONE trait, ONE adapter: embedded libsql.** Single atomic `apply(ChangeSet)`;
  write entrypoints = `apply` + `apply_cas` (GDD CAS) + `promote_working` (the GDD-commit
  atomic promotion primitive — re-stamp closes + open committed + delete working residue in ONE
  txn; built by Track V unit V3) — ChangeSet stays the only GENERAL write unit;
  reads cursor-drained by default; explicit `limit` = only truncation, always reported. Search
  tools = thin projections over storage search capability. Nebula seam guard: no caller assumes
  libsql-FTS5/free-transaction semantics; tolerate vector-less adapters.
- **Versioning = REAL time-travel**: window-closing in atomic `apply()`, typed temporal
  predicates (snapshot =/&lt;=/&gt;=/&lt;/&gt;, version ranges, git-hash-range→ordinal; `as_of` = sugar —
  was `as_of_version`), forward-only ingest, identity-triple upserts, persistent slug registry +
  rename alias edges. **Three-tier temporal model (ratified 2026-07-13)**: `Snapshot` =
  ingest-count i64 (old code `Version` renamed) ≠ `Version` = release identity i64 (semver
  bit-pack `major<<42|minor<<21|patch`, fail-loud overflow, prerelease = label only; git-hash →
  first-parent ordinal per (artifact,branch), raw hash kept as provenance, fail-loud shallow
  clone) + persisted snapshot↔version mapping table. Branches: `ArtifactRef{artifact_id,branch}`
  mandatory non-empty; ONE db, branch = filterable — NEVER artifact-copy-per-branch.
- **Weighted graph (ratified 2026-07-12)**: `veracity` (durable external fact, DOI-keyed
  retraction sources, via `apply()`) ≠ `confidence` (provenance trust) ≠ `activation`
  (usage reinforce/decay, NON-versioned side-table, never through `apply()`). Rerank blends all
  three + UCB exploration bonus. TrustRank propagation = eval-gated (DEFERRED.md EG1).
- **GDD edit leg ships in slice one**: file-first two-phase dual-write coordinator,
  region-anchored edits, xxHash64 anchor contract vs bage. **Product goal: agents edit through
  Hylla's bage-based GDD tools, never their built-in file tools.** GDD working states = scaled
  i64 snapshots (`N*SCALE+seq`, SCALE~10^6; committed = integer×SCALE); working rows UPDATEd in
  place (no per-edit history); CAS/ABA = advancing seq + region_hash; promotion =
  `hylla_gdd_commit` MCP tool (MVP — git commit runs THROUGH Hylla, hash→ordinal recorded,
  pre-session rows close at (N+1)×SCALE, working residue deleted, ONE atomic apply); abandon =
  delete working rows + git restore; external-commit detection = roadmap, ingest = reconcile
  path (stranded working rows → fail-loud report + auto-clean). Per-edit integer minting =
  superseded BUG (gdd.rs next_version); Phase A interim until G6/G9: live-graph edit leg,
  contained-arm ambiguity = typed fail-loud error.
- **Workflows (ratified)**: declarative typed DAG skeleton (serde JSON, settings.db,
  FE-renderable, auto-triggers typed agents) + rquickjs-sandboxed JS hooks (capability-scoped:
  injected hylla ops only; ops/memory/timeout caps). Fusion = both paths user-selectable
  (naive judge-compose + bage unit-level); per-agent contribution % logged; end-of-workflow
  audit agent (MAST taxonomy).
- **Harness runner + universal agent isolation (ratified; SPEC §1.1.30, §14.1)**: EVERY agent
  Hylla launches — workflow, fusion, judge, AND hylla-internal enrichment/summary +
  concept-mapping — runs in its OWN short-lived isolated tmp dir w/ own settings.json + own
  lagom-gated MCP config, no parent inheritance. **Lagom = DUAL purpose**: context minimality
  (everything the agent needs) AND authority gating (structurally nothing more, READS included);
  minting policies right IS the authority model — policies pin branch + snapshot/version bounds
  as fixed tool args → agents structurally cannot read OR write other branches. Internal agents reach code ONLY via the gated
  GDD MCP — never a real-project `cwd` (`cwd` = RunDir-relative only; cwd-escape designed out);
  agent profiles deny built-in Read/Edit/Write AND raw git — GDD MCP = only file surface,
  `hylla_gdd_commit` = only commit surface; dirty-git-tree ingest = typed reject default +
  explicit `allow_dirty`.
  ONLY the orchestrating consumer harness runs from project cwd. Isolation-by-construction =
  the authority model (orphan reap, config non-inherit, cwd-escape all structural). 10-field
  tuple in settings.db; secrets = NAMES persist, resolved values spawn-time-only never
  serialized. Embeddings = own openai-compat adapter (user-configured); everything customizable.
- **Agent tool-call audit (ratified; SPEC §1.1.31, §14.5)**: every hylla-spawned agent's full
  tool-call stream → durable `audit.db` (third db, distinct from corpus + settings), settable
  retention window, queryable per workflow/agent/run; ground truth for honesty checks. Rundir
  transcript promotes to audit.db on completion before GC.
- **Persistence split (ratified)**: corpus `hylla.db` + separate `settings.db` (settings,
  harness tuples, prompt templates, workflow defs) in platform `app_data_dir`, resolved through
  hylla-config (sole path authority); dev mode = `-dev` suffix via `cfg!(debug_assertions)` +
  `HYLLA_DATA_DIR` escape hatch.
- **Crash recovery universal (ratified 2026-07-13)**: GDD sessions = WAL + stale-seq detect →
  resume/abandon; structural ingest = atomic apply + run journal → wipe+redo; enrichment =
  per-node durable completion → ready feed re-emits ONLY incomplete nodes on restart (never
  re-spend tokens on done summaries) + crash-recovery test locks this.
- **Prompts fully customizable**: per node-TYPE × ACTION registered templates (NO generic
  fallback — missing type = fail-loud), editable FE + orch MCP, persisted in settings.db;
  untrusted content fenced ⟪HYLLA_DATA⟫ (helper in hylla-llm).
- **FIVE INVARIANTS (SPEC §1.1.22–26)**: NO SILENT CAPS · SEARCH-FIRST · AGENT-DRIVEN
  ENRICHMENT default · PER-MODEL THRESHOLDS · GENERATED TOOL DOCS.
- **Embeddings guard + tiering + usage skills (ratified 2026-07-14, DL-41)**: per-model
  `max_input_tokens` pre-flight guard, typed per-item InputTooLong, batch isolates offender,
  reported (never silent) resummarize|split|reject fallback (SPEC §6.3.2); node-split op user+
  orch-decidable, FE + orch MCP only (§6.10); per-algo model + reasoning-effort tiering keys
  editable FE + orch MCP, gated agent MCP config-mutation-free (§7.7/§5.4); Hylla ships harness
  usage skills — agent-protocol skill seeded into every spawned RunDir + user onboarding skill,
  tool docs from generated registry (§6.14). OUR dev/tests embeddings = OpenAI API; contributors
  BYO (no bundled default, fail-loud unset).
- **Trust boundary (ratified 2026-07-13, amended same day)**: TWO surfaces, distinct rules.
  (1) **Ingestion** — MAY target untrusted sources (deps, third-party repos, arbitrary PDFs):
  git clone + STATIC ANALYSIS ONLY, NEVER runs code and NEVER runs code-executing git ops
  (no `git status`-class ops on untrusted; ingest git reader = pure-Rust gix
  `Options::isolated()`, no subprocess — F2 REVERSED; untrusted content always fenced
  ⟪HYLLA_DATA⟫). (2) **GDD/editing** — TRUSTED (dev-owned/actively-worked) repos ONLY, NEVER
  untrusted; gated by an MVP **trust popup** (VS Code/Claude Code-style "do you trust this?";
  dirs+repos persisted in settings.db; GDD/edit tools refuse on untrusted). On trusted repos,
  git status/LSP/format (bage GDD-IDE tools) are legitimate wanted features. QA discipline:
  falsifiers do NOT hunt untrusted-repo exec vulns on GDD paths (trusted by definition); they
  DO hunt them on ingest/static-analysis/PDF surfaces. pdfium hostile-PDF class: pure-Rust
  pre-parse gate (MVP wave-2) + subprocess+OS-sandbox worker (roadmap RM22 — wasm-first
  AMENDED OUT, premise false; SPEC §12.24).
- **Comms/metrics rigor (ratified 2026-07-13)**: all outward docs/claims = paper posture — only
  what we've DONE, reproducible methodology (record method + data for every published metric),
  acknowledged gaps, no grand claims; GDD harness-drift caveat stated where relevant.
- **Vulnerability = cross-surface JOIN** of SARIF findings (OSV-Scanner/govulncheck/zizmor/
  hadolint/Trivy), not re-detection.
- Open quality questions tracked in `docs/DEFERRED.md` — deferred ≠ forgotten.

## 2. Stack + check commands

Rust stable latest edition · tokio · cargo workspace (crate-per-bounded-domain, root glob
members) · embedded libsql (FTS5 + native ANN) · `hylla-io/bage@main` tree-sitter parsing ·
pdfium-render + bundled pdfium · rmcp stdio MCP · clap CLI (`--json`) · **FE = Tauri v2 +
React 19 + TS (terax v0.8.5 hard-fork in `app/`, Apache-2.0 attribution kept; xterm.js,
CodeMirror 6, Tailwind v4, shadcn, Zustand)** · Playwright e2e · rquickjs workflow hooks ·
ONE `hylla-config` crate = sole reader of env/config (fail-loud, provenance-tracked cascade).

```bash
cargo xtask ci      # merge gate: fmt + clippy -D warnings + nextest + 70% coverage floor (hard)
                    #   + storage contract suite + size budget
cargo check --locked -q          # quick sanity
cargo nextest run -p <crate>     # focused tests
```

**Dependency policy:** absolute latest STABLE of every dep **that is >72h old** (younger =
supply-chain/fresh-regression window → take previous stable, note pending bump); `latest`
buggy → fix root cause, never downgrade; `[patch]`/git-rev = vuln-fix/forks only; verified
pins + sources in `docs/DEPENDENCIES.md`; audit before each wave. Orch may `cargo add`/`update`;
agents NEVER (surface to orch). **NEVER assume a "latest" version** — verify the concrete
artifact (release date, yanked flag, RUSTSEC advisory-db) and record the verification + date in
DEPENDENCIES.md; registry resolution alone ≠ verification.

## 3. Quality bar — production-grade or it does not ship

Every change is judged against ALL of these, not just "it works":

- **Correctness**: invariant-locking tests for core subsystems (storage apply/versioning, GDD
  anchors, MCP contract, enrichment gates, slug registry); no behavioral mocks — real libsql,
  real bage, real-data fixtures; env-gated tiers report SKIP, never false PASS.
- **Performance**: bounded concurrency (limiter/JoinSet), cursor-drained reads, no unbounded
  fire-and-forget; fast good code beats clever code.
- **Hardening**: reduced attack surface; capability-scoped sandbox for hooks; fenced untrusted
  content; typed input validation at every parse boundary (SARIF/PDF/MCP/config); no secrets in
  config (env overrides); see `SECURITY.md`.
- **Size**: small-ish fast binary as a CONSEQUENCE of good YAGNI code — never a gate that
  blocks needed capability (dev-ruled 2026-07-13: functionality/usability/correctness FIRST,
  optimize later). Budget (xtask-enforced when Q3 lands, adjustable when capability needs it):
  full CLI ≤38 MiB (dev-ruled 2026-07-22, DL-90 — was ≤36 DL-55; measured 36.59 after
  tiktoken + WF-3/wave-1, +headroom for E4/E6-E8/Em2-b), slim sidecar ≤22 MiB (re-baseline
  at Q4); JS bundle keeps terax size-limit budgets — bumping them for the graph-rendering stack
  is AUTHORIZED. Honest floor ~20 MiB (libsql-ffi + rustls + tree-sitter — deliberate) — no
  vanity chasing.
- **Architecture**: smallest concrete design; YAGNI restrains speculation, NOT the spec —
  fully-planned spec'd features get their designed structure completely; traits-as-ports ONLY at
  real seams (≥2 impls existing or SPEC-planned: storage, LLM, parser); fail-loud ALWAYS (no
  silent precedence/shadowing/default-coercion); always lean clean + consistent end-states.

## 4. Comms protocol (HARD RULE — all agents, both directions)

Extremely concise; sacrifice grammar for concision. Hyper-technical, maximum information
density: `file:line`, symbols, exact commands, verdict tokens. Applies to every spawn prompt AND
every report/verdict/closing comment. No filler, no restating, no hedging.

## 5. Coordination model — LEAN + Workflow orchestration

- **Parent session = orchestrator.** All other roles = subagents via the **Workflow tool**
  (build→adversarial-review pipelines). NEVER direct `Agent(subagent_type:'ta-...')`; wrap even
  1 task in a 1-item Workflow. Personas = `.claude/agents/ta-*.md` (`tools:` frontmatter = hard
  allowlist); persona registry loads from session cwd — bare-root sessions use the
  `.claude/agents` symlink → `main/.claude/agents`; if `agentType:'ta-*'` errors "not found",
  fall back to `general-purpose` + inline the persona clauses.
- **Orchestrator NEVER writes production Rust/TS.** Plans, routes, dispatches, audits agent
  output vs real tool-call stream, transitions state, commits. Writes ONLY governance/docs,
  config, task records.
- **Work tracking = built-in Task tools** (TaskCreate/TaskUpdate/TaskList).
- **Auto-advance**; STOP only for: design fork docs can't resolve · hard blocker ·
  destructive/outward action (push, PR, remote delete) · QA verdict needing human ruling.
- Adversarial review = parallel pair (proof ∥ falsification) after EVERY dispatch. Audit the
  tool-call stream — self-reported "pass" is not authoritative; stream missing required
  edits/tests = didn't happen → re-dispatch. Read TOON audits (`.claude/agent-audits/*.toon`)
  before accepting verdicts. Zero graphify-first calls = process violation. **Known subagent
  failure mode: StructuredOutput stub ("test"/"a"/"b" placeholders) — check every structured
  result for stub values; stub = re-dispatch with anti-stub clause.**
- Personas/tiers:

```toon
personas[5]{role,rs,fe}:
  planning,ta-rs-planning,ta-fe-planning
  qa-proof,ta-rs-qa-proof,ta-fe-qa-proof
  qa-falsification,ta-rs-qa-falsification,ta-fe-qa-falsification
  builder,ta-rs-builder,ta-fe-builder
  closeout,ta-closeout,ta-closeout
build_tiers[3]{tier,use}:
  opus,"DEFAULT (persona floor): builders, proof QA, closeout; falsification on ROUTINE units (+ sol LOW lens)"
  fable,"planning/decomposition, falsification on RISKY units (storage/GDD/MCP contract, concurrency, invariants) — ALWAYS paired w/ sol HIGH lens; design forks, cross-unit synthesis, milestone review"
  BANNED,"NEVER sonnet, haiku, or luna — no exceptions (DL-81; supersedes old haiku/sonnet rows)"
codex_lens[2]{model,use}:
  sol,"falsification lens (codex exec): reasoning HIGH on RISKY units (MANDATORY — opus-vs-opus blind spot), LOW on routine units"
  terra,"review/consult lens: reasoning HIGH default; use opus instead when the unit is small"
hylla_internal_agent_tiers[2]{task,model}:
  summaries,"terra or opus @ LOW reasoning (enrichment summary passes)"
  "concepts/dedup/ingest/e2e-testing","terra or opus @ HIGH or XHIGH reasoning by corpus/unit size"
research_tiers[2]{tier,use}:
  opus,"DEFAULT + FLOOR (sonnet floor KILLED, DL-81): version checks, doc lookups, multi-source research, comparisons with a rec"
  fable,"CONSEQUENCE-triggered: output lands in docs/DEPENDENCIES.md, SPEC, or a dev ruling"
```

Planner RECOMMENDS tier; orch RATIFIES at dispatch; no self-escalation. `effort` orthogonal.
Research dispatches ALWAYS pass explicit `model:`. Anti-fabrication clauses
(tool-call-per-claim / quote-actual / verify-existence / block-not-invent / self-audit)
mandatory in every research spawn at every tier.

## 6. Git — orchestrator-only (HARD RULE)

Orchestrator = SOLE actor for history/state-mutating git (commit, push, add/stage, merge,
rebase, reset, checkout, branch, tag, stash, restore, mv). Subagents: read-only git
(diff/status/log/show) — unconditional, overrides any spawn instruction. Enforcement:
`.claude/hooks/subagent_gate.py` + persona allowlists + spawn clauses + orch stream audit.
Never push without explicit request. Commit format: conventional `type(scope): message`,
subject-line ONLY, ≤~72 chars, lowercase except proper nouns/acronyms; doesn't fit = split.

## 7. Code understanding — GRAPHIFY-FIRST (HARD RULE)

`graphify-out/graph.json` = repo knowledge graph, MANDATORY first stop. Order: (1) graphify MCP
(`graph_stats` → `query_graph` → walk) to LOCATE, then Read real bytes — graph augments, never
replaces bytes; (2) live Rust via rust-analyzer LSP + Grep/Glob + Read; (3) external semantics
via Context7 + docs.rs vs pinned versions; (4) bage node contract = `HYLLA_NODE_CONTRACT.md` in
bage repo @main. Prefer `rg` (add `--no-ignore` for gitignored targets).

**Freshness:** orch refreshes via `/graphify . --update` (a) after EVERY commit, (b) before
dispatching any wave when tracked files are newer than graph.json. MCP hot-reloads on mtime.
Hylla = the PRODUCT — never the agents' code-understanding tool.

## 8. Rust development rules

- Errors: `thiserror` typed/library, `anyhow` bin edges only; wrap with context; branch typed
  variants, never string-match; never swallow (`let _ =` needs why-comment).
- Concurrency: bounded (tokio + limiter/JoinSet); every task cancellable; cleanup on drop;
  `Send`+`Sync` explicit. Outbound HTTP clients ALWAYS set timeout + connect_timeout.
- Tests: co-located `#[cfg(test)]` + `tests/`; nextest. Storage paths = real embedded libsql +
  real bage + real-data fixtures — NO behavioral mock/fake/stub. LLM seam opt-in/env-gated:
  chat/judge = local openai-compat or cheap real API; embeddings = OpenAI API (DL-41, never
  Ollama for OUR dev/tests).
- Docstrings MANDATORY, dense (rustdoc; TSDoc in app/): telegraphic, why > what. Missing OR
  verbose-narrative = QA finding.
- No silent caps anywhere. Reference lookups (Context7/docs.rs) before unfamiliar APIs and
  after any failure. Idiomatic naming/module layout/import grouping.

## 9. FE rules (Tauri + React + Playwright)

- FE QA = Playwright vs REAL backend (never binding-less standalone Vite — silent false-PASS).
  Orch passes live-backend URL into FE spawns. Verdict ≠ pass without recorded Playwright run.
- Error surfaces: assert `[role="alert"]`/`[data-tone="error"]`, not just console.
- Graph view = a PROPER navigable knowledge-graph rendering (WebGL-grade, D2): fast layout +
  pan/zoom/select/expand nav at real corpus scale (thousands of nodes), never empty/fixture
  states; research real React/WebGL graph stacks FIRST and pick best — right deps > small
  bundle (size-limit bump authorized); never port the old Solid renderer. **Renderer RULED =
  `@cosmos.gl/graph@3.3.0` GPU (DL-95/96; sigma.js failed the §9 2s-at-65k camera bar — measured,
  reproduced 3×). Swap in progress: FE3a projection landed; FE3b-d = GraphCanvas rewrite (FE3b
  MEASURES camera<2s or FINDING+STOP).**
- Keep terax's JS size-limit budgets enforced in `app/` CI.

## 10. Architecture map (per-crate; invariants inline)

```toon
crates[24]{crate,role,invariants_gotchas}:
  hylla-model,"NodeCore/Edge/ChangeSet/VersionWindow/search types (leaf, no hylla deps)","Edge.kind = relation identity today (§2.10 edge_family/relation_kind unit pending); confidence=provenance trust ≠ veracity; ChangeSet = ONLY write unit, validate-all-before-any-write, single scope; VersionWindow→SnapshotWindow rename pending (Phase A: Snapshot=ingest-count i64 ≠ Version=release identity i64 + mapping table) half-open, end=None=HEAD, forward-only per (artifact,branch); ArtifactRef{artifact_id,branch} mandatory non-empty"
  hylla-config,"SOLE env/config reader; layered cascade (defaults < TOML < env)","fail-loud, provenance-tracked; db paths resolve HERE (storage.db_path; platform app_data_dir + -dev suffix + HYLLA_DATA_DIR per persistence ruling)"
  hylla-storage,"Storage trait (port)","atomic apply(ChangeSet); Option<VectorIndex> capability probe; opaque Cursor; adapter-blended search(); typed temporal predicates on node/edge streams (snapshot/version/ordinal comparisons; as_of = sugar — was as_of_version; search/vector/path = HEAD-only today)"
  hylla-storage-libsql,"the ONE adapter (renamed from -turso, unit N1)","FTS5 vtable + triggers; native ANN (dim from config per R3 — was hardcoded 8); bound params + fts5_phrase quote-doubling = injection-safe; contract suite must stay green"
  hylla-ingest,"structural ingest: surfaces (gh_actions/dockerfile/lockfile), pipeline/runner, tier-2 emission, cross-file import edges (resolve/ + link_imports), retraction pipeline","whole_file_locator single-sourced (U1); E2 = bounded JoinSet parallelism, single-writer apply; forward-only reject typed; dirty-git-tree ingest = typed reject + allow_dirty; run journal → wipe+redo; XH2 fixed point (DL-54): decl-index candidacy DENY-by-default allowlist, spans conservative-by-default (SpanOnly), Transparent wrappers explicit, member-suffix guard on direct AND re-export-hop paths, whole-module imports = file-edge only — false-Extracted decl binds designed out; known-gaps AF10-AF12"
  hylla-doc,"lossless doc ingestion: BlobStore (content-addressed), pdfium page render + per-page text","pdfium = OnceCell global, separate 6.8MiB dylib; paper chunks (E5) = paragraph-aligned 500-1000 chars per R4 config keys"
  hylla-enrich,"ready-NOW per-node feed, child-completeness gate, eligibility policy","ready.rs per-unit dep-set predicate — level NEVER consulted; ineligible-counts-satisfied deadlock guard; R5: frontier widens to {contains,imports}; per-node durable completion — restart re-emits ONLY incomplete (crash-recovery test)"
  hylla-concept,"concept extract/refine/cross-artifact, analogy prefilter+verdict","ONE concept node per slug at corpus scope; corpus sentinel single-sourced (U2); per-model thresholds"
  hylla-llm,"Embedder/ChatModel/AnalogyJudge traits + openai-compat adapter; fence + prompt registry (E1)","client MUST set timeouts (Q5); auth = {auth_mode,key_env_var,base_url}; fence_untrusted() clause-before-fence ⟪HYLLA_DATA⟫; per-type templates, NO generic fallback"
  hylla-search,"FTS/vector/community projections, batched-BFS shortest_path, rerank","SearchHit.score adapter-defined; weighted rerank (veracity·trust·activation+UCB) lands here; activation side-table owned here, NEVER via apply()"
  hylla-findings,"SARIF ingest","serde-typed; validate() before use; fuzz pending (AF1)"
  hylla-checks,"graph checks (zizmor fixture = real 1.26.1 capture) + tier-2 pairing checks (S3a)","GraphCheck impls: resource acquire/release pairing, lock balance, spawn hygiene — containment-presence only (CFG = AF9), findings-never-verdicts, RAII FP honesty in reasons[]"
  hylla-deps,"dependency graph surfaces","cross-surface JOIN posture"
  hylla-gdd,"GDD edit leg (whole leg lives here — NO separate hylla-edit crate): two-phase dual-write coordinator, region anchors","xxHash64 anchor contract vs bage; rollback swallow has why-comment; G0 inventory scopes completion; gdd.rs next_version per-edit mint = superseded BUG — Phase A interim until G6/G9: live-graph leg, typed contained-arm error, PROBE4 fixed, PROBE5 un-ignored per F2"
  hylla-mcp,"rmcp stdio server, tool registry, skills, generated docs","registry↔router bidirectional parity (U5); wire names hylla_skill_*; hylla_gdd_commit = sole commit surface (MVP, Phase A); view.rs let _ writeln needs why-comments (Q6)"
  hylla-cli,"clap bin `hylla`, typed Report seam, --json","db default .hylla/db.sqlite3 relative cwd (until persistence lane); feature matrix llm/doc/serve/gdd = Q4; Unix-timestamp default snapshot (cmd/ingest.rs) KILLED per ruling → ingest-count semantics, Phase A code fix"
  hylla-fe-api,"FE contract crate","U7: sync ingest_start (fake-async deleted); storage adapter dep belongs in devserver bin ONLY (task #8); typed FeError (U8)"
  hylla-test-support,"real-data fixtures, shared harnesses, storage port contract suite + InMemoryStorage port double","NO behavioral mocks by construction; double must stay a FAITHFUL port mirror (DL-43 M4)"
  hylla-settings,"settings.db (settings, harness tuples, prompt templates, workflow defs, trusted_paths)","migrate.rs versioned schema; trust.rs trust_set/revoke/list/check (NFC + case-fold rules per DL-14)"
  hylla-harness,"harness runner: 10-field tuple, isolated RunDir spawns, lagom gate","own tmp dir + settings + MCP config per spawn, no parent inheritance (§14.1); orphan reap = libc::killpg (CI2); secrets = names persist, values spawn-time-only"
  hylla-workflow,"DAG engine + rquickjs hooks + fusion (naive/bage) + kanban events + MAST audit agent","HookLimits 8MiB default (UB5 quickjs band); schemars schema = generated artifact only, serde+validate() = runtime gate (DL-42)"
  hylla-audit,"audit.db store: agent tool-call streams, per workflow/agent/run query","third db; retention default 30d settable, 'forever' allowed (OQ7); rundir transcript promotes on completion before GC"
  hylla-blob-fs,"content-addressed BlobStore filesystem impl","split out of hylla-doc; lossless doc bytes"
  hylla-skill,"graph-pull/graph-nav primitive (Sk1 rename landed)","wire names hylla_skill_run/hylla_skill_list; types SkillDef/SkillResult, BUILTIN_SKILLS; findings + suggested_next + UNKNOWNS, never verdicts"
  xtask,"gate runner: ci, size (Q3)","fix broken targets, never bypass"
  app/,"terax fork (Tauri v2 + React 19), excluded from workspace","hylla crates consumed as path deps from src-tauri; keep LICENSE+attribution; size-limit budgets stay"
```

Active sequencing = `docs/HANDOFF_NEXT_SESSION.md` §2; unit specs/tracks =
`docs/MVP_EXECUTION_PLAN.md`.

## 11. Known gotchas

- Homebrew `rust` shadows rustup → `xtask ci` fails "llvm-tools-preview not found"; check
  `which rustc` for `(Homebrew)`; workaround `PATH="$HOME/.cargo/bin:$PATH"`.
- graphify `detect_incremental` reports `deleted=0` even after deletions — pass deleted paths
  manually as `prune_sources`; shrink guard (#479) on doc consolidation → verify delta then
  `force=True`.
- Persona registry loads from session cwd — bare-root sessions need `.claude/agents` symlink
  (exists); `ta-*` not found → general-purpose + inlined clauses.
- Subagent StructuredOutput stub failure ("test" placeholders) — verify + re-dispatch.
- React 19 strict-mode double-mounts (terax-inherited FE); SolidJS-era notes are obsolete.
- codex `--json`+`--output-schema` broken w/ MCP active (#15451); claude isolation =
  `--bare -p --settings --mcp-config` (needs API key); omp auto-inherits ~/.claude+~/.codex MCP
  on first run — seed clean profile FIRST.
- `pkill -f` kills other sessions — track exact PIDs. Single-line Bash only (multi-line params
  trigger prompts; payloads → file + execute). No wall-clock estimates — work-volume metrics
  only.

## 12. Safety + bare-root discipline

- Never delete files/dirs without explicit approval (bulk deletes: ask "deleting X, confirm?").
- Never run commands outside the project worktree root. Never push without explicit request.
- Secrets out of config — env overrides; key NAMES persist in settings.db, values stay in env.
- Bare repo one level up = orchestration root; primary worktree `main/`; sibling lanes =
  parallel branches. Confirm `pwd` before edits/tests/commits. Worktree completion
  (fetch/pull/merge/rebase/push/remove/branch -d) = consent-gated. rust-analyzer targets active
  worktree — resync after switching.

## 13. Recovery after session restart

1. `git status` + `git log --oneline -20`. 2. `TaskList`. 3. Re-read HYLLA.md +
`docs/MVP_EXECUTION_PLAN.md` + `docs/DEFERRED.md` + `docs/DEPENDENCIES.md`.
4. `cargo xtask ci` to confirm green. Memory at
`~/.claude/projects/<encoded-cwd>/memory/MEMORY.md` = standing rules + handoff.
