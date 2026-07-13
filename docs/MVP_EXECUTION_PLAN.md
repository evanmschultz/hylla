# MVP EXECUTION PLAN — parallel worktrees (drafted 2026-07-12, discussion-gated)

> Integrates `docs/PLATFORM_VISION.md` (items 1–8 = MVP scope; 9–13 roadmap-excluded) with
> `docs/REMEDIATION_AND_ENRICHMENT_PLAN.md` (tracks A U1–U9, B E1–E8, N N1, C GDD). Method
> unchanged: Workflow-tool orchestration, adversarial QA pairs, orchestrator-only git,
> graphify-first, `cargo xtask ci` + graphify refresh + TOON audits every wave.

## 0. Rulings ledger

RESOLVED this session: React-19 terax hard-fork (SolidJS dropped) · tillsyn merges as harness
layer (SPEC §1.1.20 amended: provider purity = CORE-crate invariant) · settings.db relational ·
omp = omp.sh (example harness; generic tuple) · fusion BOTH paths user-selectable ·
**R1 (biggest lever) RESOLVED**: thinking/summary = external harnesses headless; embeddings = own
openai-compat adapter, user-configured (terax has zero embeddings — verified).

ALSO RATIFIED 2026-07-12 (same session): workflow format = hybrid DAG + rquickjs JS hooks
(RUSTSEC sweep before pin) · terax = vendor snapshot into `app/` w/ LICENSE+attribution, local
upstream remote for cherry-picks; **current `app/` deletion APPROVED** · weighted graph = layers
1+3 in MVP, TrustRank propagation eval-gated · D data-dir rec · C 10-field tuple · R8 fence
⟪HYLLA_DATA⟫ · R9 defer stands · R6 → settings.db · R7 → workflow engine.

REMAINING pre-wave: R2–R5 settled at Wave 0 from existing plan recs · dev GO to dispatch.

## 1. Workflow definition format (rec, pending ratify)

**Hybrid**: declarative typed DAG skeleton (serde JSON, stored in settings.db, statically
validated, renderable in FE graph/kanban, auto-triggers typed agents) + sandboxed **JS hooks via
rquickjs** (no-JIT QuickJS, rquickjs 0.12.1) at extension points: conditional predicates, dynamic
fan-out producers, custom fusion/judge reducers. Hook capability model = inject-only host fns
(spawn/query/judge/persist) — no fs/net/env ambient authority; ops/memory/timeout caps.
Why rquickjs over deno_core: small binary + fast builds in Tauri (V8 = heavy), no-JIT = smaller
attack surface; JS = max LLM-authoring reliability (kills Starlark option). deno_core = fallback
if TS-first/throughput ever dominates; wasmtime = fallback if guest-lang-agnostic required.
Pre-ratify: RUSTSEC/GHSA sweep on rquickjs → docs/DEPENDENCIES.md pin.

## 2. Worktree lanes

Bare root + sibling worktrees; `main/` = integration target. Orchestrator = sole git actor; lane
merges to main consent-gated per Bare-Root discipline. Branch = lane name.

