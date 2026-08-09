# MVP BUILD PLAN — historical rewrite unit design

> **SUPERSEDED 2026-08-05. RETAINED, NOT DELETED.** Active sequencing =
> `docs/HANDOFF.md` §0-NOW; active unit specs = `docs/MVP_EXECUTION_PLAN.md`;
> architecture/quality authority = `HYLLA.md`. Nothing here is current guidance.
> **Do not delete this file:** 13 production source files (plus one test) cite it as spec provenance
> (`rg -l MVP_BUILD_PLAN crates/ app/`), so removing it would orphan those citations.
> Terminology inside is frozen at its writing date and may use retired names
> (e.g. `as_of_version`, a `hylla-edit` crate that was never built).

> **NON-EXECUTABLE STATUS/WAVE OVERLAY (2026-07-23):** this file preserves original rewrite
> rulings and unit acceptance designs. Its wave order, dependency pre-steps, test-model tiers,
> completion language, and model names are historical. Current authority is
> `docs/HANDOFF.md` §0-NOW/§0-GATE +
> `docs/MVP_EXECUTION_PLAN.md` §0-A + `HYLLA.md`, the sole operative authority for every runtime
> (`CLAUDE.md` is a pointer to it).
>
> Current execution (AF32 and QJS1 pushed/CI-green under DL-115 at
> `0c25dc1`, run 30148178750; CS1 A-E2 pushed/CI-green at `8a9c4d9`, run 30156346487,
> after 2,349 local tests, 94.81% line coverage, and 36.88/38 MiB full CLI; E7b-1,
> FE3c-A, and Em4f committed under DL-118 with the quiet gate green at 2,358
> tests / 17 intentional skips, 91.10% line coverage, and 36.93/38 MiB full CLI;
> pushed at `9618523` and exact-SHA CI-green in run 30161306333; DL-119's second
> post-CS1 checkpoint is pushed/CI-green at `8641299`, run 30171933212):
> `E4C-1B` ∥ `E7b-2B→E7c` ∥ `FE3c-C→FE3d` ∥ `EM2B` ∥ `Q4` ∥
> `PR1a→(PR1b ∥ PR1c)` ∥ `WF5C`.
> E4C-1A's typed provider authority/model join is pushed/CI-green; reject-capable production
> wiring remains, and split-policy integration waits for an approved ChangeSet-producing EM2B
> structural core. E8 starts
> after E7c and named prerequisites; QJS1's crash-band rejection is implemented and remains
> a pre-G12 invariant. CS1's exact identity/resolve/submit/pure-refine/MCP prerequisite is
> complete; E7b-1's guarded storage substrate is pushed/CI-green and E7b-2A production submit
> CAS is pushed/CI-green, while storage-backed refine waits for the DL-119 multi-scope
> transaction ruling. FE3c-A and FE3c-B accessible responsive fold are pushed/CI-green, so
> FE3c-C then FE3d remain serial. Em4f is pushed/CI-green with 18/18 live
> viewport acceptance; `3d67756` additionally closes a full-load SQLite BUSY/LOCKED
> create race with a bounded retry around the unchanged atomic insert. The current checkpoint
> quiet gate is green at 2,374 tests / 17 intentional skips, 91.19% line coverage, and
> 36.94/38 MiB full-CLI telemetry; `8641299` / run 30171933212 is green. PR1a implements M0 effective-prompt authority/provenance and non-concept
> wiring; PR1b adds persisted paper/book/ebook kind plus real PDF/EPUB routing; PR1c waits for
> PR1a and wires sense-safe concepts over landed CS1. Registry enumeration is not acceptance. WF5C must
> normalize Codex MCP lifecycle into durable audit rows and prove the generated
> forbidden-tool inventory plus read-only sandbox canary. G12 waits
> for all lanes plus E8 and is the mandatory
> stop + major handoff. It identity-verifies deletion of the separately named legacy dogfood
> file, protects FE3b, allocates an isolated empty data root covering corpus, settings, blobs,
> audit, and GDD WAL, and rebuilds from reproducibly generated real Git history and raw
> mixed-document sources. FE3b's live exact-65,275 camera measurement passed under DL-108 and
> checkpoint `2463d39` is pushed/CI-green. DL-110/DL-111 make exact speed/size values
> measured goals and regression telemetry, not MVP acceptance, merge, or capability vetoes.
> Do not dispatch from the old waves below.
>
> **HISTORICAL FE3b FINDING+STOP (2026-07-24, DL-103; resolved by DL-108):** local renderer/test commit `a66cd3e`
> is static/adversarial green, but the real devserver migrates the ruled exact DB on startup
> (adds E4C-0 `embedding_rejected`, schema version 29→30), changing its SHA before any camera
> sample. **RESOLVED FOR REATTEMPT by DL-104 developer ruling:** the deliberately versioned
> post-E4C-0 fixture `fe3b-e4c0-schema30-v1` is authoritative. Two independent migrations
> produced identical bytes; normal restart is byte-idempotent; tracked manifest:
> `docs/fixtures/FE3B_E4C0_FIXTURE.json`. DL-105 separately resolves Vite 8 choosing
> `gl-bench`'s non-ESM browser file via an exact alias to its shipped ESM entry, with Cosmos
> 3.3.0 bytes unchanged. DL-106's developer-approved single config-backed repeat authority
> landed at `021c960`. **HISTORICAL DL-107 FINDING+STOP:** the next exact run measured six live camera
> samples at 28.5–49.6ms, all strictly under 2s with every JSON invariant green, but a later
> affected-suite launch erased the default Playwright output before complete independent
> trace/screenshot audit. **RESOLVED by DL-108:** isolated canonical output retained 28/28
> independently audited artifacts; the exact rerun measured 28.2–37.4ms and the headed
> affected suite passed 37 with 23 intentional skips. FE3b is green, pushed, and CI-green;
> its quiet
> Rust gate passed 2,295 tests, 94.73% coverage, and 36.77/38 MiB; checkpoint `2463d39`
> is pushed and CI-green in run 30134865586.

# Orchestrator rulings (2026-07-07, pre-wave-1; historical)

