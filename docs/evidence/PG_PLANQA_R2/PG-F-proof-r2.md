VERDICT: **REFUTED** · node `PG-F-plan-qa-proof-r2` (round 2, terminal) · 1 BLOCKING, 10 MAJOR, 5 MINOR
NOT RECORDED — brief forbids any write under `docs/`, including `node.py`. Findings are this text.
Graphify: `graph_stats` 20079 nodes / 51971 edges / 818 communities.
SHELL-IO SYSTEM-REMINDER: **none received** this session; nothing refused on that ground.

## BLOCKING
**B1 · PG-F6 paths do not cover its own acceptance.** Clause 1 (`PG-F6.json:23`) requires facets persisted *inside the finalize transaction*. The head is published in `crates/hylla-storage-libsql/src/ingest_checkpoint.rs:362-400`, payload type `IngestFinalize` at `crates/hylla-storage/src/traits.rs:1378`, called from `crates/hylla-ingest/src/pipeline.rs:1380`. PG-F6 `paths` = `pipeline.rs` + `tests/pipeline.rs` only; `crates`=["hylla-ingest"]; validation `-p hylla-ingest`. Ingest never calls `upsert_artifact` in production (`rg` in pipeline.rs: hits at :193,:215,:787 are doc comments). Builder BLOCKS. `prod_files: 1` understated (≥3 + port double). Sol r1 [7] VERIFIED STILL TRUE — the 17:34 repair changed the clause, not the paths.

## MAJOR
- **M1 PG-F1 unbuildable in-paths.** `unicode_normalization` at `crates/hylla-settings/src/profile_name.rs:27-28`; declared ONLY at `crates/hylla-settings/Cargo.toml:22` (not a workspace dep); `crates/hylla-model/Cargo.toml:11-18` lacks it; `PG-F1.json:18-23` omits `hylla-model/Cargo.toml`. External dep = orchestrator-only (HYLLA §2; DL-259 carve-out is path-deps only). Unknown [1] names it, no node owns it.
- **M2 PG-F2 index claim unobserved.** Objective says "PLUS an observed index"; neither clause (`:27,:28`) inspects an index or plan. `artifacts` has only the PK (`schema.rs:54-60`). A table-scan impl passes. DL-222 (`MVP_DECISIONS_LOG.md:7597`) is *indexed* columns.
- **M3 PG-F7 zero-effect inference false.** `:23` claims a same-snapshot retry succeeding proves no checkpoint was written. `pipeline.rs:1188-1211` resumes a matching-digest same-candidate checkpoint and finalizes successfully; Applied commits at `ingest_checkpoint.rs:196-206` without head publication. The arm cannot discriminate.
- **M4 PG-F8 clause 2 has no instrument.** "fails to COMPILE" (`:24`) needs `cargo test --doc`/compile_fail; validation_plan is `nextest run -p hylla-search` only and nextest does not run doctests (HYLLA §2.1). Falsifier 2 also needs an unspecified "probe field" edit.
- **M5 PG-F1 coverage limit exceeds instrument.** Claims ranging over "every key type that routes through the shared parse fn"; instrument is one case table applied to the two named types = enumeration of 2. A third routing type is inside the claimed coverage, unreached.
- **M6 Temporal semantics unstated.** `artifacts` is non-versioned, overwritten in place (`artifact.rs:21-25,:54-56`). PG-F4/PG-F5 join it into statements that also carry snapshot predicates (`search.rs:180`; `reads.rs:812`), so a snapshot-pinned facet-filtered read answers with today's facet. No clause, no COVERAGE LIMIT names it.
- **M7 Obligation 6 still uncovered for MCP + Tauri INGEST.** PG-F9 closes CLI; PG-D7/D8 are search/query; PG-G8/G8a/G8b are ingest *modes* — `rg -c 'artifact_type|prompt_group'` over the cascade returns zero hits in PG-G8*.json and every PG-E ingest record. DL-297 §6 (`:12002-12003`) names Tauri, MCP, CLI.
- **M8 PG-D8 push-down has no owning storage change.** `Storage::list_artifacts(&self)` (`traits.rs:1436`) takes no filter/limit and drains a `Vec`; PG-D8 `paths` = hylla-mcp only; PG-F2 unknown [2] explicitly declines a filtered `list_artifacts`. PG-F owns the storage crates.
- **M9 PG-F9 clause 1 is a wire claim with no wire instrument.** Clap acceptance validated only by `nextest run -p hylla-cli`, paths hold no integration test. Precedent: `crates/hylla-cli/tests/search_after_cli_ingest.rs:61` `Command::new(env!("CARGO_BIN_EXE_hylla"))`.
- **M10 PG-F5 falsifier-2 ledger conditional** (`:62` "ONLY IF … builder must confirm"). `nodes` (`schema.rs:71-90`) carries `(artifact_id,branch)` with no FK to `artifacts` (`:54-60`), so it is genuinely open; the guard may be collateral.

