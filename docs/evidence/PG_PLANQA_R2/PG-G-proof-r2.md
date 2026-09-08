VERDICT: **REFUTED** · node `PG-G-plan-qa-proof-r2` · 3 BLOCKING, 1 MAJOR, 3 MINOR
Round-1 dispute settled: **Sol was right, round-1 proof was not.** `PG-G-plan-qa-proof.json:36-39` records only `"0 BLOCKING, 0 MAJOR, 4 MINOR"` — zero cited bytes, unsubstantiated on its face. Sol's coordinates re-derived and mostly held.

**NOT RECORDED** — per brief I wrote nothing under `docs/`. Orchestrator owns the `outcome` write.

---

**BLOCKING-1 · PREMISE DEAD. PG-G2 and PG-G3 were minted against a tree that no longer exists.**
Planner re-derived at HEAD `0aca1860` (`PG-G.json:57`). HEAD is `22063779`, 31 commits later. `c98445c3` *"feat(runtime): a production entry point assembles and drives a run"* landed **2026-09-08 00:45** — 7 min AFTER Sol's verdict ts `2026-09-08T00:37:58Z`, so neither round-1 lens could see it.
- PG-G2 objective (`PG-G2.json:9`) "there is no proof type and no `Admitted` symbol anywhere" — **FALSE**. `pub struct AdmittedRun` `crates/hylla-runtime/src/lib.rs:142`, private fields `:145,:147`, sole mint `admit_run` `:171-181`, two `compile_fail` doctests `:122-129` (struct literal) and `:133-140` (constructor). That is PG-G2 acceptance clause 1 (`:24`) already shipped. Residual real work = clause 4 only: `crates/hylla-cli/src/cmd/workflow.rs:107` still calls raw `admit`, `:123` loads the definition without a proof.
- PG-G3 objective (`PG-G3.json:9`) "Add the composition entry point" — already added. `run_admitted` `lib.rs:247-282`: `resolve_route_table` `:252`, `WorkflowAgentSpawner::new` `:258`, `Engine::new` `:264`, `engine.run` `:281`. Residual real work = the CLI half only.
- Both RISKY + `pending`. Sizing (G2 70/90, G3 190/230) measured pre-`c98445c3`, now wrong.

**BLOCKING-2 · PG-G3 clause 2 is unsatisfiable inside PG-G3's `paths`.**
`PG-G3.json:28` fails any bypass "via any publicly constructible definition or run-spec that accepts a definition directly." At HEAD that bypass is real: `WorkflowDefinition` 4 pub fields `crates/hylla-workflow/src/def.rs:42-51`; `RunSpec` 6 pub fields incl. `definition` `crates/hylla-workflow/src/engine.rs:412-431`; `Engine::new` pub `engine.rs:663`. Closing it needs `crates/hylla-workflow/src/{engine,def}.rs` — absent from `PG-G3.json:15-21`. Builder either reports BLOCKED or ships the clause unmet. (Sol MAJOR[4], re-derived, upgraded.)

**BLOCKING-3 · PG-G8's named surfaces have no owner.** (Sol BLOCKING[6] — children minted, defect NOT closed.)
- `PG-G8b.json:23` asserts the typed error "reaches both the devserver and the desktop callers unchanged rather than being flattened"; its `paths` (`:15-19`) = `crates/hylla-fe-api/src/api.rs` **only**. The callers are `crates/hylla-fe-api/src/bin/devserver.rs:536-543` and `app/src-tauri/src/hylla.rs:160-176`, where `to_wire_err` (`:164`) is exactly the flattening forbidden. Neither file is editable by any PG-G8 child.
- `PG-G8b.json:22` defaults `FeApi::ingest_start` to FULL. `devserver.rs:553` seeds the Playwright fixture through **that same entry** (module doc `devserver.rs:10`: "the same code-only ingest path `FeApi::ingest_start` uses"). A FULL default refusing without a declared route breaks the e2e tier at startup — the hazard `PG-G8.json:9` names and `PG-G.json:52` leaves open. No child owns the seed-side declaration.

**MAJOR-1 · PG-G8 clause 2 composes from nothing.** `PG-G8.json:23` requires "an executed run of both blind-surface gate steps." PG-G8a runs `-p hylla-mcp` (`:34`); PG-G8b runs `-p hylla-fe-api --all-features` + tauri `cargo check --all-targets` (`:33-34`) — a **check, not a run**, and no `pnpm test:e2e` in any child. PG-G8's own plan is a placeholder delegating both upward (`:58`).

**MINOR** — (a) `PG-G3.json:56` anchors `lib.rs:77`, actual `:89`. (b) `PG-G6.json:55` anchors `HYLLA.md:976`, actual `:979`. (c) `PG-G.json:62`'s Playwright-vs-PG-G serialization edge is still owed and unwritten.

**SUPPORTED, re-derived:**
- r2 clause 1: `PG-G3.json:27` + FALSIFIER 1 `:88` genuinely exclude the unreached wrapper; materially needed — `run_admitted` has **ZERO production callers** (`rg` over `crates/` + `app/` → only `lib.rs` and `crates/hylla-runtime/tests/production_compose.rs`; graphify agrees, no inbound call edge to `AdmittedRun` `lib.rs:142`). Sol's residual PG-G4/PG-G5 "direct assembly" worry graded **MINOR not BLOCKING**: both are `blocked_by` behind PG-G3, so the assembly they extend is already CLI-reached.
- PG-G7 `blocked_by ["PG-G6","PG-C2"]` (`:12-15`), PG-C2 exists — Sol MAJOR[7] repaired ✓.
- All doc anchors resolve: `MVP_DECISIONS_LOG.md:11237,11256,11350,11913,11942`, `HYLLA.md:444`, `packaging/lagom/README.md:20,22,102`, `crates/hylla-config/src/data_dir.rs:144,191`, `routes.rs:120,242`, `upstream.rs:80,82`, `admission.rs:242`, `cmd/workflow.rs:107`, `cmd/ingest.rs:144,221,330`. `run.rs` correctly `anchor_state:"new"` (`PG-G7.json:48-49`) — absent at HEAD.
- nextest filters `-E test(admission) + test(workflow)` / `test(ingest_modes) + test(ingest)` use the literal union form ✓.

**UNSUBSTANTIATED, stated as such:** whether `c98445c3` was authorized by a sibling cascade node or landed outside one — I did not trace its record.

**PROCESS:** I received NO system-reminder preferring `cat`/`head`/`sed -n` reads or heredoc writes this session; nothing to refuse. Zero writes, zero git mutation. Two `cd`-prefixed commands were refused by the persona gate and re-issued with absolute paths.