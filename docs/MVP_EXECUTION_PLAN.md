# MVP EXECUTION PLAN — unit specs + tracks

> **The order of work is the board** (DL-447, DL-544 item 4): the newest order card, the running
> column, and what waits on the developer. This document holds unit specifications only (tracks
> S/Sk/Em/Hs/V/Q/G): what each unit must do. It carries no status; derive state from git and the
> board before acting on any row.

> Integrates `docs/PLATFORM_VISION.md` (items 1–8 = MVP scope; 9–13 roadmap-excluded). Method:
> `HYLLA.md` (sole authority; `CLAUDE.md` is a pointer).

## 0. Rulings ledger

RESOLVED this session: React-19 terax hard-fork (SolidJS dropped) · tillsyn merges as harness
layer (SPEC §1.1.20 amended: provider purity = CORE-crate invariant) · settings.db relational ·
omp = omp.sh (example harness; generic tuple; after MVP, DL-417) · fusion BOTH paths user-selectable ·
**R1 (biggest lever) RESOLVED**: thinking/summary = external harnesses headless; embeddings = own
openai-compat adapter, user-configured (terax has zero embeddings — verified). **Amended
(DL-478, DL-491 item 5):** summaries default to the direct OpenAI-compatible API route; Claude Code
stays available and is the GDD route.

ALSO RATIFIED 2026-07-12 (same session): workflow format = hybrid DAG + rquickjs JS hooks
(RUSTSEC sweep before pin) · terax = vendor snapshot into `app/` w/ LICENSE+attribution, local
upstream remote for cherry-picks; **current `app/` deletion APPROVED** · weighted graph = layers
1+3 in MVP, TrustRank propagation eval-gated · D data-dir rec · C 10-field tuple · R8 fence
⟪HYLLA_DATA⟫ · R9 defer stands · R6 → settings.db · R7 → workflow engine.

Pre-wave rulings resolved (R1–R9, e4615f2). RATIFIED 2026-07-12/13: versioning/GDD rulings
R-A–R-K (snapshot/version split, scaled GDD working snapshots, hylla_gdd_commit, typed query
predicates, branch model, lagom pinning, enforcement, crash recovery, roadmap adds, CLI
timestamp-default killed) — specified as Track V units below.

## 1. Workflow definition format (RATIFIED)

**Hybrid**: declarative typed DAG skeleton (serde JSON, stored in settings.db, statically
validated, renderable in FE graph/kanban, auto-triggers typed agents) + sandboxed **JS hooks via
rquickjs** (no-JIT QuickJS, rquickjs 0.12.1) at extension points: conditional predicates, dynamic
fan-out producers, custom fusion/judge reducers. Hook capability model = inject-only host fns
(spawn/query/judge/persist) — no fs/net/env ambient authority; ops/memory/timeout caps.
Why rquickjs over deno_core: small binary + fast builds in Tauri (V8 = heavy), no-JIT = smaller
attack surface; JS = max LLM-authoring reliability (kills Starlark option). deno_core = fallback
if TS-first/throughput ever dominates; wasmtime = fallback if guest-lang-agnostic required.
(rquickjs 0.12.1 pinned with advisory sweep, c3bd2c6.)

## 2. Unit specifications by track

### Track F — the founding ingest model (DL-345, DL-346, DL-348 items 1-10)

Credit: the developer's own 2023 fenec/python_parser work and his 2025 PLAN.md (`d726cd0f`), given
its vocabulary by Code-Craft / HCGS (Sounthiraraj et al., Cisco, arXiv:2504.08975). Unit table (one
seam, one oracle each), serializers and open questions:
`docs/evidence/INGEST_FOUNDATION_PLAN_2026-09-18.md`. Every oracle is a test in
`crates/hylla-foundation`, red until built; `cargo xtask foundation` fails unless the failures are
exactly `KNOWN_RED.txt`, and that list only shrinks (DL-348 item 10). Only the developer defers or
drops a unit's scope (DL-348 item 11). Each unit meets its DL clause, never a narrower one:
edges from the language server, a missing server refusing that language (item 1); level =
dependency level, artifact always the top, container rule OPEN (item 2); every dependant
re-summarised up to the artifact (item 3); artifact-root-relative ids (item 4); one declared branch
(item 5); per-language embedding units — functions embed content, containers only a summary
(item 6); content stored once and reproducible (item 7); exact search by default (item 8);
benchmarks against known-good baselines including graphify (item 9). U-DOC's check is
`cargo xtask doc-foundation`, run inside `cargo xtask ci`.