Rulings on the original plan's open forks, made before dispatch; builders at that checkpoint
built to these. Current work uses the active overlays above.

1. **LSP reference edges: DEFERRED past MVP.** Wave 2 builds containment + import edges
   structurally (tree-sitter via bage) tagged INFERRED; LSP-resolved cross-file reference
   edges are a fast-follow, not slice one. (Planner recommendation accepted; consistent
   with LESSONS §6 which never forced LSP into the first slice.)
2. **schemars bumped 0.8 → 1.2 in the workspace** — rmcp 2.1.0 requires schemars ^1.0
   (verified live on crates.io/docs.rs). Already applied.
3. **rmcp 2.1 wiring verified live** (docs.rs): `#[tool_router(server_handler)]` + `#[tool]`,
   `Parameters<T>` (schemars) inputs, `Json<T>` structured returns, `.serve(stdio()).await`
   + `.waiting().await`. U4.4 builds to this, re-verifying only if compilation disagrees.
4. **libsql core-only confirmed sufficient**: FTS5 (`-DSQLITE_ENABLE_FTS5`) and native vector
   (`F32_BLOB`/`FLOAT32(n)` + `libsql_vector_idx` + `vector_top_k`) are compiled
   unconditionally into libsql-sys. U1.9 still proves both with live smoke tests.
5. **bage digest corrections (verified against v0.7.0 source)**: `outline()` returns
   `Vec<Symbol>` (no region_hash) — use `read_blocks()` for hash-anchored `Block`s;
   `check_drift`/`DriftStatus` live in `bage::edit` (not `bage::region`); data grammars
   (JSON/YAML/TOML/XML/HTML/CSS) DO produce outline entries (digest gotcha was wrong).
   reqwest 0.13 renamed `rustls-tls` → `rustls` (workspace already fixed).
6. **Second embedded-engine candidate DROPPED entirely** (dev ruling 2026-07-12). libsql is
   the sole backend; the earlier wave-8 re-check directive is void.

All crate scaffolds + workspace deps for every wave are already landed (orchestrator
pre-step complete).

---

Grounded historical snapshot: the workspace Cargo.toml resolved the eval doc's crate-naming
fork (`hylla-model`, `hylla-storage-libsql` for libsql) and pinned every dependency. The
original build plan follows for unit-design provenance; it is not current sequencing.

---

# Hylla Rust MVP — Dependency-Leveled Build Plan

## Preamble: locked rulings this plan encodes (do not relitigate)

The 5 "load-bearing open questions" the eval doc flagged are already resolved by `RUST_REWRITE_LESSONS.md §6` and the workspace Cargo.toml — this plan builds to the resolutions, not the questions:

1. **Edit leg = IN** (Wave 5, first-slice product identity).
2. **Embedded backend = libsql 0.9.30 now** (`hylla-storage-libsql`; wraps libsql). No second adapter (dev ruling 2026-07-12). FTS5 + vector are baked into `libsql-sys` unconditionally — search is a **thin projection over the storage trait**, not a separate index engine.
3. **Node-ID = persistent slug registry** (stable-on-first-encounter, store-backed) + rename alias edges (§6.9).
4. **Versioning = REAL time-travel** — window-closing inside atomic `apply()`; `as_of_version` reads return history rows.
5. **PDF = pdfium bundled per-platform** (pdfium-render, tag `chromium/7934`).

**Crate naming is authoritative from the live `Cargo.toml`**, which supersedes the eval doc's synthesis inconsistency (`hylla-model` not `hylla-core`; `hylla-storage-libsql`).

**Per-wave orchestrator pre-step (governance, not a build unit):** scaffold each NEW crate's `Cargo.toml` + add the workspace `members` entry + wire the workspace deps listed for that wave BEFORE dispatching builders. Builders never touch any `Cargo.toml`.

**Test tiers (naming used in every acceptance block):**
- **fast** = in-process libsql + real bage parse + real-data fixtures, runs in default `cargo nextest run`. There is NO storage container tier — storage is embedded/in-process only.
- **llm** = `#[ignore]`-gated real Ollama (`/v1`) + Haiku opt-in; never a behavioral mock.
- **playwright** = FE e2e against the real axum devserver / tauri-driver.
- Gate = `cargo xtask ci` (fmt + clippy -D + nextest + llvm-cov floor 70%). NO behavioral mocks anywhere; fakes only as real-data providers or observation spies.

---

## GLOBAL: workspace deps to add up front (orchestrator, before the named wave)

| Dep | Version (verify latest-stable at wave start) | Crates that consume it | Add before |
|---|---|---|---|
| `petgraph` | latest stable | hylla-enrich, hylla-search | Wave 3 |
| `serde-sarif` | latest stable (UNVERIFIED maint — verify) | hylla-findings | Wave 5 |
| `pdfium-render` | 0.9.x | hylla-doc | Wave 2 |
| `image` | latest stable | hylla-doc | Wave 2 |
| `axum` | latest stable | hylla-fe-api | Wave 7 |
| `uuid` (feature `v4`) | latest stable | hylla-model (RunId), hylla-mcp | Wave 1 |
| `tauri` + `tauri-build` | 2.11.x | app/src-tauri (SEPARATE Cargo, not workspace member) | Wave 7 |

Already present (reuse `{ workspace = true }`): tokio, futures, async-trait, serde, serde_json, schemars, toml, thiserror, anyhow, tracing(+subscriber), time, sha2, xxhash-rust, camino, smol_str, libsql, bage, rayon, ignore, rmcp, reqwest, clap, insta, tempfile, pretty_assertions.

**Flag to orchestrator before Wave 4:** confirm `schemars` version compat between the workspace pin (`0.8`) and `rmcp 2.1` (its derive path uses `schemars::JsonSchema`). If rmcp 2.1 requires schemars 1.x, bump the workspace pin — this is a hard blocker for the MCP crate. Verify against `docs.rs/rmcp/2.1.0` deps.

---

## WAVE 1 — model + storage trait + contract suite + libsql adapter + config

