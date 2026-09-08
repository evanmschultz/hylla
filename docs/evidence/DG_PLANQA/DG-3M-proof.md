VERDICT: SUPPORTED · DG-3M · 0 BLOCKING, 0 MAJOR, 6 MINOR

**Shell-I/O directive: NOT received this session.** All file I/O via Read; searches via `rg`. No `cat`/`head`/`sed`/heredoc used. Nothing written under `docs/`.

## Graphify-first
`graph_stats` (20079/51971) → `query_graph "hylla_ingest MCP tool IngestParams run_ingest mode"` → graph reports `IngestParams` at `ingest.rs:L305` (pre-commit, stale) → re-derived from bytes.

## The three named checks — all VERIFIED

**1. Refusal precedes every storage touch, and the test reads the corpus back. SUPPORTED.**
`crates/hylla-mcp/src/tools/ingest.rs:670-674` is the FIRST statement of `run_ingest`. Re-derived ordering: refusal `:671` < `ArtifactRef::new` `:676` < `Version::parse_semver` `:684` < `self.storage_arc()` `:686` < `next_committed_snapshot` `:695` < `pipeline.ingest` `:711`. Nothing reads or writes storage before `:671`.
Test `an_omitted_mode_is_full_and_refuses_leaving_the_corpus_empty` `:1887-1932` — asserts typed variant `:1913`, wire message `:1919`, `INVALID_PARAMS` `:1924`, **then** `published_nodes(&storage,&artifact)` `:1926` and `nodes.is_empty()` `:1927`. `published_nodes` `:1862-1874` drains `storage.nodes(NodeQuery{scope: Artifact(...)})` over the real `Arc<LibsqlStorage>` — not a stub.
**The `is_none`-style trap is closed by a real positive control:** the SAME helper is asserted `!nodes.is_empty()` at `:1969-1973` in the guard test. The helper demonstrably returns rows, so the zero-rows assertion is a firing assertion, not a vacuous one.

**2. Wire default, not a Rust `Default`. SUPPORTED.**
`:1899-1906` — `serde_json::from_value::<IngestParams>` over a `json!` payload with keys `repo, artifact_id, branch, version, blob_root` and **no `mode`**. `:1907` asserts `params.mode == IngestMode::Full`. The struct field `:372` is `#[serde(default)]` over `#[derive(Default)] #[default] Full` (`:325-341`). Deserialization is genuinely the path exercised — the params handed to `run_ingest` `:1910` are the deserialized ones.

**3. The guard discriminates. SUPPORTED.**
`an_explicit_narrow_mode_is_not_refused_and_still_publishes_nodes` `:1944-1994` drives two arms over the same `fixture_repo()`:
- `Embeddings` `:1963` → `.expect(...)` `:1966`, `out.nodes_written > 0` `:1968`, rows read back non-empty `:1969-1973`.
- `Structural` `:1982` → `expect_err` `:1985`, `matches!(structural, IngestToolError::Ingest(inner) if matches!(**inner, IngestError::MissingEmbeddingDeclaration{..}))` `:1986-1993`.
The two failures are genuinely distinct variants of `IngestToolError`: `EnrichmentUnavailable` (`:98-113`, minted here) vs `Ingest(Box<IngestError>)` wrapping `MissingEmbeddingDeclaration`, raised at `crates/hylla-ingest/src/pipeline.rs:1128` (re-derived; record/report said `1125-1130`). Over-refusal ⇒ the `Embeddings` arm's `.expect` panics AND the `Structural` `matches!` fails. Guard would go red, and can only say NO.

**Exhaustiveness. SUPPORTED at the UNCONSTRUCTIBLE tier.** Exactly ONE match over `IngestMode` in the workspace — `:670-674`, three arms, no `_`. `rg -n "IngestMode" --type rust crates/` returns **zero** hits outside this file, so no other site can absorb a fourth variant. A fourth variant is E0004, not a silent default.

## Gate output — verbatim, with selection counts

