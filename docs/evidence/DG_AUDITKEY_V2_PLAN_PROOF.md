VERDICT: SUPPORTED (acceptance clause) · node `DG-AUDITKEY-v2-plan-qa-proof` · 2 MAJOR, 1 MINOR outside the graded clause
No record written — brief forbids `docs/` writes; orchestrator lands the outcome.

Tree: `df1155c9`, clean across hylla-audit/-harness/-workflow/-runtime/-mcp. Graphify-first done (`graph_stats` 21130n/54358e, `query_graph` RunMeta/AgentSpawnRequest), then bytes.

## Graded acceptance (verbatim, 1 clause) — SUPPORTED

**"Each child has a distinct observable"** — VERIFIED. SCHEMA oracle = storage/migration roundtrip of caller-supplied values; WRITER oracle = real-run attribution separation from admission. Disjoint: SCHEMA passes over an inert writer, WRITER cannot. Both `validation_plan`s name production-code mutations that discriminate (SCHEMA: drop `workflow_run_id` from the SQL projection; WRITER: `None`, and separately the definition id — the latter collapses both runs onto shared `WORKFLOW_ID`, so separation fails). check_nodes' `ADVISORY: … names no falsifier that must be RUN and go RED` on both is a **keyword false positive** — it scans for the token `RED`; the mutations are present and discriminating.

**"adequate scope"** — VERIFIED, exhaustively for SCHEMA. `rg -c RunMeta --type rust -g '!target'` → exactly 7 files. Constructions/destructures: `hylla-audit/src/lib.rs:973,1354,1410`, `hylla-harness/src/workflow.rs:443`, `hylla-harness/src/promote.rs:508`, `hylla-mcp/src/tools/audit.rs:100,336`, def at `hylla-audit/src/model.rs:27`. All 5 files ∈ SCHEMA `paths` (which also carries `migrate.rs`, holder of `runs` DDL at `:48-50` — no `workflow_run_id` column today). The other two hits are non-constructing: `hylla-workflow/src/engine.rs:346` is a doc comment; `hylla-runtime/tests/production_compose.rs:25,242,253` only reads, and is in WRITER's `paths` anyway. **"every RunMeta construction covered" holds.** Coverage limit of this instrument, stated: a source scan is a syntax recogniser — a macro-generated or `..rest` construction would evade it; I confirmed `RunMeta` derives no `Default` (`model.rs:26`) and found no struct-update site.

**"no origin plumbing is invented where the request already carries the value"** — VERIFIED end to end, and this is the load-bearing one:
- `engine.rs:525` `run_id: admission.run_id().to_string()` → ctx
- `engine.rs:1318-1319` `AgentSpawnRequest { run_id: ctx.run_id.clone(), … }`; field declared `engine.rs:323` `/// Owning run id.`
- `harness/src/workflow.rs:287` `spawn_one(… req: AgentSpawnRequest …)` — the value is IN SCOPE
- `workflow.rs:297` mints `Uuid::now_v7()`; `:444` writes THAT as `run_id`
- `rg -c 'req\.run_id' crates/hylla-harness` → **exit 1, zero hits** (rg, not ugrep; exit path checked, not empty stdout)

WRITER's `paths` correctly exclude `engine.rs` and `hylla-runtime/src/lib.rs`. Its "expected workflow-run IDs come from admission" is constructible with no src edit: `production_compose.rs:550-551` already holds `RUN_A`/`RUN_B` as literals fed to `mint_and_record_root`/`admit_run` at `:563-580`, and `two_runs_over_one_database_complete_concurrently_and_each_leaves_its_own_rows` at `:549` is the existing concurrent vehicle. The two-hop it replaces is `promoted_audit_run_id` at `:320-344`, whose own docstring (`:316-317`) names the gap. WRITER `blocked_by` SCHEMA's QA pair is correct — the audit-only reader it needs lands in SCHEMA's `hylla-audit/src/lib.rs`.

## Findings outside the graded clause (objective + §5 plan-QA duties)

**MAJOR-1 — the inherited cross-cascade HARD STOP is dropped.** `DG-AUDITKEY.json:34` and the orchestrator comment at `:56` ("THE HARD STOP IN validation_plan[1] STANDS AND IS INHERITED") forbid scheduling anything cut from that node while a cascade-39 harness or audit node is in flight. `comments` on DG-AUDITKEY-v2, -SCHEMA and -WRITER are all `[]`; no `validation_plan` entry names cascade 39. VERIFIED live collision: `crates/hylla-harness/src/workflow.rs` is in the `paths` of **pending** cascade-39 nodes HD-B1, HD-B2, HD-B7, HD-W-SPLIT, HD-A-C, HD-A-AUD — and in the `paths` of both AUDITKEY children. `node.py` refuses a cross-cascade `blocked_by`, so this is only expressible as prose and is currently absent. My objective's "external scheduling explicit" is **NOT supported**. Precedent for the right shape: DG-7's `OWED NON-WRITABLE FIELD EDIT` comment, entries 1-2.

**MAJOR-2 — intra-cascade shared-file `blocked_by` gap.** `crates/hylla-runtime/tests/production_compose.rs` is in the `paths` of DG-1c-REGRESSION (pending), DG-1c-DOC (pending), DG-7 (pending) and DG-AUDITKEY-WRITER. WRITER `blocked_by` names only DG-7's QA pair. DG-1c-REGRESSION's oracle mutates-and-restores that exact file; DG-1c-DOC rewrites its commentary. check_nodes did not flag it.

**MINOR-1 — sizing not stated.** `DG-AUDITKEY-SCHEMA.json:29-34` and `-WRITER.json:28-33` are `{0,0,0,0}` with no `basis`. Not a cascade convention: DG-7 states real counts plus a written basis. Per §5 a droplet must state symbol count and prod-LOC / test-LOC separately. Reported as drift, not as a veto (DL-241) — no count of mine is a finding on its own.

Non-findings I checked and cleared: seal barrier (SCHEMA `blocked_by` DG-SEAL-v2, WRITER transitively) ✓; segment closes only on all four child QA nodes ✓; all four twin records exist ✓; blocker graph acyclic, no orphans in this subtree ✓. SCHEMA's clause bundles migration-repeatability with the roundtrip — I graded that a GUARD over already-shipped `migrate.rs` behaviour, not a second oracle, so no split is owed.

No cargo run: plan node, no diff exists to measure, none named in any `validation_plan` I own. No listening socket bound. **I received no instruction preferring shell I/O over the built-in tools this session** — reporting the absence as required. `cd` was refused twice by the persona gate; both commands re-issued as `git -C` / absolute paths.