**Goal:** the hexagonal foundation — pure data shapes, the single `Storage`/`BlobStore` trait surface, the executable contract suite the storage adapter must pass, the libsql adapter passing it (real time-travel + no-silent-caps + FTS/vector), and the sole config reader.

| id | name | crate(s) | file scope | acceptance (test cmd) | blocked_by | deps |
|---|---|---|---|---|---|---|
| U1.1 | model-identity | hylla-model | `src/{lib,artifact,version,scope,slug,ids}.rs` | ArtifactRef=(artifact_id,branch) both-non-empty-or-error; Version window (version_start/end, forward-only comparator); slug derivation matches §6.9 vectors (`## Quick Start`→`quick-start`, intra-file `overview`/`overview-2`); NodeId hierarchical-ID builder. `cargo nextest run -p hylla-model` | — | uuid |
| U1.2 | model-graph | hylla-model | `src/{node,edge,enrichment,locator,blob,drift}.rs` | NodeCore/Node/Edge with 6 flat `enrichment_*` predicates + `algo_provenance`/`confidence`/`confidence_tier`(EXTRACTED/INFERRED/AMBIGUOUS); locator bundle (file_path,start/end byte/line/col,region_hash,file_raw_hash,file_norm_hash all xxHash64); `Validate()` all-or-nothing (zero writes if any item invalid); BlobRef={hash,content-type,byte-len}. `cargo nextest run -p hylla-model` | U1.1 | — |
| U1.3 | model-read | hylla-model | `src/{query,page,cursor,changeset,report,search_types}.rs` | `Page{items,next_cursor,truncated}`; NodeQuery/EdgeQuery carry `as_of_version:Option`; SearchQuery has plural `fields`+`imports` facet+`language`; `ChangeSet{scope,evict_file_paths,nodes,edges}`; ApplyReport. Truncated flag serde round-trips. `cargo nextest run -p hylla-model` | U1.2 | — |
| U1.4 | storage-trait | hylla-storage | `src/{lib,error,traits,blob}.rs` | `Storage` trait exactly per eval sketch (`apply` sole write; `nodes`/`edges` BoxStream default + `*_page(NonZeroU32,Option<Cursor>)`; `search`; `vector()->Option<&dyn VectorIndex>`); `BlobStore` trait; typed `StorageError` (thiserror, NO string-match — `ErrArtifactNotFound` variant). Compiles, no impl. `cargo nextest run -p hylla-storage` | U1.3 | — |
| U1.5 | storage-contract-suite | hylla-test-support (NEW) | `src/{lib,contract,fixtures}.rs` | Generic `storage_contract_suite<S>(mk)` async fn asserting: apply atomicity (all-or-nothing on validation fail), get_node/stream/page parity, cursor-drain completeness, **no-silent-cap** (unlimited stream returns ALL of a >100-row fixture; only explicit limit truncates + sets `truncated`), forward-only reject, `as_of_version` returns closed history row, search+vector recall. Compiles + self-test on a trivial in-mem impl. `cargo nextest run -p hylla-test-support` | U1.4 | — |
| U1.6 | blob-fs | hylla-blob-fs | `src/{lib,store}.rs` | content-addressed `.hylla/blobs/<sha256>` put/get; dedup (same bytes→one file); returns `{hash,content-type,byte-len}`; rejects bytes-in-graph. `cargo nextest run -p hylla-blob-fs` | U1.2, U1.4 | — |
| U1.7 | libsql-apply+schema | hylla-storage-libsql | `src/{lib,schema,apply,artifact}.rs` | libsql in-process; `ensure_schema`; `apply(ChangeSet)` in ONE txn with **window-closing** (identity-triple upsert closes prior `version_end`, opens new row — history row physically exists); artifact CRUD returns `ErrArtifactNotFound` not zero-nil. fast integration: apply→history row present. `cargo nextest run -p hylla-storage-libsql` | U1.4 | libsql |
| U1.8 | libsql-reads | hylla-storage-libsql | `src/{reads,cursor,page}.rs` | `nodes`/`edges` streams cursor-drained (no `first:100`); `*_page` honors NonZeroU32 + emits Cursor + `truncated`; `get_node`; `as_of_version` reads see closed rows. fast: >100-node fixture fully drained. `cargo nextest run -p hylla-storage-libsql` | U1.7 | — |
| U1.9 | libsql-search+vector | hylla-storage-libsql | `src/{search,vector}.rs`, `tests/contract.rs` | FTS5 virtual table keyword search + libsql `FLOAT32(n)`/`libsql_vector_idx`/`vector_top_k` vector search behind `search()`+`vector()`; `language` field on hits. **RUNS `storage_contract_suite` and passes.** `cargo nextest run -p hylla-storage-libsql` (incl. a real `CREATE VIRTUAL TABLE ... USING fts5` smoke — FTS5 syntax UNVERIFIED live, prove here). | U1.8, U1.5 | — |
| U1.10 | config | hylla-config (NEW) | `src/{lib,layers,cascade,provenance,thresholds}.rs` | SOLE reader of `std::env`/TOML; fail-loud layered cascade (most-specific-wins, provenance-tracked); **per-model embed/judge thresholds** live here (never a constant); `deny_unknown_fields`. Missing required key = loud error, never silent default. `cargo nextest run -p hylla-config` | U1.1 | — |

**Parallelism map:** L0 `U1.1` → L1 `U1.2 ∥ U1.10` → L2 `U1.3` → L3 `U1.4` → L4 `U1.5 ∥ U1.6 ∥ U1.7` → L5 `U1.8` → L6 `U1.9`. (U1.10 can float from L1 onward.)

**Exit gate:** `cargo xtask ci` green; `hylla-storage-libsql` passes the full `storage_contract_suite`; a >100-row read returns every row (no silent cap); a history row exists after a second apply and `as_of_version` returns it.

---

## WAVE 2 — ingest (bage) + blobstore + pdfium doc

**Goal:** real bage-driven structural ingest of a repo into the store with hierarchical IDs + stable-slug registry, plus lossless multimodal PDF ingestion (Layer0 blob / Layer1 page PNG / Layer2 text) and markdown section chains.

