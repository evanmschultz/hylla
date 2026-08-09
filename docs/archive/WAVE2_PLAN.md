> **HISTORICAL — NOT AUTHORITATIVE — DO NOT CITE.** Archived 2026-08-09 (DL-203) for provenance
> only. Nothing here is current state. Authorities: `SPEC.md` (normative) ·
> `docs/MVP_DECISIONS_LOG.md` (ratified intent) · `docs/HANDOFF.md` (current state) ·
> `docs/CASCADE_METHODOLOGY.md` (process).

# WAVE-2 PLAN — unit decks + resolved OQs (planned 2026-07-13, workflow wf_b5a3599f; ratifications = MVP_DECISIONS_LOG DL-10)

> **SUPERSEDED 2026-08-05. RETAINED, NOT DELETED.** The wave framing is superseded by the
> handoff groups in `docs/HANDOFF.md` §0-NOW. **Do not delete:** referenced by
> `crates/hylla-workflow/src/audit_agent.rs`, `docs/DEFERRED.md`, and `docs/MVP_DECISIONS_LOG.md`.
> W7's "bage region-anchor surface (exists, hylla-edit)" names a crate that was never built —
> the GDD edit leg lives entirely in `hylla-gdd` (HYLLA.md §10).

Sources read: SPEC.md §1.1.28/§14.1/§14.2/§14.5 (ln 63-66, 2382-2497) · docs/MVP_EXECUTION_PLAN.md:50,155 · docs/DEFERRED.md OQ5/OQ6/OQ8, EG2 · docs/PLATFORM_VISION.md §G,§RULINGS · docs/MVP_DECISIONS_LOG.md DL-1..9 · docs/DEPENDENCIES.md:121-131 (rquickjs 0.12.1 / quickjs-ng 0.15.1) · tillsyn docs FOUND at /Users/evanschultz/Developer/hylla/tillsyn/main/RESTART/{PLAN_V0.1.0.md,BEST_OF_CURRENT.md,INVENTORY_KEEP_DELETE_ALTER.md} (OQ6 mined below) · arXiv 2503.13657 v3 HTML fetched (OQ5 resolved below).

# LANE A — WORKFLOW-ENGINE UNIT DECK (W1–W9)

## Resolved / proposed items (orch ratification needed where marked)

**OQ5 MAST taxonomy — RESOLVED (WebFetch arxiv.org/html/2503.13657v3).** 3 categories, 14 modes:
- FC1 System Design Issues: FM-1.1 Disobey task specification · FM-1.2 Disobey role specification · FM-1.3 Step repetition · FM-1.4 Loss of conversation history · FM-1.5 Unaware of termination conditions
- FC2 Inter-Agent Misalignment: FM-2.1 Conversation reset · FM-2.2 Fail to ask for clarification · FM-2.3 Task derailment · FM-2.4 Information withholding · FM-2.5 Ignored other agent's input · FM-2.6 Reasoning-action mismatch
- FC3 Task Verification: FM-3.1 Premature termination · FM-3.2 No or incomplete verification · FM-3.3 Incorrect verification
Use these exact strings as the W8 classifier enum; cite v3.

**OQ6 tillsyn IP mined** (PLAN_V0.1.0.md §2.1-2.5, BEST_OF_CURRENT §1-4). Carry: MCP tool naming `workflow_create/add_step/connect/set_params/validate/run/cancel` + `events_subscribe{after,run_id,events,wait_ms≤25000}` (stateless long-poll cursor; `after` omitted=tail, `"0"`=full replay) → hylla wire names `hylla_workflow_*`, `hylla_events_subscribe`. Event taxonomy (snake_case, NO aliases): run_started/run_failed/run_cancelled/workflow_completed · step_scheduled/started/completed/failed/retrying/skipped · gate_passed/gate_blocked/human_gate_waiting/human_gate_resumed · qa_failed_repeated/audit_discrepancy · fusion_panel_completed/fusion_degraded. Envelope `{id:UUIDv7=cursor, ts_ms, scope, run_id?, workflow?, step_key?, name, payload}`. step_key = `/`-joined instance path, `[i]` map index, `#n` loop iter; cache key `(run_id, step_key, input_hash)`, `input_hash = xxh64(JCS(resolved_inputs)‖step_def_hash)`; definition snapshot frozen at run start. Kanban = versioned pure fold events→board, columns backlog|ready|running|blocked|waiting_on_human|failed|skipped|done. Validator per-delta at tool boundary: id-uniqueness, edge endpoints, acyclic-outside-loops, selector-resolves, max_iterations required, nesting ≤3, errors `Vec<{code,path,message}>`. Drop tillsyn's daemon/PTY/mobile/hylla-mode-Store — Hylla already has settings.db + hylla-harness.

**OQ8 spawn wiring — PROPOSAL (orch ratify).** Two client models, ONE spawn path. (a) Consumer-driven (§1.1.24 default): user's OWN harness agent calls `hylla_enrichment_ready/context/submit_summary` MCP tools — Hylla spawns nothing, §1.1.30 vacuously satisfied (no hylla-launched agent exists). (b) Hylla-driven (workflow step, FE "enrich" button, `hylla enrich --drive`): the ONLY process that spawns is hylla-harness RunDir — engine models enrichment/concept as typed agent steps (`agent_type: enrichment|concept_map`) whose runner resolves to a hylla-harness `AgentRun` with lagom policy pinning branch+snapshot + enrichment-tool-only MCP. Reconciliation rule: **§1.1.30 binds the spawner, not the tool surface** — whenever Hylla is the spawner it MUST route through hylla-harness; consumer-driven path involves no spawn so no rundir. No third path; enrich/concept crates never spawn directly (they expose the tools both paths call). Wiring = W5 AC5; enrich/concept-side integration tests ride W9.

