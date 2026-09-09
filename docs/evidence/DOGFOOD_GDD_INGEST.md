VERDICT: **REFUTED** — "GDD + ingest are dogfood-ready" does not hold. 1 BLOCKING · 3 MAJOR · 2 MINOR. Most of the surface IS built and wired; one ratified ruling is unimplemented and locked green by the repo's own tests.

**LENS DECLARATION (DL-140):** this is the Opus FALLBACK falsification persona, not Sol. No `codex exec` lens was obtained. Read-only; no file written, no node record written (brief forbids writes). No shell-I/O-preference directive was received this session.

---

## BLOCKING

**B1 · DL-234 is UNIMPLEMENTED: ingest silently DESTROYS a live GDD working band. VERIFIED + EXECUTED.**

- `crates/hylla-ingest/src/pipeline.rs:854-865` — every new-candidate ingest calls `Storage::reconcile_working_band` unconditionally (no override flag, no liveness check).
- `crates/hylla-storage-libsql/src/reconcile.rs:367-387` — that call is `DELETE FROM nodes … version_start >= ?4 AND version_start % ?4 != 0` and the byte-equivalent `DELETE FROM edges`. Pure band arithmetic. Open working rows and closed residue alike.
- The only signal is `tracing::warn!` at `pipeline.rs:871-878`. No typed refusal exists anywhere.

Ruling: `docs/MVP_DECISIONS_LOG.md:8050` (DL-234, dev-ruled 2026-08-23) — **"RULED 1: reconcile REFUSES. It does not delete GDD working rows."** (`:8070`), override cleans inside `apply_ingest_candidate`'s txn (`:8089-8099`). `HYLLA.md` §1 GDD bullet restates it.

**Concrete dogfood failure:** operator has an agent mid-session editing `hylla@main` through `hylla_graph_edit` (working rows at `N*SCALE+1..k`). A concurrent or subsequent `hylla ingest repo` on the same `(artifact_id, branch)` reaches `:862`, deletes the entire working band, warns, and publishes. The agent's next `hylla_gdd_commit` finds no band. Uncommitted edits are unrecoverable. This is verbatim the hazard DL-234 names at `:8067-8068` ("DL-232 clause 4 called routing a live session into reconcile auto-clean a BLOCKING defect; **that IS the shipped path**").

**Executed confirmation** — the repo's tests LOCK the repealed behaviour green:
```
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-ingest \
  -E 'test(reingest_reconciles_stranded_working_band_rows) + test(vectorless_eligible_content_is_rejected_with_zero_nodes_published) + test(vectorless_eligible_reject_leaves_the_reconcile_write_already_executed)'
  Summary [0.067s] 3 tests run: 3 passed, 357 skipped
```
`pipeline.rs:2415` asserts *"the stranded open working row was swept"*; `pipeline.rs:2805-2807` asserts *"reconcile_working_band already swept the residue before eligibility was knowable"* — i.e. the destructive write commits BEFORE the embeddings reject, so a REJECTED ingest still destroys the band. A repair must delete these assertions, not just add a branch.

Tracked, not novel: `docs/HANDOFF.md:2006-2021`. Still a hard dogfood blocker — do not open a GDD session on an artifact you will re-ingest.

---

## MAJOR

**M1 · PDF gate caps are a compiled constant a user cannot override. VERIFIED.**
`crates/hylla-doc/src/loader.rs:185` — `screen_then_parse(bytes, &PdfGateCaps::default(), …)` on the PRODUCTION load path. `gate.rs:89-100` fills all six caps from private consts. `HYLLA.md` §10 hylla-doc: *"GATE CAPS ARE RESOLVED FROM DECLARATION, never defaulted at the call site."* §1 first rule (DL-196/197) makes this a violation even where the values are right.
Absence control: `rg -rn "PdfGateCaps" crates/` returns hits **only** in `hylla-doc/src/{loader.rs,lib.rs,gate.rs}` — zero in `hylla-config`, `hylla-cli`, `hylla-mcp`. Failure: an operator ingesting a legitimate 250-page book or a >`MAX_FILE_BYTES` scan gets a hard `PdfGateError` with **no declaration that can raise the cap**.

**M2 · Ingest concurrency is compiled, not declarable. VERIFIED.**
`crates/hylla-ingest/src/pipeline.rs:78-82` `default_concurrency()`; used at `:585, :618, :649, :685` by every constructor a surface calls. `rg -n "concurrency" crates/hylla-cli/src/cmd/ingest.rs crates/hylla-mcp/src/tools/ingest.rs` → **zero output**. §10 hylla-ingest: *"every concurrency bound MUST be DECLARED, never a compiled constant a user cannot override."* The `IngestPipeline.concurrency` field (`:428`) is a Rust-caller seam, not a declaration. The docstring at `:76-77` states the gap honestly ("absent a tuned config key"), which is why this is MAJOR, not BLOCKING.