### Track S — static-analysis substrate (REQUIRED per SPEC §6.7.8/§6.2)

Below the declaration-level graph (bage outline → node per declaration block, system-created
`contains`/import edges — never LLM-authored; polyglot via tree-sitter) sits the tier-2
resource-site layer that makes prevention-by-graph-nav possible ("memory opened at X, used at
Y, never released"). It is required scope.

```toon
s_units[4]{id,unit,detail}:
  S1,"bage tier-2 node contract","extend hylla-io/bage (OURS) node contract to emit sub-declaration resource/lifecycle/concurrency sites as tier-2 blocks: Allocation, ResourceAcquisition, ResourceRelease, EarlyReturn, Panic/Throw, Defer/Finally, Spawn, lock/unlock (§6.2 MVP set); opt-in per language adapter; declaration-level floor unchanged"
  S2,"tier-2 ingest emission","hylla-ingest persists tier-2 nodes with contains parent-child + content-duplication invariant (§6.2); tier-2 = summary_required=false (§1.2.4.4 — NO LLM summary on sub-symbol nodes; summaries stay on tier-1 functions/methods/classes); edge sourcing per SPEC INV-063: tree-sitter within a unit, the LANGUAGE SERVER for every cross-file code edge with static resolution NEVER a fallback (DL-348 item 1), LLM only across the code-to-non-code boundary — structural edges NEVER LLM"
  S3,"§6.12 static checks","graph-nav analyzers over tier-2: resource open/close pairing (missing ResourceRelease), lock/unlock balance, concurrency; findings surfaced via skills (§6.13), never verdicts"
  S4,"drill-down deps (RM9 slice)","traverse open-source dep graph N layers (workflows, lockfiles) so a poisoned dep surface is navigable → dev pivots/pins the dep"
```

Cross-file edges (DL-348 item 1): static resolution is NEVER a fallback for a code language. A
cross-file code edge comes only from the language server (`crates/hylla-ingest/src/lsp/`); the
AF10/AF11/AF15 residuals that refined the old static resolver are VOID, and no unit is owed against
them. A walked language with no server and no declaration saying it needs none is NAMED in
`IngestReport::unserved_languages`.

### Track Sk — skill rename (RATIFIED 2026-07-13 DL-45; back to standard language)

```toon
sk_units[1]{id,unit,detail}:
  Sk1,"skill rename sweep (ATOMIC docs+code)","crate hylla-skill; wire names hylla_skill_run/hylla_skill_list; SkillDef/SkillResult; SPEC §6.13/§6.14 + all normative docs swept; registry↔router parity green; clean break — no aliases"
```

### Track Em — embedding guard + tiering surfaces (RATIFIED 2026-07-14, DL-41; SPEC §6.3.2/§6.10/§7.7 amendments; Em1 gates E4)

```toon
em_units[5]{id,unit,detail}:
  Em1,"embedding input-cap guard (GATES E4)","per-model max_input_tokens + tokenizer config keys (per-model-thresholds pattern, fail-loud unset/unknown model); effective_cap = cap − configurable margin; Embedder port → index-preserving per-item result (typed InputTooLong slot, siblings embed); provider-error classification: item-attributable → offending slot, aggregate/batch-limit → deterministic chunking + sibling retry; phase matrix (summary: resummarize target effective_cap, bounded attempts default 2, terminal reject; content: SPLIT into `_N` nodes with no eligible byte lost, resummarize INVALID, and a declared-model capacity failure is LOUD — never a rejection-only successful ingest, per DL-319/DL-320 and SPEC DES-120); typed fallback event (node, field, model, tokens, cap, policy, outcome, run id) in run report; embedding_rejected queryable flag = terminal per run; acceptance: tokenizer-mismatch, stale-cap, whole-batch-reject, aggregate-limit, every fallback × both vector fields covered by always-on tests + env-gated OpenAI integration test"
  Em2,"node-split operation (SPEC DES-120, DL-319/DL-320)","split size = the USER-DECLARED CHARACTER size (settings.db, Tauri AND MCP, global AND per ingest), never clamped or derived; ingest splits AT NODE PARSING so chunks are nodes and edges attach to them; oversized units of EVERY kind, code included, become new `_N` nodes under the parent's path id with no eligible byte lost; meaningful boundaries preferred (code syntactic, prose paragraph→sentence→clause); code embeds by the language's declared unit rule (DL-348 item 6): a function-level unit embeds its content plus its summary once one exists, a container embeds ONLY its summary, statement-level nodes embed nothing, structural mode embeds nothing (DL-328); a size the declared model cannot take fails LOUD; an explicit split of an already-persisted node = ONE atomic branch-pinned ChangeSet via apply(): original window closes, fragments = `_N` siblings under original's parent with typed persisted SplitState origin/index provenance, no new edge kind; CAS conflicts standard; explicit split-node op on FE node inspector + trusted orch surface — RESERVED from gated agent MCP by DL-41 capability ruling (graph_edit agent surface unaffected)"
  Em3,"tiering + effort config family","models.<algo_id> scalar→TABLE migration: .model/.reasoning_effort(low|medium|high|xhigh|max normalized, adapter-mapped, typed unsupported-effort error)/.max_input_tokens/.tokenizer/.fallback_policy; bare scalar = structured migrate error, no silent coercion; settings-change invalidation: model/cap/policy edits invalidate affected vectors + schedule re-embed/re-split, mixed-dimension index = defect"
  Em4,"FE + orch-surface customization","settings UI panes for Em3 keys (model, effort, caps, split policy per algo); SPEC §5 amendment unit: define trusted orch surface (transport + authn, non-agent-reachable, §5.4 agent exclusion intact) then orch tools for these keys + prompt templates; until it lands FE = only mutation surface; negative test: gated agent MCP cannot mutate any Em3 key; Playwright vs live backend per FE rules"
  Em5,"Ollama-default supersession sweep","SPEC §4.3/§6.3/§6.3.1 Go-era 'Ollama default' wording → 'supported openai-compat option, no implicit default, §7.7 fail-loud'; docs-only, pairs with Em3"
```

### Track Hs — harness usage skills (RATIFIED 2026-07-14, DL-41; SPEC §6.14)

```toon
hs_units[2]{id,unit,detail}:
  Hs1,"agent usage skill + RunDir seeding","Agent-Skill wrapper teaching Hylla protocol (search-first, scoped-query-then-drill, enrichment trio/ready feed, GDD on a declared paired copy only → fast-forward merge → the copy branch's graph promoted, never re-ingested (DL-474, DL-491; SPEC DES-160), with any gap between that protocol and the built GDD labelled, skills, temporal predicates, provider-not-decider); SPAWN-FILTERED render from lagom-gated visible registry (never names a tool absent from that spawn's tools/list); per-harness destination matrix (claude skills dir; AFTER MVP, DL-417: CODEX_HOME instruction surface / omp profile) in §14.1 spawn contract + discovery test per harness; explicit consumer emit/install op (concrete command/API, idempotent update + removal) shared w/ §6.13 wrapper emission; content = protected generated blocks (byte-parity w/ registry, CI-checked) + editable prose; canonical store settings.db, RunDir copies = projections"
  Hs2,"user onboarding skill","teaches human workflow: FULL ingest by default = structure + embeddings + summaries on the direct OpenAI-compatible API route by default (Claude Code stays available and is the GDD route; DL-478, DL-491 item 5), with the narrower modes as explicit choices (DL-296, DL-320; in the enrichment mode a function-level code unit embeds its content, DL-328 and DL-348 item 6, while what a container embeds there is an open developer ruling) → concept-map → navigate → paired-copy GDD → workflows + customization surfaces (tiering, caps, character split size, prompts); installed via Hs1 emit op (discovery acceptance test); settings.db canonical, editable FE + orch surface, not compiled-in"
```

### Track V — versioning redesign Phase A (RATIFIED 2026-07-12/13)

```toon
v_units[7]{id,unit,detail}:
  V1,"snapshot/version rename + version axis","code Version(i64)→Snapshot repo-wide; NEW Version = release identity i64: semver bit-pack major<<42|minor<<21|patch fail-loud overflow, prerelease label-only; git-hash→first-parent commit ordinal per (artifact,branch), raw hash kept as provenance, fail-loud on shallow clone; persisted snapshot↔version mapping table"
  V2,"GDD edits on a paired copy (SPEC DES-160, DL-322, DL-323 item 4)","GDD edits act only on a paired copy, never on live state. The scaled-i64 in-place working band (working = N*SCALE+seq, rows UPDATEd in place) and promote_working publication are OUT of the copy: edits use ordinary versioned close/insert. KEPT and extracted into the copy: bage anchor parity, the file-first coordinator (with its cleanup and partial-write reporting corrected), reingest classification, and CAS/ABA validation (validate-all-before-any-write)"
  V3,"GDD merge (DL-322, DL-474, DL-477, DL-489, DL-491)","completion of a GDD copy: user checks green, a byte-verify structural ingest of the copy, a fast-forward git merge through Hylla (fail loud on conflict or a moved target), enrichment of only what changed, what sits above it and its dependents (DL-474 item 2), then promotion of the copy branch with replaced rows' windows closing at merge; a GDD merge never re-ingests; the git commit records git-hash PROVENANCE only, never an ordinal (SPEC INV-178); the declared copy-history retention applies (SPEC INV-177, DES-160)"
  V4,"typed query predicates","as_of_version→comparison predicates (snapshot =/<=/>=/</>, version ranges, git-hash-range→ordinal range); as_of = sugar; consumer scenario: time-travel deps context (query dep version project actually uses, replaces context7-style lookups)"
  V5,"contained-arm ambiguity","contained-arm ambiguity = typed fail-loud error (SPEC INV-179). GDD edits act only on the paired copy (DL-322); a live-graph edit leg is a conformance defect, not an interim design"
  V6,"CLI snapshot default","ingest-count semantics; snapshots are never wall-clock (SPEC INV-041)"
  V7,"ingest reconcile + dirty-tree guard","ingest never cleans GDD working state: working rows → fail-loud REFUSAL, read-and-report only, NO auto-clean (DL-234, SPEC INV-077); cleanup only under an explicit recorded override committing inside the candidate-apply txn; dirty-git-tree ingest = typed reject default + explicit allow_dirty override; external-commit DETECTION = roadmap only"
```

### Track Q — quality/refactor (audit-sourced 2026-07-12; full reports in workflow journal)

Each unit is one surgical quality change:

```toon
q_units[6]{id,unit,wave,detail}:
  Q1,"dead deps removal",0,"cargo remove: petgraph(hylla-search) rayon(hylla-ingest) uuid(hylla-model) camino(test-support); async-trait→[dev-dependencies](test-support); verify xtask ci"
  Q2,"[profile.release] tuning",0,"a [profile.release] with strip=symbols lto=thin codegen-units=1 panic=abort(release only); keep opt-level=3 (fast>small)"
  Q3,"xtask size regression tripwire",1,"(DL-90; priority clarified DL-110/DL-111): build release and measure after nextest; a miss forces explicit review/rebaseline but never vetoes required capability or MVP acceptance; size goals are owned by HYLLA.md §3 (DL-314) and the comparator is xtask/src/size.rs, pdfium dylib external; honest bundled-SQLite+rustls floor, no vanity"
  Q4,"feature matrix",1,"features llm(reqwest/rustls/aws-lc) doc(image/pdfium-render) serve(rmcp) gdd; default=all; payoff = purpose-built slim Tauri sidecar (storage+fe-api), NOT the CLI; compile-time: reqwest ring provider or llm-gate kills aws-lc-sys cmake hog"
  Q5,"hylla-llm reqwest timeout",1,"every outbound client in hylla-llm (openai_compat) is built ONLY with a declared request timeout AND connect timeout — reqwest's default is none, and a hung provider would stall enrichment/concept forever; a fired timeout is a typed fail-loud error; pair w/ CancellationToken when the CLI serve seam lands"
  Q6,"single-impl trait triage",1,"NodeLocatorResolver/EnrichmentStore/ScopeProvider/EligibilityPolicy/GraphCheck all 1-impl-0-doubles; verify vs SPEC seam list; collapse non-seams (prime suspect: EnrichmentStore duplicating Storage); + why-comments mcp/view.rs:45-49 let _ writeln"
```

The `wave` column is the audit's original grouping, not an order of work. Fuzzing hostile
SARIF/PDF, a rust-analyzer pub-item dead-code sweep and a cargo-bloat snapshot are `DEFERRED.md`
AF1-AF3.

### Track G — governance adoption (RATIFIED 2026-07-12; terax patterns, verified from bytes)

```toon
g_units[3]{id,unit,wave,detail}:
  GV1,"HYLLA.md full inversion",0,"(DL-98/99, DL-355): HYLLA.md = the shared architecture/quality/safety constitution and owns runtime policy for every harness; CLAUDE.md only points to it"
  GV2,"community files",0,"CONTRIBUTING.md (alignment>volume, discuss-first, one-PR-one-change, invariant-locking test for core changes, AI-code-must-be-read, branch prefixes, heavy-dep justification) + SECURITY.md (contact-address-TBD placeholder, 3-field report, in/out-scope: workspace+src-tauri+MCP, honest can't-promise: agents-run-with-your-perms + providers-see-data) + CODE_OF_CONDUCT.md (short covenant + ladder). KEEP stricter divergences: 70% coverage floor, dense-docstring mandate"
  GV3,"CI hygiene",1,"cargo-machete advisory job (would've auto-caught Q1); keep terax .size-limit.json and Q3 Rust size values as measured goals/regression telemetry, not MVP, merge, or capability vetoes (DL-110/DL-111). Never claim hosted CI runs the nested app size workflow unless `.github/workflows/` shows it. win+mac platform matrix w/ nextest retries; dependabot + PR/issue templates + CODEOWNERS; SKIP coderabbit (own review machinery). Correctness/security/lint block; audit/dead-code advise"
```

### Unit PARSE-REFUSE + TYPE-ARG (DL-383 item 3; SPEC INV-218)

- **Parse-or-refuse:** an unrecognized extension has NO route (`crates/hylla-ingest/src/router.rs`);
  plain text is reached only through the declared, loud opt-in (DL-386), never as a silent fallback.
  Before any write, every non-ignored file must have a supported parse route (grammar, plus its
  language server for code). Otherwise a typed, whole-ingest refusal: a missing
  server names it and says install and retry; an unsupported format names the file and format and
  asks for an issue. This covers CLI, MCP, fe-api and the app.
- **Required `--type`** (an open registry seeded with code, docs/markdown, paper and ebook, editable)
  and a **required prompt set** declared for that type. A set on the wrong type is refused. The app
  pre-fills the field visibly from the user's saved per-type choice.
- **The prompt coverage refusal** (DL-378 gate) names uncovered kinds; the fix is declaring rules
  or a per-call ignore list beyond `.gitignore`.
- **Proof:** three-host tests. An unsupported file (e.g. `.jl`) refuses with zero writes. A missing
  server names it. A wrong-type prompt set refuses. A per-call ignore makes the same call pass.
  Mutating a silent plain-text fallback into the router fails the tests.

## 3. E2E / battle-testing strategy

- FE: Playwright vs REAL Tauri backend (never bindingless Vite), real dogfood corpus (thousands
  of nodes), error-surface assertions (`[role="alert"]`), graph view at scale.
- Harness: env-gated real spawns (claude headless smoke in isolated tmp roots) asserting
  isolation (no parent MCP leak) + output parsing. AFTER MVP (DL-417): the codex headless smoke
  and the omp auto-inherit regression test.
- Workflow engine: golden DAG runs + resume-replay determinism tests; rquickjs hook cap tests
  (fs/net/env denied, timeout/memory trip).
- Fusion: blind eval, naive-vs-bage-fusion precision@budget before bage path promotes.
- Storage: contract suite stays; weights = real-SQLite tests incl. snapshot/version comparison
  predicates (`as_of` sugar) untouched by activation writes.
- G12 corpus: no cloned/migrated state. Identity-verify the separately named legacy dogfood
  file and exact sidecars against the reviewed deletion manifest; never infer deletion from
  an arbitrary corpus override and never delete/reuse the FE3b fixture. Allocate a dedicated
  `HYLLA_DATA_DIR`; manifest and require empty corpus/settings/blobs/audit/GDD-WAL state and
  force MCP ingest to the exact fresh blob root. Generate a reproducible real Git repo from a
  recipe pinning bytes/modes, topology, object format, identities, timestamps/timezones,
  refs, generator version/seed, predetermined hashes, and ordered clean checkout/ingest
  expectations; ingest raw hashed paper/book/ebook sources through PR1b's real kind/format
  routing with DOI/revision/edition labels; pin settings, effective prompt
  source/body/hash/version, models, and graph/output provenance after PR1a/b/c prove real
  production call paths.
- Crash recovery: kill-mid-run tests for GDD sessions (WAL resume/abandon), ingest (keep finished
  work, rerun only what failed; DL-481 item 4, DL-486 item 2), enrichment (incomplete-only re-emit) — universal per ruling.
- GDD invariant: e2e proving agents complete edit tasks with GDD tools ONLY (builtin file tools
  gated).

## 4. Not in MVP

Roadmap 9–13 (drill-down, sharding — indexing redesign documented as future cross-cutting,
nebula adapter, concept refinement loop, mobile). Nebula seam = one guard only (no
SQLite-FTS5/transaction assumptions in callers). Ratified roadmap adds (DEFERRED.md RM14–16):
fuller semver-ordering algorithm (community input invited) · back-in-time ingest of older
versions writ large · optional `hylla gdd install-hooks`
pre-commit guard (defense-in-depth).

External-commit reconcile is MVP, not roadmap (DL-496 item 3): a reconciliation tool sweeps an
existing artifact's version, git-hash and snapshot windows against the real bytes and git history
and corrects them, on every new ingest of an existing artifact, on pull-request review and on
demand, prompting the user with what changed.