**audit.db schema sketch (W2; third libsql file, path via hylla-config):**
```sql
runs(run_id TEXT PK/*UUIDv7*/, workflow_id TEXT NULL, agent_id TEXT, run_kind TEXT/*workflow|fusion|judge|enrichment|concept|audit*/,
     step_key TEXT NULL, harness TEXT, model TEXT, started_ms INT, ended_ms INT NULL,
     outcome TEXT/*ok|failed|cancelled|orphaned*/, usage_json TEXT, transcript_xxh64 TEXT)
tool_calls(run_id TEXT, seq INT, ts_ms INT, tool_name TEXT, args_json TEXT,
     result_digest TEXT/*xxh64*/, result_bytes INT, is_error INT, PRIMARY KEY(run_id,seq))
contributions(run_id TEXT, step_key TEXT, region_anchor_xxh64 TEXT, agent_id TEXT, pct REAL)  -- §14.2 fusion provenance
gc_log(gc_id INTEGER PK, ts_ms INT, retention TEXT, pruned_runs INT, pruned_calls INT)        -- NO SILENT CAP: GC reports
-- idx: (workflow_id,started_ms), (agent_id,started_ms), tool_calls(run_id)
```
Retention = hylla-config key `audit.retention` (humantime duration | `"forever"`), **default 30d (PROPOSAL — SPEC says "default TBD at build")**; queries older than window surface truncation notice.