| id | name | crate(s) | file scope | acceptance (test cmd) | blocked_by | deps |
|---|---|---|---|---|---|---|
| U2.1 | parser-port | hylla-ingest (NEW) | `src/{lib,parser.rs}` | wrap `bage::parser::Adapter` + `bage::inspect::outline`; `Lang::for_path` routing (TOTAL, Text fallback); emit ParsedFile of decl Blocks carrying `region_hash` + full locator bundle. **Pins bage parity vectors** (`xxh64("")=ef46db3751d8e999`, `"hello world\n"=5215e13b207d6d8c`, normalize(v4)). fast: Rust fixture→decl blocks; JSON→empty-outline-but-file-hash. `cargo nextest run -p hylla-ingest parser` | U1.2 | bage |
| U2.2 | walker+router | hylla-ingest | `src/{walker,router,skiplist}.rs` | `ignore`-crate gitignore-aware walk; literal-only skip-list w/ `test_skip_list_no_duplicates`; route by byte-addressability (code/text→bage, pdf/epub→DocLoader). fast: fixture repo walk honors skip-list, manifests NOT skipped. `cargo nextest run -p hylla-ingest walker` | U2.1 | — |
| U2.3 | code-builder | hylla-ingest | `src/builder/{code,ids,registry}.rs` | build NodeCore + containment + import edges (tag INFERRED where no LSP); hierarchical §6.9 IDs; **store-backed stable-slug registry** (reads prior graph state) + `section-rename`/decl-rename alias edges. fast: re-ingest a renamed decl → alias edge, old ID still resolves, summaries not orphaned. `cargo nextest run -p hylla-ingest builder::code` | U2.1, U1.1, U1.8 | — |
| U2.4 | doc-loader-pdfium | hylla-doc (NEW) | `src/{lib,loader,render,text}.rs` | `DocLoader` impl: Layer0 raw blob (hashed), Layer1 per-page PNG blob (pdfium `render_with_config`), Layer2 per-page text (`PdfPageText` — verify exact accessor chain first). llm/asset tier: real small PDF fixture→N pages w/ blob refs+text (`#[ignore]` if pdfium lib absent, loud SKIP). `cargo nextest run -p hylla-doc` | U1.2, U1.6 | pdfium-render, image |
| U2.5 | doc-builder | hylla-ingest, hylla-doc | `hylla-ingest/src/builder/{doc,docload}.rs` | markdown §6.9 section slug-chain (via bage markdown outline) + rename alias; `doc.Doc→doc.Page` spine from DocLoader (Position==nil for non-byte-addressable). fast: markdown→section chain; asset: arxiv PDF fixture→doc/page nodes. `cargo nextest run -p hylla-ingest builder::doc` | U2.4, U2.1 | — |
| U2.6 | ingest-pipeline | hylla-ingest | `src/{pipeline,runner,report}.rs` | `IngestPipeline.ingest(repo,ref,version)` wiring parser+doc+builders+`storage.apply`+blobs; typed `IngestReport` with **real non-zero counts**; forward-only guard rejects earlier-commit re-ingest with structured error. fast integration (libsql): ingest fixture repo→graph populated, counts>0, second lower version rejected. `cargo nextest run -p hylla-ingest pipeline` | U2.2, U2.3, U2.5, U1.7 | — |
| U2.7 | surfaces | hylla-ingest | `src/surfaces/{gh_actions,dockerfile,lockfile}.rs` | `SurfaceWalker` trio → BuildOutput nodes for `.github/workflows`, Dockerfile, lockfiles. fast: fixtures→surface nodes with source locators. `cargo nextest run -p hylla-ingest surfaces` | U2.2 | — |

**Parallelism map:** L0 `U2.1` → L1 `U2.2 ∥ U2.4` → L2 `U2.3 ∥ U2.5 ∥ U2.7` → L3 `U2.6`.

**Exit gate:** `cargo xtask ci` green; end-to-end fast ingest of a real fixture repo into libsql with non-zero IngestReport; re-ingest of a renamed decl produces an alias edge (ID-stability proven); arxiv PDF fixture ingests to doc/page spine with page-image + text blobs.

---

## WAVE 3 — LLM seam + enrichment gate/ready-queue + concepts/analogy

**Goal:** the agent-driven enrichment substrate (containment gate + per-node ready-queue + eligibility) and the killer-feature concept/analogy pipeline (embeddings PREFILTER + LLM pairwise VERDICT, per-model thresholds), all drivable via store-backed handlers. Ready-queue is per-node (blocked ONLY by immediate children + deps, SPEC §7.1); levels = metadata, never a dispatch barrier.