**M3 · The DL-250 untrusted-code warning does not reach the FE/desktop ingest surface. VERIFIED with a control.**
`rg -rn "EXECUTE code|trusted code|untrusted" crates/hylla-fe-api/src app/src app/src-tauri/src -i` → **no hit on the warning**. Control: the same pattern DOES hit `crates/hylla-cli/src/cmd/ingest.rs:58-59` and `crates/hylla-mcp/src/registry.rs:446-448`, so the search works.
The surface is real and production: Tauri command `hylla_ingest_start` registered at `app/src-tauri/src/lib.rs:335`, impl `app/src-tauri/src/hylla.rs:160-176` → `FeApi::ingest_start`. DL-250 makes the warning *the entire MVP control* ("a WARNING, NOT A GATE, so it must reach the point of use"). The desktop operator — the one who will actually run the dogfood ingest from the FE launcher `trust.spec.ts` exercises — never sees it. HYLLA's literal wording is "every ingest tool definition and CLI surface", so whether the FE is in scope is arguably ambiguous; the *control-reaches-the-point-of-use* rationale is not.

---

## MINOR

**N1 · Anchor-contract parity was verified against bage `main`, not the pinned tag.**
`crates/hylla-gdd/tests/anchor_contract_parity.rs:12-13`: *"Contract verified live 2026-07-12 against `raw.githubusercontent.com/hylla-io/bage/main/HYLLA_NODE_CONTRACT.md`"*. Pin is `Cargo.toml:44` `tag = "v0.8.6"`. §7 requires reading the contract **at the tag we build against**. The parity test itself is sound (it calls `bage::hashing`/`bage::region` directly, so parity holds by construction) — the defect is the provenance sentence, which would read as verification if bage's `main` had drifted from `v0.8.6`. Also `docs/dep-digests/bage.md` is titled a **v0.7.0** digest.

**N2 · The warning-parity lock is ENUMERATES-tier, and says so.**
`crates/hylla-mcp/src/registry.rs:485-496`: the routed surface is pinned by `the_marked_routed_surface_is_exactly_ingest_and_gdd_abandon_and_is_in_parity` (`:949-954`), which asserts the marked set is exactly `{hylla_gdd_abandon, hylla_ingest}`. A new hazard-bearing tool gets no automatic coverage; the docstring states this explicitly ("no test checks the routed surface against `WARNING_MARKER`'s criterion"). Declared residual → MINOR, not a refutation. M3 is the live instance of the same blind spot on a non-MCP surface.

---

## BUILT + WIRED — verified at bytes, cite these

Production entry point for both legs: `hylla serve` → `crates/hylla-cli/src/cmd/serve.rs:96-104` → `hylla_mcp::serve_stdio(build_server(...))`; `build_server` at `:117-192` wires storage, GDD WAL (`:155`), TrustGate over the real settings.db (`:181`), commit identity (`:176`), audit db (`:177`), and fail-loud EMBEDDINGS-REQUIRED refusal before a byte is served (`:146-151`).

