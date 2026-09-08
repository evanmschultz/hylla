VERDICT: REFUTED · node `PG-G8-plan-qa-proof-r2` (not recorded — brief forbids any write under `docs/`) · 4 BLOCKING, 2 MAJOR, 1 MINOR

**Round-1 premise correction.** `PG-G8-plan-qa-falsification.json:10,34` — `status: "pending"`, `outcome: null`. R1 falsification never ran. There is no disagreement to adjudicate.

## SUPPORTED

1. **Surface enumeration IS complete.** Derived, not checked: `rg IngestPipeline crates/ app/ -g '*.rs'` minus `hylla-ingest/` → production constructors only at `crates/hylla-cli/src/cmd/ingest.rs:263` and `crates/hylla-mcp/src/tools/ingest.rs:646`; all other hits are doc comments or tests (`hylla-mcp/src/tools/search.rs:1321`, `tools/skill.rs:4173`, `hylla-enrich/tests/real_ingest_regression.rs:170,370`). fe-api reaches ingest via `code_only_pipeline` (`api.rs:17`). Devserver HTTP (`devserver.rs:543`), devserver seed (`devserver.rs:553`) and Tauri (`app/src-tauri/src/hylla.rs:164`, cmd at `:172`, registered `lib.rs:335`) are all CONSUMERS of `FeApi::ingest_start`, not separate pipelines. So `PG-G8.paths` = {mcp `ingest.rs`, fe-api `api.rs`} covers the entire non-CLI production seam set. R1-falsification's named worry (a missed seeding path) is refuted — the seed is inside the seam. **STATED LIMIT: this RANGES over `IngestPipeline`/`code_only_pipeline` constructors at HEAD. A later surface using another constructor is caught by nothing; no node locks the enumeration.**
2. **All three anchors resolve, all `existing` correct.** `docs/MVP_DECISIONS_LOG.md:11913` = "A surface that offers no choice MUST behave as `full`" exact. `HYLLA.md:444` = "BLIND TO TWO FURTHER SURFACES" exact. `devserver.rs` exists; label byte-true (`:549` seed, `:597` before router `:639`).
3. **R1 proof's BLOCKING is closed.** `PG-G8a.json`, `PG-G8b.json` exist; both state sizing (3/75/95/1 and 2/55/75/1).
4. **Premise true.** `hylla-mcp/src/tools/ingest.rs:649-667` — `Ok(report.into())` immediately after pipeline + `record_snapshot_version`; no enrichment.

## BLOCKING

- **B1 · Both children are unbuildable as scoped (DL-259).** Full enrichment needs the composition PG-G7 puts in `crates/hylla-runtime/src/run.rs` (`PG-G7.json:18`). `crates/hylla-mcp/Cargo.toml:12-30` and `crates/hylla-fe-api/Cargo.toml:12-31` carry NO `hylla-runtime`/`hylla-harness` edge (fe-api's `hylla-settings:20` is `optional`, devserver-gated `:45`); `rg hylla_harness|hylla_runtime crates -g '*.rs' -l` returns neither crate. Adding the edge requires the manifest in `paths`; neither droplet names it. Both builders return BLOCKED.
- **B2 · No node mints the shared three-mode type.** `rg 'IngestMode|enum .*Mode'` over `hylla-ingest/src` + `hylla-model/src` → absent (only `ModelError`, a test-local `DriftMode`). PG-G7 = hylla-cli + hylla-runtime; PG-G8a = mcp only; PG-G8b = fe-api only. `PG-G8a.json:24` and `PG-G8b.json:22` both need the type; no droplet can place it where all three surfaces reach.
- **B3 · Parent clause 3 ("asserted at the wire rather than in Rust") is owned by nothing.** `crates/hylla-mcp/tests/` **does not exist**; `PG-G8a.json:34` is `cargo nextest run -p hylla-mcp` = in-process. fe-api's wire is `devserver.rs:639 .route("/ingest", post(ingest_start))`, and `devserver.rs` is not in `PG-G8b.paths`.
- **B4 · The plan's own named blast radius is unowned AND unfixable in scope.** `devserver.rs:596-598` seeds through `ingest_start` BEFORE `SettingsDb::open*` at `:604-613`. A full-default needing a declared route cannot resolve one there — settings is not open and fe-api holds no route source. The fix edits `devserver.rs`, outside every droplet's `paths`.

## MAJOR

- **M1 · Parent clause 2 is unfalsifiable as decomposed.** `PG-G8.json:58` delegates both `GATE_BLIND_SURFACES` steps to the orchestrator — not a node-owned observable. `PG-G8b.json:34` carries only `cargo check --manifest-path app/src-tauri`; per HYLLA.md §2.1 `check` compiles test targets and never runs them. No `pnpm test:e2e`, no tauri `nextest run`.
- **M2 · `PG-G8b.json:23`** asserts the typed error "reaches both the devserver and the desktop callers unchanged" — `devserver.rs` and `app/src-tauri/src/hylla.rs:160-176` are outside its `paths`; no landable assertion.

## MINOR

- **m1 · `PG-G8.unknowns: []`** though DL-296:11937-11949 names three unbuilt dependencies that "gate the ruling absolutely" and orders "Ship the modes only behind a TYPED, LOUD refusal until all three land." Only dependency 2 is tracked (via `PG-G8a.blocked_by: PG-G7`); dependency 3 (prompt layer) is unnamed on this subtree.

## Process

Graphify: `graph_stats` + `query_graph` + `get_neighbors` — done first. Read-only throughout; no `docs/` write, no git mutation, no source edit. **No shell-I/O-preference instruction was delivered to me this session** (no `cat`/`sed -n`/heredoc directive) — nothing to refuse.

Relevant paths: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/PG-G8.json`, `PG-G8a.json`, `PG-G8b.json`, `PG-G7.json`; `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-fe-api/src/bin/devserver.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-fe-api/Cargo.toml`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-mcp/Cargo.toml`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-mcp/src/tools/ingest.rs`.