| id | name | crate(s) | file scope | acceptance (test cmd) | blocked_by | deps |
|---|---|---|---|---|---|---|
| U3.1 | llm-seam | hylla-llm (NEW) | `src/{lib,traits,openai_compat}.rs` | `Embedder`/`ChatModel`/`AnalogyJudge` traits (with `model_id`/`prompt_version`); OpenAI-compat reqwest adapter (Ollama `/v1`). fast: request/response serde (pure, not a behavioral server mock). llm: real Ollama embed+generate round-trip `#[ignore]`. `cargo nextest run -p hylla-llm` | U1.1 | — |
| U3.2 | enrich-gate | hylla-enrich (NEW) | `src/{lib,gate,policy}.rs` | pure `containment_complete(node,children,summaries,ineligible)`→REJECT if any containment child unsummarized; `EligibilityPolicy.classify` (decls/files/pkgs eligible; anonymous blocks ineligible). fast: rejects incomplete, accepts once filled, ineligible-child treated as satisfied. `cargo nextest run -p hylla-enrich gate` | U1.2 | — |
| U3.3 | enrich-plan | hylla-enrich | `src/{plan,ready,scc}.rs` | `EnrichmentPlan.from_graph` level assignment (METADATA only) + Tarjan SCC collapse (petgraph `tarjan_scc`); `ready()` per-node ready-queue (node dispatchable when its IMMEDIATE children + deps are `enriched`\|`enrichment_ineligible` — NEVER gated on level completion, SPEC §7.1); multi-root/disjoint-subtree independence; cross-level non-SCC cycle = fail-loud. fast: per-node unblock (ready node with incomplete level still dispatches), multi-root independence, SCC collapse, cycle fail-loud. `cargo nextest run -p hylla-enrich plan` | U3.2 | petgraph |
| U3.4 | enrich-handlers | hylla-enrich | `src/handlers/{context,submit,ready}.rs` | store-backed logic for `hylla_enrichment_context` (containment children+summaries), `hylla_submit_summary` (child-completeness-gated write of 6 enrichment predicates), `hylla_enrichment_ready` (READY-NOW dep-satisfied set — every node whose immediate children+deps are satisfied at query time; NOT a completed-level batch, SPEC §7.1). fast integration (libsql): submit rejected until children done, then accepted; ready returns per-node ready-NOW set (a node at an incomplete level appears once its own deps are done). `cargo nextest run -p hylla-enrich handlers` | U3.3, U1.7 | — |
| U3.5 | concept-core | hylla-concept (NEW) | `src/{lib,slug,candidate,mint}.rs` | concept `slug`=concept_id; ONE-global-node-per-slug upsert (2nd artifact→edge to existing node, never dup); candidate gating; edge minting with full provenance (`algo_provenance`,`confidence`,`confidence_tier`,human-curated-wins). fast: slug collapse, provenance fields present. `cargo nextest run -p hylla-concept` | U1.2 | — |
| U3.6 | analogy-pipeline | hylla-concept | `src/analogy/{prefilter,verdict,threshold}.rs` | embeddings PREFILTER (Embedder over concept SUMMARIES, not labels) ranks candidates within a budget; LLM pairwise VERDICT (AnalogyJudge); thresholds from `hylla-config` per-model (NOT a constant). fast: prefilter ranking deterministic + threshold sourced from config; llm: real judge `#[ignore]`. `cargo nextest run -p hylla-concept analogy` | U3.5, U3.1, U1.10 | — |
| U3.7 | concept-handlers | hylla-concept | `src/handlers/{submit,link}.rs` | store-backed `hylla_submit_concepts` (+`expresses` edges) / `link_corpus` mint. fast integration (libsql): submit→global concept nodes + expresses edges; re-submit same slug→converges. `cargo nextest run -p hylla-concept handlers` | U3.5, U1.7 | — |

**Parallelism map:** L0 `U3.1 ∥ U3.2 ∥ U3.5` → L1 `U3.3 ∥ U3.6 ∥ U3.7` → L2 `U3.4`.

**Exit gate:** `cargo xtask ci` green; gate refuses an incomplete parent then accepts it (real store); per-node ready-queue dispatches a node the instant its immediate children + deps are satisfied (level incompleteness never blocks it, SPEC §7.1) with SCC collapse; concept slug collapses to one node across two artifacts; analogy threshold is read from config, never hardcoded.

**Wave-3 follow-up stubs (plan detail deferred to post-gap-analysis):**

- **U3.8 (stub) — concept-refinement phase** (`hylla-concept`): per-artifact prune/dedup/split/repoint pass + concept→concept edges over existing membership (SPEC §4.11.1 phase 2). No new member extraction.
- **U3.9 (stub) — cross-artifact concept phase** (`hylla-concept`): standing scheduled/post-ingest pass; auto third-party-dep concept nodes for code; embeddings PREFILTER + LLM VERDICT (SPEC §4.11.1 phase 3).
- **U3.10 (stub) — structural-phase content embeddings** (`hylla-ingest` × `hylla-llm`): compute `content` embedding at node creation; structural-exit guarantee every node carries a content vector (SPEC §6.3.2).
- **U3.11 (stub) — paper chunk-node ingestion** (`hylla-doc`): 500–1000-char paragraph-aligned chunk nodes, deterministic artifact/page/section/chunk IDs, identical bottom-up machinery (SPEC §6.6.7).
- **U3.12 (stub) — prompt-template fence contract** (`hylla-llm` × `hylla-enrich`): injection-fence + concise-register on every prompt template (SPEC §6.3.3).

---

## WAVE 4 — search + analytics + skills + MCP (rmcp) + CLI

**Goal:** the MCP surface — search-first, graphify-parity analytics, deterministic skills, scope-gated typed tools with GENERATED docs — plus the CLI. **Search-first invariant lands here.**

