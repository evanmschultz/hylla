# DOGFOOD READINESS — measured 2026-09-08

Reconciles four independent audits taken this date. **A dated measurement, not a status file**: every
row is true at HEAD `5261d0cb` and must be re-derived before it is relied on. Sources:
`DOGFOOD_GDD_INGEST.md` · `DOGFOOD_ENRICH_PROMPTS_CONCEPTS.md` · `DOGFOOD_TAURI_FE.md` ·
`DOGFOOD_MCP_AUDIT_DB.md` · `AUTONOMOUS_WORKFLOW_GAP_2026-09-08.md` ·
`HARDCODE_CONFORMANCE_2026-09-08.md`.

**Lens provenance, stated because it bounds every verdict:** the GDD/ingest and Tauri/FE audits ran
as the **Opus falsification FALLBACK**, not Sol, and both declared it. A cross-family pass is owed on
their BLOCKING findings. The enrichment and MCP audits were proof-lens passes.

---

## STOP THE LINE — data loss

**Ingest DELETES a live GDD working band.** `hylla-ingest/src/pipeline.rs:862` calls
`reconcile_working_band` on every new-candidate ingest with no liveness check and no override; that
call is a raw `DELETE FROM nodes` / `DELETE FROM edges`
(`hylla-storage-libsql/src/reconcile.rs:369,382`). Only signal is a `tracing::warn!`.

DL-234 ruled the opposite (`docs/MVP_DECISIONS_LOG.md:8070`, *"reconcile REFUSES"*). **Two tests lock
the repealed behaviour green** — `pipeline.rs:2415` and `:2807` — and the second proves the
destructive write commits BEFORE the embeddings reject, so even a REJECTED ingest destroys the band.
A repair must DELETE assertions, not add a branch.

**Operational rule until fixed: never open a GDD session on an artifact you will re-ingest.**

---

## THE SINGLE CAUSE BEHIND MOST "MISSING" FEATURES

`resolve_spawner`, `run_admitted` and `admit_run` (`hylla-runtime/src/lib.rs:220,328,171`) are
reachable **only** from `hylla-runtime/tests/production_compose.rs`. `Engine::new` outside
`SpawnEngine` appears once, inside `run_admitted`. `hylla workflow run` admits and returns the
definition without executing it (`hylla-cli/src/cmd/workflow.rs:93-132`).

ONE cause, five symptoms: no autonomous summaries · empty kanban (`event_log` has no production
writer) · zero audit rows · the per-spawn agent-protocol skill never seeded · no workflow ever runs.

**`run_admitted`'s own docstring reads *"This is the production caller the engine has never had"*
(`lib.rs:312`) — a false-guarantee docstring: it is the site, and nothing calls it.**

---

## WHAT A DOGFOOD RUN CAN AND CANNOT DO TODAY

**VIABLE NOW — operator-driven, via an external harness on `hylla serve` (stdio MCP):**
ingest (code) · GDD edit + commit · search · graph read · concept linking · enrichment through the
`hylla_enrichment_context` / `hylla_submit_summary` / `hylla_enrichment_ready` trio.

**NOT VIABLE:** anything autonomous · anything from the desktop app beyond settings · workflow runs
from any host · audit-based honesty checks (substrate empty) · prompt-profile-governed generation ·
concept refine · paper/book/PDF/Markdown-directory ingest from the UI.

---

## PER LEG