```
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-mcp
     Summary [  13.670s] 518 tests run: 518 passed, 0 skipped
```
Narrowed run, **3 selected (not zero)**:
```
    Starting 3 tests across 1 binary (515 tests skipped)
        PASS [   0.048s] (1/3) hylla-mcp tools::ingest::tests::an_omitted_mode_is_full_and_refuses_leaving_the_corpus_empty
        PASS [   0.048s] (2/3) hylla-mcp tools::ingest::tests::the_generated_tool_schema_declares_the_mode_selector
        PASS [   0.060s] (3/3) hylla-mcp tools::ingest::tests::an_explicit_narrow_mode_is_not_refused_and_still_publishes_nodes
     Summary [   0.061s] 3 tests run: 3 passed, 515 skipped
```
```
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-mcp --all-targets --all-features -- -D warnings
cargo clippy: No issues found
CLIPPY_EXIT=0
```
(First clippy invocation was piped to `tail`; re-run unpiped so the exit status is clippy's, not `tail`'s.)

`git status --short -- crates/hylla-mcp/` → empty. The graded bytes are exactly commit `77aa3c1b`.

## DL-296 conformance
`docs/MVP_DECISIONS_LOG.md:11948-11949` (re-derived): *"A `full` default wired over any of these would produce a silent structural-only ingest… Ship the modes only behind a TYPED, LOUD refusal until all three land."* The droplet ships precisely that. Conformant.

## Findings — all MINOR

- **MINOR-1 · clause 2 literal narrowing, DISCLOSED.** Acceptance clause 2 says "an explicit **structural** mode still completes and still publishes nodes". Structural does NOT publish here — it dies at `pipeline.rs:1128`. The builder disclosed this and substituted `Embeddings` as the completing arm. The fix lives in `crates/hylla-ingest/`, outside `paths`; the builder correctly did not widen. Clause met in function and in the discrimination the record's falsifier-2 needs; not in its literal wording.
- **MINOR-2 · clause 3 instrument is in-process, not stdio.** `:2007` calls `server.visible_router_tools()` rather than driving `CARGO_BIN_EXE_hylla` over JSON-RPC `tools/list`. Mitigated to MINOR, not MAJOR: `crates/hylla-mcp/src/lib.rs:718` shows `ServerHandler::list_tools` returns *exactly* that Vec verbatim, so the only untested hop is rmcp's own serialization. Spelling check is a per-token `from_value::<IngestMode>` round-trip `:2026-2036`, not a substring match — correctly avoids the longer-neighbour trap.
- **MINOR-3 · two `validation_plan` tiers skipped, both named.** `cargo check --workspace --all-targets --all-features` and `cargo xtask doc-counts`. The E0004 hazard the first exists for is nil today — `IngestMode` has zero consumers outside this file (rg, above). `doc-counts` checks HYLLA §10's crate table; no crate added. Skips are reported, not booked green.
- **MINOR-4 · sizing drift (telemetry only, DL-241 — not a finding on the count).** Planner: `prod_loc 40 / test_loc 70 / prod_symbols 2 / prod_files 1`. Re-derived from the diff hunks: prod ≈ **+69**, test ≈ **+189** (12 literal-field additions + 13-line helper + 3 tests ≈ 177), `prod_files 1` ✓, `prod_symbols 2` ✓ (`IngestMode`, `EnrichmentUnavailable`; the `mode` field is a third if counted).
- **MINOR-5 · stale `context_block` anchor.** `DG-3M.json:28` cites `crates/hylla-mcp/src/tools/ingest.rs:305` expecting `pub struct IngestParams`; re-derived post-commit that symbol is at **`:347`**. Expected drift from the landed droplet, not a planner defect. **OWED NON-WRITABLE FIELD EDIT** (orchestrator's verb): set that `context_block.ref` to `crates/hylla-mcp/src/tools/ingest.rs:347`.
- **MINOR-6 · commit hygiene, not the builder's.** `77aa3c1b` also carries `crates/hylla-runtime/src/lib.rs` and `crates/hylla-runtime/tests/production_compose.rs` (the live sibling builder's work) plus 8 `docs/evidence/` files. Out of DG-3M's `paths`; the ingest.rs half is cleanly separable and I graded only it. Per instruction I ran no cargo against `hylla-runtime`/`hylla-harness`.

## Not verified / routed upward
- Whether the sibling's `hylla-runtime` half bundled into `77aa3c1b` is itself sound — outside my scope and its lens is live.
- Rustdoc register: `pub enum IngestMode` `:325-341` and `pub mode` `:372` are documented in the dense telegraphic WHY register; no verbose narrative, no dated provenance. PASS.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-mcp/src/tools/ingest.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-mcp/src/lib.rs:718` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-ingest/src/pipeline.rs:1128` · `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG-3M.json`