| id | name | crate(s) | file scope | acceptance (test cmd) | blocked_by | deps |
|---|---|---|---|---|---|---|
| U4.1 | search-projection | hylla-search (NEW) | `src/{lib,keyword,vector,imports,rank}.rs` | thin projection over `Storage::search`; `imports` filter + `hylla_imports_find` reverse-lookup; qualified-identifier tokenization ranks import/usage first; behavior-over-data-carrier bias; token budget + reported elisions. fast (libsql): NL query returns right nodes (beats substring); imports.find works; `language` on every hit. `cargo nextest run -p hylla-search` | U1.9 | — |
| U4.2 | analytics | hylla-search | `src/analytics/{god_nodes,shortest_path,stats,community}.rs` | graphify-parity: `god_nodes` (global degree/centrality), `shortest_path`, `graph_stats`, `get_community`. fast (libsql): parity assertions on fixture corpus. `cargo nextest run -p hylla-search analytics` | U1.8 | petgraph |
| U4.3 | skill-core | hylla-skill (NEW) | `src/{lib,skilldef,group,suggest,scope}.rs` | TOML `SkillDef`; bounded-BFS `GraphGroup` (truncation REPORTED, never silent); deterministic `suggest_next`; `ScopeRegistry`/`ScopeProvider` (no hardcoded scope-key switch). fast: skill-def parse, BFS bound reported, suggest_next determinism, provider-not-verdict (returns group+findings+suggested_next+UNKNOWNS, never a verdict). `cargo nextest run -p hylla-skill` | U1.8 | — |
| U4.4 | mcp-skeleton | hylla-mcp (NEW) | `src/{lib,scope,registry,error,view,filter}.rs` | rmcp `#[tool_router(server_handler)]` + stdio (`transport-io`); mandatory §1.1.16 scope gate (kinds/language allow-deny, out-of-scope-write raised); typed IO via `Parameters<T>`/`Json<T>`; **GENERATED tool docs from the registry table (§1.1.26)** with a test asserting docs==registry. **VERIFY rmcp serve/stdio call-site + schemars compat FIRST.** fast: `tools/list` reflects scope; doc-drift test. `cargo nextest run -p hylla-mcp` | U1.4 | uuid |
| U4.5 | mcp-read-tools | hylla-mcp | `src/tools/{search,read,analytics,link}.rs` | `hylla_search`/`hylla_node_full`/`hylla_graph_nav`(tunneling)/`hylla_imports_find` + analytics tools wired. fast integration: stdio JSON round-trip returns typed results, scope-filtered. `cargo nextest run -p hylla-mcp read` | U4.4, U4.1, U4.2 | — |
| U4.6 | mcp-enrich+concept+skill-tools | hylla-mcp | `src/tools/{enrich,concepts,skill}.rs` | enrichment trio + `hylla_submit_concepts` + `hylla_skill_run`/`hylla_skill_list` wired (wire-name discipline, clean break — no aliases). fast integration: enrichment submit gated over stdio; skill run returns GraphGroup. `cargo nextest run -p hylla-mcp enrich` | U4.4, U3.4, U3.7, U4.3 | — |
| U4.7 | mcp-ingest-tool | hylla-mcp | `src/tools/ingest.rs` | privileged `hylla_ingest` (`full` tier only) → IngestReport. fast integration: ingest fixture over stdio→counts. `cargo nextest run -p hylla-mcp ingest` | U4.4, U2.6 | — |
| U4.8 | cli | hylla-cli (NEW) | `src/{main,cmd/*,report}.rs` | clap tree (`serve` stdio, `ingest`, `skill`, `config show`); typed `Report` + global `--json`; transport-injected server construction; **stdout protocol purity** on `serve` (no log bleed into stdio). fast: `--json` shape snapshot (insta); serve stdout-purity test. `cargo nextest run -p hylla-cli` | U4.4, U4.7, U1.10 | — |

**Parallelism map:** L0 `U4.1 ∥ U4.2 ∥ U4.3 ∥ U4.4` → L1 `U4.5 ∥ U4.6 ∥ U4.7` → L2 `U4.8`.

**Exit gate:** `cargo xtask ci` green; `hylla serve` over stdio answers `hylla_search` with the right nodes on a real ingested fixture (search-first proven); generated tool docs match the registry (doc-drift test passes); skill returns a bounded GraphGroup with reported elisions.

---

## WAVE 5 — GDD edit leg + checks/findings/deps (vuln JOIN)

**Goal:** the file-first two-phase dual-write coordinator over bage's `Session` (region_hash OCC, drift taxonomy, structural-only re-ingest), plus the SARIF-ingest cross-surface vulnerability JOIN.

| id | name | crate(s) | file scope | acceptance (test cmd) | blocked_by | deps |
|---|---|---|---|---|---|---|
| U5.1 | gdd-coordinator | hylla-gdd (NEW) | `src/{lib,coordinator,resolve,drift}.rs` | `Coordinator` over `bage::session::Session` (prepare/commit/rollback, WAL dir); `node_id→Region` resolution under per-file lock; region_hash OCC (conflicting same-node edit→hard reject); drift taxonomy via `bage::resolve` (Exact/Shifted/Conflict/Ambiguous) + `check_drift`. fast: bage parity vectors match; Shifted uses new offset; Conflict/Ambiguous reject. `cargo nextest run -p hylla-gdd` | U1.2, U2.1 | — |
| U5.2 | gdd-reingest | hylla-gdd | `src/{reingest,rename}.rs` | incremental **structural-only** re-ingest of `EditResult` (CST/ranges/hashes — NOT full enrichment); rename = version-window transition migrating all edges in one commit. fast integration (libsql): edit→changed-range reingest updates graph; assert enrichment pipeline NOT fired; rename closes old `version_end`, no orphaned edges. `cargo nextest run -p hylla-gdd reingest` | U5.1, U2.6 | — |
| U5.3 | gdd-mcp-tools | hylla-mcp, hylla-gdd | `hylla-mcp/src/tools/{gdd,shadow}.rs` | `hylla_graph_edit.{add_node,add_edge,update_metadata,remove_edge}` + `hylla_shadow.{copy,delete,diff,merge}` wired, scope-gated writes (`out-of-scope-write`). fast integration (stdio): mode-2 edit prepares/commits; out-of-scope write rejected. `cargo nextest run -p hylla-mcp gdd` | U5.1, U4.4 | — |
| U5.4 | findings-sarif | hylla-findings (NEW) | `src/{lib,sarif,finding}.rs` | falsifiable `Finding` (requires `reasons[]`+`source_location`); SARIF 2.1.0 interchange round-trip. fast: SARIF 2.1.0 sample round-trips; a finding without reasons/location fails validation. `cargo nextest run -p hylla-findings` | U1.2 | serde-sarif |
| U5.5 | checks-graphcheck | hylla-checks (NEW) | `src/{lib,graphcheck,sarif_ingest,topology}.rs` | flat `GraphCheck` trait over graph queries; SARIF INGEST primary (lands external findings onto graph nodes); native topology checks (god-object/fan-in-out); never runs a test runner (§1.1.14). fast integration (libsql): ingest zizmor/OSV SARIF onto nodes; topology check flags a fixture god-object. `cargo nextest run -p hylla-checks` | U5.4, U1.8 | — |
| U5.6 | deps-drift | hylla-deps (NEW) | `src/{lib,manifest,drift,join}.rs` | `ManifestParser`/`DriftChecker` (Cargo + Go + npm ecosystems); **cross-surface vuln JOIN** (dep ⇄ CI ⇄ Dockerfile findings on one graph, queryable together). fast integration (libsql): 3 drift kinds + a JOIN query spanning dep+workflow surfaces. `cargo nextest run -p hylla-deps` | U1.8, U5.4 | — |