| Capability | State | Evidence |
|---|---|---|
| Two-phase dual-write coordinator reachable from MCP | **BUILT+WIRED** | tool `hylla_graph_edit` registered `registry.rs:332-339`, routed `tools/gdd.rs:1728`; drives the one long-lived `Coordinator` (`tools/gdd.rs:10-11`, `hylla-gdd/src/coordinator.rs:127,177`) |
| `hylla_gdd_commit` = sole commit surface, git through Hylla | **BUILT+WIRED** | `registry.rs:377-384`, routed `tools/gdd.rs:1821`; in-process **gix**, never a shell — `tools/gdd.rs:5232-5236` `gix::open_opts(…, Options::isolated())`, explicit `SignatureRef` `:5519` (never gitconfig), commit-then-promote ordering `:4226,:4377` |
| `hylla_gdd_{abandon,resume,read}` | **BUILT+WIRED** | `registry.rs:385-411`, routed `tools/gdd.rs:1839,1857,1877` |
| Mode-2 metadata legs | **BUILT+WIRED** | `registry.rs:345-376`, routed `tools/gdd.rs:1746-1800` |
| Scaled i64 working snapshots `N*SCALE+seq` | **BUILT+WIRED** | `hylla-model/src/snapshot.rs:50` `SCALE = 1_000_000`; `working()` `:100-107` rejects `seq ∉ 1..SCALE` and checked-muls (typed overflow, never wrap) |
| Working rows UPDATEd in place, CAS/ABA on seq + region_hash | **BUILT+WIRED** | `advance_working_set` called `tools/gdd.rs:2534, 2669`; in-place `UPDATE nodes/edges` at `hylla-storage-libsql/src/advance.rs:749,772,814,1209`; per-node CAS on working snapshot + `region_hash` documented and enforced `tools/gdd.rs:2389-2397` |
| **INV-179** contained-arm ambiguity = typed fail-loud, never silent close | **BUILT+WIRED** | `hylla-gdd/src/reingest.rs:177 AmbiguousContained`, `:193 ContestedContained`; **returned** at `:886, :903, :965`; production call `tools/gdd.rs:2526 reingest_intersection_working_set` |
| `UnmappedGitHead` fails loud with ZERO mutation | **BUILT+WIRED** | raised `tools/gdd.rs:5420`; mapped to `invalid_params` `:1180`; test at `:8390` asserts *"a refused UnmappedGitHead never staged the target tree into the index"* |
| xxHash64 anchor contract vs bage | **BUILT+WIRED** (see N1) | `hylla-gdd/tests/anchor_contract_parity.rs` — Hylla never reimplements normalization; calls `bage::hashing::{norm_hash,raw_hash}` / `bage::region::hash_region` directly; §4 edge-case matrix incl. the `EF BB \r BF` fuzz case `:57-80` |
| LSP-unavailable refusal on code targets, after the trust gate, zero disk touch | **BUILT+WIRED** | `tools/gdd.rs:3723-3747`; tests `:9662, :9795`. Registration surface: `hylla lsp register` (`hylla-cli/src/cmd/lsp.rs:33-58`) — **dogfood precondition: register rust-analyzer or `edit_region` on `.rs` refuses.** Correct per HARDCODES-NOTHING |
| EMBEDDINGS REQUIRED hard-fail | **BUILT+WIRED** | rejection site `hylla-ingest/src/pipeline.rs:1124-1128` `IngestError::MissingEmbeddingDeclaration{eligible_nodes}`; capability/dimension pre-check `:841-851`; contentless carve-out honoured (`:2678` zero-eligible publishes vector-less). **Executed green above.** |
| Dirty-tree typed reject + explicit `allow_dirty` | **BUILT+WIRED** | `pipeline.rs:763-779` → `IngestError::DirtyTree`; non-git root admitted via `NotAGitRepo`, any other git error fail-loud (never silently "clean"); `is_dirty` uses gix `isolated()` so inherited `GIT_CONFIG_*` cannot force false-clean (`git.rs:684-710`) |
| "Ingest only trusted code" on CLI + MCP | **BUILT+WIRED** | `hylla-cli/src/cmd/ingest.rs:58-59`; `registry.rs:446-448`; `tools/ingest.rs:642`. The lock at `ingest.rs:1762-1889` is a genuine **RANGES**-tier check — it walks clap's own tree, covers both renders × three operator spellings, folds wrap-column whitespace, and its docstring `:1812-1821` states its bound honestly ("a leg that starts a language server has to sit under `repo`, or earn its own coverage"; "an MCP tool definition is outside this walk"). Good work; do not weaken it |
| Cross-file import edges | **BUILT+WIRED** | `pipeline.rs:1064 build_cross_file` on the main path; deny-by-default decl-index roles `:1590-1608` |
| Tier-2 surfaces (gh_actions/dockerfile/lockfile) | **BUILT+WIRED** | `pipeline.rs:59-61, :1076` exclusive routing via `surfaces::classify` |
| CLI ingest dispatch | **BUILT+WIRED** | `hylla-cli/src/cmd/mod.rs:140-150` (`Repo`/`Retractions`/`Abandon`) |
| PDF pre-parse gate on raw bytes before pdfium | **BUILT+WIRED** (caps defect M1) | `hylla-doc/src/loader.rs:185` → `screened.rs:51 gate(&bytes, caps)?` — gate runs before parse on the production loader |

---

## Adjacent, outside my subject but load-bearing for dogfood

`hylla-harness`'s spawn path still has no production caller: `rg -n "hylla_runtime" crates/hylla-cli/src` reaches **only** `hylla_runtime::admission::{admit, mint_and_record_root, capability_hash}` (`cmd/workflow.rs:24,137`, `cmd/capability.rs:17,96`) — never `SpawnEngine`/`WorkflowAgentSpawner`. **This does NOT block GDD dogfood**: a human-driven harness with Hylla MCP configured reaches every GDD leg through `hylla serve`. It does block the agent-spawned enrichment/concept legs.

## Commands run
`graph_stats`; `query_graph "GDD two-phase dual-write coordinator commit tool"` (depth 3); then `rg` for locate + `Read` for every cited byte (`registry.rs:320-540`, `serve.rs:60-200`, `pipeline.rs:66-88,720-880,1539-1608`, `reconcile.rs:355-400`, `ingest.rs:40-120,1750-1889`, `anchor_contract_parity.rs:1-80`, `gate.rs:89-100`, `MVP_DECISIONS_LOG.md:8050-8104`, `HANDOFF.md:2006-2035`); one `cargo nextest` run (above). No socket bound, no file written, no git mutation.