## MINOR
m1 `PG-F2.json:61` label "the DL-247 precedent" is byte-false — DL-247 is `MVP_DECISIONS_LOG.md:8855`; the ruling text (`:12004-12006`) names DL-222/DL-224 (objective + block `:64-68` already correct).
m2 `anchor_state:"new"` on three EXISTING files — `PG-F5.json:45-46` (`search.rs`), `PG-F6.json:45-46` (`traits.rs`), `PG-F8.json:44-46` (`search_types.rs`). "new" is existence/bounds-EXEMPT (`node.py:116-125`), so the intent silently disables verification.
m3 PG-F9 `context_blocks: []`; parent PG-F `sizing` all zeros.
m4 PG-F4 falsifier 2 needs "the fixture's third artifact with NULL facets" — the oracle fixture declares two.
m5 PG-F5 guard "byte-identical … before this change" names no preserved expected bytes / two-version harness.

## VERIFIED HOLDS (do not re-litigate)
All 14 cited code/doc anchors resolve at HEAD: `profile_name.rs:53`; `schema.rs:54`,`:370`; `traits.rs:40`; `artifact.rs:106`,`:71`; `search.rs:200`,`:452`,`:163`,`:110`; `reads.rs:346`; `query.rs:79`; `keyword.rs:65`; `pipeline.rs:727`; DL `:11983`,`:12004`,`:12008`,`:7597`.
PG-F4/PG-F5 push-down discriminators are CONSTRUCTIBLE — limit 20 (`search.rs:110`), over-fetch 21 (`:203`), truncation at `:452-461`; `nodes_sql` `ORDER BY node_id ASC` (`reads.rs:819`) makes F5's "sorts after" premise deterministic.
**PG-F3 unknown [1] ANSWERED:** `crates/hylla-test-support/src/contract.rs` already drives `advance_artifact_latest_version` (16 refs) and asserts display_name preservation (`:6962,:7003,:7011`) — the guard is landable as written.
Other artifacts writers are safe by construction: `promote.rs:478` and `ingest_checkpoint.rs:367/380` `ON CONFLICT` set only `latest_version`, so unnamed columns survive; `lib.rs:1427` is test code. PG-F3's COVERAGE LIMIT is honest.
Blocker graph acyclic, no orphans. `PG-F9 ← PG-G6, PG-G7` is a correct same-file serializer on `crates/hylla-cli/src/cmd/ingest.rs`.

## ROUND-1 ADJUDICATION
`PG-F-plan-qa-proof.json` r1 recorded no findings ("truncated in transport") — nothing to adjudicate. Sol r1: BLOCKING[7] STANDS (=B1); BLOCKING[4] PARTLY RESOLVED (PG-F9 closes CLI; M7 residue); MAJORs on F7 zero-effect, index, FK/join, F5 before-state, F8 falsifier, F1 dep, temporal all STAND; the **F6 assertion-ordering MAJOR is STALE** — `PG-F6.json:60` now folds the head read into the same assertion; MINOR DL-247 STANDS, narrowed to one label.

## SIZING (re-derived from records; planner's figures)
F1 3/150/110/4 · F2 3/130/120/4 · F3 1/40/90/2 · F4 2/90/150/2 · F5 2/90/140/2 · **F6 3/110/120/1 ← understated, see B1** · F7 3/90/130/1 · F8 2/60/110/2 · F9 3/60/85/1 · parent PG-F 0/0/0/0.