**Parallelism map:** L0 `U5.1 ∥ U5.4` → L1 `U5.2 ∥ U5.5 ∥ U5.6` → L2 `U5.3`.

**Exit gate:** `cargo xtask ci` green; a region-anchored edit commits file-first then reingests structurally without firing enrichment; a concurrent same-node edit hard-rejects (OCC proven); external SARIF findings JOIN across dep+CI+Docker surfaces on one graph.

---

> **WAVE 6 REMOVED (dev ruling 2026-07-10):** the prior graph-database backend is dropped from the
> product. Storage = ONE trait, ONE embedded libsql adapter (proven in Wave 1). There is no
> second-backend wave; the port abstraction stands on the single adapter. Wave numbering below is
> unchanged (no renumber — Waves 7/8 are cross-referenced).

---

## WAVE 7 — Tauri v2 + SolidJS FE (from scratch, no stil)

**Goal:** the desktop app — FeApi contract + axum devserver for Playwright, thin Tauri shim, hand-rolled design system, and a KG view that fixes every v1 failure (decl-level default, folding, force/cluster, names-not-IDs, concept communities). **Dogfood at real scale, never fixtures.**

| id | name | crate(s) | file scope | acceptance (test cmd) | blocked_by | deps |
|---|---|---|---|---|---|---|
| U7.1 | fe-api+devserver | hylla-fe-api (NEW) | `src/{lib,api,dto}.rs`, `src/bin/devserver.rs` | `FeApi` trait + typed DTOs (per eval sketch); axum devserver exposing FeApi as JSON+SSE over the REAL libsql core (NO binding-less Vite). fast: devserver answers `graph_view`/`search`/`graph_stats` against a real ingested fixture; `GraphForArtifact` reports true totals (never silently truncates). `cargo nextest run -p hylla-fe-api` | U4.1, U4.2, U2.6 | axum |
| U7.2 | tauri-shell | app/src-tauri (NEW, non-workspace Cargo) | `app/src-tauri/{Cargo.toml,tauri.conf.json,src/lib.rs,src/main.rs}` | scaffold via `create-tauri-app --template solid-ts`; `#[tauri::command]` wrappers over `Arc<dyn FeApi>` via `generate_handler!`; `tauri.conf.json` v2 (`frontendDist`/`devUrl`). build: `cargo build -p hylla-tauri` (or `cargo tauri build --debug`). | U7.1 | tauri, tauri-build |
| U7.3 | fe-shell+search | app/ (SolidJS TS) | `app/src/{App.tsx,lib/api.ts,components/{Layout,ArtifactList,Search}/*}`, `app/src/design/*` | hand-rolled design system primitives; artifact list + search; single `createResource` data-loader seam; `[role="alert"]`/`[data-tone="error"]` error contract (NOT just console.error). playwright against devserver: `pnpm test:e2e` — list+search render real data; error path shows alert element. | U7.1 | — |
| U7.4 | fe-graph-view | app/ | `app/src/components/Graph/*`, `app/src/lib/layout.ts` | force/cluster layout; **decl-level default granularity + block folding**; names-not-IDs; concept groups as communities; LOD. playwright at **real corpus scale** (thousands of nodes from an ingested fixture, never empty): `pnpm test:e2e graph` — renders without collapsing to noise; folding toggles; concept community visible. | U7.3 | — |
| U7.5 | fe-ingest+coverage | app/ | `app/src/components/{Ingest,Coverage}/*`, `app/src/lib/events.ts` | ingest start/cancel + progress via SSE; enrichment-coverage view. playwright: `pnpm test:e2e ingest` — start ingest, progress events arrive, coverage renders. | U7.3, U7.1 | — |

**Parallelism map:** L0 `U7.1` → L1 `U7.2 ∥ U7.3` → L2 `U7.4 ∥ U7.5`.

**Exit gate:** `cargo xtask ci` green; Playwright suite passes against the real axum/tauri backend (never a binding-less server); graph view dogfooded at thousands-of-nodes scale without the v1 grid-noise collapse; every error path asserts an alert element.

---

## WAVE 8 — e2e dogfood + bake-off + push

**Goal:** the harness-side ingest recipe, the graphify bake-off acceptance test, and the full-integration green + push. Orchestrator-driven (governance/harness artifacts + gates), minimal builder work.

| id | name | crate(s)/scope | acceptance | blocked_by | deps |
|---|---|---|---|---|---|
| U8.1 | hylla-ingest recipe | `.claude/` or `packaging/` harness skill wrapping ingest→summary-fleet→concepts→link→verify (Workflow scripts port unchanged) | recipe runs end-to-end against a live `hylla serve` and lands summaries+concepts+analogy edges on a real corpus. | Waves 3,4 | — |
| U8.2 | graphify bake-off | `docs/` + `tests/e2e/bakeoff.rs` (or xtask target) | ingest+enrich THIS repo; blind side-by-side vs graphify on real code-understanding questions ("how does hylla entry work?" returns the right nodes); track concept-edge precision@budget. Acceptance = hylla matches/beats graphify on the read-side analytics scorecard (query_graph/shortest_path/god_nodes/community/stats). | U8.1 | — |
| U8.3 | full-integration + push | xtask ci integration lane | `cargo xtask ci` green with the llm tier run (Ollama up); **orchestrator** commits + pushes (consent-gated). | U8.1, U8.2, all waves | — |

**Exit gate:** blind bake-off shows parity-or-better on the graphify read-side scorecard; killer feature demonstrated on ≥2 disparate corpora with per-model thresholds; `cargo xtask ci` green across all tiers; orchestrator push on explicit consent.

---

## Risks / decisions made / forks for the orchestrator