```toon
lanes[7]{lane,surface,units,depends_on}:
  lane/core-remediation,"existing crates (mcp,fe-api,registry,enrich,zizmor…)","U1 U2 U3 U5 E1 E2 G0 then U7 U4 E3 E5 U9 G-units",main-after-wave-0
  lane/fe-terax,"app/ (terax snapshot) + FE TS only","vendor v0.8.5 snapshot; strip terax-app-specific; wire src-tauri→hylla path-deps; boot vs real backend; then panes: graph/search/artifact/settings-UI/kanban",wave-0(app-deletion consent)
  lane/persistence,"hylla-config + NEW hylla-settings","app_data_dir cascade; settings.db schema (settings, harness tuples, prompt templates, workflow defs); dev/prod -dev suffix + HYLLA_DATA_DIR; Tauri open_in_memory→persistent; migration for .hylla/",wave-0
  lane/harness,"NEW hylla-harness (+lagom gate)","10-field tuple; headless spawn (claude --bare -p / codex exec+CODEX_HOME / omp profile); tmp-dir isolation defeating MCP inherit; per-run MCP seed; output_mode parsers; lagom MintRecord gatekeeper; claude+codex+omp default profiles",persistence(schema)
  lane/workflow-engine,"NEW hylla-workflow (+fusion, audit) + NEW audit.db store","DAG serde schema; rquickjs hook runtime (caps, injected ops); engine (resume, typed-agent triggers); kanban event stream; fusion naive path; bage unit-fusion (eval-gated flag); contribution-% log; MAST-style audit agent; tool-call audit persistence (§14.5): rundir transcript→audit.db on completion, config retention window + GC, per-workflow/agent/run query surface (§1.1.31); ALL hylla-internal agents (enrichment/summary + concept-mapping) spawn via hylla-harness isolated rundirs (§1.1.30) — wire that spawn path here + in enrich/concept integration",harness+persistence
  lane/weights,"hylla-model hylla-storage-libsql hylla-search hylla-ingest","veracity f32 on NodeCore+Edge via apply(); Crossref-RW/OpenAlex retraction ingest; trust TrustRank side-table (incremental); activation side-table (non-versioned, hylla-search-owned); rerank score·g·h·r + UCB; per-model thresholds",wave-0(N1 + edge_family unit ordering)
  lane/gdd-e2e,"gdd/edit crates + tests/ + xtask","GDD leg completion (G-units after G0); Playwright suites vs live backend @ dogfood scale; harness smoke e2e (env-gated); xtask e2e target; NO-builtin-file-tools enforcement test (agents use GDD tools only)",core-remediation(G0)
```

Conflict management: workspace `Cargo.toml` is glob (new crates = no member edits); hylla-model
touched ONLY by lane/weights + edge_family unit (sequence those); SPEC.md/docs = orch-only on
main; lanes rebase onto main after each wave merge.

## 3. Wave order