**Audit store location — RECOMMEND own crate `hylla-audit`** (not a hylla-workflow module): writer = hylla-harness (transcript promotion on run completion), readers = hylla-workflow (W8 audit agent) + hylla-mcp (query tools) + FE. Module-in-hylla-workflow forces hylla-harness→hylla-workflow dep (inverted/circular vs W5's workflow→harness dep). Small crate: schema+migrations, promote(), query, GC.

**rquickjs 0.12.1 capability-cap test list (W3; §1.1.28 four guardrails):**
1. `Runtime::set_memory_limit` — hook allocating past limit → typed `HookError::MemoryExceeded`, host unaffected.
2. `set_max_stack_size` — unbounded recursion → typed stack error, no host stack overflow.
3. `set_interrupt_handler` ops budget — `while(true){}` trips within budget → `HookError::Interrupted{ops}`.
4. `set_gc_threshold` — allocation-churn loop completes under limit (guardrail constructed, exercised).
5. Wall-clock deadline via same interrupt handler — sleep-free busy loop killed at timeout_ms.
6. Ambient-authority absence: quickjs-ng `std`/`os` modules NOT registered; `typeof require/fetch/process === 'undefined'`; golden snapshot of globalThis own-props == injected-ops list ONLY.
7. Injected-ops-only surface: calling an unregistered name → typed error; ops list golden test.
8. Fresh `Context` per hook invocation — global mutated in hook A invisible to hook B (no state leak).
9. Fail-loud construction: the ONLY runtime constructor sets all four guardrails; unit test asserts a builder missing any guardrail is unrepresentable (private ctor) — falsifiable clause of §1.1.28.
10. Determinism for W9 replay: `Date.now`/`Math.random` overridden by injected deterministic clock/rng — hook output byte-identical across two runs (PROPOSAL: seed recorded in step result).

## Unit deck (dependency-leveled)

**LEVEL 0** (parallel; deps outside lane: hylla-settings settings.db [persistence lane], hylla-config)

- **W1 — DAG definition types + serde schema + validator.** Crate: NEW `hylla-workflow` (`def.rs`, `validate.rs`, `selector.rs`). Node kinds agent|parallel|pipeline|judge|fusion|conditional|loop (SPEC §14.2); selectors + lexical scoping + step_key/instancing + JCS input_hash per tillsyn §2.1; defs persisted settings.db; def snapshot content-hash frozen at run start. AC: (1) golden defs round-trip serde byte-stable; (2) validator rejects each invalid-delta class w/ typed `{code,path,message}` (unit test per class); (3) acyclic-outside-loop-bodies enforced; (4) `max_iterations` mandatory on loops — absence = validation error; (5) JCS hash property tests: key-reorder invariance, single-field change ⇒ new hash; (6) FE-renderable: schema exported (schemars) + snapshot. Tests: real settings.db (no mocks). blocked_by: hylla-settings schema unit. risky: YES (contract for everything downstream) → fable falsification. builder: opus.
- **W2 — `hylla-audit` crate: audit.db store + retention GC + query.** NEW crate; schema above; path via hylla-config (`audit.db`, `-dev` suffix). AC: (1) distinct db file, zero audit tables in hylla.db/settings.db; (2) `promote(transcript: NdjsonPath, meta)` ingests verbatim — row count == transcript tool-call count, transcript_xxh64 recorded; (3) GC prunes exactly rows older than `audit.retention`, writes gc_log, returns pruned report (NO SILENT CAP); (4) `"forever"` = no prune; (5) query per workflow/agent/run cursor-drained. Tests: real libsql, real captured claude/codex NDJSON fixtures (from hylla-harness lane's parsers). blocked_by: none (hylla-config exists). risky: moderate → opus falsification OK. builder: opus.

**LEVEL 1**

- **W3 — rquickjs sandboxed hook runtime.** `hylla-workflow/src/hooks.rs`; rquickjs 0.12.1 (DEPENDENCIES.md:123, quickjs-ng 0.15.1 vendored). Hook points: conditional predicates, dynamic fan-out producers, custom fusion/judge reducers. Injected hylla ops table only. AC: the 10-item cap test list above, ALL green; typed `HookError` enum (thiserror); hook results schema-validated. blocked_by: W1 (hook slot types). risky: YES (security invariant §1.1.28) → fable falsification. builder: opus.
- **W4 — typed event taxonomy + kanban fold.** `hylla-workflow/src/{event.rs,board.rs}`; tillsyn envelope + EventName set (adapted: drop agent_activity/PTY events — no daemon; add `agent_spawned`/`agent_promoted_to_audit` for §14.5 linkage); append-only event log table (settings.db PROPOSAL — events are workflow metadata, never corpus; alternative audit.db — orch pick; RECOMMEND settings.db: audit.db = tool-call ground truth only); UUIDv7 id = cursor. Kanban = versioned pure fold. AC: (1) persist-then-broadcast ordering test; (2) `events_after(cursor)` monotonic, replay-from-`"0"` reproduces board; (3) kanban projector property test — deterministic, every step instance in exactly one column; (4) no alias event names (golden enum snapshot). blocked_by: W1. risky: no. builder: opus (sonnet viable if W1 lands crisp types).

**LEVEL 2**

- **W5 — engine executor: readiness, bounded concurrency, resume cache, typed-agent triggers.** `hylla-workflow/src/engine.rs`. Readiness = incoming edges satisfied; tokio JoinSet + limiter (HYLLA.md §8); retries w/ backoff; join all-only; bounded map/loop; step-result cache keyed `(run_id, step_key, input_hash)`; cancel = tree-kill via hylla-harness orphan reap; **AC5 = OQ8 wiring: agent steps (incl. `agent_type: enrichment|concept_map`) resolve to hylla-harness RunDir spawns w/ lagom policy pinning branch+snapshot — zero direct spawn paths in enrich/concept crates (grep-enforced test)**. AC: (1) fan-out ordering + concurrency-cap integration suite vs fake-harness binary (a real subprocess, not a mock — echoes scripted NDJSON); (2) resume: fail step 4/5 → resume replays 1-3 from cache with ZERO harness spawns, runs 4-5; (3) upstream input mutation ⇒ cache miss; (4) crash: kill -9 engine process mid-run → restart → resume from durable step results (crash-recovery universal ruling); (5) OQ8 as above; (6) run pins def snapshot — editing def mid-run has no effect. blocked_by: W1, W4, hylla-harness runner unit (lane-harness). risky: YES (concurrency + resume invariants) → fable falsification. builder: opus.
- **W6 — transcript→audit.db promotion + MCP/FE query surface.** hylla-harness completion path calls `hylla_audit::promote` BEFORE RunDir GC (§14.5 capture rule; resolves F5 transcript-drop); hylla-mcp tools `hylla_audit_query_{workflow,agent,run}` (generated docs §1.1.26). AC: (1) completed run's audit rows == verbatim transcript count (SPEC §14.5 falsifiable clause); (2) crash between completion and promotion → RunDir NOT GC'd, promotion retried on next startup (durable-before-delete ordering test); (3) orphaned run (reaped) promotes partial transcript w/ outcome=orphaned; (4) query tools cursor-drained, truncation reported. blocked_by: W2, hylla-harness runner. risky: YES (durability ordering) → fable falsification. builder: opus.

**LEVEL 3**

- **W7 — fusion: naive judge-compose (default) + bage unit-level behind EG2 flag.** `hylla-workflow/src/fusion/{naive.rs,bage.rs}`. Naive: panel fan-out → temp-0 judge emits five-field structured JSON {consensus,contradictions,partial_coverage,unique_insights,blind_spots} BEFORE composing (PLATFORM_VISION §G), one retry-on-invalid, evidence truncation logged. Bage path: decompose→align by identity-triple/region-anchor→embed-prefilter+LLM-pairwise→recompose→gap re-query — compiled but gated `fusion.bage_unit_level=false` default; promotion requires EG2 blind-eval beating naive at precision@budget (DEFERRED.md:32); flag-on without eval record = typed refusal (fail-loud, not silent enable). Contribution-% via xxHash64 region-anchor provenance → audit.db contributions table. AC: (1) judge schema valid/retry/fail paths; (2) fusion_panel_completed/fusion_degraded events asserted; (3) contribution pcts sum≈100 golden vs hand-spliced fixture; (4) EG2 flag default-off + refusal test; (5) blind-eval harness EXISTS (SPEC §14.2 acceptance: "fusion blind-eval harness exists before (b) defaults") even though eval deferred. Tests: LLM seam = Ollama/cheap-API opt-in tier, SKIP-not-PASS when ungated. blocked_by: W5, W6, bage region-anchor surface (exists, hylla-gdd). risky: bage path YES → fable falsification on bage.rs; naive = opus. builder: opus.
- **W8 — end-of-workflow audit agent (MAST).** `hylla-workflow/src/audit_agent.rs`; spawns via hylla-harness (itself audited — run_kind=audit); input = audit.db tool-call streams + step results; output = typed report: per-agent contribution %, MAST classification using the exact FC/FM strings above (closed enum — no free-text categories), prompting-issue vs model-issue verdict, self-report-vs-stream discrepancies (`audit_discrepancy` events). AC: (1) fixture run where agent claims "tests run" but stream has no test tool-call → FM-3.2 flagged + discrepancy event; (2) report schema-validated, stub-value guard (rejects "test"/"a" placeholders); (3) MAST enum golden == the 14 verified strings; (4) audit agent itself lands in audit.db. blocked_by: W5, W6, prompt-registry template for (audit × report) — NO generic fallback. risky: no. builder: opus.

**LEVEL 4**

- **W9 — e2e golden DAG + resume-replay determinism + isolation e2e.** `hylla-workflow/tests/e2e_golden.rs`. Golden definition exercising every node kind (agent, parallel fan-out, pipeline, conditional w/ JS predicate hook, loop w/ until, judge, fusion-naive) over fake-harness + real settings/audit dbs. AC: (1) golden DAG runs green, full event log snapshot-stable modulo ids/ts; (2) DETERMINISM: run twice from same def+args ⇒ identical step_keys, identical cache keys, identical board fold; resume-after-kill ⇒ byte-identical step results for replayed steps, zero re-spawns; (3) isolation e2e (SPEC §14.1 acceptance): spawned run sees ZERO parent MCP servers; (4) hylla-driven enrichment step e2e: workflow enrich step → hylla-harness RunDir → submits summary via MCP → audit.db row present (locks OQ8 wiring); (5) `cargo xtask ci` green incl. coverage floor. blocked_by: W1-W8. risky: cross-unit synthesis → falsification fable. builder: opus.

## Deck summary
```toon
units[9]{id,level,crate,blocked_by,risky_fable_falsif,builder}:
  W1,0,hylla-workflow(def/validate/selector),hylla-settings,YES,opus
  W2,0,hylla-audit(NEW),–,no,opus
  W3,1,hylla-workflow/hooks,W1,YES,opus
  W4,1,hylla-workflow/event+board,W1,no,opus
  W5,2,hylla-workflow/engine,"W1,W4,harness-runner",YES,opus
  W6,2,hylla-audit+hylla-harness+hylla-mcp,"W2,harness-runner",YES,opus
  W7,3,hylla-workflow/fusion,"W5,W6",bage-path-YES,opus
  W8,3,hylla-workflow/audit_agent,"W5,W6,prompt-registry",no,opus
  W9,4,hylla-workflow/tests,W1-W8,YES,opus
```
Cross-lane deps: hylla-settings (persistence lane) gates W1/W4 persistence; hylla-harness runner (harness lane) gates W5/W6. W1∥W2 dispatchable immediately.

## Ratification queue for orch
1. OQ8 reconciliation rule ("§1.1.30 binds the spawner") — PROPOSAL.
2. audit.retention default 30d — PROPOSAL (SPEC leaves TBD).
3. `hylla-audit` as own crate (dep-cycle avoidance) — RECOMMEND.
4. Event log lives in settings.db, audit.db stays tool-call-only — RECOMMEND.
5. Hook determinism: injected clock/rng, seed in step result — PROPOSAL (W3 item 10).
6. OQ5 close in DEFERRED.md with the 14 verified MAST strings (arXiv 2503.13657v3).
7. Adapted event-name deltas vs tillsyn (drop agent_activity, add agent_spawned/agent_promoted_to_audit).
---

PLANNING DECK — wave-2 cross-cutting, 4 items → 11 atomic units. Evidence base: read `../lane-persistence/crates/hylla-settings/src/{lib,settings,prompt}.rs`, `main/crates/hylla-fe-api/src/{api,dto}.rs`, `main/crates/hylla-doc/src/loader.rs`, `../lane-core/crates/hylla-llm/src/prompts/mod.rs`, `../lane-core/crates/hylla-mcp/src/tools/` listing, `main/crates/hylla-config/src/` listing, docs/MVP_DECISIONS_LOG.md DL-1/2/8. Key placement facts: E1 prompt registry = STATIC in-code registry at `lane-core/crates/hylla-llm/src/prompts/mod.rs` (typed `PromptError`, no settings wiring); settings.db `prompt_templates` repo = `lane-persistence/crates/hylla-settings/src/prompt.rs` (upsert/get/delete/list already built); GDD MCP tools = `lane-core/crates/hylla-mcp/src/tools/gdd.rs` (52.1K); hylla-mcp errors = `src/error.rs`; fe-api has NO delta/poll seam beyond `ingest_status` (process-lifetime, in-memory) + full-scan `graph_view`; main's hylla-llm has NO prompts module (E1 lives on lane-core only). GLOBAL blocked_by: units touching both hylla-settings AND hylla-mcp/fe-api require task #5 (4-lane merge) — all units below assume post-merge tree unless noted.

## ITEM 1 — TRUST POPUP (DL-1, task #6) → 4 units

**T1 · trusted-paths table + trust-check API (hylla-settings)**
- goal: persist VS Code-style trust decisions; single query API answering "is this path trusted?"
- scope: `crates/hylla-settings/src/{migrate.rs,trust.rs,lib.rs,error.rs}` — SCHEMA_VERSION 1→2, new table `trusted_paths(path TEXT PK, kind TEXT CHECK(kind IN('dir','repo')), decision TEXT CHECK(decision IN('trusted','denied')), decided_at TEXT NOT NULL)`; paths stored canonicalized-absolute. API: `trust_set(path,kind,decision)`, `trust_revoke(path)→bool`, `trust_list(limit)→Listing<TrustEntry>`, `trust_check(path)→TrustDecision{Trusted,Denied,Unknown}` — longest-ancestor-prefix match (a trusted `dir` covers descendants; `denied` at deeper prefix wins over shallower `trusted` = most-specific-wins, documented, never silent).
- acceptance: (a) v1 file migrates to v2 idempotently, future-version reject preserved; (b) descendant of trusted dir → Trusted; (c) deeper denied beats shallower trusted; (d) miss → Unknown (never a default-coerced Trusted); (e) list drain/truncation per §1.1.22.
- tests: co-located, in-memory SettingsDb (pattern = settings.rs tests); migration test opens real v1 tempfile then reopens at v2.
- blocked_by: none (buildable on lane-persistence now). LOC ~140. Tier: builder opus / falsification opus.

**T2 · GDD/edit MCP refusal gate (hylla-mcp)**
- goal: every `hylla_gdd_*` filesystem-touching tool refuses on non-Trusted repo root with a typed error the FE/CLI can branch on.
- scope: `crates/hylla-mcp/src/error.rs` (+`UntrustedRepo{path, decision}` variant, distinct wire code `trust_required`), `src/tools/gdd.rs` (check at each leg entry before any fs/coordinator call), server ctor threading `SettingsDb` (or a minimal `TrustGate` newtype over it — keep ONE concrete impl, no speculative trait: single impl = no port per HYLLA.md §3). `Unknown` and `Denied` BOTH refuse; error carries decision so callers distinguish "prompt the user" vs "user said no".
- acceptance: (a) untrusted/unknown repo → typed `trust_required` error on every gdd tool, ZERO fs writes occurred; (b) trusted → unchanged behavior (existing gdd suite green); (c) registry↔router parity (U5) intact; (d) error is typed-branched, never string-matched.
- tests: real in-memory SettingsDb + real libsql corpus + tempdir repo; one test per refusal path + one trusted pass-through.
- blocked_by: T1, task #5 merge. LOC ~100. Tier: builder opus / falsification FABLE (MCP contract + authority invariant).

**T3 · CLI trust prompt fallback (hylla-cli)**
- goal: interactive "do you trust this folder?" at CLI GDD/edit entry; non-interactive = fail-loud.
- scope: `crates/hylla-cli/src/cmd/` gdd/edit command entry: `trust_check` before dispatch; Unknown + TTY → prompt `trust this folder? [y]es-always / [o]nce / [N]o` (yes-always persists via `trust_set`, once = in-process only, no row); Unknown + non-TTY or `--json` → typed error report `trust_required` (exit nonzero, machine-readable) — NEVER auto-trust; Denied → refuse, point at `hylla trust` mgmt. Add `hylla trust {list,add,revoke}` subcommand (thin over T1 API, `--json` support).
- acceptance: (a) non-TTY/--json never prompts, emits typed report; (b) yes-always persists row, second run silent; (c) once does NOT persist; (d) trust list/add/revoke round-trip via --json.
- tests: nextest w/ non-TTY path (typed error assert) + trust subcommand round-trip against real settings tempfile; interactive branch isolated behind a testable `fn prompt(...)` seam.
- blocked_by: T1, task #5. LOC ~150. Tier: builder opus / proof opus.

**T4 · Tauri trust dialog (app/)**
- goal: VS Code-style modal on `trust_required`: repo path, kind, trust-folder / trust-once / deny buttons; also surfaces P1b PDF warnings (see below) in the same trust surface per DL-2.
- scope: `app/` — Tauri v2 commands `trust_check/trust_set/trust_list` (shim over hylla-settings path-dep from src-tauri), React modal component + Zustand slice; intercept `trust_required` from GDD invocations and any fe-api error with that code; re-dispatch original action on grant.
- acceptance: (a) untrusted repo action → modal renders (`[role="dialog"]`), deny → action aborted with `[role="alert"]` error surface; (b) trust-folder → persisted, action auto-retries and succeeds; (c) trust-once grants session-only; (d) strict-mode double-mount safe (no double prompt).
- tests: Playwright vs REAL backend (orch passes live URL; verdict ≠ pass without recorded run per §9).
- blocked_by: T1+T2, task #5. LOC ~150 TS. Tier: builder ta-fe-builder opus / qa ta-fe-qa-* opus.

## ITEM 2 — PDF PRE-PARSE GATE (DL-2) → 3 units

**P1a · lopdf structural gate core (hylla-doc)**
- goal: pure-Rust structural validation BEFORE any pdfium bind — hostile-PDF cheap-reject layer.
- scope: new `crates/hylla-doc/src/gate.rs` + wire into `loader.rs` `PdfiumDocLoader::load` entry (gate runs on the raw `Vec<u8>` before `Pdfium` touch). lopdf `0.44.0` (orch-supplied pin — orch runs `cargo add`, verifies against crates.io at dispatch per dep policy; agents never add). Typed `PdfGateError` (thiserror): `TooLarge{bytes,cap}`, `ObjectCountExceeded`, `NestingTooDeep`, `DecompressionBomb{ratio}`, `PageCountExceeded`, `StructureInvalid(source)`. Caps checked in cheap→expensive order; file-size check before lopdf parse. PROPOSED DEFAULTS (each cite-checked by builder vs pdfcpu/pdfid norms at build time): `max_file_bytes=268_435_456` (256 MiB), `max_object_count=1_000_000`, `max_nesting_depth=32` (lopdf dict/array recursion), `max_decompression_ratio=100` per stream + `max_total_decompressed_bytes=1_073_741_824` (1 GiB), `max_pages=10_000`.
- acceptance: (a) valid real-paper fixture passes gate then loads via pdfium unchanged; (b) each cap has a violating fixture → its exact typed variant, pdfium NEVER invoked (assert via gate-before-bind ordering, no OnceCell init); (c) malformed structure → `StructureInvalid`, never a panic; (d) no silent cap — every rejection names cap+observed value.
- tests: real tiny hostile fixtures generated in-test (oversize stream w/ crafted /Length, deep nested arrays, object farm) + existing real-PDF fixture; no mocks.
- blocked_by: orch `cargo add lopdf` (verify 0.44.0 = latest stable at dispatch). LOC ~150. Tier: builder opus / falsification FABLE (parse-boundary security, DL-1 QA discipline says falsifiers DO hunt PDF surfaces).

**P1b · pdfid-style flags → typed warnings surfaced (hylla-doc → report/trust surface)**
- goal: non-fatal risk flags surfaced to caller (and onward to T4 trust popup per DL-2), never swallowed, never blocking by themselves.
- scope: `gate.rs` `PdfGateWarning` enum: `JavaScript`(/JavaScript|/JS), `AutoAction`(/AA|/OpenAction), `Launch`, `EmbeddedFile`, `RichMedia`, `Xfa`, `AcroForm`, `Encrypted`; scan = lopdf object-name walk (already parsed in P1a — zero extra parse). Return type of gate = `GateReport{warnings: Vec<PdfGateWarning>}`; `LoadedDoc` (loader.rs:75) gains `gate_warnings` field; ingest report/CLI `--json` prints them; fe-api/T4 consume later.
- acceptance: (a) fixture w/ /OpenAction+/JS yields exactly those warnings AND still loads; (b) clean fixture → empty vec; (c) warnings appear verbatim in CLI ingest --json output.
- tests: crafted minimal-PDF fixtures per flag (real bytes, in-repo `tests/fixtures/`); assert warning set equality.
- blocked_by: P1a. LOC ~120. Tier: builder opus / proof opus.

**P2 · gate config keys (hylla-config)**
- goal: all P1a caps user-tunable through the ONE config cascade, provenance-tracked, fail-loud on invalid values.
- scope: `crates/hylla-config/src/` new `doc.pdf_gate.*` keys mirroring the six caps (pattern = existing R4 paper-chunk keys / thresholds.rs `Resolved<T>`); zero/negative cap = typed config error (never "0 = unlimited" silent semantics — explicit `unlimited=false` absent by design; caps are ALWAYS on); hylla-doc gate ctor takes the resolved struct, no env reads in hylla-doc (config-reader monopoly).
- acceptance: (a) defaults < TOML < env precedence each proven w/ provenance assert; (b) invalid (0/negative/non-int) → typed fail-loud; (c) hylla-doc has zero `std::env` usage (grep-assert in test).
- tests: co-located cascade tests per existing hylla-config patterns.
- blocked_by: P1a (struct shape). LOC ~90. Tier: builder sonnet (crisp, patterned) / proof sonnet.

## ITEM 3 — FE-API INGEST DELTA (DL-8 gap) → 2 units

**F1 · `graph_head` cheap-poll seam (hylla-fe-api) — the MVP unit**
- goal: smallest correct live-growth seam: FE polls a cheap head marker, refetches `graph_view` only on change — works for ANY writer (MCP/CLI ingest in another process sharing the db), which `ingest_status` (api.rs:411, process-lifetime in-memory map) structurally cannot cover.
- scope: `crates/hylla-fe-api/src/{api.rs,dto.rs}` + `bin/devserver.rs` route: `async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, FeError>`; `GraphHead{node_count, edge_count, max_version: i64}` — `max_version` = max open-window start over scope (one aggregate query via existing `graph_stats`-style projection in hylla-search, or a thin storage aggregate — builder picks the cheaper existing surface; NOT a full node drain). FE contract: poll graph_head; any field delta → refetch graph_view (sigma warm-start merge handles diffing client-side per DL-8 build order).
- acceptance: (a) ingest between two `graph_head` calls changes `max_version` and counts; (b) no-write steady state returns identical value (poll is stable); (c) endpoint cost = O(1) aggregate, asserted no cursor-drain of nodes; (d) devserver route serialized + reachable.
- tests: real libsql in-memory, ingest fixture (existing api.rs test pattern), two-call delta assert.
- blocked_by: none on main (buildable pre-merge). LOC ~80. Tier: builder opus / proof opus.

**F2 · true delta cursor `graph_delta(scope, since)` — post-V4 follow-up, NOT MVP-blocking**
- goal: `{added_nodes, closed_node_ids, added_edges, closed_edge_ids, head}` since a snapshot — kills full refetch at 10k+ nodes.
- scope: fe-api method + dto over Track V V4 typed temporal predicates (window.start > since ∪ window.end ≥ since); devserver route.
- acceptance: delta(since=head) = empty; delta across an ingest = exactly the changed rows; delta+prior view ≡ fresh graph_view (equivalence test).
- tests: equivalence property vs full graph_view on real fixture across 2 ingests.
- blocked_by: Track V V4 (task #3) + task #5 merge. LOC ~140. Tier: builder opus / falsification fable (temporal predicate correctness). RECOMMEND: log to DEFERRED-style plan slot if wave-2 capacity tight; F1 alone satisfies DL-8 "poll/refetch interim".

## ITEM 4 — PROMPT-TEMPLATE MCP MUTATION (gap flag #1) → 2 units

**M0 · prompt resolver: settings-override over built-in E1 (hylla-llm)**
- goal: explicit two-layer resolution — settings.db row (user-customized) SHADOWS built-in static template; provenance reported, never silent; miss in BOTH = fail-loud.
- scope: `crates/hylla-llm/src/prompts/` new `resolver.rs`: `ResolvedPrompt{body, source: PromptSource{Builtin|Settings}}`; `resolve(settings: &SettingsDb, node_type, action)` → settings `prompt_get` hit wins, `PromptNotFound` falls through to static registry, static miss → typed `PromptError::UnknownNodeType` (existing prompts/mod.rs:38). Key mapping: settings `(node_type, action)` strings ↔ E1 `PromptKind` via existing `CodeBlockKind::from_bage_kind` (mod.rs:83). Precedence documented in rustdoc as the RATIFIED order (HYLLA.md §1 "editable FE + orch MCP, persisted in settings.db" — settings layer IS the customization surface, so override-wins is spec, not silent shadowing; source field keeps it loud).
- acceptance: (a) no settings row → Builtin body + source=Builtin; (b) settings row → its body + source=Settings; (c) row deleted → reverts to Builtin; (d) both missing → typed error, no generic fallback.
- tests: in-memory SettingsDb + real static registry, 4 acceptance cases.
- blocked_by: task #5 merge (hylla-llm↔hylla-settings dep; new dep edge = orch `cargo add` in-workspace path dep). LOC ~90. Tier: builder opus / proof opus.

**M1 · orch-MCP prompt tools (hylla-mcp)**
- goal: orchestrating harness can list/read/set/delete prompt templates over MCP (HYLLA.md §1 "editable FE + orch MCP").
- scope: new `crates/hylla-mcp/src/tools/prompts.rs`: `hylla_prompt_list` (drain default, explicit limit→reported truncation), `hylla_prompt_get(node_type,action)` (returns body + source via M0 resolver — shows effective template), `hylla_prompt_set(node_type,action,template)` (upsert settings layer; REJECT node_type outside E1 taxonomy via `from_bage_kind`/kind mapping — typed error, never store an unreachable row), `hylla_prompt_delete` (removes override; response states reverted-to-builtin vs now-missing). Register in registry.rs + router; generated tool docs (invariant §1.1.26).
- acceptance: (a) set→get round-trip shows source=Settings; delete→get shows source=Builtin; (b) set w/ unknown node_type → typed reject, no row; (c) registry↔router parity test extended (U5 suite); (d) generated docs include all 4 tools; (e) list truncation reported.
- tests: real in-memory SettingsDb through the MCP tool layer (existing tools/* test harness pattern).
- blocked_by: M0, task #5. LOC ~150. Tier: builder opus / falsification fable (MCP contract surface).

## DISPATCH ORDER / PARALLELISM
Pre-merge (now): T1 (lane-persistence) ∥ P1a→P1b→P2 (main, after orch cargo-add lopdf) ∥ F1 (main). Post-merge (#5): T2→{T3 ∥ T4} ∥ M0→M1. F2 = post-V4 only. Cross-item note: P1b warnings → T4 dialog = the DL-2 "surfaced to trust popup" requirement; T4 spawn prompt must carry both.

## OPEN FLAGS FOR ORCH
1. lopdf 0.44.0 = orch-supplied; verify latest-stable + record in docs/DEPENDENCIES.md at cargo-add (policy §2).
2. New dep edges (hylla-mcp→hylla-settings, hylla-llm→hylla-settings, hylla-doc→lopdf, src-tauri→hylla-settings) = orch-only adds.
3. M0 override-wins precedence: reading HYLLA.md §1 prompts clause as ratifying settings-as-customization-layer; if orch reads it as ambiguous vs fail-loud-no-shadowing, that is a ruling to log in MVP_DECISIONS_LOG before M0 dispatch.
4. T2 `Unknown→refuse` means headless/isolated hylla-spawned agents can never self-grant trust (no TTY, no dialog) — trust must be pre-seeded by the user surface; this is the intended authority posture (SPEC §1.1.30), stating it so it's tested not accidental.
---

OQ1/OQ3/OQ4 research results:

## OQ1 — Retraction Watch dataset license: NO explicit license found; CC0 UNCONFIRMED

Evidence (all fetched 2026-07-13):
- Repo tree via GitLab API (`gitlab.com/api/v4/projects/crossref%2Fretraction-watch-data/repository/tree`): exactly 2 files — `README.md`, `retraction_watch.csv`. **NO LICENSE file.**
- README (`/-/raw/main/README.md`): describes columns; no license/terms language.
- Crossref docs (crossref.org/documentation/retrieve-metadata/retraction-watch/): no dataset license stated; only site footer "The content of this site is licensed under a Creative Commons Attribution 4.0 International License" (applies to site, not asserted for dataset).
- Crossref blog (crossref.org/blog/retraction-watch-retractions-now-in-the-crossref-api/): "Like the rest of our metadata, the retractions are freely available" + "if you make use of the Retraction Watch retraction metadata in a published work, we kindly request that you provide a citation to the source." No CC0/CC-BY.
- Acquisition posts (crossref.org/blog/news-crossref-and-retraction-watch; retractionwatch.com 2023-09-12): "completely open and freely available" — no formal license instrument.
- A secondary source (Zenodo record 20023896) claims "CC-BY 4.0 redistribution of the registry" — NOT corroborated by any Crossref/RW primary source; treat as unverified.

**Verdict: bundling/redistribution rights = UNKNOWN — not explicitly granted, not explicitly denied.** Crossref's general metadata posture is no-license-claimed/freely-reusable, but the RW dataset carries no license file and CC0 is unconfirmed. Recommendation: do NOT bundle the CSV in Hylla artifacts; ship a fetch-at-use ingester (user clones/downloads `gitlab.com/crossref/retraction-watch-data` themselves — fits local-first + BYO-data posture), emit the requested citation in generated docs, and optionally email Crossref for written confirmation before any future bundling. Unblocks weights lane without license risk.

## OQ3 — RetractionNature→veracity mapping (PROPOSAL, needs ratification)

Field values confirmed at crossref.org/documentation/retrieve-metadata/retraction-watch/: `Retraction | Correction | Expression of concern | Reinstatement`. RW User Guide (retractionwatch.com/retraction-watch-database-user-guide/) verbatim semantics: Retraction = "removed from publication either temporarily or permanently"; Correction = "a change has been made to a published article, but... not been removed from publication"; Expression of concern = "any editorial note that is not a retraction or correction which addresses the status or reception of a published item"; Reinstatement = no explicit guide definition (UNKNOWN — operationally: prior notice withdrawn, paper restored).

```toon
mapping[5]{nature,veracity,rationale}:
  (no record),1.0,"default; absence of notice = no external doubt"
  Retraction,0.05,"removed from publication → findings unreliable; NOT 0.0 so multiplicative rerank blends don't hard-annihilate (node still exists/navigable, fail-visible not fail-invisible)"
  Expression of concern,0.5,"validity explicitly uncertain pending investigation (guide: status-addressing note, neither retraction nor correction)"
  Correction,0.85,"article stands, error acknowledged + fixed; mild discount only"
  Reinstatement,1.0,"restore default; notice withdrawn"
```

Rules: multiple notices per DOI → latest `RetractionDate` wins (notice sequence, not min-score); reason "Retract and Replace" → Retraction on original DOI, replacement DOI unaffected; scores flow through `apply()` as durable veracity per weighted-graph ruling (HYLLA.md §1), source row keeps `RetractionNature` + notice DOI as provenance. Numbers are PROPOSAL — only the ordering (Retraction < EoC < Correction < clean) and latest-notice-wins are evidence-grounded; exact constants = dev ratification, and per-model-thresholds invariant suggests they be config keys not code constants.

## OQ4 — DOI-keyed identity join (PROPOSAL, smallest correct design)

Read: SPEC.md:1771-1787 (§6.9 hierarchical IDs), SPEC.md:53 (§1.1.18: `external_refs` are "auxiliary navigation metadata, NOT join keys" — for concepts), crates/hylla-model/src/ids.rs:1-77 (NodeId = `artifact@branch/path/...`), crates/hylla-model/src/artifact.rs:17 (identity-triple foundation key `(artifact_id, branch)`), node.rs:78-101 (NodeCore).

Key constraints found: (a) node identity is artifact@branch-rooted hierarchical — a DOI can never BE a NodeId; (b) §1.1.18 bans external IDs as join keys **for concept joins specifically** — retraction joins are a different axis (external-fact attachment, not cross-artifact concept identity), so no conflict, but DOI must not become a second corpus identity; (c) slug registry (§6.9) is slug↔node for rename stability — wrong shape for DOI (DOIs don't rename; papers do get DOI-known at ingest).

**Proposal: separate `external_ids` registry table** (NOT alias edges, NOT slug-registry reuse):
- `external_ids(scheme TEXT, value TEXT, node_id TEXT, PRIMARY KEY(scheme,value))`, scheme=`doi` today (ISBN/arXiv later free). Populated at paper ingest when hylla-doc extracts/receives a DOI for the paper-root node. Non-versioned identity metadata (like slug registry), sibling table in hylla-storage-libsql schema.
- Retraction ingest = two-sided lazy join: (1) RW record arrives → lookup `external_ids(doi, OriginalPaperDOI)` → hit: one ChangeSet through `apply()` setting veracity on the paper-root node + persist notice row (`retraction_sources(doi, nature, date, notice_doi, reason)` keyed by DOI); miss: persist notice row only (dormant). (2) Paper ingest registers a DOI → probe `retraction_sources` → pending notice found → apply veracity in same ingest flow. Neither side orders the other.
- Why not alias edges: edges are versioned graph content scoped to `(artifact,branch)`; a DOI→node mapping is corpus-level identity metadata with no temporal window semantics — edge machinery (window closing, forward-only) is wrong-shaped and heavier. Why not a `RetractionNotice` node: RW records reference mostly-absent papers (60k+ rows, corpus has few); minting nodes for absent papers pollutes the graph — dormant side-table rows + veracity-on-real-node is the minimal correct surface. Notice provenance stays queryable via `retraction_sources`.
- Veracity propagation paper-root→children = separate question (TrustRank propagation is eval-gated per DEFERRED.md EG1) — MVP: veracity lands on paper-root node only; rerank reads nearest-ancestor veracity or root-only, dev's call.

Sources: [Crossref RW docs](https://www.crossref.org/documentation/retrieve-metadata/retraction-watch/) · [Crossref API blog](https://www.crossref.org/blog/retraction-watch-retractions-now-in-the-crossref-api/) · [Acquisition announcement](https://www.crossref.org/blog/news-crossref-and-retraction-watch) · [RW open announcement](https://retractionwatch.com/2023/09/12/the-retraction-watch-database-becomes-completely-open-and-rw-becomes-far-more-sustainable/) · [GitLab repo](https://gitlab.com/crossref/retraction-watch-data) · [RW User Guide](https://retractionwatch.com/retraction-watch-database-user-guide/) · [Crossref Labs page](https://www.crossref.org/labs/retraction-watch/)