**Decisions I made (justify):**
- **Merged eval's `hylla-parsers` grammar-registry crate INTO `hylla-ingest`** — bage's `Adapter::new()` already registers all 20 grammars; a separate registry crate would be speculative abstraction. Hylla owns only the ParsedFile→node/edge mapping.
- **`hylla-search` = analytics + ranking projection, not a tantivy index** — libsql bakes FTS5+vector into `libsql-sys` unconditionally (verified), so search is a `Storage::search` method; `hylla-search` holds only the ranking/imports/analytics projections. Dropped tantivy from the plan.
- **Folded eval's `hylla-edit` file-leg crate into `hylla-gdd`** — bage's `session::Session`/`editor::Editor` ARE the file leg (prepare/commit/rollback + WAL + OCC). A separate hylla-edit would duplicate bage. `hylla-gdd` is just the coordinator + reingester.
- **Split model into 3 units and the storage adapter into apply/reads/search units** to stay under the ~1200 LOC / ~8 file atomicity ceiling.
- **No second storage backend (dev ruling 2026-07-10):** the prior graph-DB backend is dropped; the whole product is proven on the embedded libsql adapter (fast tier) end-to-end. The port abstraction stands on the single adapter + the contract suite.

**Genuine forks — orchestrator must rule before the dependent wave (do not let a builder silently pick):**
1. **LSP reference edges (§1.1.11 "LSP required from day one").** The Go-era SPEC mandates LSP for cross-file ref/dep edges; the lessons doc does NOT force it into slice one, and bage exposes an `lsp` module + `Editor{lsp_command}`. **My recommendation: MVP builds containment + import edges structurally (tree-sitter) tagged INFERRED, and DEFERS LSP-resolved cross-file reference edges to a Wave-5-or-later fast-follow.** This is a scope decision that gates U2.3 edge completeness — rule before Wave 2.
2. **schemars/rmcp version compat** (workspace pins schemars 0.8; rmcp 2.1 derive uses `schemars::JsonSchema`). Hard blocker for Wave 4 if rmcp needs schemars 1.x. Verify against docs.rs and bump the workspace pin if needed BEFORE dispatching U4.4.
3. **rmcp exact serve/stdio call-site** (`serve_server` vs `ServiceExt::serve` + the `transport::io` stdio constructor) was NOT retrieved verbatim. U4.4 must open with a docs.rs verification step; flag if the wiring differs from the digest.

**Verify-before-code (fold into the named unit's first action, not a fork):**
- FTS5 `CREATE VIRTUAL TABLE ... USING fts5` syntax in libsql (only vector syntax was verified live) → prove in U1.9.
- `F32_BLOB` vs `FLOAT32(n)` literal token in libsql → reconcile in U1.9.
- `PdfPageText` text-extraction accessor chain → verify in U2.4.
- `serde-sarif` maintenance/version currency → verify before Wave 5 add.

**Standing risks (mitigations already in plan):**
- Coverage floor 70% is workspace-aggregate in the current xtask — a heavy integration-only crate (tauri) could drag it; if it does, that's an xtask fix (per-crate floor), never a bypass.

Relevant paths: `/Users/evanschultz/Developer/hylla/hylla/main/Cargo.toml` (authoritative crate names + pins), `/Users/evanschultz/Developer/hylla/hylla/main/docs/dep-digests/bage.md` (bage v0.7.0 API surface), `/Users/evanschultz/Developer/hylla/hylla/main/xtask/src/main.rs` (the `cargo xtask ci` gate); node contract = `HYLLA_NODE_CONTRACT.md` in the bage repo (verify vs bage@main).

---

## Orchestrator-provisioned local assets (pre-downloaded, gitignored)

- **pdfium native lib (mac-arm64)**: `vendor/pdfium/lib/libpdfium.dylib` (bblanchon chromium/7934). Doc tests should honor `HYLLA_PDFIUM_LIB` env override and default to that path; absent lib = loud #[ignore]-style SKIP, never silent pass.
- **Dogfood corpora**: `fixtures/papers/quant-ph-0702225.pdf` + `fixtures/papers/1708.00887.pdf` (the Go-era killer-feature pair).
- **Ollama live** at http://localhost:11434 with qwen3-embedding:8b (llm tier: HYLLA_TEST_OLLAMA=1).

- **FE endpoints (pinned ruling)**: Vite dev/Playwright UI = http://localhost:1420 (HMR 1421, scaffold default). The `hylla-fe-api` axum devserver MUST default-bind **127.0.0.1:4952** (override env `HYLLA_FE_API_ADDR`) — U7.1 builds to this; Playwright and the Tauri shell point at it.

- **Lagom integration (dev directive, 2026-07-07)**: lagom v0.1.0 is READY and is part of the MVP MCP story from the start — ship first-class lagom projection configs narrowing the Hylla MCP surface per agent role (read-only researcher; enrichment fleet: enrichment trio + search only; GDD editor: edit tools + search, no ingest), under packaging/lagom/, plus a documented .mcp.json wiring of lagom-wrapping-`hylla serve`. Hylla-native ScopeBinding stays the in-server gate; lagom is the consumer-side sealed sandbox on top. See scratchpad preflight/lagom_digest.md.
- **bage v0.7.0 confirmed fully ready** (main is code-identical to the tag).

- **Hardening task (from the eval, OUR bug)**: hylla-search shortest_path.rs materializes every edge in scope into an in-memory petgraph per call — no budget, no depth cap (OOM instead of report). Apply a batched IN-query frontier BFS + node_budget + loud budget-exceeded error (batched frontier-BFS pattern from the 2026-07 storage-engine eval, git history). Fix before wave-8 close.

- **Storage naming ruling (dev, 2026-07-12): libsql is the sole backend, libsql-only naming.** Crate renamed to `hylla-storage-libsql` (unit N1, EXECUTED 2026-07-12).

- **Paper hierarchy directive (dev, 2026-07-08 — supersedes doc→page-only ingestion, SPEC §6.6.6 amended by this ruling):** one page per node is far too coarse. Papers get a code-mirroring containment hierarchy — paper/section/paragraph(-chunk) — with token-size-limited leaf chunks and deterministic §6.9-style IDs using integer ordinals (…/para-1, /para-2; stable-on-first-encounter registry semantics apply). Chunk-overlap policy is NOT ruled yet: decide from the research report docs/research/PAPER_PARSING_RESEARCH.md (best practices + open questions incl. an empirical overlap A/B on our corpus). Page nodes may remain as the lossless render/text layer beneath or beside sections — design call next session.