| Leg | State | Key evidence |
|---|---|---|
| **Enrichment** | **WIRED, conforming** | trio registered `registry.rs:257,265,273`; dispatch is a per-unit predicate `enrich/src/ready.rs:90-106`, no level counter; deps = {containment, imports} `handlers/ready.rs:123`; completion durable on `node.enrichment` with an EXECUTED restart proof; **no `ChatModel` in `hylla-enrich`** (DL-193 clean). 63/63 green |
| **GDD** | **WIRED**, one BLOCKING | coordinator via `hylla_graph_edit`; `hylla_gdd_commit` sole commit surface using in-process **gix** `Options::isolated()`, never a shell; INV-179 typed errors actually RETURNED at 3 sites; `UnmappedGitHead` zero-mutation proven; scaled i64 snapshots checked-mul |
| **Ingest** | **WIRED**, 3 gaps | EMBEDDINGS-REQUIRED hard-fail verified green; dirty-tree reject cannot be forced false-clean by inherited `GIT_CONFIG_*`; DL-250 warning lock is real RANGES-tier. Gaps: DL-234 above; PDF gate caps compiled (`hylla-doc/src/loader.rs:185`); concurrency compiled (`pipeline.rs:78-82`) |
| **Concepts** | **WIRED**, refine ABSENT | prefilter AND judge both on the production path (`concept/src/handlers/link.rs:127,146`); zero/one/many never guesses; group ≠ community. **Refine lowering has no MCP/CLI surface — its atomicity invariant is UNGRADED, not violated** |
| **Prompts** | **UNWIRED** | profile-keyed store reaches only the Tauri editor; **enrichment resolves no template at all**. DL-297 keystone: `Template.body: &'static str + Copy` vs stored `String`, no bridge. `checked_render` (the ⟪HYLLA_DATA⟫ fail-loud fence) has ZERO production callers |
| **MCP** | **WIRED, well-instrumented** | 37 tools; parity is RANGES-tier over the LIVE router, executed green; temporal refusal inventory is **TIER 1** — macro-minted, a new variant fails to COMPILE; skills carry no verdict field |
| **audit.db** | **real db, empty** | third db locked against a corpus-path override; wire-proven on the REAL binary over stdio (`serve_audit_wired.rs`). No production writer; `AuditDb::gc` has no caller; `Retention` has no declaration surface |
| **Tauri app** | **NOT dogfood-ready** | `tauri.conf.json` declares ONE window; only secondary opener is hardcoded to `settings.html`; **zero** graph/kanban openers. 8 real Tauri commands dead-wired. FE drops `prompt_group` entirely → edits land on the DEFAULT profile, the silent cross-profile fallback DL-253 forbids |

---

## CONFORMANCE DEBTS (HYLLA §1 first rule)

Seven, from `HARDCODE_CONFORMANCE_2026-09-08.md`. Sharpest two: `Node::Judge`/`Node::Fusion` are
compiled variants byte-equivalent to `Agent{agent_type}` (`engine.rs:961-968`), so a user's own
composite is rejected at deserialize; and the audit failure taxonomy is a CLOSED 14-mode enum with
`FM-1.1..FM-3.3` baked into the prompt.

---

## WHAT IS EXEMPLARY — cite these as the standard

DL-283 admission ordering is **TIER 1 UNCONSTRUCTIBLE**: `AdmittedRun` private fields, sole mint
`admit_run`, four `compile_fail` doctests PLUS two positive nameability controls so a lock cannot
pass because a path is wrong. · DL-164/289 env refusal **exhaustively destructures**
`HarnessProfile`, so a new env-bearing field fails to compile, and covers `mcp_seed` as well as
`env`. · The trust popup is the one Hylla capability wired end to end in the shipped binary. ·
Embeddings are fully declared with fail-loud `MissingKey` and no substituted default.

---

## OWED BEFORE ANY DOGFOOD CLAIM

1. **DL-234 repair** — highest priority; the only finding that destroys work rather than wasting time.
2. **Run the isolation tier once and retain output.** All six live-harness proofs are `#[ignore]`d
   (`isolation_live.rs`, `workflow_spawner_live_binary.rs`). HYLLA §1 says the isolation default
   "MUST be test-proven"; a tier that never executes proves the mechanism compiles, not that the
   hardening holds. `HYLLA_TEST_HARNESS=1`.
3. **Cross-family Sol pass** on the two fallback-lens BLOCKINGs.
4. **A ruling on `version_pin`:** it is a MANDATORY `String` on `SearchParams` and `GraphNavParams`,
   so a query carrying no temporal information is a DESERIALIZATION ERROR, not an open-window
   answer. HYLLA §1 says absence of temporal information IS the request for latest, with "no
   parameter to add". Deliberate and arguably safer — but it is a letter-level deviation that needs
   a ruling or a §1 correction, not silent divergence.

---

## TOOLING HAZARD FOUND IN PASSING

**`rtk` mangles literal tokens in `rg` output** — observed `generated`→`n`, `view::`→`n`,
`hylla-audit`→`n`. Do not quote piped `rg` output verbatim as evidence; re-derive with `Read` on the
real bytes. This compounds the existing `rtk` 200-result cap.
