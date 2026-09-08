VERDICT: REPAIRED · node `PG-F` · 11 droplets (PG-F1..PG-F10 + PG-F6b) · findings detail + 4 owed edits in `PG-F.json` comments

**BLOCKING B1 — VERIFIED, FIXED BY SPLIT.** Ingest's only publication call is `crates/hylla-ingest/src/pipeline.rs:1380` → `finalize_ingest_candidate(IngestFinalize)` (`crates/hylla-storage/src/traits.rs:1378`), head published at `crates/hylla-storage-libsql/src/ingest_checkpoint.rs:362-400`; `upsert_artifact` hits in pipeline.rs (:193,:787) are doc comments. `PG-F6` re-scoped to the storage seam (paths = traits.rs + ingest_checkpoint.rs, `-p hylla-storage-libsql -p hylla-storage`), oracle = the head-drift arm. New `PG-F6b` owns ingest threading (`-p hylla-ingest`). `PG-F7`/`PG-F9` re-pointed.

**MAJOR — 8 fixed, 1 escalated, 1 escalated-with-spec.**
- M2 fixed: `EXPLAIN QUERY PLAN` USING-INDEX guard on PG-F2 (artifacts has PK only, `schema.rs:54-60`).
- M3 fixed: retry arm deleted (resume at `pipeline.rs:1188-1211` proved non-discriminating); zero effect now asserted via `Storage::ingest_checkpoint` (traits.rs:1443) = None and `artifact_mutation_epoch` (:1457) unchanged.
- M4 fixed by reframing, `cargo test --doc` deliberately NOT added — a doctest is an external crate and cannot see crate-internal exhaustiveness; instrument is `cargo check -p hylla-search` run in TWO WORLDS with both outputs pasted.
- M5 fixed: coverage limit now says ENUMERATION OF TWO.
- M6 fixed + fork raised: temporal coverage-limit clause on PG-F4 and PG-F5 (`artifact.rs:21-25` non-versioned, overwritten in place).
- M8 fixed: new **PG-F10** — paged facet-filtered artifact read in the `nodes_page` shape, fail-loud trait default; `list_artifacts` (traits.rs:1436) left alone.
- M9 fixed: PG-F9 gains `crates/hylla-cli/tests/ingest_facets_cli.rs`, spawns `CARGO_BIN_EXE_hylla` per `search_after_cli_ingest.rs:38-62`.
- M10 resolved at bytes: `schema.rs` contains no `FOREIGN KEY`, so an orphan node is constructible; PG-F5 fixture must mint one → LEFT JOIN forced, falsifiers unconditional.
- **M1 ESCALATED — needs you.** `unicode-normalization` exists only at `crates/hylla-settings/Cargo.toml:22`; absent from `crates/hylla-model/Cargo.toml` and the workspace manifest. External dep = orchestrator-only. PG-F1 paths now include the manifest; validation_plan carries a PRECONDITION + STOP trigger.
- **M7 UNOWNED, ESCALATED, no blind mint.** Obligation 6 open for MCP `hylla_ingest` (`crates/hylla-mcp/src/tools/ingest.rs`, `IngestParams:305`), fe-api ingest, Tauri ingest (`app/src-tauri/src/hylla.rs`). All in other planners' edit scopes; recommendation recorded (MCP leg as PG-D successor; fe-api+Tauri into PG-G8).

**MINOR** m1–m5 all applied.

**Owed non-writable edits (in PG-F comments):** canonical `sizing` for PG-F6 / PG-F9 / PG-F (node.py appends only), `unknowns`/`seams` text for PG-F6, PG-F6b, PG-F10, and `node.py block <dir> --id PG-D8 --on PG-F10` (I must not edit PG-D8).

**Coordination:** added `PG-F6b blocked_by PG-B5b` (both build `pipeline.rs`).

SHELL-IO SYSTEM-REMINDER: **none received**; nothing refused on that ground. All record writes via `node.py`; production code and git read-only; graphify called first.

---

Hook re-ran `check_nodes.py` cascade-wide (168 nodes, 129 problems). Nothing new for `PG-F`: I already filtered that same run to my prefix before returning.

Disposition of the hook's output:
- **PG-SEAL / PG-XCARGO / PG-A* / PG-B* / PG-C* / PG-D* / PG-E* / PG-NUL* FAILs** — other prefixes, outside my write scope (brief: touch only `PG-F*`). Orchestrator's to route.
- **`PG-F6` / `PG-F9` / `PG-F` canonical-`sizing` FAILs** — not writable: `node.py sizing` appends to `sizing_rederived` and never overwrites canonical (`node.py:452-470`). Exact replacement values are in `PG-F.json` comment 2 (OWED NON-WRITABLE FIELD EDIT 1).
- **`PG-B5b` vs parent `PG-F` on `pipeline.rs`** — parent is a plan node carrying a subject path, not an edit scope; the droplet-level collision is ordered (`PG-F6b blocked_by PG-B5b`, `PG-F7` behind `PG-F6b`).
- **`PG-F10` listed under the PG-E6..E9 Playwright-lane FAILs** — those lanes carry the ordering obligation and are another planner's records; `PG-F10` is cargo-only, no port, no shared corpus.

Problem count fell 139 → 129 across this pass.

---

Same hook output as the prior turn — identical counts (168 nodes, 129 problems, 66 advisories), no new findings, no `PG-F` regressions. Disposition unchanged and already recorded in `PG-F.json` comment 2.

No further action taken. Work is complete:

- **Records edited (all via `node.py`):** `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/` — `PG-F.json`, `PG-F1.json`, `PG-F2.json`, `PG-F4.json`, `PG-F5.json`, `PG-F6.json`, `PG-F7.json`, `PG-F8.json`, `PG-F9.json`; new `PG-F6b.json`, `PG-F10.json`. `PG-F3.json` untouched (verdict marked it VERIFIED HOLDS).
- **Orchestrator decisions owed:** M1 (`unicode-normalization` into `crates/hylla-model/Cargo.toml`, or rule the parse fn stays in hylla-settings), M6 (whether DL-297 requires versioned facets), M7 routing (MCP/fe-api/Tauri ingest facets).
- **Owed non-writable edits:** canonical `sizing` for `PG-F6`/`PG-F9`/`PG-F`; `unknowns`/`seams` text for `PG-F6`/`PG-F6b`/`PG-F10`; `node.py block <dir> --id PG-D8 --on PG-F10`.