- **Wave 0 (main, orch + small units):** remaining rulings w/ dev · SPEC amendments (§1.1.20
  harness-layer, veracity §2-Δ, workflow-format §, data-dirs/settings §, harness §) · N1 rename ·
  edge_family/relation_kind implementation unit (spec'd §2.10, code = Edge.kind today) · E-fixes
  (hylla-fe-api prod storage-adapter dep → devserver bin; bin [features] carving; EMBEDDING_DIM=8 →
  configurable per R3) · **Track Q wave-0 units (audit 2026-07-12)** · spawn worktrees.

### Track Q — quality/refactor (audit-sourced 2026-07-12; full reports in workflow journal)

Audit verdict: tree unusually clean — zero prod unsafe, FTS injection-safe (bound params +
FTS5 quote-doubling), panic discipline invariant-guarded, no god files, no dead code
blocks/allow(dead_code), no unnecessary shared-mutable-state. Findings are surgical:

```toon
q_units[6]{id,unit,wave,detail}:
  Q1,"dead deps removal",0,"cargo remove: petgraph(hylla-search) rayon(hylla-ingest) uuid(hylla-model) camino(test-support); async-trait→[dev-dependencies](test-support); verify xtask ci"
  Q2,"[profile.release] tuning",0,"NONE exists today; bin=41.8MiB stock+unstripped(60k syms,~6MiB free). Add strip=symbols lto=thin codegen-units=1 panic=abort(release only); keep opt-level=3 (fast>small)"
  Q3,"xtask size gate",1,"build release, assert bytes ≤ BUDGET, fail-loud in cargo xtask ci after nextest. BUDGET: full CLI ≤30MiB(target 26) / slim sidecar ≤22MiB / +6.8MiB pdfium dylib external. Terax 7-8M NOT chaseable (libsql-ffi+rustls floor ~20M) — honest budget, no vanity"
  Q4,"feature matrix",1,"features llm(reqwest/rustls/aws-lc) doc(image/pdfium-render) serve(rmcp) gdd; default=all; payoff = purpose-built slim Tauri sidecar (storage+fe-api), NOT the CLI; compile-time: reqwest ring provider or llm-gate kills aws-lc-sys cmake hog"
  Q5,"hylla-llm reqwest timeout",1,"openai_compat.rs:33 Client::new() = NO timeout → hung Ollama stalls enrichment/concept forever. builder().timeout+connect_timeout config-driven fail-loud; pair w/ CancellationToken when CLI serve seam lands"
  Q6,"single-impl trait triage",1,"NodeLocatorResolver/EnrichmentStore/ScopeProvider/EligibilityPolicy/GraphCheck all 1-impl-0-doubles; verify vs SPEC seam list; collapse non-seams (prime suspect: EnrichmentStore duplicating Storage); + why-comments mcp/view.rs:45-49 let _ writeln"
```

Q1/Q2 = Wave 0 (mechanical, orch-dispatched sonnet/haiku tier). Q3–Q6 = core-remediation lane
Wave 1. Fuzzing hostile SARIF/PDF + rust-analyzer pub-item dead-code sweep + cargo-bloat
snapshot → DEFERRED.md (tracked, scheduled with gdd-e2e lane).

### Track G — governance adoption (RATIFIED 2026-07-12; terax patterns, verified from bytes)

```toon
g_units[3]{id,unit,wave,detail}:
  GV1,"HYLLA.md full inversion",0,"orch-authored: HYLLA.md = canonical living constitution (one-liner+stack+check-cmds, 5-axis quality bar, conventions, per-crate architecture map w/ invariants+gotchas, known gotchas, orchestration rules in marked section); CLAUDE.md + AGENTS.md → one-line pointer stubs ('HYLLA.md'); bare-root CLAUDE.md repointed"
  GV2,"community files",0,"CONTRIBUTING.md (alignment>volume, discuss-first, one-PR-one-change, invariant-locking test for core changes, AI-code-must-be-read, branch prefixes, heavy-dep justification) + SECURITY.md (security@hylla.io, 3-field report, in/out-scope: workspace+src-tauri+MCP, honest can't-promise: agents-run-with-your-perms + providers-see-data) + CODE_OF_CONDUCT.md (short covenant + ladder). KEEP stricter divergences: 70% coverage floor, dense-docstring mandate"
  GV3,"CI hygiene",1,"cargo-machete advisory job (would've auto-caught Q1); keep terax .size-limit.json JS budget enforced in app/ (fe-terax lane) alongside Q3 rust size gate; win+mac platform matrix w/ nextest retries; dependabot + PR/issue templates + CODEOWNERS; SKIP coderabbit (own review machinery). Blocking-vs-advisory split adopted: correctness/lint/size block, audit/dead-code advise"
```
- **Wave 1 (4 lanes parallel):** core-remediation R1-wave units ∥ fe-terax vendor+boot ∥
  persistence ∥ harness.
- **Wave 2 (5 lanes parallel):** core-remediation R2-wave ∥ workflow-engine ∥ weights ∥ fe-terax
  panes ∥ gdd-e2e G-units.
- **Wave 3:** E4 embeddings-at-creation (own adapter) ∥ E6→E7→E8 concept phases ∥ integration
  merges to main.
- **Wave 4 (single lane, main):** full e2e hardening — Playwright @ real corpus scale, harness
  smoke matrix, fusion eval harness, coverage floor, milestone `/code-review ultra`.

Every merge to main: `cargo xtask ci` green + graphify refresh + TOON audit review.

## 4. E2E / battle-testing strategy

- FE: Playwright vs REAL Tauri backend (never bindingless Vite), real dogfood corpus (thousands
  of nodes), error-surface assertions (`[role="alert"]`), graph view at scale.
- Harness: env-gated real spawns (claude/codex headless smoke in isolated tmp roots) asserting
  isolation (no parent MCP leak — regression test for omp auto-inherit) + output parsing.
- Workflow engine: golden DAG runs + resume-replay determinism tests; rquickjs hook cap tests
  (fs/net/env denied, timeout/memory trip).
- Fusion: blind eval, naive-vs-bage-fusion precision@budget before bage path promotes.
- Storage: contract suite stays; weights = real-libsql tests incl. as_of_version untouched by
  activation writes.
- GDD invariant: e2e proving agents complete edit tasks with GDD tools ONLY (builtin file tools
  gated).

## 5. Not in MVP

Roadmap 9–13 (drill-down, sharding — indexing redesign documented as future cross-cutting,
nebula adapter, concept refinement loop, mobile). Nebula seam = one guard only (no
libsql-FTS5/transaction assumptions in callers).
