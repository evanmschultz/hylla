# Hylla Rust Rewrite — Full Subsystem Evaluation (2026-07-07)

> Produced by the 11-evaluator + completeness-critic workflow immediately after the
> killer-feature demonstration. Companion to `RUST_REWRITE_LESSONS.md` (which holds the
> locked decisions). Every claim below is grounded in file:line evidence gathered read-only.

## Completeness critique (read first)

**Not covered by any evaluator:**
- META: only 4 of the 11 digests reached me (storage-model, ingest-parsing, enrichment-agent-tools, concept-analogy — truncated mid-sentence at 'budget defaults, and who'). Gaps below are relative to those four; items marked [maybe-missing-digest] may be owned by a digest I never received. The orchestrator should re-run me with the full set if the other 7 exist.
- internal/gdd/ + cmd/hylla/edit.go — the GDD dual-write coordinator (atomic file+graph edit via bage Prepare/Commit/Rollback, SPEC §6.7, coordinator.go:1-8). No digest owns a verdict; ingest-parsing only references it inside an open question. A whole subsystem with zero KEEP/CHANGE/DROP ruling.
- internal/lang/ (Analyzer contract, go_analyzer, registry — note registry.go imports bage directly) + internal/check/ (SPEC §6.12 deterministic no-LLM heuristic-check pipeline that EMITS SARIF 2.1.0, sarif.go:1-8). Distinct from SARIF vuln INGEST (which ingest-parsing flags as never-built) — this is Hylla producing findings. internal/debrief/engine.go imports internal/check, so debriefs depend on it. Uncovered.
- internal/service/{artifact,node,search} — the SPEC §3.2.10 service layer (no-concrete-adapter-import seam, search.go:1-5). Storage digest covers the port beneath it; nobody rules whether Rust v2 keeps this layer or collapses it into MCP handlers.
- internal/ports/lsp.go LSPPort — a full port interface (Definition/PackageInfo/refs/docs) with ONLY lsp_fake.go and NO concrete adapter under internal/adapters/. Dead/aspirational surface; needs an explicit drop-or-build ruling for v2.
- internal/adapters/algoregistry/ + internal/ports/algorithm.go (SPEC §2.11 AlgorithmRegistry, mutex-map keyed name@semver). Storage digest keeps AlgoProvenance edge FIELDS but no one evaluated the registry mechanism itself or whether v2 needs it as a runtime registry vs static enum.
- internal/ports/logger.go + internal/adapters/log/{slog,noop} — the logging seam. Uncovered; Rust answer (tracing vs a Logger trait) unowned.
- internal/ports/drift.go and internal/ports/chatmodel.go — drift port and the ports.ChatModel/Embedder LLM seam plus internal/adapters/llm/openaicompat and internal/adapters/embed/embeddings_judge.go [maybe-missing-digest: an LLM/embeddings digest]; concept-analogy covers judge QUALITY, not the seam/adapter design.
- internal/mcp/ beyond agent_tools.go: server.go, tools.go, neighborhood_scope.go, link_corpus.go, vuln.go, debrief.go, ingest.go — the MCP server surface itself (tool registry, transport, scoping) [maybe-missing-digest].
- internal/debrief/ (engine/recipe/loader — the product's graph-pull primitive and the staged hylla_skill_*→hylla_debrief_* wire rename) + internal/config/ [maybe-missing-digest].
- cmd/hylla/ CLI (fang/cobra wiring, serve/ingest/edit/version + laslig output discipline) [maybe-missing-digest].
- ui/ Wails app is presumably superseded by the DECIDED Tauri-from-scratch FE [maybe-missing-digest], but web/templates_embed/ (Astro/Solid cascade viewer) and workflow/drops/ are ta DEV-TOOLING, not product — need an explicit 'out of rewrite scope' ruling rather than silent omission.
- magefile.go build/test automation + testcontainers CI story — no digest owns the Rust build-system migration (cargo xtask/just equivalent, coverage gate, checkPkg analogue).
- internal/core/ primitives (artifact_ref, locator_hash, position, enrichment_mode) and internal/batch/result.go — referenced by the storage digest as patterns but their Rust crate placement is unowned. Minor.
- Operational doc contracts that encode behavior (HYLLA_NODE_CONTRACT.md at repo root, docs/MCP_TOOLS.md, docs/ENRICHMENT_MESSAGE_SIZE.md) — which survive as v2 contracts vs die with the Go code is unruled. Minor.

**Cross-report contradictions to resolve:**
- Pagination ownership: storage-model CHANGEs to stream-by-default reads with explicit-limit-only truncation ('kill defaultQueryLimit=100 and the cursorless port read contract'), while enrichment-agent-tools KEEPs 'pagination-drain semantics: exhaustive cursor reads' as a consumer pattern (yet DROPs the drain helpers), and ingest-parsing simultaneously KEEPs the storedFileHashes drain-to-exhaustion defense and CHANGEs it away ('runner's pagination loop disappears'). One digest must own truncation semantics; drain-as-consumer-pattern is obsolete the moment the trait streams.
- Enrichment digest relitigates a DECIDED constraint: dev ruled 'summaries/concepts stay agent-driven via MCP tools', but its QUESTIONS still ask whether the server-driven drive.rs fast path ships and whether an MCP-sampling Summarizer should be 'built now behind capability probe' — while its own DROP list removes MCP sampling as a first-class backend. Internally and externally inconsistent; should collapse to 'agent-driven only, fast path deferred'.
- Vector/search capability strength: storage-model CHANGE asserts search+vector become first-class trait capabilities 'from day one', but its own question retreats to Option-based capability probes pending the turso fork; concept-analogy's embed-once persisted-vector pipeline hard-depends on vector being guaranteed. If DGraph stays a first-class backend without vector support, the concept pipeline silently breaks there — no digest owns this joint constraint.
- ID stability vs staleness wiring: ingest-parsing leaves node-ID stability as an open dev fork (pure stateless builders vs stable-slug-on-first-encounter), but enrichment-agent-tools' CHANGE to wire review_due re-enrichment (§4.14) and concept-analogy's artifact-scoped expresses edges both presuppose stable node identity across re-ingest. If the dev picks pure builders (v1 behavior), summaries orphan and expresses edges dangle on every rename/insertion — the digests decide dependent halves of one decision independently.
- Concept-summary ownership gap: concept-analogy REQUIRES agent-authored concept summaries (fixing Core.Summary==label), but enrichment-agent-tools' gate and tool trio are containment-scoped over artifact nodes; corpus-scope concept nodes have no containment children, so neither digest specifies which tool/gate governs concept-summary submission (hylla_submit_summary's gate would trivially pass or reject them).
- Hash decision surfaced twice with different framings: storage-model asks whether anything pins xxHash64 (schema continuity) while ingest-parsing conditions the same choice on bage edit-leg interop (blake3 if free). Same single decision — should be answered once via the edit-leg ruling.

**Top open questions for the dev:**
1. EDIT LEG IN OR OUT: does Rust v2 ship the graph-driven-development dual-write edit subsystem at all (internal/gdd coordinator + cmd/hylla/edit.go + bage Prepare/Commit/Rollback contract, SPEC §6.7) in the first slice? This one ruling decides: (a) whether the xxHash64 %016x + normalization contract must stay bit-compatible with the Go bage binary or can be re-chosen (blake3), (b) whether incremental re-ingest must eventually go subtree-level, and (c) whether an entire currently-unevaluated subsystem needs a verdict set.
1. TURSO FORK PURPOSE + BACKEND PRIORITY: what exactly is the fork FOR (FTS5 completeness? vector index? concurrent readers? embedded replicas?), and is turso the primary/reference backend with DGraph secondary at launch? This single answer settles three digest forks at once: search/vector as guaranteed trait methods vs capability probes, whether concept-analogy's persisted-embedding pipeline must work on DGraph, and whether the ChangeSet atomicity asymmetry (turso strict transaction vs DGraph best-effort ApplyReport) is an acceptable documented difference.
1. NODE-ID STABILITY POLICY (joint ingest+enrichment+concept ruling): pure stateless builders that re-derive IDs every ingest (v1 behavior — accepts summary orphaning and dangling expresses edges on any heading rename or decl insertion) OR stable-slug-on-first-encounter + rename alias edges per SPEC §6.9 (requires builders to read prior graph state)? Re-enrichment/review_due (§4.14) is incoherent under ID churn, and the global-ordinal decl-ID bug must be fixed either way — decide once for all three subsystems.
1. VERSIONING HONESTY: cut to a single monotonic version column + forward-only guard (matches actual v1 behavior — no history row was ever written), or implement real window-closing in apply() and ship as_of_version time-travel reads (SPEC §3.1.2)? Decides the row schema for BOTH backends and whether enrichment staleness can be version-derived instead of a review_due flag.
1. PDF ENGINE SHIPPING: pdfium via pdfium-render (UNVERIFIED crate; if chosen, how is the pdfium shared library distributed — bundled per-platform, downloaded on first use, or system-provided?), versus pure-Rust extraction with NO page images (breaks the proven §6.6.6 raw-blob + page-text + page-PNG contract), versus a Docling/MinerU-class sidecar (adds Python but also solves the heading-detection layer the lessons demand)? Blocks the doc-load route design.


---

## storage-model

The v1 storage layer's architecture is fundamentally sound and its hexagonal seam is genuinely backend-neutral — internal/ports/storage.go leaks zero DQL, and the proven invariants (identity-triple idempotent upserts, forward-only version guard, fail-loud sentinels, mandatory scope gates, content-addressed blobs, exact partial-failure reporting) all port to Rust traits directly. The two structural embarrassments are (1) the read contract: a silent first:100 default limit combined with a port that never returns the next cursor, making correct pagination impossible by construction — v2 fixes this with stream-by-default reads plus an explicit-NonZeroU32-limit paged API whose Page type always reveals truncation via a keyset (not offset) cursor; and (2) the write contract: five per-item write methods plus a DGraph-shaped 'must fan-out concurrently' mandate that forced the abort-retry and check-then-set machinery — v2 collapses these into a single atomic ChangeSet apply, which on the turso backend becomes one transaction with the forward-only guard folded into the ON CONFLICT clause (eliminating the read-before-write race entirely). The ext-pointer-plus-kind-prefix-string node model becomes a typed NodeBody enum, deleting ~140 lines of validation and dispatch by making the invariant unrepresentable. A crucial discovery for the relational-first-class question: v1 never actually used DGraph as a graph — edges reference nodes by string-ID predicates with no UID links, so the data model is already relational and turso is arguably the more natural backend. The biggest genuine decision the dev must make is versioning honesty: v1 carries full bi-temporal machinery (version_end, OpenVersionEnd filters on every query) but never writes a single history row — v2 should either implement real window-closing (trivial in SQL) or cut version_end entirely. Search and vector indexing move into the trait from day one per the lessons' #1 product gap, with the turso fork's FTS5/vector maturity flagged as the load-bearing UNVERIFIED dependency.

### KEEP

- **Backend-neutral port with validated DTOs (ports -> traits 1:1)** — internal/ports/storage.go has zero DGraph imports; no DQL shape leaks into the contract. This is exactly why the same pipeline ran against real DGraph and fakes, and why a turso adapter can slot in.
  - evidence: internal/ports/storage.go:1-30 (imports only context/errors/fmt/time/core); RUST_REWRITE_LESSONS.md:14-16 'Never regretted'
- **Identity-triple idempotent upserts: nodes keyed (artifact_id, branch, node_id), edges keyed (artifact_id, branch, source, target, relation_kind)** — This is the mechanism behind Q2 one-global-concept-node-per-slug — proven live with two artifacts collapsing onto one physical concept row. Maps directly onto SQL UNIQUE + ON CONFLICT DO UPDATE.
  - evidence: dgraph/node.go:126-152 (WriteNode upsert doc), dgraph/edge.go:174-176 (lookupEdgeScope 5-field key), concept_corpus_integration_test.go:41-57; RUST_REWRITE_LESSONS.md:29-31
- **Forward-only version guard as a port-level contract (reject version rewind with structured error)** — Caller-supplied version + adapter-enforced monotonicity is the right split (SPEC §3.1.13/§3.7); it caught real re-ingest ordering issues and is trivial to enforce in SQL via a WHERE guard on the conflict-update.
  - evidence: ports/storage.go:52-57, dgraph/node.go:242-247 (rewind rejection), SPEC.md:598-606
- **Fail-loud discipline: NotFound sentinels (never nil,nil), mandatory (artifact_id, branch) scope gate on every query, empty-eviction no-op, validate-before-write** — These invariants repeatedly caught real bugs (empty-Branch rows silently persisting, cross-branch drift contamination). They translate directly to Rust Result<T, StorageError::NotFound> and non-optional scope params.
  - evidence: ports/storage.go:27 (ErrArtifactNotFound), dgraph/query.go:170-172, dgraph/drift.go:101-106 (branch check preventing bogus cross-branch drift)
- **BlobStore as a separate content-addressed trait (SHA-256 hash + ContentType + ByteLen integrity gate); nodes carry refs, never bytes** — 136 real PDF pages round-tripped losslessly; dedup-by-hash and the ByteLen corruption gate are proven. Keep the trait separate from Storage so blob substrate scales independently.
  - evidence: ports/blob.go:37-102, RUST_REWRITE_LESSONS.md:17-19
- **DeleteNodesByFilePath as the incremental re-ingest eviction primitive (scoped, typed, current-rows-only)** — Correct granularity for file-level re-ingest; in SQL it is a single DELETE ... WHERE file_path IN (...). Fold it into the atomic ChangeSet write (see change list) rather than a standalone method.
  - evidence: ports/storage.go:889-905, dgraph/node.go:305-354
- **Structured partial-failure reporting for batch writes (batch.Result[T] pattern: exact succeeded/failed item lists)** — 'Partial success is never silently swallowed' is load-bearing for agent-driven fleets that must retry exactly the failed items. Rust: ApplyReport { committed, failed: Vec<(Item, Error)> }.
  - evidence: ports/storage.go:814-843, dgraph/batch.go:33-138, SPEC.md §2.10 batch semantics
- **Schema applied at adapter construction with transient-condition retry** — Embedded schema.dql + applySchemaWithRetry (retry only DGraph's 'not ready', fail fast on bad schema) is the right lifecycle. Turso analog: embedded SQL migrations + schema_version table run in the constructor.
  - evidence: dgraph/client.go:107-113 (go:embed), client.go:303-358
- **Edge contract fields: RelationKind open enum, AlgoProvenance, AlgoConfidence, ConfidenceTier (EXTRACTED/INFERRED/AMBIGUOUS), evidence-site provenance, algo vs human metadata split** — Full provenance on the 3 minted analogous-to edges was called out as a win; the tier + provenance model is what makes trust-filtering and stale-reference flagging possible. Carry over field-for-field.
  - evidence: ports/storage.go:468-664, RUST_REWRITE_LESSONS.md:33-36,100
- **DGraph aborted-txn retry with fresh txn per attempt — as DGraph-adapter-internal machinery only** — mutateWithAbortRetry fixed a latent production bug only real infra found. Keep it inside the dgraph adapter crate; it must NOT shape the trait (turso's single-writer model has no equivalent and needs none).
  - evidence: dgraph/client.go:40-105, RUST_REWRITE_LESSONS.md:37-39

### CHANGE

- **Kind-prefix string + five nullable *Ext pointers -> a Rust typed enum NodeBody { Code(CodeExt), Doc(DocExt), Concept(ConceptExt), Paper(PaperExt), Dep(DepExt), Plain }** — NodeCore.Validate is ~80 lines of hand-rolled prefix-string <-> pointer matching (storage.go:200-260) and jsonToNode re-implements the same dispatch (query.go:777-808). In Rust the mismatch becomes unrepresentable; the entire validation switch and its test surface evaporate. Kind string is DERIVED: family from the enum discriminant + a subtype field ('Block', 'Section').
  - **v2:** struct Node { id: NodeId, scope: Scope, version: Version, subtype: String, body: NodeBody, enrichment: Enrichment, locator: Option<Locator>, raw_blob: Option<BlobRef>, created_at, updated_at }. Locator groups file_path + Position + region/file hashes so the 'Position requires FilePath' invariant (storage.go:186-188) is also structural. Serde internally-tagged enum for wire/storage encoding.
  - evidence: ports/storage.go:179-263 (Validate switch), dgraph/query.go:777-808 (duplicate dispatch)
- **No-silent-caps: kill defaultQueryLimit=100 and the cursorless port read contract** — The first:100 default (query.go:46, applied at query.go:410-413 and 545-548) bit twice in one day (phantom-unsummarized enrichment gate, FE search over 100/7230 nodes). Worse: the PORT never returns the next cursor at all — QueryNodes returns ([]Node, error) (storage.go:863), so a caller cannot even page correctly; encodeCursor (query.go:640) is dead at the port surface.
  - **v2:** Default read = fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node>> (adapter drains internally in pages). Explicit paging = async fn nodes_page(&self, q, limit: NonZeroU32, after: Option<Cursor>) -> Result<Page<Node>> where Page { items, next: Option<Cursor> } — limit is required (NonZeroU32, no zero-means-default), next=None means drained. Truncation is always visible in the type.
  - evidence: dgraph/query.go:42-46,410-419,545-558; ports/storage.go:858-876; RUST_REWRITE_LESSONS.md:49-53
- **Offset-integer cursor -> opaque keyset cursor** — parseCursor is a base-10 offset (query.go:616-633). Offset pagination skips/duplicates rows under concurrent writes and is O(offset) in both DGraph and SQLite. Keyset (ORDER BY node_id, cursor = last key) is stable and indexed in both backends.
  - **v2:** struct Cursor(String) — opaque, adapter-encoded (e.g. last (node_id) or (version, node_id) pair). Contract test: cursor remains valid across interleaved writes without duplicates.
  - evidence: dgraph/query.go:616-642
- **Five write methods (WriteNode/WriteNodes/WriteEdge/WriteEdges/DeleteNodesByFilePath) -> one atomic ChangeSet apply; transactionality becomes an explicit, per-backend-stated expectation** — A relational backend's natural unit is a transaction; per-item txns (current WriteNode-per-goroutine fan-out, batch.go:157-206) would be pathologically slow on SQLite and is where the check-then-set race + abort-retry complexity comes from on DGraph. The port's 'adapters MUST fan-out concurrently, serializing is a violation' mandate (storage.go:814-816, SPEC §1.1.17d) is DGraph-shaped and actively harmful for a single-writer engine — concurrency must be adapter policy, not port contract.
  - **v2:** async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport>; ChangeSet { scope, evict_file_paths: Vec<String>, nodes: Vec<Node>, edges: Vec<Edge> } — the per-file ingest unit. Turso adapter: ONE transaction, all-or-nothing, forward-only guard folded into the upsert statement itself (INSERT ... ON CONFLICT(artifact_id,branch,node_id) DO UPDATE ... WHERE excluded.version >= nodes.version — no read-before-write, no abort-retry loop at all). DGraph adapter: best-effort with exact ApplyReport of failures (keeps the honest-partial-failure contract). Trait docs state both levels; contract tests assert the report is exact.
  - evidence: dgraph/batch.go:12-21 (semaphore fan-out rationale), ports/storage.go:813-826, dgraph/node.go:166-195 (per-write lookup txn)
- **ListArtifacts full-node scan + client-side dedup -> server-side distinct / artifact-table read** — listArtifactsDQL fetches artifact_id+branch of EVERY current node (7,230 rows live) and dedups in a Go map — O(N) over the wire for a distinct-set question.
  - **v2:** Turso: SELECT ... FROM artifacts (metadata table is authoritative) or SELECT DISTINCT artifact_id, branch FROM nodes. Return Vec<(ArtifactRef, ArtifactMeta)> so the FE picker gets metadata in one call instead of ListArtifacts + N ReadArtifact.
  - evidence: dgraph/query.go:298-363
- **DepDrift: keep on the trait but allow full pushdown; drop the fetch-everything + Go-side JOIN as the mandated shape** — drift.go fetches ALL current rows for the artifact with no kind filter (depDriftDQL has no dep.* filter; kind filtering happens client-side at drift.go:171-173) then groups in Go — justified for DGraph's missing GROUP BY, but a relational backend does this in one self-join. The port method (DriftChecker) is right; the implementation strategy must be adapter-chosen.
  - **v2:** async fn dep_drift(&self, r: &ArtifactRef) -> Result<Vec<DriftFinding>> on the Storage trait. Turso: single SQL FULL-OUTER-JOIN-style query on dep rows grouped by (name, ecosystem) across surface. Deterministic (module, kind) ordering stays a trait-level contract test.
  - evidence: dgraph/drift.go:7-14 (why Go-side JOIN), drift.go:53-61 (unfiltered fetch), drift.go:121-137
- **JSON-string smuggling for structured values (BlobRef as JSON-encoded string predicate, Algo/Edge metadata as JSON strings) -> native representations** — encodeBlobRef/decodeBlobRef (node.go:629-657) and encodeMetadataString store structs as opaque strings inside DGraph predicates — unqueryable and a per-field custom codec. In a relational backend these are just columns / a JSON column.
  - **v2:** BlobRef = three real columns (blob_hash, blob_content_type, blob_byte_len) or an FK into a blobs table; metadata = serde_json::Value persisted in a JSON column (queryable via json_extract in SQLite lineage). DGraph adapter may keep string encoding internally — it stays behind the trait.
  - evidence: dgraph/node.go:629-657, dgraph/query.go:499-513, schema.dql:56-62,90-91
- **Corpus-scope-as-magic-ArtifactRef sentinel -> typed Scope enum** — Concept nodes are scoped by a reserved concept.CorpusRef + fixed CorpusVersion so per-artifact ingest versions don't rewind the shared corpus row (concept_corpus_integration_test.go:41-57,133-137). It works, but it is a stringly sentinel encoding of a real domain concept — corpus scope — that every query must know about.
  - **v2:** enum Scope { Artifact(ArtifactRef), Corpus } on Node/Edge/queries. Storage maps Corpus to a reserved key internally; the type system stops a caller accidentally writing a concept node under a per-artifact scope (the exact bug class the fixed CorpusVersion works around).
  - evidence: concept_corpus_integration_test.go:40-57
- **Search and vector indexing become first-class trait capabilities from day one** — NO SEARCH was the #1 product gap; hylla_query_nodes filters by kind only and embeddings were never indexed. Both target backends have native support: SQLite-lineage FTS5 + turso/libSQL vector types; DGraph v25 has fulltext + HNSW indexes.
  - **v2:** async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>> (keyword/FTS over summary+content+docstring, scope + kind facets, explicit limit) and a VectorIndex capability: upsert_embeddings(Vec<(NodeKey, Vec<f32>)>) + nearest(filter, &[f32], k) -> Vec<(NodeKey, f32)>. Turso: FTS5 external-content table + vector column (FTS5/vector maturity in the turso Rust rewrite is UNVERIFIED — validate before committing; rusqlite over real SQLite is the verified fallback). DGraph: @index(fulltext) + HNSW (UNVERIFIED for v25 dgo-less client path).
  - evidence: RUST_REWRITE_LESSONS.md:54-59,104-113 (graphify parity table)
- **Versioning honesty: version_end/OpenVersionEnd bi-temporal machinery either gets real or gets cut** — Every row carries version_end and every query filters eq(version_end, MAXINT64), but NO code path ever closes a window — WriteNode updates in place, so history rows never exist. node.go:358-362 admits the guard protects a hypothetical 'should the system ever accumulate bi-temporal history'. v2 must not carry write-only columns + a universal filter for a feature that doesn't exist.
  - **v2:** Preferred: single monotonic version column + forward-only upsert guard; drop version_end entirely (schema and queries shrink everywhere). If the dev wants real time-travel: the turso adapter closes windows transactionally in apply() (UPDATE old SET version_end = new.version; INSERT new) — cheap in SQL, and AsOfVersion becomes a real query param. This is open question #1.
  - evidence: dgraph/node.go:126-152 (in-place update), node.go:356-362, core/artifact_ref.go:93-102 (OpenVersionEnd = MaxInt64), SPEC.md:598-606 (§3.7 time-travel deferral)

### DROP

- **enforceForwardOnly standalone duplicate of the lookup-folded check** — node.go:464-513 is retained only as 'the isolated, directly-tested expression of the invariant' while WriteNode uses lookupNodeUpsert — duplicated logic kept for tests. In the turso adapter the invariant is one WHERE clause on the conflict-update; in Rust the contract test suite (run against both adapters) replaces the mirror implementation.
- **Per-item goroutine fan-out + semaphore batch machinery (fanOutNodes/fanOutEdges, poolCapacity)** — batch.go:140-259 exists to satisfy the port's concurrency mandate on top of per-item transactions. The ChangeSet transactional apply removes the need; whatever parallelism the DGraph adapter wants internally is its own business, not 100 lines of port-shaped scaffolding.
- **txnFactory/readTxnFactory fake-injection hooks and the dgraphTxn sub-interface** — client.go:230-244 + node.go:515-546 exist so unit tests can exercise mutation paths without Docker. v2 policy stays real-backends-only, and turso is IN-PROCESS — the primary adapter needs no container at all, so the fake-txn seam loses its reason to exist. DGraph paths keep testcontainers.
- **Silent 'Limit <= 0 means adapter default' and 'negative means no limit' semantics in NodeQuery/EdgeQuery** — ports/storage.go:713-716,763-766 document three overlapping meanings for one int; this ambiguity is precisely what produced the first:100 trap. Replaced by NonZeroU32 + stream-by-default; nothing to carry over.
- **ListArtifacts client-side dedup map** — query.go:338-348 dedups what the storage engine should have deduped; superseded by SELECT DISTINCT / artifact-table read.
- **Kind-prefix validation switch and its attack tests as a port concern** — ports/storage.go:179-263 + the adapter's mirrored dispatch: the typed enum makes the entire invariant (and the 'exactly one Ext non-nil' failure modes) unrepresentable, so validation shrinks to real value checks (confidence range, non-empty ids, blob-ref shape).
- **String-substring error detection ('has been aborted', 'not ready to accept requests') as anything but a last-resort inside the dgraph adapter** — client.go:100-105, 360-373 — pragmatic Go workarounds for broken error chains. Rust adapter should match on tonic::Code::Aborted / typed status first; if a substring fallback is still needed it stays a private detail with a comment, never a pattern.

### V2 design sketch

```
CRATE LAYOUT
- `hylla-model`: pure data shapes (Node, Edge, Scope, BlobRef, DriftFinding, Cursor, Page). No IO deps.
- `hylla-storage`: the `Storage` + `BlobStore` traits, `StorageError`, `ChangeSet`, `ApplyReport`, and a reusable CONTRACT TEST SUITE (a `#[macro_export]` or generic fn taking `impl Storage`) that both adapters must pass — this replaces the Go fake-parity problem by construction.
- `hylla-storage-turso`: primary adapter (in-process, no container). `hylla-storage-dgraph`: secondary adapter (tonic/prost client generated from DGraph's api.proto; the `dgraph-tonic` crate exists but its maintenance state is UNVERIFIED — vendoring generated protos is the safe path).
- `hylla-blob-fs`: filesystem content-addressed blob store (sha2 crate).

DATA SHAPES (key deltas from Go)
```rust
pub struct ArtifactRef { pub artifact_id: String, pub branch: String }
pub enum Scope { Artifact(ArtifactRef), Corpus }          // replaces concept.CorpusRef sentinel
pub struct Version(pub i64);                               // monotonic, caller-supplied; forward-only enforced by adapter

pub struct Node {
    pub id: NodeId,                 // newtype(String)
    pub scope: Scope,
    pub version: Version,
    pub subtype: String,            // "Block" | "Section" | ... ; kind = body.family() + "." + subtype
    pub body: NodeBody,             // typed enum — ext/kind mismatch unrepresentable
    pub enrichment: Enrichment,     // summary, content, docstring, language, status, algo provenance/version, review_due
    pub locator: Option<Locator>,   // file_path + Position + region/file hashes bundled: Position-requires-FilePath is structural
    pub raw_blob: Option<BlobRef>,
    pub created_at: OffsetDateTime, pub updated_at: OffsetDateTime,
}
pub enum NodeBody { Code(CodeExt), Doc(DocExt), Concept(ConceptExt), Paper(PaperExt), Dep(DepExt), Plain }
// doc.Doc-requires-RawBlob stays a value check in Node::validate(); everything prefix-shaped is gone.

pub struct Edge {
    pub scope: Scope, pub version: Version,
    pub src: NodeId, pub dst: NodeId, pub relation: RelationKind,   // open newtype(String)
    pub tier: ConfidenceTier,        // enum Extracted | Inferred | Ambiguous
    pub confidence: f32,             // validated 0.0..=1.0
    pub algo_provenance: String,
    pub algo_metadata: serde_json::Value, pub metadata: serde_json::Value,
    pub evidence: Option<EvidenceSite>,   // source_file + region, required iff tier == Inferred (constructor-enforced)
}

pub struct Page<T> { pub items: Vec<T>, pub next: Option<Cursor> }  // next=None ⇒ drained; truncation always visible
pub struct Cursor(String);                                          // opaque KEYSET cursor, not offset
```

THE TRAIT (async-trait for dyn-compatibility; alternatively an enum Backend { Turso(..), Dgraph(..) } with inherent async fns — enum dispatch avoids BoxStream/dyn friction and there are exactly two backends. Recommend enum dispatch.)
```rust
#[async_trait]
pub trait Storage: Send + Sync {
    async fn ensure_schema(&self) -> Result<(), StorageError>;      // constructor-called; migrations adapter-internal
    async fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> Result<(), StorageError>;
    async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError>;   // Err(NotFound), never default
    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError>;
    async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError>;

    /// The ONLY write primitive. Turso: one transaction, all-or-nothing.
    /// DGraph: best-effort; ApplyReport lists exactly what failed. Never silent partial success.
    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError>;

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError>;
    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>>;   // DEFAULT read: cursor-drained
    async fn nodes_page(&self, q: NodeQuery, limit: NonZeroU32, after: Option<Cursor>) -> Result<Page<Node>, StorageError>;
    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>>;
    async fn edges_page(&self, q: EdgeQuery, limit: NonZeroU32, after: Option<Cursor>) -> Result<Page<Edge>, StorageError>;

    async fn dep_drift(&self, r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError>;  // pushdown allowed
    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError>;        // FTS, day one
    fn vector(&self) -> Option<&dyn VectorIndex>;   // capability probe; DGraph adapter may return None initially
}

pub struct ChangeSet { pub scope: Scope, pub evict_file_paths: Vec<String>, pub nodes: Vec<Node>, pub edges: Vec<Edge> }
```

TURSO SCHEMA SKETCH (what makes relational first-class)
```sql
CREATE TABLE artifacts(artifact_id TEXT NOT NULL, branch TEXT NOT NULL, source_url TEXT, ingest_ts TEXT,
                       content_hash TEXT, description TEXT, PRIMARY KEY(artifact_id, branch));
CREATE TABLE nodes(
  artifact_id TEXT NOT NULL, branch TEXT NOT NULL, node_id TEXT NOT NULL,
  version INTEGER NOT NULL, family TEXT NOT NULL, subtype TEXT NOT NULL,
  summary TEXT, content TEXT, docstring TEXT, language TEXT,
  enrich_provenance TEXT, enrich_version TEXT, enrich_status TEXT, review_due INTEGER,
  file_path TEXT, start_byte INTEGER, end_byte INTEGER, /* ... */ region_hash TEXT, file_raw_hash TEXT, file_norm_hash TEXT,
  blob_hash TEXT, blob_content_type TEXT, blob_byte_len INTEGER,
  ext TEXT NOT NULL DEFAULT '{}',            -- JSON; hot ext fields promoted to generated columns:
  slug TEXT GENERATED ALWAYS AS (json_extract(ext,'$.slug')),
  dep_name TEXT GENERATED ALWAYS AS (json_extract(ext,'$.name')),
  dep_surface TEXT GENERATED ALWAYS AS (json_extract(ext,'$.surface')),
  created_at TEXT, updated_at TEXT,
  PRIMARY KEY(artifact_id, branch, node_id)
);
-- forward-only + identity upsert in ONE statement (no read-before-write, no retry loop):
-- INSERT INTO nodes ... ON CONFLICT(artifact_id,branch,node_id) DO UPDATE SET ...
--   WHERE excluded.version >= nodes.version;   -- rewind rows-affected==0 ⇒ ForwardOnlyViolation
CREATE INDEX idx_nodes_scope_kind ON nodes(artifact_id, branch, family, subtype);
CREATE INDEX idx_nodes_file ON nodes(artifact_id, branch, file_path);
CREATE INDEX idx_nodes_slug ON nodes(slug) WHERE slug IS NOT NULL;
CREATE TABLE edges(... UNIQUE(artifact_id, branch, src, dst, relation), ...);
CREATE VIRTUAL TABLE nodes_fts USING fts5(summary, content, docstring, content='nodes', ...);
-- embeddings: turso/libSQL vector column, else a separate embeddings table + brute-force/HNSW sidecar.
```
Note the v1 model already fits relational perfectly: edges reference nodes by STRING ids (schema.dql:84-85 source_node_id/target_node_id are string predicates — no UID links even in DGraph), so v1 never used native graph traversal anyway. Keyset pagination = WHERE node_id > ?cursor ORDER BY node_id LIMIT ?n.

CRATES: tokio, futures, async-trait (if dyn), serde + serde_json, thiserror, time, sha2, xxhash-rust (region/file hashes — must match Go xxHash64 values only if old data is migrated, else free choice). UNVERIFIED: `turso` crate API surface + FTS5/vector completeness in the Rust rewrite (dev plans a custom fork — this is the load-bearing unknown); `dgraph-tonic` maintenance; `refinery` compatibility with turso (hand-rolled schema_version table is the safe default). VERIFIED-SAFE fallback: rusqlite/libsql over real SQLite if the turso fork's FTS5 lags.

MIGRATION NOTE: live data is small (7,230 structural nodes + 2 papers, RUST_REWRITE_LESSONS.md:144-149) — re-ingest, don't migrate.
```

### Open questions

- Bi-temporal versioning: v1 carries version_end/OpenVersionEnd on every row and filters on it in every query, but no code path ever closes a window (WriteNode updates in place — history rows never exist). For v2: (a) cut to a single monotonic version column + forward-only guard (simplest, matches actual v1 behavior), or (b) implement REAL window-closing in apply() (cheap in SQL) and ship as_of_version time-travel reads per SPEC §3.1.2? This decides the schema for both backends.
- Backend priority: is turso the primary/reference backend (in-process, containerless CI) with DGraph as a secondary adapter, or must DGraph stay first-class at launch? If DGraph is secondary, the vector/search capabilities can be turso-only initially (vector() -> None on DGraph) and the dgraph-tonic/proto-generation work can be deferred.
- ChangeSet atomicity asymmetry: is 'turso = strict all-or-nothing transaction; DGraph = best-effort with exact ApplyReport' an acceptable documented difference, or must the DGraph adapter emulate atomicity (write-then-compensate or single giant upsert request) so both backends give identical guarantees?
- Edge endpoints stay string-ID joins (portable, and what v1 actually did even in DGraph) — or should the DGraph adapter mint native UID edges for traversal pushdown (shortest_path, k-hop debriefs)? String-joins mean path/traversal analytics are recursive CTEs on turso and multi-query loops on DGraph; native UID edges would fork the two adapters' data models significantly.
- Your custom turso fork: what are you forking FOR (FTS5 completeness? vector index? concurrent readers? embedded replicas?)? The answer determines whether the storage trait can assume FTS + vector as guaranteed capabilities or must keep them behind Option<&dyn ...> capability probes.
- Dep/vuln extensibility: keep the closed NodeBody enum (add SARIF/vuln variants as they land, breaking-change-per-addition inside the workspace) or add a NodeBody::Extension { family: String, fields: serde_json::Value } escape hatch for surfaces not yet designed? Closed is safer; the escape hatch avoids workspace-wide recompiles when experimenting with new node families.
- Hash algorithm continuity: region/file hashes are xxHash64 in Go (schema.dql:37-39). Since data will be re-ingested rather than migrated, may v2 switch freely (e.g. xxh3), or does anything external (bage contract, fixture expectations) pin xxHash64?

---

## ingest-parsing

The ingest subsystem's architecture is the strongest part of v1 and ports to Rust nearly shape-for-shape: the four-route runner (loader/doc/dep/code), pure IO-free builders, file-hash incremental re-ingest, the lossless PDF contract, hierarchical IDs, and the two-surface dep model are all proven-live keeps. The parsing layer is the weakest part: the bage adapter extracts docs/imports/containers via substring heuristics on node kinds (with a hardcoded Go receiver special case), throws away the exact byte offsets bage.Outline already provides (columns are hardcoded 0, bytes are line-start approximations), and never emits the import edges it collects — all fixed by construction with native Rust tree-sitter plus per-language .scm queries and a LangSpec registry. Three latent defects to fix by design, not patching: decl IDs use a global source-order ordinal so one insertion churns every later ID in the file (orphaning summaries); production never wires the markdown doc path (the §6.9 slug-chain builder is test-only dead code) and the MCP runner wires no doc loader at all, so CLI and MCP ingest silently diverge — v2 must make route assembly non-optional and shared; and the walker's ~10-extension table means YAML/shell/HTML/CSS/Makefile/Dockerfile files are never even walked, while the SPEC-required per-surface walkers (GH-Actions/Dockerfile/lockfiles) that feed the SARIF vuln JOIN were never built. The PDF engine swaps from go-pdfium's WASM pool to a native Rust binding (pdfium-render is the candidate, UNVERIFIED — the pdfium shared-library shipping story and license-clean alternatives need a dev ruling), keeping the raw-blob + page-text + page-PNG contract and adding the heading layer the lessons doc demands. The biggest genuinely open forks are whether the bage editing leg constrains the hash contract, block-level vs decl-level node granularity (a never-ratified design gate), and ID-stability-vs-pure-builders.

### KEEP

- **Four-route runner design: loader (binary docs) > doc (text docs) > dep (manifests) > code, checked in priority order per changed file, with pure IO-free builders (BuildFile/BuildDoc/BuildDocLoad/BuildDeps) separated from the orchestrating runner.** — Cleanly separates concerns, makes every transform table-testable without adapters, and ran end-to-end in the dogfood campaign. Maps 1:1 onto Rust enums + pure functions.
  - evidence: internal/ingest/runner.go:200-238 (route priority), internal/ingest/builder.go:1-21 (package doc stating the split); RUST_REWRITE_LESSONS.md §1 'Hexagonal ports/adapters … Never regretted'.
- **Incremental re-ingest via file-level raw-hash diff: partition walked files into changed/unchanged/removed by comparing on-disk RawFileHash to stored per-file hashes, evict stale nodes by file path, re-parse only changed files. First ingest degenerates to full ingest.** — Simple, proven, and correct: the edit→re-ingest cycle only touches edited files. Tree-sitter subtree-level incrementality (HYLLA_NODE_CONTRACT §6) is only needed when the bage-style editor leg lands; file-level is the right ingest granularity.
  - evidence: internal/ingest/runner.go:98-199 (Ingest flow, change-set computation, DeleteNodesByFilePath eviction); HYLLA_NODE_CONTRACT.md §6.
- **Lossless doc-load contract: doc.Doc node carrying content-addressed raw-bytes BlobRef + one doc.Page per page with extracted text in Content and rendered PNG BlobRef; Position == nil for non-byte-addressable nodes; page hashes mirror the parent file hash so the incremental diff treats the PDF as one unit; IDs `<rel>#doc/page-<i>`.** — This is the proven §6.6.6 architecture: 136 real pages round-tripped and grounded high-quality summaries. The DATA CONTRACT is engine-independent — only the pdfium-WASM engine gets replaced.
  - evidence: internal/ingest/docload_builder.go:10-139; internal/adapters/doc/pdfium/adapter.go:1-15; RUST_REWRITE_LESSONS.md §1 'Lossless doc ingestion … 136 real pages round-tripped'.
- **Hierarchical path-shaped node IDs with the §6.9 slug rule and the doc-path slug-chain nesting (heading-depth containment tree, dual-map same-title disambiguation), plus the distinct ID namespaces #file / #<kind> / #doc / #doc/page-N / #dep/ that never collide.** — Deterministic, human-readable, machine-independent (artifact-relative) IDs are load-bearing for idempotent writes and debugging. The dual-map disambiguation genuinely solves the 'Overview / Overview 2 / Overview' silent-duplicate case.
  - evidence: internal/ingest/builder.go:133-163 (declNodeID/fileNodeID), internal/ingest/doc_builder.go:154-217 (slug-chain + seenChainCount/emittedChains), internal/ingest/dep_builder.go depNodeID '#dep/' comment; SPEC.md §6.9 (line 1696).
- **Two-surface dep model: one dep.Module node per go.mod require (surface=manifest) and one per distinct module@version in go.sum (surface=lock), zero ingest-time edges — drift (version-mismatch, missing-lock, orphan-lock) is a query-time JOIN. Dep nodes stamped with FilePath/FileRawHash so incremental eviction covers them.** — The vuln-JOIN differentiator was proven live over real fixtures; keeping drift as a JOIN rather than materialized edges keeps ingest pure and re-runnable.
  - evidence: internal/ingest/dep_builder.go:1-80 (two-surfaces rationale, no edges), internal/ingest/runner.go:289-358 (dir-pair resolution + FilePath stamping); RUST_REWRITE_LESSONS.md §1 'Vuln JOIN slice … proven'.
- **Deterministic, fail-loud walking: sorted output, absolute paths, wholesale pruning of .git/vendor/node_modules/hidden dirs, mid-walk errors abort rather than silently skipping; deterministic write order via sortNodesByID.** — Determinism is a prerequisite for stable IDs and reproducible writes; fail-loud prevents a partial ingest masquerading as complete.
  - evidence: internal/ingest/walker.go:42-110, internal/ingest/builder.go:455-460.
- **Two-hash drift-gate fields on every node: file_raw_hash (raw bytes, byte-offset validity gate), file_norm_hash (normalization-immune drift classifier), region_hash — xxHash64 rendered as %016x with the exact BOM/CRLF/trailing-whitespace normalization order.** — This is the ratified cross-tool contract with bage (oh-my-pi drift discipline); even if bage itself is dropped, per-node drift detection against live files remains the mechanism for locator validity.
  - evidence: HYLLA_NODE_CONTRACT.md §2, §4 (ratified 2026-06-01); internal/ingest/builder.go:244-275 stamps all three on every node.
- **Silent-cap defense in storedFileHashes: paginate QueryNodes to exhaustion instead of trusting one call.** — The dgraph adapter's silent `first: 100` default bit the project twice in one day; the drained-cursor pattern is correct — but in v2 it should be a storage-trait guarantee, not a caller-side loop (see CHANGE).
  - evidence: internal/ingest/runner.go:375-412; RUST_REWRITE_LESSONS.md §2 'Silent default query limits are a landmine'.

### CHANGE

- **Replace bage (Go library) with a native Rust tree-sitter parsing layer driven by per-language tree-sitter QUERIES (.scm) instead of string-Contains kind heuristics.** — Decided: full Rust, and tree-sitter's first-party bindings are Rust. The v1 adapter's enrichment is a pile of substring heuristics — `strings.Contains(kind, "comment"/"import"/"spec")`, a hardcoded Go method-receiver special case, container detection via `Contains(k,"class")||k=="type_spec"` — that 'degrades to best-effort' silently per grammar. Tree-sitter queries (tags.scm-style captures for @definition, @doc, @import, @name) make this precise per language and are the ecosystem-standard mechanism.
  - **v2:** A `LangSpec` registry: `struct LangSpec { lang: LangId, language: tree_sitter::Language, outline_query: Query, import_query: Query, doc_query: Query, kind_map: &'static [(&'static str, CatalogKind)], visibility: fn(&Decl, &str) -> Visibility }`. Grammar crates: tree-sitter-{go,typescript,javascript,python,rust,java,c,cpp,c-sharp,ruby,json,html,css,yaml,toml,xml,bash,md} — all real crates; pin a version-compatible matrix (grammar crates lag tree-sitter core releases; this friction is real). tree-sitter-dockerfile and tree-sitter-make exist but are third-party — UNVERIFIED maintenance status, validate before committing.
  - evidence: internal/adapters/parser/bage/parser.go:104-137 (Contains-based walk), :198-231 (goReceiverType Go special case), :423-439 (containerName heuristic); SPEC.md:1318 (known bage bugs: CSS false-positive, TS arrow-const — direct products of heuristic extraction).
- **Stop discarding exact byte offsets and columns. bage.Symbol carries StartByte/EndByte, but symbolToDecl throws them away (line-only ports.Decl, Column hardcoded 0), and the builder then RECONSTRUCTS approximate byte spans from line offsets.** — HYLLA_NODE_CONTRACT §1 requires exact start_byte/end_byte/start_col/end_col — 'tree-sitter provides all of them for free'. v1 ships line-start-approximated byte ranges and always-zero columns, weakening every locator downstream.
  - **v2:** Rust Decl carries `byte_range: Range<usize>` and `points: (Point, Point)` straight off the tree-sitter node; the builder never re-derives positions. `struct Decl { kind: CatalogKind, raw_kind: SmolStr, name: Option<SmolStr>, byte_range: Range<usize>, start: Point, end: Point, container: Option<SmolStr>, doc: Option<String>, visibility: Visibility }`.
  - evidence: internal/adapters/parser/bage/parser.go:540-572 (symbolToDecl drops sym.StartByte/EndByte, 'Column is set to 0'); internal/ingest/builder.go:302-304 (byteForLineCol reconstruction); HYLLA_NODE_CONTRACT.md §1 note 'Byte range is authoritative'.
- **Fix decl-ID churn: declNodeID uses the GLOBAL source-order loop index as the disambiguator, so inserting one decl at the top of a file changes the ID of every decl after it.** — Node IDs are the anchor for enrichment summaries and concept edges. On re-ingest after an unrelated edit, all later decls in the file get new IDs and their summaries/edges orphan. §6.9's intent was SAME-NAME disambiguation only (like the doc path's -2/-3 suffixing), not positional indexing.
  - **v2:** Per-(kind, container, name-slug) occurrence counter: first `Function/_/foo` gets no suffix (or /0), the second identically-named one gets /1. Unrelated insertions no longer churn IDs. Combine with an explicit re-enrichment policy: nodes whose RegionHash is unchanged keep their summaries.
  - evidence: internal/ingest/builder.go:298-300 (`id := declNodeID(rel, catalogKind, d.ContainerType, d.Name, i)` — i is the decl loop ordinal), builder.go:133-155 (docstring admits 'ordinal index').
- **Make ingest assembly non-optional and single-sourced. Production NEVER wires WithDocParser (the §6.9 markdown slug-chain path is dead code outside tests — .md files fall through to the code parser), and the MCP server's runner wires NEITHER doc parser NOR doc loader, so MCP hylla_ingest silently drops PDFs while CLI ingest handles them.** — Optional functional-options wiring let two production surfaces diverge silently. The runner even documents the PDF case as 'SILENTLY DROPPED'. This is exactly the class of quiet degradation the lessons doc bans.
  - **v2:** One `IngestPipeline::new(deps: IngestDeps)` constructor where every route handler is REQUIRED (no Option fields); CLI and MCP share the same assembly function. Files matching a route with no handler is a compile-time impossibility; files matching NO route are counted and reported in the ingest result (`skipped: Vec<(PathBuf, SkipReason)>`), never silent.
  - evidence: cmd/hylla/ingest.go:93 + cmd/hylla/edit.go:142 (WithDocLoader only, no WithDocParser), internal/mcp/server.go:313 (`ingest.NewRunner(s.parser, s.storage)` — no options at all); internal/ingest/runner.go:130-133 ('SILENTLY DROPPED'); grep shows DocParserPort implemented only by test fakes (internal/ingest/integration_test.go:61).
- **Widen the walk candidate set and make it gitignore-aware. langIDForPath covers only ~10 extensions, so .yaml/.yml, .sh, .html, .css, .xml, Makefile, Dockerfile, and every lockfile except go.sum are never even WALKED — despite bage having grammars for several and the SPEC demanding config-surface nodes.** — The walker's suffix table is narrower than the parser's own grammar set, and skipDirs is a hardcoded 5-entry list with no .gitignore support (build output like dist/ or target/ gets ingested; .yaml configs don't).
  - **v2:** Use the `ignore` crate (ripgrep's walker: gitignore-aware, deterministic with sort enabled, parallel) with the hardcoded prunes retained as overrides. Route table decides handling; the walker only excludes VCS/ignored/binary-unknown files. Unknown text files become a single file node via a text-fallback route (not skipped, not per-line symbols).
  - evidence: internal/ingest/builder.go:387-413 (langIDForPath table), internal/ingest/walker.go:32-38 (skipDirs), walker.go:100 (candidate predicate); SPEC.md:1317 (config surfaces must produce nodes via dedicated walkers).
- **Build the per-surface adapter walkers the design docs required: GH-Actions workflows, Dockerfile, lockfiles (and YAML/TOML top-level keys) as first-class node producers, since generic grammar Outline yields ZERO symbols for these surfaces.** — SPEC §6.5's bage reality check and BAGE_NODE_GRANULARITY §2 both state config/markup structure must become nodes so a config value naming a symbol can be an edge endpoint, and so SARIF vuln findings (zizmor/hadolint/OSV) have graph nodes to land on. v1 shipped none of them.
  - **v2:** A `SurfaceWalker` trait: `trait SurfaceWalker { fn surface(&self) -> SurfaceId; fn matches(&self, path: &Utf8Path) -> bool; fn extract(&self, unit: &SourceUnit) -> Result<BuildOutput, SurfaceError> }` with initial implementations: gh_actions (jobs/steps/uses from .github/workflows/*.yml via serde_yaml or tree-sitter-yaml), dockerfile (stages/instructions via tree-sitter-dockerfile UNVERIFIED, or a hand parser — the format is line-oriented), lockfiles (go.sum, Cargo.lock via the `cargo-lock` crate, pnpm-lock.yaml). These produce the JOIN targets for the SARIF ingest subsystem.
  - evidence: SPEC.md:1317, SPEC.md:1642 (config/markup structure requirement), SPEC.md:1773 (SARIF cross-surface JOIN needs these nodes); BAGE_NODE_GRANULARITY_AND_LSP_ABSENCE.md §2.
- **Actually emit import/reference edges. The bage adapter painstakingly extracts ParsedFile.Imports (sorted, deduped, aliases), and BuildFile never reads the field — no imports edge, no imports facet, no cross-file edges of any kind exist in v1.** — The lessons doc names 'NO SEARCH is the #1 product gap' including 'imports facet … never built'; the extraction work exists and is discarded at the builder.
  - **v2:** BuildFile emits `code.imports` edges from file node → an import target node (module path as a dep-style node, resolved to an in-artifact file node when the path matches), EXTRACTED tier. Cross-file symbol references stay tier-2/tier-3 (LSP/LLM) per BAGE_NODE_GRANULARITY §3 and belong to a later enrichment stage, not structural ingest.
  - evidence: internal/adapters/parser/bage/parser.go:170-179 (imports populated); grep of internal/ingest shows zero `.Imports` consumers; RUST_REWRITE_LESSONS.md §2 (SPEC §5.9 imports facet never built).
- **Per-language visibility instead of the uppercase-first-letter heuristic, and a real per-language kind map instead of the 8-case kindForDecl that collapses everything else to 'Block'.** — visibilityForName applies Go's export rule to every language — wrong for Rust (pub keyword), Python (_ prefix), TS (export keyword). kindForDecl covers Go grammar kinds plus a few generic spellings; Python's function_definition, Rust's impl_item/enum_item, TS's arrow-const all fall to 'Block', which is why the FE renders 'anonymous blocks as bare numbers' at scale.
  - **v2:** Visibility and catalog kind come from the LangSpec's kind_map + a per-language visibility fn evaluated against the tree-sitter node (e.g. Rust: presence of a visibility_modifier child; TS: export_statement ancestor). Unmapped kinds still fall back to Block, but each fallback increments a per-language counter reported in ingest stats so gaps are visible.
  - evidence: internal/ingest/builder.go:89-105 (visibilityForName), builder.go:66-87 (kindForDecl); RUST_REWRITE_LESSONS.md §2 FE-at-scale item.
- **Replace the WASM pdfium loader with a native Rust PDF path, and add heading/section detection between doc and page.** — go-pdfium's wazero WASM pool (single instance, 30s borrow timeout) was a Go workaround for CGO; Rust can bind pdfium natively. Separately, the lessons doc calls out 'PDF hierarchy is flat: doc → pages only' — markdown got §6.9 section chains, PDFs didn't.
  - **v2:** Primary candidate `pdfium-render` (Rust bindings over the pdfium dynamic library; supports page render-to-bitmap AND text extraction — covers the full lossless contract: raw blob + per-page text + per-page PNG) — UNVERIFIED: confirm current maintenance and the pdfium binary distribution story (the .so/.dylib must ship or be fetched). Fallbacks: `mupdf-rs` (AGPL — license question), or keep extraction pure-Rust (`lopdf`/`pdf-extract`, no rendering — fails the page-image contract, so only viable if page images are demoted). Heading detection: font-size/weight clustering over extracted text spans, or an optional Docling/MinerU sidecar per the lessons doc; sections become `#doc/<slug-chain>` nodes between doc and pages, reusing the markdown slug-chain builder.
  - evidence: internal/adapters/doc/pdfium/adapter.go:1-60 (WASM pool, single instance, timeout); RUST_REWRITE_LESSONS.md §2 'PDF hierarchy is flat'.
- **Multi-ecosystem dep manifests with real parsers instead of the hand-rolled go.mod/go.sum scanner, and dep-route detection generalized beyond two hardcoded basenames.** — isDepManifestPath is literally `base == "go.mod" || base == "go.sum"`; dep_builder.go itself apologizes for hand-parsing ('golang.org/x/mod is NOT in go.mod … replace with modfile.Parse'). A Rust-first project ingesting itself needs Cargo.toml/Cargo.lock day one, and the FE/TS surface needs package.json/pnpm-lock.yaml.
  - **v2:** An `Ecosystem` registry keyed by basename: go (go.mod/go.sum — hand-parse is fine, format is simple), cargo (`cargo_toml` + `cargo-lock` crates — both real, reasonably confident; verify versions), npm/pnpm (serde_json for package.json; serde_yaml for pnpm-lock.yaml). Same two-surface manifest/lock node model, unchanged JOIN semantics.
  - evidence: internal/ingest/walker.go:22-25; internal/ingest/dep_builder.go:13-20 (hand-parse admission).
- **Move the no-silent-caps rule into the storage trait so the runner's pagination loop disappears: reads are cursor-drained by default, explicit limit is the only truncation, truncation is reported.** — storedFileHashes hardcodes pageSize=100 and the base-10 offset-cursor contract of the dgraph adapter — an adapter implementation detail leaked into the runner. The same landmine bit the enrichment gate and FE search.
  - **v2:** Storage trait returns `impl Stream<Item = Result<Node>>` (or a drain-by-default method + an explicit `limited()` variant whose result carries `truncated: bool`). The Rust ingest runner just collects the stream.
  - evidence: internal/ingest/runner.go:387-412 ('the adapter caps each page at its default limit (100)… cursor is the base-10 running offset (matching the dgraph adapter's parseCursor contract)'); RUST_REWRITE_LESSONS.md §2 item 1.
- **Decide and implement (or explicitly reject) stable-slug-on-first-encounter for doc sections. SPEC §6.9 requires caching the first slug and emitting section-rename alias edges; BuildDoc is pure/stateless and re-derives slugs from current titles every ingest, so a heading rename churns the section ID and orphans its summary.** — Same summary-orphaning failure mode as decl-ID churn, on the doc side. Implementing it makes ingest stateful (must read prior slugs), which conflicts with the pure-builder property — a real design fork.
  - **v2:** If accepted: runner pre-loads existing section IDs for changed files (it already loads per-file hashes) and passes a slug-cache into BuildDoc; renames emit `section-rename` alias edges. If rejected: document that ID stability is hash-gated (unchanged files keep IDs because they're skipped entirely) and renames intentionally re-key.
  - evidence: SPEC.md §6.9 'Stability across renames — stable-slug-on-first-encounter'; internal/ingest/doc_builder.go:111-119 (pure, caller supplies nothing but sections/src).

### DROP

- **The bage Go dependency and its whole adapter (internal/adapters/parser/bage/*), including the OpenFile/Outline/CST-walk pipeline and the ports.ParserPort line-only Decl DTO shape.** — Decided: full Rust rewrite. bage is a Go library; tree-sitter's home bindings are Rust. The adapter's value (grammar registry, outline, doc/import/container extraction) is replicated better with native tree-sitter queries. bage's genuinely novel part — region-anchored round-trip EDITING with drift rejection — is a GDD/editor concern, not an ingest concern, and is out of this subsystem's v2 first slice (see open question 1).
- **The go-pdfium WASM/wazero runtime and its single-instance pool machinery (instanceTimeout, borrow/return discipline).** — A Go-CGO-avoidance workaround. The lossless CONTRACT survives; the engine goes native Rust (see CHANGE: pdfium-render evaluation).
- **The orphaned DROP_12 doc-format adapters: internal/adapters/doc/{markdown,html,css} and the ports.DocParseResult family they emit.** — Grep-verified wired into NOTHING in production — no import outside the adapter dirs and tests; the runner's doc route consumes the incompatible DocSection DTO, and only test fakes implement DocParserPort. v2 markdown goes through tree-sitter-md (or pulldown-cmark with byte offsets — UNVERIFIED which preserves offsets more faithfully) into the slug-chain builder; HTML/CSS become ordinary grammar routes; the tdewolff CSS parser (source of the false-positive caution) disappears with them.
- **bage's text-fallback one-Symbol-per-LINE outline semantics.** — Per-line symbols for unknown text files would explode node counts with trivia (the enrichment-eligibility lesson: 'anonymous blocks are ineligible trivia'). v1 never actually hit this path (the walker skipped unknown extensions), so nothing is lost: v2's text fallback is one file node, optionally paragraph-split per §6.10.
- **Silent-drop behaviors: loader-path files dropped without trace when no loader is wired (runner.go:130-133), and unknown-extension files silently excluded by the walker.** — Both violate the fail-loud rule the rest of the runner claims. v2's non-optional assembly makes the first impossible; the ingest result's skipped-files report makes the second visible.
- **The consumer-side DocLoaderPort/DocParserPort interface duplication (local re-declarations of ports interfaces in the ingest package).** — A Go consumer-side-interface idiom with no Rust equivalent benefit — Rust traits defined once in a hylla-ports crate serve both sides without the duplicate-DTO drift risk (DocSection vs DocParseResult was exactly that drift, realized).

### V2 design sketch

```
CRATE LAYOUT (workspace members):
- `hylla-ports` — shared DTOs + traits: Node, Edge, Position, BlobRef, ArtifactRef, Version; `StorageWrite`, `BlobStore` traits (owned by storage subsystem, consumed here).
- `hylla-parsers` — tree-sitter registry. `struct LangSpec { lang: LangId, language: tree_sitter::Language, outline_query: tree_sitter::Query, import_query: Query, doc_comment_query: Query, kind_map: &'static [(&'static str, CatalogKind)], visibility: fn(tree_sitter::Node, &[u8]) -> Visibility }`. One `lang_<name>.rs` per grammar with its .scm queries embedded via include_str!. Grammar crates (confident, first-party or de-facto standard): tree-sitter, tree-sitter-go, tree-sitter-typescript, tree-sitter-javascript, tree-sitter-python, tree-sitter-rust, tree-sitter-java, tree-sitter-c, tree-sitter-cpp, tree-sitter-c-sharp, tree-sitter-ruby, tree-sitter-json, tree-sitter-html, tree-sitter-css, tree-sitter-bash, tree-sitter-md. UNVERIFIED (validate crate health before committing): tree-sitter-yaml, tree-sitter-toml(-ng), tree-sitter-xml, tree-sitter-dockerfile, tree-sitter-make. NOTE: grammar crates version-lag tree-sitter core; pin a compatible matrix in workspace Cargo.toml and expect this to be the recurring maintenance cost.
- `hylla-ingest` — walker.rs (the `ignore` crate: gitignore-aware, sorted, with hardcoded .git/vendor/node_modules overrides), router.rs, builder/ (pure: code.rs, doc.rs, docload.rs, dep.rs — direct ports of BuildFile/BuildDoc/BuildDocLoad/BuildDeps with the ID-churn + byte-offset fixes), runner.rs, surfaces/ (gh_actions.rs, dockerfile.rs, lockfile.rs).
- `hylla-doc` — PDF loader behind `trait DocLoader { async fn load(&self, unit: &SourceUnit) -> Result<DocLoad, DocLoadError>; }` with `struct DocLoad { raw: BlobRef, pages: Vec<Page> }`, `struct Page { index: u32, text: String, image: BlobRef }` (+ future `sections: Vec<DocSection>` for heading detection). Candidate: pdfium-render (UNVERIFIED — must confirm render+text-extraction API coverage and the pdfium shared-library distribution story; AGPL mupdf-rs and render-less lopdf/pdf-extract are the fallbacks).

CORE DATA SHAPES:
```rust
pub struct SourceUnit { pub abs: Utf8PathBuf, pub rel: String, pub bytes: Vec<u8> }
pub enum Route { Code(LangId), TextDoc(DocFormat), Loader(LoaderFormat), Dep(Ecosystem), Surface(SurfaceId), TextFallback }
pub struct ParsedFile { pub decls: Vec<Decl>, pub imports: Vec<Import>, pub package: Option<String>, pub file_doc: Option<String> }
pub struct Decl {
    pub kind: CatalogKind,           // mapped; fallback Block COUNTED in stats
    pub raw_kind: SmolStr,           // grammar node kind, preserved
    pub name: Option<SmolStr>,
    pub byte_range: Range<usize>,    // EXACT from tree-sitter (fixes v1 loss)
    pub start: Point, pub end: Point,// row + col, both endpoints
    pub container: Option<SmolStr>,
    pub doc: Option<String>,
    pub visibility: Visibility,
}
pub struct IngestReport { pub changed: usize, pub unchanged: usize, pub removed: usize,
    pub nodes: usize, pub edges: usize, pub skipped: Vec<(Utf8PathBuf, SkipReason)>,
    pub kind_fallbacks: BTreeMap<LangId, usize> }  // fail-loud replaces silent-drop
```

TRAITS (route handlers, ALL required at assembly — no Option fields):
```rust
pub trait CodeParser: Send + Sync { fn parse(&self, unit: &SourceUnit, lang: LangId) -> Result<ParsedFile, ParseError>; }
pub trait DocLoader: Send + Sync { /* as above */ }
pub trait SurfaceWalker: Send + Sync {
    fn surface(&self) -> SurfaceId;
    fn matches(&self, path: &Utf8Path) -> bool;
    fn extract(&self, unit: &SourceUnit) -> Result<BuildOutput, SurfaceError>;
}
pub struct IngestPipeline { parser: Arc<dyn CodeParser>, loader: Arc<dyn DocLoader>,
    surfaces: Vec<Arc<dyn SurfaceWalker>>, ecosystems: EcosystemRegistry,
    storage: Arc<dyn StorageWrite>, blobs: Arc<dyn BlobStore>, clock: fn() -> OffsetDateTime }
impl IngestPipeline { pub async fn ingest(&self, repo: &Utf8Path, r#ref: ArtifactRef, version: i64) -> Result<IngestReport, IngestError> }
```
CLI and MCP call the SAME `IngestPipeline` constructor — the v1 CLI/MCP wiring divergence becomes unrepresentable.

FLOW (preserved from proven v1, with fixes): walk (ignore crate, sorted) → upsert artifact → drain stored file hashes (storage trait streams; no caller pagination) → partition changed/unchanged/removed by raw xxHash64 → evict changed+removed by file path → route changed files → pure builders → sort nodes by ID → write nodes then edges. Parsing parallelizes with rayon across files (tree_sitter::Parser is per-thread); writes stay batched + ordered.

IDS: `<rel>#file`, `<rel>#<kind>/<container|_>/<name-slug|anon>/<occurrence>` (occurrence = per-(kind,container,name) counter, NOT global ordinal), `<rel>#doc`, `<rel>#doc/<slug-chain>` (dual-map disambiguation ported as-is), `<rel>#doc/page-<i>`, `<rel>#dep/<name>@<version>`.

HASHES: xxHash64 as %016x via the `xxhash-rust` crate (UNVERIFIED vs `twox-hash` — pick whichever matches cespare/xxhash bit-for-bit; the HYLLA_NODE_CONTRACT §4 normalization order — LF, strip trailing hspace, THEN strip all leading BOMs — ports verbatim with the idempotency fuzz test).

EDGES AT INGEST: code.contains / doc.contains (EXTRACTED, provenance `structural-ingest@v1`, confidence 1.0) + NEW code.imports edges from ParsedFile.imports. Tier-2 (LSP) and tier-3 (LLM) edges per BAGE_NODE_GRANULARITY §3 remain enrichment-stage, not ingest-stage.
```

### Open questions

- Does the v2 first slice need the bage-style EDIT/write-back leg (GDD, region-anchored edits, drift rejection) at all, or is ingest read-only? This decides whether the xxHash64 %016x + normalization contract must stay bit-compatible with the still-Go bage binary (interop) or can be re-chosen freely (e.g. blake3), and whether incremental re-ingest must eventually go subtree-level (Tree::edit + changed_ranges) or stays file-level.
- Node granularity commitment: BAGE_NODE_GRANULARITY §5 was an explicit 'REQUIRED dev confirmation' gate that appears never to have been ratified — v1 shipped decl-level only, and the lessons doc's FE verdict favors 'decl-level default granularity with block folding'. Does v2 ingest emit block-level tier-2 nodes (defer/lock/spawn/channel-op lifecycle+concurrency constructs) from day one, decl-level only, or decl-level with tier-2 behind a per-language opt-in?
- ID stability vs pure builders: accept summary-orphaning on heading rename / decl insertion (pure, stateless builders — v1 behavior), or implement stable-slug-on-first-encounter + rename alias edges (SPEC §6.9), which requires ingest to read prior graph state into the builders? Same decision governs whether unchanged-RegionHash nodes keep their summaries across re-keying.
- PDF engine ruling: pdfium via pdfium-render (native speed, full render+text, but a C++ shared library to distribute — how do you want to ship it: bundled per-platform, downloaded on first use, or system-provided?), versus pure-Rust extraction with NO page images (breaks the proven §6.6.6 page-image contract), versus an external Docling/MinerU-class sidecar (adds Python to the stack but solves heading detection too)?
- Dep-ecosystem priority for the first slice: is go+cargo+npm/pnpm the right set, and does the lockfile SurfaceWalker also cover yarn.lock/poetry.lock/uv.lock now or later?
- Walk policy: should v2 honor .gitignore by default (ignest of build output disappears, but so does anything the repo ignores that you might WANT ingested, e.g. generated docs) — and should unknown-extension text files produce a file node by default (node-count cost on weird repos) or only behind a flag?
- The 12-language MVP list (SPEC §6.5) includes Swift and Kotlin, which have tree-sitter grammars in the wild but were absent from bage — are they in the v2 first slice now that grammar choice is ours, or do they stay gated?

---

## enrichment-agent-tools

The enrichment subsystem is v1's proven core: the ready-queue scheduler (internal/enrich) is a clean, correct implementation of §1.1.17(c)/§6.3 (Tarjan SCC collapse, coordinator-owned dispatch, short locks, back-pressure), and the containment-completeness gate caught real fleet drop-outs live. The agent-driven tool trio in internal/mcp/agent_tools.go (enrichment_context / submit_summary / submit_concepts) was the decisive unlock — 136 real summaries + 27 concepts landed through it after MCP sampling proved unavailable in Claude Code. The three structural defects to fix by construction in v2: (1) agents cannot see the dep-ordered plan (no enrichment_ready — agents had to be spoon-fed node ids), (2) the eligibility policy is vaporware (nothing ever stamps enrichment_ineligible, so anonymous blocks are summarizable trivia), and (3) the gate's readiness check re-reads the ENTIRE artifact per call (queryAllNodes over 7,230 nodes = ~73 pages for one node's gate). V2 inverts the architecture: the scheduler's condensation/leveling logic becomes a read-side planner serving dep-leveled batches to agents via hylla_enrichment_ready; the server-driven cascade becomes an optional fast path behind the same trait; the gate stays server-side and authoritative at submit time. Re-enrichment (§4.14) gets wired for the first time via review_due staleness flowing into the same ready-batch surface.

### KEEP

- **Containment-completeness gate as a PURE function, enforced server-side at submit time (not just advisory in context)** — Live-proven: refused both doc-root summaries while 4 page summaries were missing, then accepted (RUST_REWRITE_LESSONS.md:20-22). The double placement — advisory `ready`/`unsummarized` in enrichment_context AND a hard re-check inside submit_summary — is what makes a fleet of concurrent agents safe: an agent racing ahead gets a deterministic first-offender error, never a silently ungrounded summary.
  - evidence: internal/enrich/enforce.go:29-58 (pure gate, sorted deterministic first-offender); internal/mcp/agent_tools.go:324-329 (submit-side re-check); agent_tools.go:76-84 (advisory Ready/Unsummarized)
- **Agent-driven tool trio protocol shape: context-pull → gated submit → concept submit, with the same engine/write path as the server-driven pass** — The decisive unlock (RUST_REWRITE_LESSONS.md:23-28). MCP sampling cannot be assumed (fail-loud confirmed live), so plain tool calls driven BY the agent are the consumer-subscription path. submit_concepts reusing the exact concept.Engine + corpus-scope upsert (Q2 one-node-per-slug) means agent-minted and server-minted concepts are indistinguishable in the graph.
  - evidence: internal/mcp/agent_tools.go:92-150 (enrichment_context), 294-338 (submit_summary), 416-471 (submit_concepts reusing concept.NewEngine + concept.CorpusRef upsert)
- **Ready-queue (not level-serial) internal dispatch semantics + SCC collapse + coordinator-owns-dispatch concurrency pattern** — §1.1.17(c) forbids level-by-level serial dispatch; the implementation is textbook: a unit fires the moment its own deps are satisfied, cycles collapse to one combined call, workers never call g.Go (self-deadlock avoidance), mutex never held across an Enrich/LLM call, back-pressure at pool*4. All of this maps 1:1 onto a tokio+semaphore design. NOTE: keep these semantics for the optional server-driven fast path; the AGENT-facing view is leveled batches (see change).
  - evidence: internal/enrich/scheduler.go:99-167 (coordinator/closer pattern), units.go:102-186 (iterative Tarjan), dispatcher.go:117-153 (back-pressure), dispatcher.go:12-15 + 206-231 (no lock across Enrich)
- **Intra-SCC containment exemption in the gate** — Collapsed cycle members enrich together in one call, so there is no summarize-first ordering among them — without this exemption every containment cycle deadlocks the gate. Subtle, correct, easy to lose in a rewrite.
  - evidence: internal/enrich/dispatcher.go:20-25, 85-97 (extContainment excludes same-unit children)
- **Ineligible-counts-as-satisfied rule in both gate and dep-set satisfaction** — This is how stub/external deps avoid deadlocking the cascade (§7.1) and how the eligibility policy (v2) composes with the gate for free: marking anonymous blocks ineligible automatically removes them from parents' grounding requirements without touching gate code.
  - evidence: internal/enrich/units.go:92-94 (isSatisfiedStatus), enforce.go:44-46, agent_tools.go:257-260 (containmentReadiness)
- **Provenance stamping discipline: canonical string form <algo>@<model>@<prompt-version>, distinct agent-submitted marker, stamped identically by both paths** — agent-submitted@v0 lets a later audit distinguish agent-authored from server-driven summaries (§4.1.1); the enrichment status transition to `enriched` in the same write keeps the scheduler's dep-set queries correct. Extend (see change) but keep the shape.
  - evidence: internal/mcp/agent_tools.go:18-24 (agentSummaryProvenance), 331-333 (stamp+status+write); internal/enrich/fantasy/fantasy.go:26-30 (provenancePrefix + model)
- **Fail-loud composite backend selection and fail-loud presetExtractor validation** — No silent no-op enrichment (empty config, missing sampling session, unresolvable model all error — composite.go:44-60); no dangling concepts (empty label or unknown node id fails the WHOLE submission, agent_tools.go:385-408). Both are §1.1.20 discipline that paid off live.
  - evidence: internal/enrich/composite/composite.go:44-60; internal/mcp/agent_tools.go:391-399
- **Pagination-drain semantics: exhaustive cursor reads for gate-relevant queries** — The `first: 100` silent cap produced 10 phantom-unsummarized children on a 111-node artifact — the gate MUST see every child. The drain-until-short-page loop is the correct read shape; in v2 it moves INTO the storage trait (see change) rather than living tool-side.
  - evidence: internal/mcp/agent_tools.go:181-237 (agentQueryPageSize + queryAllNodes/queryAllEdges); RUST_REWRITE_LESSONS.md:49-53

### CHANGE

- **Expose the dep-ordered plan to agents: new `hylla_enrichment_ready` tool serving dep-LEVELED batches (level 0 = no unsatisfied internal deps … level n = repo/artifact root)** — The ready-queue scheduler is exactly the bottom-up policy agents need, but it is invisible to them (RUST_REWRITE_LESSONS.md:72-76) — in the live dogfood run the orchestrator had to hand-derive which nodes were summarizable. Note the deliberate tension: internally §1.1.17(c) forbids level-serial dispatch, but LEVELS are the right AGENT presentation because an agent fleet consumes batches — a level is a proof that every member is independently summarizable right now. Levels are computed from the condensed SCC DAG as longest-path-from-satisfied-leaves; a batch is the current ready FRONTIER filtered to a requested level (or all ready units), so a fast branch is never blocked on a slow sibling if the agent asks for the frontier rather than a specific level.
  - **v2:** enrich::plan::EnrichmentPlan::from_graph(nodes, dep_adj, containment) -> condensation + unit levels; tool `hylla_enrichment_ready { scope, level: Option<u32>, max_units, include_stale: bool }` -> `{ levels_total, frontier: [ReadyUnit { node_ids, kind, level, reason: New|Stale, content_available }], remaining, truncated: bool }`. Cursor over the frontier; recomputed cheaply from enrichment_status counts, not cached across writes.
  - evidence: internal/enrich/scheduler.go:49-97 (Schedule is library-internal, driven only by enrichArtifact at internal/mcp/ingest.go:181); no agent-facing surface exists in internal/mcp/tools.go for readiness
- **Implement the eligibility policy — v1 defines enrichment_ineligible but NOTHING ever sets it** — Verified: `grep 'EnrichmentStatus = '` across internal/ shows only two assignments, both to Enriched (internal/mcp/ingest.go:218, agent_tools.go:333); no producer stamps Ineligible. So today anonymous blocks (the `Block` kind fallback at internal/ingest/builder.go:85) are summarizable work items — the '10 phantom children' class of noise and wasted LLM calls. Dev direction: decls/files/packages/doc-sections summarizable; anonymous blocks ineligible trivia; external stubs ineligible.
  - **v2:** trait EligibilityPolicy { fn classify(&self, node: &NodeCore) -> Eligibility } with Eligibility::Summarizable | Ineligible(Reason::AnonymousBlock | ExternalStub | NoContent). Stamped at INGEST time so the status is queryable/indexed; the gate and dep-set satisfaction then compose unchanged (ineligible == satisfied). enrichment_context reports eligibility so an agent never pulls context for trivia.
  - evidence: internal/ports/enrichment.go:17-23 (constant defined); grep evidence above (never assigned); internal/ingest/builder.go:61,85 (Block fallback kind exists)
- **Kill the O(artifact) gate read: containmentContext drains ALL nodes of the artifact to check one node's children** — internal/mcp/agent_tools.go:170-178 runs queryAllNodes over the whole artifact per enrichment_context/submit_summary call. On the 7,230-node repo artifact that is ~73 sequential pages per call, per node, per agent. It was correct-first (fixing the phantom-children bug) but is quadratic across a full enrichment run.
  - **v2:** StorageTrait gets `read_nodes(scope, ids: &[NodeId]) -> Vec<Node>` (batch by-id read); the gate reads exactly the containment children. Combined with the no-silent-caps rule: reads are cursor-drained streams by default, explicit `limit` is the only truncation and truncation is flagged in the result (RUST_REWRITE_LESSONS.md:51-53), so the tool-side drain loops (agent_tools.go:199-237) disappear into the adapter.
  - evidence: internal/mcp/agent_tools.go:159-179 (full-artifact QueryNodes for one node's gate)
- **Wire re-enrichment/staleness (§4.14) into the same ready surface — v1 has the schema fields but zero producers/consumers** — SPEC §4.1.1 defines enrichment_review_due/last_reviewed_at/review_pass and §4.14 defines the cadence lane, but nothing in v1 sets or reads them. Dev direction: re-review cadence is a v2 requirement. The natural design: staleness is just another way a unit enters the ready frontier.
  - **v2:** (a) On re-ingest, content-hash change or algo-version mismatch sets review_due=true. (b) Submitting a NEW summary for a node marks its containment ANCESTORS review_due (bottom-up invalidation — a parent grounded in a now-changed child is stale by the gate's own logic). (c) `hylla_enrichment_ready { include_stale: true }` surfaces review_due units with reason: Stale once their own subtree is consistent. (d) submit_summary stamps last_reviewed_at + increments review_pass. Cadence modes beyond `disabled`/manual (continuous/scheduled background passes) stay behind the optional server-driven path.
  - evidence: SPEC.md §4.1.1 (six predicates, review_due 'primary hot-path query') + §4.14 (SPEC.md:962-1000); grep shows no Go field for review_due is ever written in internal/
- **Demote the server-driven cascade to an optional fast path behind one Summarizer trait; agent-driven tools are the PRIMARY protocol** — Dev decision: summaries/concepts stay agent-driven via MCP; MCP sampling cannot be assumed (RUST_REWRITE_LESSONS.md:68-71 — keep sampling as optional fast path only). In v1 enrichArtifact runs the full cascade inline during ingest (internal/mcp/ingest.go:106,181-230) with the recordingPort hack to recover results the scheduler doesn't return. Invert it: the PLAN (condensation/levels/gate) is the shared core; who executes a unit — an external agent via submit_summary, or an in-process Summarizer (sampling if the client advertises it, or an OpenAI-compatible/Ollama client) — is pluggable per unit batch.
  - **v2:** trait Summarizer { async fn available() -> Result<()>; async fn summarize(&self, ctx: UnitContext) -> Result<SummaryOutcome> } — the sampling adapter and the openai-compat adapter both implement it; the driver walks the same ready frontier the MCP tool serves and writes through the same gated submit path (ONE write path, so gate + provenance + staleness stamping can never diverge between agent and server paths — v1 already duplicated the gate in enforce.go vs containmentReadiness, agent_tools.go:239-247 admits it).
  - evidence: internal/mcp/ingest.go:181-230 (inline cascade + recordingPort at 370-380); internal/enrich/sampling/sampling.go:1-14 (§7.7 token-free path); agent_tools.go:243-246 ('reimplementing the internal/enrich/enforce.go containmentComplete check … no unexported enrich internals imported')
- **Enrich the submission provenance: agent-submitted@v0 is a CONSTANT — it records nothing about which model/agent authored the summary** — §4.1.1's form is <algo-name>@<model-id>@<prompt-version>; the agent path collapses all three into a fixed string (agent_tools.go:24), so the 136 live summaries are audit-indistinguishable (haiku vs sonnet vs human). Re-review candidacy queries ('which nodes were enriched by a now-stale version?') need the model dimension.
  - **v2:** submit_summary/submit_concepts accept optional `model: Option<String>` (and the server records the MCP client identity if available); provenance struct { algo, model, prompt_version } with canonical string rendering `agent-submitted@<model|unknown>@v1` kept for hash-indexed queries.
  - evidence: internal/mcp/agent_tools.go:18-24, 332

### DROP

- **The `fantasy` package (name and its standalone role) and the recordingPort decorator** — The package self-documents its name as legacy ('retained as fantasy for now… no longer imports charm.land/fantasy', fantasy.go:13-14); charm.land/fantasy was DROPPED per CLAUDE.md. Its prompt-building logic folds into the one Summarizer trait's openai-compat implementation. recordingPort (ingest.go:370+) exists only because Schedule doesn't return per-unit results — in v2 the executor returns SummaryOutcome per unit and writes through the gated submit path, so the decorator has no reason to exist.
- **MCP sampling as an assumed/first-class enrichment backend (§7.7 'token-free mode' as designed)** — Fail-loud confirmed live that Claude Code does not advertise sampling (RUST_REWRITE_LESSONS.md:26-27, 68-71). It survives only as one optional Summarizer impl gated on an explicit capability probe at session init — never the default, never assumed, never blocking the agent-driven path.
- **Tool-side pagination-drain helpers (queryAllNodes/queryAllEdges) as a pattern** — They are the bandage over the storage adapter's silent `first: 100` cap (agent_tools.go:183-190 documents the bug). The v2 rule — no silent caps, cursor-drained by default, truncation only via explicit limit and always reported — lives in the storage trait contract, so per-tool drain loops are dead code by construction.
- **Inline enrichment-during-ingest as the default flow (enrichArtifact called from the ingest tool)** — Couples a long LLM cascade to the ingest call's lifetime and made agent-driven the awkward path. In v2 ingest stamps eligibility + leaves nodes unsummarized; enrichment is a separate, resumable, agent-visible phase driven off hylla_enrichment_ready (server-driven fast path opt-in). The dogfood run already worked this way in practice — ingest with enrichment off, then the agent fleet.

### V2 design sketch

```
Crate: `hylla-enrich` (library) + tool handlers in `hylla-mcp`. Modules:

```
hylla-enrich/
  src/
    plan.rs        // condensation + leveling (read-side planner)
    gate.rs        // pure containment-completeness gate
    policy.rs      // eligibility classification (ingest-time)
    staleness.rs   // review_due producers + ancestor invalidation
    drive.rs       // optional server-driven executor (fast path)
    summarizer/    // Summarizer impls: openai_compat.rs, mcp_sampling.rs
```

Core data shapes (mirroring v1's proven ones):

```rust
pub struct UnitId(u32);
pub struct Unit { pub members: Vec<NodeId>, pub deps: SmallVec<[UnitId; 4]>, pub level: u32 }
pub struct EnrichmentPlan { units: Vec<Unit>, node_unit: HashMap<NodeId, UnitId>,
                            ext_containment: Vec<Vec<NodeId>> /* SCC-internal children exempt */ }

impl EnrichmentPlan {
    /// Tarjan SCC condensation (petgraph::algo::tarjan_scc) over the to-enrich
    /// subgraph; pre-satisfied (enriched|ineligible) nodes are never units.
    /// level(u) = 0 if deps empty else 1 + max(level(dep)) — level n == artifact root.
    pub fn from_graph(nodes: &[NodeCore], dep_adj: &Adjacency, containment: &Adjacency) -> Result<Self, PlanError>;
    /// Ready FRONTIER (dep-satisfied, not yet enriched), optionally filtered to one level,
    /// optionally including review_due=true stale units whose subtrees are consistent.
    pub fn ready(&self, state: &EnrichState, f: ReadyFilter) -> ReadyBatch;
}

pub enum Eligibility { Summarizable, Ineligible(IneligibleReason) }
pub enum IneligibleReason { AnonymousBlock, ExternalStub, NoContent }
pub trait EligibilityPolicy: Send + Sync { fn classify(&self, n: &NodeCore) -> Eligibility; }

/// PURE, table-testable — direct port of enforce.go:29-58 incl. sorted first-offender.
pub fn containment_complete(node: &NodeId, children: &[NodeId],
    summaries: &HashMap<NodeId, &str>, ineligible: &HashSet<NodeId>) -> Result<(), GateError>;

pub struct UnitContext { pub node: Node, pub scc_members: Vec<Node>,
    pub dep_summaries: Vec<String>, pub page_images: Vec<BlobRef> }

#[async_trait]
pub trait Summarizer: Send + Sync {           // optional fast path ONLY
    async fn available(&self) -> Result<(), SummarizerError>;   // fail-loud probe
    async fn summarize(&self, ctx: UnitContext) -> Result<SummaryOutcome, SummarizerError>;
}
pub struct SummaryOutcome { pub summary: String, pub provenance: Provenance }
pub struct Provenance { pub algo: String, pub model: Option<String>, pub prompt_version: String }
// canonical rendering "<algo>@<model|unknown>@<prompt_version>" kept for hash indexes (§4.1.1)
```

ONE gated write path (both agent submissions and the server driver call it — the v1 gate duplication between enforce.go and containmentReadiness cannot recur):

```rust
pub async fn submit_summary(store: &dyn Storage, scope: &ArtifactRef, node: NodeId,
    summary: NonEmptyString, prov: Provenance) -> Result<(), SubmitError> {
    // 1. read node (fail-loud unknown); 2. read EXACT containment children by id
    //    (batch read_nodes(ids) — never full-artifact scan); 3. containment_complete;
    // 4. stamp summary + provenance + status=enriched + last_reviewed_at=now
    //    + review_pass+=1 + review_due=false; 5. mark containment ANCESTORS review_due=true.
}
```

MCP tools (wire names, `hylla_` prefix kept):
- `hylla_enrichment_ready { artifact_id, branch, level?: u32, max_units?: usize, include_stale?: bool }` → `{ levels_total, frontier: [{ node_ids, kind, level, reason: "new"|"stale" }], remaining, truncated }`
- `hylla_enrichment_context { …, node_id }` → v1 shape + `eligibility`, `stale: bool`, and dep summaries; Content falls back to file_path, never fabricated (keep agent_tools.go:130-137 semantics)
- `hylla_submit_summary { …, node_id, summary, model? }` → gate re-checked server-side, deterministic first-offender error
- `hylla_submit_concepts { …, concepts: [{ label, node_ids, domain? }] }` → unchanged validation semantics (fail-loud whole-submission on empty label / unknown id), corpus-scope one-node-per-slug upsert

Server-driven fast path (`drive.rs`): tokio ready-queue executor keeping v1's discipline — coordinator task owns dispatch, workers publish completions over an mpsc channel, `tokio::sync::Semaphore` bounds the pool at min(cores*2, 16), in-flight cap pool*4, no lock held across a summarize call (state behind a std Mutex touched only for bookkeeping), any unit error cancels via CancellationToken, terminal check that zero units remain (unresolvable-dependency fail-loud, scheduler.go:160-165 semantics).

Crate candidates: `petgraph` (tarjan_scc + condensation — confident), `tokio` + `tokio-util` (CancellationToken — confident), `async-trait`, `serde`, `thiserror` (confident). MCP server crate: `rmcp` (the official modelcontextprotocol Rust SDK) — UNVERIFIED: verify current name/maturity/latest release before committing, per the always-research-latest rule. `smallvec` for Unit::deps — optional micro-opt, UNVERIFIED benefit.
```

### Open questions

- Ancestor invalidation semantics: when a child's summary is re-submitted, ancestors get review_due=true — should a STALE parent's existing summary remain served in reads (flagged stale) or should any read of a stale-summarized node surface a warning/block? (§4.14 only defines re-enrichment scheduling, not read-side presentation.)
- Batch submit_summary: allow `summaries: [{node_id, summary}]` per call for fleet efficiency, and if so is the batch atomic (one gate failure rejects all, matching submit_concepts' fail-loud-whole-submission) or per-item with a partial-failure result shape?
- Eligibility boundary for Block nodes: are anonymous blocks fully ineligible (their CONTENT folded into the parent decl's enrichment context) or ineligible-but-context-contributing via a separate mechanism? And are file/package summaries agent-authored like decls, or derived/rollup-only?
- Does the server-driven fast path (drive.rs + Summarizer over Ollama openai-compat) ship in v2 at all, or is agent-driven the ONLY summary path initially with drive.rs deferred? (MCP-sampling Summarizer impl: build now behind capability probe, or drop entirely?)
- Trust/identity on submissions: any connected MCP client can submit summaries/concepts with self-declared `model` provenance — is per-client identity/authz on the write tools needed in v2, or is single-user local operation the assumed deployment?
- Should hylla_enrichment_ready inline each unit's dep summaries + content (token-heavy but one round-trip per batch) or serve ids only, requiring a follow-up enrichment_context per node (v1's live pattern)?

---

## concept-analogy

The concept+analogy subsystem's MECHANISM is proven and ports cleanly: corpus-scope global concept identity via fixed-version idempotent upserts, artifact-scoped expresses edges, pure/seam-separated edge minting with correct dedup invariants, agent-driven submission with dangling-reference validation, and full edge provenance all ran end-to-end on real papers and should carry into Rust nearly 1:1. The QUALITY layer is where v1 is thin by construction: concept nodes carry only labels (Core.Summary = label, so the embeddings judge saw bare labels — the direct cause of the compressed 0.39-0.69 cosine band and the mono- false cognate), the embeddings judge issues verdicts instead of prefiltering, the 0.80 threshold was a universal constant that minted zero edges, and the slug registry is a functional no-op (Resolve(candidate,candidate), fresh instance per call). V2 restructures the killer feature as a staged pipeline — required agent-authored concept summaries, embed-once persisted vectors, budget-based cross-domain candidate ranking, concurrent LLM pairwise verdicts with persisted rationale, and a judgment log that doubles as resume cache and blind-eval dataset — with per-model config replacing env-var cascades and a governed domain taxonomy replacing free-text domains (whose exact-string gate currently both fragments on typos and silently excludes domain-less concepts forever). Unimplemented SPEC surface (§4.8 hierarchies, §4.9 concept-of-concept kinds, §4.2 aliases) should enter the v2 data model even if tool support is staged. The open questions are all governance/calibration forks: taxonomy ownership, empty-domain semantics, gate granularity, budget defaults, and who runs the blind eval.

### KEEP

- **Q2 one-global-concept-node-per-slug at corpus scope, implemented as a reserved sentinel scope (ArtifactID '__corpus__', branch 'concepts') + FIXED corpus version + idempotent identity-triple upsert** — Proven live: two artifacts writing the same slug collapsed onto one physical node (RUST_REWRITE_LESSONS.md:29-31). The fixed-version trick (equal-version upsert is never a forward-only rewind) is subtle and load-bearing — port it verbatim.
  - evidence: internal/concept/corpus.go:38 (CorpusRef sentinel), corpus.go:44-56 (CorpusVersion rationale: per-ingest versions would make the lower-versioned ingest a rejected rewind)
- **Scope split: concept NODES corpus-scoped, 'expresses' EDGES artifact-scoped** — Makes 'what concepts does artifact A express?' a normal scoped edge query and 'what unites A and B?' a slug-set intersection — the §4.10 join with zero extra machinery.
  - evidence: internal/concept/concept.go:127-144 (Result doc: Nodes in CorpusRef, Edges in per-artifact ref); corpus.go:28-32
- **Pure edge-minting core split from the LLM seam: JudgedPair in → deduped edges out, with unordered-pair dedup, no self-edges, and slug-merge of colliding concepts in Extract** — linkEdges and the Extract merge logic are pure functions table-tested without any LLM; this ports 1:1 to Rust pure fns and keeps the judge swappable. The dedup invariants (unordered {A,B} minted once, distinct labels slugifying to one slug merged not duplicated) prevent real storage corruption.
  - evidence: internal/concept/link.go:189-231 (linkEdges), link.go:236-241 (unorderedKey), concept.go:166-176 (seenIdx/emittedEdge merge rationale)
- **Agent-driven concept submission (hylla_submit_concepts): agent does the grouping reasoning, server validates node ids against the artifact and mints via the same engine, excluding prior concept.* nodes from the referenceable set** — The decisive unlock per the lessons doc (MCP sampling unavailable in Claude Code; 27 sonnet-identified concepts landed through this path) and matches the DECIDED constraint that concepts stay agent-driven via MCP tools. The dangling-reference validation is a real safety gate.
  - evidence: internal/mcp/agent_tools.go:385-408 (presetExtractor validation), 436-442 (concept.* exclusion); RUST_REWRITE_LESSONS.md:23-28
- **Full provenance on analogy edges: relation_kind 'analogous-to', versioned algo tag, graded confidence, ConfidenceTier INFERRED, plus candidate-pair count reported (no silent cap)** — Trust-filtering by algo_provenance and cost transparency both proved their worth; the no-silent-caps rule is a top-line v2 lesson (silent limits bit the project twice in one day).
  - evidence: internal/concept/link.go:32-48, 120-130 (LinkResult.CandidatePairs doc); RUST_REWRITE_LESSONS.md:49-53
- **Fail-loud discipline throughout: empty slug aborts extraction, judge error aborts the whole link run, empty submission refused, partial embed env config is an explicit error (never a silent fallback to a different judge)** — Silent degradation in an LLM-judged pipeline is invisible corruption; the partial-config guard specifically prevents 'you thought you were using embeddings but got sampling'.
  - evidence: internal/concept/concept.go:179-193, link.go:165-172, internal/mcp/link_corpus.go:246-254, agent_tools.go:424-425
- **Deterministic §6.9 slugify (lowercase, non-alnum runs → single hyphen, trim)** — Cross-run/cross-artifact slug stability comes from determinism of this function, not from any cache. 30 lines, ports directly.
  - evidence: internal/concept/concept.go:254-279

### CHANGE

- **Concept nodes must carry REAL summaries, distinct from labels** — v1 stamps Core.Summary = the label (concept.go:218) and the link-corpus projection sets ConceptInfo.Label AND .Summary both from Core.Summary — so the embeddings judge only ever saw bare labels. This is the direct cause of the compressed 0.39-0.69 cosine band and the 'monogamy constraint'~'Monodromy eigenvalues' 0.574 lexical false cognate.
  - **v2:** hylla_submit_concepts REQUIRES a summary field (agent-authored grounded definition: what the idea is + how it manifests in the cited source nodes, ~2-5 sentences). Embed/judge input = label + summary + domain path. Concept struct carries label and summary as separate fields; label is never a stand-in.
  - evidence: internal/concept/concept.go:218 (Summary: c.Label); internal/mcp/link_corpus.go:370-371 (Label: n.Core.Summary, Summary: n.Core.Summary); RUST_REWRITE_LESSONS.md:60-67
- **Judge architecture: EITHER/OR judge selection → staged pipeline (embeddings PREFILTER, LLM pairwise VERDICT)** — v1's buildAnalogyJudge picks embeddings XOR sampling; when embeddings were configured, cosine>=threshold WAS the verdict — the degenerate baseline Q1 warned about. Also the embeddings judge embeds per-pair (2 texts per Judge call), making O(n²) embed calls where O(n) suffices.
  - **v2:** Stage 1: embed every concept once (batch, model-tagged, persisted). Stage 2: generate cross-domain candidate pairs ranked by cosine, cut by per-model budget/band. Stage 3: LLM judges each surviving candidate with bounded concurrency; judgments persisted to a log (resumable, negatives cached per prompt-version). Stage 4: pure mint from positive verdicts. Edge provenance records BOTH stages: embed model + cosine + judge model + prompt version + confidence + rationale.
  - evidence: internal/mcp/link_corpus.go:232-266 (XOR selection); internal/adapters/embed/embeddings_judge.go:74 (per-pair Embed), :89 (cosine >= threshold IS the verdict); RUST_REWRITE_LESSONS.md:64-67
- **Thresholds: hardcoded 0.80 default env const → per-model calibrated config, budget-first** — 0.80 minted ZERO edges live; 0.60 was hand-calibrated post-hoc; cosine distributions are model- and corpus-dependent so no universal constant exists. Worse, an unparseable HYLLA_EMBED_THRESHOLD is silently ignored (link_corpus.go:299-307), contradicting the project's own fail-loud invariant.
  - **v2:** Config-file table keyed by embed model id: candidate_budget (top-K pairs) as the primary knob, optional cosine band as a secondary floor. Unparseable/out-of-range config fails loud. Prefer budget over absolute threshold: 'judge the top 200 pairs' is robust to distribution shift; a fixed cosine floor is not.
  - evidence: internal/mcp/link_corpus.go:219 (defaultEmbedThreshold 0.80), :299-307 (silent ignore comment); RUST_REWRITE_LESSONS.md:62-63
- **Slug registry: in-memory per-call no-op → storage-backed persistent registry + alias table** — MemSlugRegistry is constructed FRESH per hylla_submit_concepts call (agent_tools.go:444) so it never spans calls; and Engine.Extract calls Resolve(candidate, candidate) with key == candidate == slugify(label) (concept.go:187), so Resolve always returns slugify(candidate) — the registry is a functional no-op even within a run. All actual stability comes from deterministic slugify. registry.go:16-17 itself documents the persistent registry as a follow-up. Near-duplicate labels ('Forward-Only Ingest' vs 'Forward Only Ingestion') currently mint two nodes.
  - **v2:** The corpus-scope concept nodes ARE the registry: submission checks slug existence, and additionally runs an embedding-similarity check of the new concept against existing corpus concepts — a near-duplicate returns a 'merge or alias?' response to the agent instead of silently minting. ConceptAlias nodes + alias-of edges per SPEC §4.2 for accepted synonyms. Slug immutable post-mint (§1.1.18).
  - evidence: internal/concept/registry.go:16-17, concept.go:187, internal/mcp/agent_tools.go:444; SPEC.md:695-699 (aliases + ConceptAlias pattern)
- **Domain handling: agent free-text + exact-string-inequality gate + silent skip of empty domains → governed taxonomy + top-level gate + loud empty-domain policy** — v1 Domain is uncontrolled free text (submitConceptSubmission.Domain) and the candidate gate is a.Domain != b.Domain (link.go:161) — so 'quantum-information' vs 'quantum information' are DIFFERENT domains (spurious candidates), and two concepts with EMPTY domains are treated as same-domain and silently excluded from analogy forever (link.go:69-70 doc). Extraction was also agent-prompted toward abstraction, partially seeding the bridges the judge later 'found' — domain and extraction prompting both need governance.
  - **v2:** Seed domain taxonomy in config (top-level roots: math, physics, biology, cs/software, ...); hylla_submit_concepts validates the domain path against it, agent may propose a new path via an explicit flag that is surfaced (not silently accepted). Candidate gate compares the TOP-LEVEL segment. Empty domain is a loud submission error (or an explicit 'unclassified' bucket — dev call, see open questions). Neutral extraction prompt ships in the packaged ingest skill so bridges aren't pre-seeded.
  - evidence: internal/concept/link.go:161, :66-70 (empty-domain skip doc); internal/mcp/agent_tools.go:350-351; RUST_REWRITE_LESSONS.md:121-124 (prompted-toward-abstraction)
- **Judge rationale: parsed then discarded → persisted onto the edge** — samplingAnalogyJudge already asks the model for {analogous, confidence, why} but rawVerdict.Why is never read after parse — the single most valuable artifact for blind eval and FE display is thrown away.
  - **v2:** Verdict { analogous, confidence, rationale }; rationale lands in edge metadata and in the judgment log. The orbit-classification analogy's value was its DEPTH — rationale is how a human audits that.
  - evidence: internal/mcp/link_corpus.go:49-53 (Why field), :82-89 (only Analogous/Confidence returned)
- **LinkCorpus execution: sequential all-or-nothing → concurrent, resumable, with a persisted judgment log** — v1 judges pairs one at a time in a nested loop and any single judge error discards ALL prior verdicts (link.go:156-172). At real corpus scale (hundreds of concepts → tens of thousands of candidates even post-filter) this is unusable, and re-runs re-pay every judged pair.
  - **v2:** Bounded-concurrency judging (tokio Semaphore / buffer_unordered); every (pair, prompt_version, models) judgment — positive AND negative — persisted before minting; a re-run skips already-judged pairs unless the concept's summary or the prompt version changed. The judgment log doubles as the quality-eval dataset (precision at candidate budget K, blind eval of minted vs rejected).
  - evidence: internal/concept/link.go:156-172; RUST_REWRITE_LESSONS.md:118-124 (v2 quality protocol)
- **Concept hierarchies (§4.8) + concept-of-concept relation kinds (§4.9): unimplemented stub → first-class in v2 data model** — ConceptNodeExt carries only {Slug, Domain} (storage.go:347-355); parent_concept_ids, depth_hint, aliases, external_refs, and the non-hierarchy relations (prerequisite-of, generalizes, ...) all exist only in SPEC. Analogy is one relation kind of several; the data model should not special-case it.
  - **v2:** Concept struct gains parents (DAG), aliases, external_refs; hylla_submit_concepts accepts optional parent slugs; analogous-to is minted by the pipeline while other concept-concept kinds are agent-submittable through the same edge contract. Scope of day-one hierarchy support is a dev call (open question).
  - evidence: internal/ports/storage.go:336-355; SPEC.md:859-873 (§4.8, §4.9)

### DROP

- **EmbeddingsAnalogyJudge as a verdict-issuing AnalogyJudge (cosine >= threshold ⇒ mint edge, confidence = raw cosine)** — This is precisely the degenerate slug-match-adjacent baseline Q1 forbade, and it produced the 0.574 false cognate live. Cosine is a candidate-ranking signal, not an analogy verdict; the component is demoted to the prefilter stage, not carried forward as a judge implementation.
- **fallbackAnalogyConfidence = 0.5 (the 'boolean judge said yes but gave no score' patch, link.go:44-48)** — Exists only to accommodate scoreless judges. The v2 Verdict type makes graded confidence + rationale mandatory in the judge trait contract, so the fabricated-constant path has nothing to patch.
- **SlugRegistry seam + MemSlugRegistry as designed** — Functionally a no-op today (Resolve(candidate, candidate) at concept.go:187, fresh instance per MCP call at agent_tools.go:444). The persistent registry is not this interface grown a backend — it is the corpus concept store itself plus an alias/near-duplicate check at submission time, so the seam is superseded rather than ported.
- **samplingConceptExtractor + samplingAnalogyJudge's MCP-sampling backing as a primary path (and the whole call-time env-var judge-selection cascade HYLLA_EMBED_*/OLLAMA_*/sampling)** — MCP sampling is confirmed unavailable in Claude Code (RUST_REWRITE_LESSONS.md:24-27,68-71) and the dev DECIDED concepts stay agent-driven via MCP tools with embeddings via OpenAI-compatible Ollama endpoints. v2 LLM calls (the pairwise judge) go through an OpenAI-compat chat client configured in the config file; sampling survives at most as an optional adapter behind the same judge trait, never as an env-cascade fallback selected at call time.

### V2 design sketch

```
MODULE LAYOUT (workspace crates)

- `hylla-concept` — pure domain logic, no I/O: types, slugify, candidate gating, edge minting. Depends only on `hylla-core` (ArtifactRef, Edge, ConfidenceTier).
- `hylla-llm` — `Embedder` + `ChatModel` traits and the OpenAI-compat adapter (reqwest against Ollama/OpenAI/vLLM `/v1/embeddings` and `/v1/chat/completions`).
- `hylla-mcp` — tool handlers wiring concept pipeline to storage + config.

CORE TYPES (hylla-concept)

```rust
pub struct Slug(String);                       // §6.9 slugify is the only constructor; non-empty invariant
pub struct DomainPath(Vec<String>);            // validated against config taxonomy; top_level() -> &str
pub struct Concept {
    pub slug: Slug,
    pub label: String,
    pub summary: String,                       // REQUIRED, agent-authored — never the label
    pub domain: DomainPath,
    pub parents: Vec<Slug>,                    // §4.8 DAG
    pub aliases: Vec<String>,
    pub external_refs: BTreeMap<String, String>,
}
pub struct ConceptCard<'a> { pub slug: &'a Slug, pub label: &'a str, pub summary: &'a str, pub domain: &'a DomainPath } // judge/embed projection
pub struct Verdict { pub analogous: bool, pub confidence: f32, pub rationale: String }  // rationale mandatory
pub struct Judgment { pub a: Slug, pub b: Slug, pub cosine: f32, pub verdict: Verdict,
                      pub embed_model: String, pub judge_model: String, pub prompt_version: String }

// pure fns (ports of linkEdges / Extract merge — keep the exact dedup invariants):
pub fn mint_analogy_edges(judgments: &[Judgment]) -> Vec<Edge>;          // unordered dedup, no self-edges, INFERRED
pub fn mint_concepts(subs: &[ConceptSubmission], artifact_nodes: &NodeIdSet) -> Result<MintResult, MintError>; // slug-merge + expresses dedup + dangling-ref rejection
pub fn candidate_pairs(cards: &[ConceptCard], gate: &DomainGate, cos: &CosineMatrix, budget: CandidateBudget) -> Vec<(usize, usize, f32)>;
```

TRAITS (hylla-llm; async fn in traits — use `async_trait` crate if dyn dispatch needed. UNVERIFIED: exact 2026 state of native dyn-compatible async traits)

```rust
pub trait Embedder: Send + Sync {
    async fn embed(&self, inputs: &[&str]) -> Result<Vec<Vec<f32>>, LlmError>;
    fn model_id(&self) -> &str;
}
pub trait AnalogyJudge: Send + Sync {
    async fn judge(&self, a: &ConceptCard<'_>, b: &ConceptCard<'_>) -> Result<Verdict, LlmError>;
    fn model_id(&self) -> &str;
    fn prompt_version(&self) -> &str;
}
```

STORAGE SURFACE (extends the storage trait owned by the storage subsystem)

- Corpus scope constants carry over: sentinel artifact `__corpus__`/`concepts`, fixed Version{start:1, end:OPEN}; identity-triple idempotent upsert is the global-node mechanism (DGraph adapter proven; turso adapter must honor the same upsert-on-(artifact,branch,node_id) contract).
- New tables/predicates: concept embedding vectors keyed (slug, embed_model) — persisted so prefilter is incremental (new concept embeds once, compares against stored vectors; also feeds the search subsystem's vector index); judgment log keyed (slug_a, slug_b unordered, judge_model, prompt_version) storing verdict + rationale + cosine — the resume cache AND the eval dataset.

LINK PIPELINE (hylla-mcp `hylla_link_corpus`)

1. Load corpus concepts; fail loud on any missing summary.
2. Ensure embeddings: batch-embed concepts lacking a vector for the configured model (O(n), not O(n²) pair-embeds).
3. Candidates: all pairs with differing TOP-LEVEL domain, ranked by cosine desc, cut at per-model `candidate_budget` (optional cosine floor as secondary). `dry_run: true` returns the ranked candidate list WITHOUT judging (calibration + blind-eval sampling).
4. Judge un-judged candidates with `futures::stream::buffer_unordered(concurrency)` + persist each Judgment immediately (resumable; negatives cached per prompt_version).
5. Mint via pure `mint_analogy_edges`; edge provenance = `emb-prefilter+llm-pairwise@v1` + embed_model + judge_model + cosine + confidence; rationale in edge metadata.
6. Output: {edges_minted, candidates_generated, judged_new, judged_cached, skipped_over_budget} — every count reported, nothing silently capped.

CONFIG (serde + toml; no env-var cascade — env only overrides secrets)

```toml
[concepts.domains]
roots = ["math", "physics", "biology", "cs", "engineering", "humanities"]
allow_agent_proposals = true            # proposals surfaced in tool output, never silent

[concepts.embedding]
base_url = "http://localhost:11434/v1"
model = "qwen3-embedding:8b"

[concepts.prefilter."qwen3-embedding:8b"]
candidate_budget = 200                  # primary knob: judge top-K pairs
cosine_floor = 0.40                     # optional secondary; per-model, never universal

[concepts.judge]
base_url = "http://localhost:11434/v1"
model = "..."                           # chat model for pairwise verdicts
prompt_version = "v1"
concurrency = 4
```
Unparseable or out-of-range config = hard startup/tool error (no silent-default like v1's threshold parse).

MCP TOOLS

- `hylla_submit_concepts` — now per-concept: label, summary (REQUIRED), domain (taxonomy-validated), node_ids (validated against artifact, concept.* excluded — port of presetExtractor checks), optional parents/aliases. Response includes near-duplicate warnings: submission embeds the new concept and compares against existing corpus vectors; above a similarity floor it returns "merge/alias with <slug>?" instead of minting.
- `hylla_link_corpus` — args: domain filter, budget override, dry_run.
- `hylla_concept_alias` — mint ConceptAlias node + alias-of edge (§4.2).
- `hylla_analogy_eval` — serve shuffled minted+rejected-near-threshold pairs (labels+summaries, verdicts hidden) for blind human/agent scoring; write scores back → precision@budget over the judgment log.

CRATES: tokio, serde/serde_json/toml, reqwest, thiserror, futures. Cosine: hand-rolled f32 fn (15 lines, port the clamp) — `simsimd`/`ndarray` UNVERIFIED and unnecessary at this scale. Slugify: port the 30-line Go fn byte-for-byte; the `slug` crate is UNVERIFIED to match §6.9 semantics (unicode handling differs — Go version is ASCII-only by design). OpenAI-compat: plain reqwest recommended over `async-openai` (UNVERIFIED Ollama embeddings compatibility).
```

### Open questions

- Domain taxonomy governance: fixed seed taxonomy in config that agents must pick from (with surfaced proposals), or fully agent-assigned free paths normalized post-hoc? Who arbitrates when two agents propose overlapping domains?
- Empty/missing domain: hard submission error, or an 'unclassified' bucket — and if the latter, does unclassified pair against EVERY domain in the candidate gate (cost implication) or none (v1's silent-exclusion behavior)?
- Candidate gate granularity: top-level domain segment only, or should same-top-level cross-subfield pairs (e.g. math/knot-theory vs math/spectral-geometry) also be judged? The live orbit-classification win was quantum-information vs differential-geometry — arguably both 'physics/math adjacent'.
- Prefilter default: what candidate_budget ships as default (200? 500?), and is budget-per-run or budget-per-concept (top-k neighbors each) the right shape?
- Concept summaries: strictly agent-authored at submission, or may the server compose/refresh one from the expressing nodes' summaries when the agent omits it? If summaries can be updated later, what invalidates cached negative judgments?
- Where do embedding vectors physically live: float-array predicate on the concept node in DGraph, vs the turso fork's vector support, vs a sidecar index file? (Interacts with the storage-subsystem decision — this subsystem only needs the (slug, model) -> vector contract.)
- Are §4.8 hierarchies (parents on submission) in v2 day-one scope, or deferred to a later drop with only the data-model fields reserved?
- Should a human/agent curation tool be able to upgrade a minted analogy edge INFERRED -> CONFIRMED (and delete false positives), and does deletion tombstone the pair in the judgment log so it is never re-minted?
- Blind-eval protocol ownership: is the evaluator a human (you), a stronger LLM, or both — and what precision@budget number gates 'quality is real' for the v2 acceptance test?

---

## mcp-surface

The v1 MCP surface (internal/mcp/, 13 wire tools) got the WRITE side right and the READ side wrong. Its proven wins — the mandatory (artifact_id, branch) scope gate validated before any storage access, struct-derived schemas with additionalProperties:false, the agent-driven enrichment trio with the server-side child-completeness gate, capability-conditional tool registration, and the alias-gate rename discipline — all port to Rust nearly 1:1 and should be kept as load-bearing patterns. The fatal gap is that an agent cannot FIND anything: there is no search of any kind, no path/stats/hotspots/communities, so hylla loses to grep and to graphify on daily use; v2 must be search-first (keyword FTS + vector over summaries+content, per SPEC §5.9) with the graphify-parity analytics tools as tier-1. Two SPEC invariants (§1.1.7 dynamic per-spawn schemas, §1.1.16 kinds/language scope_binding filtering with graph-nav tunneling) were never built and should land in v2 as a middleware layer over a tool registry, not bolted on later. The sampling-dependent tools (hylla_ingest inline enrichment, hylla_link_corpus) must be restructured because MCP sampling is fail-loud absent in Claude Code — the agent-driven pull/submit pattern is the primary path. rmcp (the official MCP Rust SDK, crates.io rmcp 2.x) is verified and fits: #[tool_router]/#[tool] macros + schemars-derived schemas map directly, with one real gotcha (serde deny_unknown_fields does not compose with serde(flatten), so the embedded-scope-struct trick needs a macro or explicit fields).

### KEEP

- **Mandatory (artifact_id, branch) scope gate on every tool, validated fail-loud BEFORE any storage access** — Prevented every silent-widening bug in live dogfooding; the error names the missing field instead of returning a masking-empty result. Cheap, universal, proven.
  - evidence: internal/mcp/server.go:319-338 (scope struct + validate()); every handler calls in.validate() first, e.g. tools.go:71-73
- **Strict typed tool IO with additionalProperties:false derived from the input structs (schema strictness by construction, not by hand)** — Proved great in live dogfooding — malformed agent calls were rejected at the schema layer. The mechanism was the SDK inferring schemas from Go structs and closing them.
  - evidence: go-sdk v1.6.1 depends on google/jsonschema-go v0.4.3 whose infer.go:248 sets AdditionalProperties = falseSchema() for structs; typed inputs at internal/mcp/tools.go:47-55, agent_tools.go:271-278
- **Agent-driven enrichment trio (hylla_enrichment_context / hylla_submit_summary / hylla_submit_concepts) with the child-completeness gate enforced SERVER-side, registered unconditionally (StoragePort-only deps)** — The decisive unlock per RUST_REWRITE_LESSONS §1: MCP sampling is absent in Claude Code, so agent-driven tool calls are the only consumer-subscription path. 136 real summaries + 27 concepts landed through these tools; the gate refused doc-root summaries until 4 missing pages were filled.
  - evidence: internal/mcp/agent_tools.go:294-338 (gate refusal naming first offender, deterministic via sorted unsummarized list agent_tools.go:247-267); server.go:197-223 (unconditional registration rationale)
- **Capability-conditional tool registration (tool appears in tools/list ONLY when its dependency is wired: parser → ingest+link_corpus, recipes → debriefs, drift checker → vuln_drift)** — Never advertises a tool that can only fail; it is also the embryo of §1.1.7 dynamic tool lists. Maps cleanly to Option<Arc<dyn Port>> + registry filtering in Rust.
  - evidence: internal/mcp/server.go:228-302 (if s.parser != nil / s.recipes != nil / s.driftChecker != nil blocks)
- **Alias-gate rename discipline (deprecated wire names bound to the SAME handler with deprecation text in the description)** — The staged hylla_skill_* → hylla_debrief_* rename shipped with zero client breakage; RUST_REWRITE_LESSONS §5 says 'alias gates worked; plan them for any rename'. Keep the PATTERN (not the specific aliases — see drop).
  - evidence: internal/mcp/server.go:272-287 (hylla_skill_run/list registered to handleDebriefRun/List)
- **Dedicated wire-view types decoupled from storage DTOs (nodeView/edgeView, enrichmentContextNode)** — Tool wire shape and storage DTO evolve independently; the enrichment view deliberately adds Content with a FilePath fallback that is never fabricated. In Rust these are plain serde Serialize structs.
  - evidence: internal/mcp/tools.go:20-42, agent_tools.go:39-53 (Content 'NEVER fabricated' fallback at 129-136)
- **Deterministic bounded-BFS debrief scope with honest Unknowns (nodes reached but unreadable are recorded, never silently pruned) and no embedded verdict** — Matches the §1.1.20 provider-not-harness identity and is a hylla-AHEAD-of-graphify feature per the parity scorecard; the MaxHops/MaxNodes always-bounded contract is correct.
  - evidence: internal/mcp/neighborhood_scope.go:20-120 (defaultMaxHops=2/defaultMaxNodes=50, Group.Unknowns accumulation)
- **Transport-decoupled server construction (Run(ctx, transport); server holds no transport state, handlers are pure functions of input+ports)** — Made the server testable without a wire and reusable across transports; rmcp has the same shape (serve_server over any transport).
  - evidence: internal/mcp/server.go:147-160, 40-47
- **Idempotent write semantics behind the tools (submit_concepts reruns the same engine/dedup path as ingest; corpus artifact upserted before concept nodes)** — Two artifacts submitting the same slug collapse to ONE corpus node (Q2), proven live and in real-DGraph integration tests.
  - evidence: internal/mcp/agent_tools.go:444-470; RUST_REWRITE_LESSONS.md:29-31

### CHANGE

- **Add search as the FIRST tool built: hylla_search (hybrid keyword-FTS + vector over summaries + content + qualified identifiers), with kind/language/imports facets, token_budget, and reported truncation** — NO SEARCH is the #1 product gap (lessons §2); hylla_query_nodes filters by kind only, so natural-language queries return nothing and hylla loses to grep (SPEC §5.9's own commitments were never built).
  - **v2:** One tool with mode: keyword|vector|hybrid (default hybrid) to keep the tool count low per §1.1.7, plus the SPEC-committed hylla_imports_find reverse-lookup; results server-side filtered per §1.1.16; acceptance = the lessons-doc bake-off vs graphify ('how does hylla entry work?' returns the right nodes).
  - evidence: internal/mcp/tools.go:75-79 (kind-only NodeQuery); SPEC.md:1113-1122 (§5.9 imports facet, qualified-ident tokenization, ranking bias); RUST_REWRITE_LESSONS.md:54-59, 106-113
- **Add the graphify-parity analytics tier: hylla_graph_path (shortest path), hylla_graph_stats (counts by kind/language + enrichment coverage), hylla_hotspots (global degree/centrality), hylla_concept_groups (list corpus concepts with group summaries + members)** — The parity scorecard marks all four as v2 REQUIREMENTS — they are what makes a code-KG usable daily; v1 has only debrief-local fan-in.
  - **v2:** Priority P1, immediately after the P0 core; concept_groups doubles as the killer-feature read surface (concepts rendered as listable, summarized groups).
  - evidence: RUST_REWRITE_LESSONS.md:103-113 (parity table: query_graph/shortest_path/god_nodes/get_community/graph_stats all 'none' in hylla v1)
- **Expose hylla_enrichment_ready: dep-leveled batches of summarize-eligible nodes from the internal ready-queue scheduler, plus the eligibility policy (anonymous blocks are ineligible trivia)** — The level-0..n bottom-up scheduler exists internally (§1.1.17 dep-ordered, SCC collapse) but agents can't see it — the dogfood fleet had to discover readiness by trial-calling submit_summary.
  - **v2:** Tool returns {level, node_ids, remaining} so a fleet can drain level-by-level without wasted gate-refusal calls.
  - evidence: RUST_REWRITE_LESSONS.md:72-76
- **Kill silent default limits at the WIRE contract: every list-returning tool takes cursor+limit, drains by default, and reports truncation explicitly (Page{items, truncated, next_cursor})** — The first:100 adapter default bit twice in one day (phantom-unsummarized children on a 111-node artifact; FE search seeing 100 of 7,230 nodes); v1 patched it per-handler with queryAllNodes/queryAllEdges drain loops — v2 makes drain-by-default a storage-trait guarantee instead of a tool-layer workaround.
  - **v2:** Rust storage trait returns paged results with an explicit has_more; MCP handlers surface truncated:true + next_cursor; no adapter-side implicit cap can exist because the trait has no 'unbounded query' method.
  - evidence: internal/mcp/agent_tools.go:181-237 (agentQueryPageSize drain loops + the comment documenting the 111-node bug); RUST_REWRITE_LESSONS.md:48-53
- **Fix the O(artifact) enrichment-context read: containmentContext currently drains EVERY node in the artifact to check the summaries of ~a dozen children** — On the 7,230-node repo artifact each hylla_enrichment_context / hylla_submit_summary call pages through all 7,230 nodes (73 storage round-trips) to build a byID map it uses for a handful of child lookups.
  - **v2:** Storage trait gets read_nodes(ref, ids: &[NodeId]) (batch read by id) and query_edges(source=x, relation in CONTAINMENT); gate check becomes 2 targeted reads.
  - evidence: internal/mcp/agent_tools.go:159-179 (queryAllNodes(ctx, ports.NodeQuery{ArtifactRef: ref}) with no filter, feeding a map used only for childIDs lookups)
- **Implement §1.1.16 scope_binding (kinds_allow/deny + language_allow/deny) as server-side result filtering on every read tool, with graph-nav tunneling through filtered nodes** — Half of §1.1.16 is missing in v1: the artifact/branch gate exists but per-spawn kind/language filtering does not — any agent sees every node kind and language.
  - **v2:** A ScopeFilter middleware applied between handler and port results: search/read/query filter results; neighbors/path/debrief-BFS tunnel through filtered intermediates (dead-end chains terminate gracefully; filtered cycles return traversal-error: filtered-cycle-detected); writes on disallowed kinds return structured out-of-scope-write.
  - evidence: SPEC.md:41 (§1.1.16 full contract incl. tunneling rules); no kinds/language filtering anywhere in internal/mcp/ (queryNodesInput has Kind as a user filter, not a binding)
- **Implement §1.1.7 dynamic per-spawn schema generation: tools/list output computed from a tool registry + the spawn's config tuple (disallowed tools absent, bound params stripped, disallowed kind values removed from advertised enums)** — v1 has a static hard-coded registration sequence (the SPEC explicitly calls out the 16-AddTool antipattern at §3.2.3); token-efficiency-by-construction was never built.
  - **v2:** In rmcp, implement ServerHandler::list_tools manually over a HashMap registry instead of relying solely on the #[tool_router] default, mutating the schemars-generated schema JSON per SpawnConfig before advertising.
  - evidence: SPEC.md:32 (§1.1.7), SPEC.md:547 (§3.2.3 rebuild uses a tool registry); internal/mcp/server.go:165-305 (static build())
- **Restructure the two sampling-dependent tools: hylla_ingest becomes structural-ingest-only (repo/PDF/doc → nodes+edges, no inline enrichment); hylla_link_corpus becomes embeddings-PREFILTER + judgment, with the judge either config-key LLM or the agent itself via a candidates/submit pair** — MCP sampling is fail-loud absent in Claude Code (confirmed live); v1 registers both tools promising token-free sampling enrichment that the flagship client can never deliver. Also the label-only-embeddings + fixed-0.80-threshold judge was the degenerate Q1 baseline (0 edges until hand-calibrated to 0.60; 'monogamy/Monodromy' false cognate).
  - **v2:** ingest returns counts + enrichment_ready pointer so the agent fleet takes over; link path = per-model thresholds from config, concept SUMMARIES (not bare labels) as embed/judge input, sampling kept only as an optional fast path.
  - evidence: internal/mcp/server.go:228-250 ('Requires the client to advertise sampling' in both descriptions); RUST_REWRITE_LESSONS.md:23-28, 60-71
- **Generate tool documentation from the registered tool table (a `hylla mcp tools --json` dump the docs build consumes) instead of hand-maintained MCP_TOOLS-style markdown** — Doc drift was real and costly — status docs repeatedly lagged the actual tool surface with stale 'not wired' claims.
  - **v2:** The registry (name, description, input/output schema, capability requirement, tier) is the single source; docs and the §1.1.7 advertised schemas both derive from it.
  - evidence: RUST_REWRITE_LESSONS.md:86-89

### DROP

- **The hylla_skill_run / hylla_skill_list alias tools and the WithSkills deprecated option** — The rename is complete in SPEC §1.1.20 and v2 is a clean wire break anyway (new binary, new clients); lessons §5 says keep wire-name discipline from DAY ONE — hylla_debrief_* only. Retain the alias-gate PATTERN for future renames, not these aliases (server.go:109-115, 272-287).
- **Sampling-driven enrichment as a registered behavior of hylla_ingest (the 'token-free MCP-sampling enrichment' half of the tool contract)** — It cannot run on the flagship client (Claude Code advertises no sampling capability — fail-loud confirmed live, RUST_REWRITE_LESSONS.md:23-28, 68-71); the agent-driven trio + enrichment_ready IS the enrichment path. If sampling support is ever wanted it re-enters as an optional fast path, not as ingest's advertised contract (server.go:229-235).
- **The unconditional full-artifact node scan as the gate-evaluation mechanism (queryAllNodes-into-byID-map)** — It was a correct hotfix for the first:100 truncation bug but is the wrong v2 shape — superseded by batch read-by-id in the storage trait (agent_tools.go:159-237). Drop the pattern, keep the invariant it protected.
- **The Go functional-options constructor idiom (Option func(*Server)) as the wiring mechanism** — Idiomatic Go, not idiomatic Rust; v2 uses a typed builder / plain struct with Option<Arc<dyn Port>> fields feeding the tool registry, which also makes the §1.1.7 per-spawn tool list a first-class input rather than an emergent property of which options were passed (server.go:76-128).

### V2 design sketch

```
CRATE: `hylla-mcp` (lib) + wiring in `hylla` bin. SDK: **rmcp 2.x** — VERIFIED official (github.com/modelcontextprotocol/rust-sdk, crates.io `rmcp`, 2.1.0 latest as of 2026-07-07), features `["server", "transport-io"]`; tokio runtime; tool macros `#[tool_router]`/`#[tool]` with `Parameters<T>` inputs deriving `serde::Deserialize + schemars::JsonSchema`.

SERVER SHAPE:
```rust
pub struct HyllaMcp<S: StoragePort> {
    storage: Arc<S>,
    search: Arc<dyn SearchPort>,          // keyword FTS + vector, REQUIRED (search-first)
    enrich_queue: Arc<dyn EnrichQueuePort>, // dep-leveled ready batches (§1.1.17 scheduler)
    ingest: Option<Arc<dyn IngestPort>>,   // gates hylla_ingest registration
    debriefs: Option<Arc<RecipeSet>>,      // gates hylla_debrief_*
    drift: Option<Arc<dyn DriftChecker>>,  // gates hylla_vuln_*
    spawn: SpawnConfig,                    // per-spawn tuple (§3.1.3)
}
pub struct SpawnConfig {
    pub tools_allow: Option<Vec<String>>,
    pub kinds_allow: Option<Vec<String>>, pub kinds_deny: Vec<String>,
    pub language_allow: Option<Vec<String>>, pub language_deny: Vec<String>,
    pub bound: BTreeMap<String, serde_json::Value>, // params stripped from schemas (§1.1.7)
}
```
Registration conditionality carries over as `Option<Arc<dyn Port>>` + registry filtering. `ServerHandler::list_tools` is implemented MANUALLY over a `ToolRegistry` (name → description, schema, capability req, tier): filter by wired capabilities ∩ tools_allow, strip `bound` params, remove denied kind values from advertised enums (§1.1.7). UNVERIFIED detail: whether rmcp 2.x's `ToolRouter` composes cleanly with a hand-written `list_tools` override / whether routers merge with `+` — verify against rmcp docs before committing the macro layout.

SCOPE GATE + STRICT IO (serde mapping): every input struct carries explicit `artifact_id: String, branch: String` fields plus `#[serde(deny_unknown_fields)]` (schemars emits `additionalProperties: false` — the exact strictness the Go build got from jsonschema-go infer.go:248). **GOTCHA (load-bearing): `#[serde(deny_unknown_fields)]` does NOT compose with `#[serde(flatten)]`, so the Go embedded-`scope`-struct trick cannot port literally.** Use a small declarative macro `scoped_input! { QueryNodesIn { kind: Option<String>, cursor: Option<String>, limit: Option<u32> } }` that expands the two scope fields inline, or a proc-macro attribute. `fn scope(&self) -> Result<ArtifactRef, HyllaMcpError>` validates non-empty and fail-louds with the field name, before ANY port call — identical semantics to server.go:330-338.

ERRORS: `#[derive(thiserror::Error)] enum HyllaMcpError { ScopeMissing(&'static str), NotFoundInScope{id}, GateNotReady{node, first_offender}, OutOfScopeWrite{kind}, FilteredCycle, Truncation-free-by-construction … } → impl From<HyllaMcpError> for rmcp::ErrorData` with stable machine-readable codes (agents branch on them).

PAGINATION ENVELOPE (no silent caps, by construction):
```rust
#[derive(Serialize, JsonSchema)]
pub struct Page<T> { items: Vec<T>, truncated: bool, next_cursor: Option<String> }
```
Storage trait exposes only paged reads (`query_nodes(q) -> Page<Node>`) + `read_nodes(ref, &[NodeId]) -> Vec<Node>` batch-by-id; handlers drain unless the caller passed `limit`, and truncation is always reported in-band.

SCOPE-BINDING MIDDLEWARE (§1.1.16): a `ScopeFilter` applied to every read result (kind/language allow/deny) and a `tunnel()` combinator used by neighbors/path/debrief-BFS (skip filtered intermediates, continue to next eligible neighbor, graceful dead-end termination, `filtered-cycle-detected` error on filtered cycles).

COMPLETE V2 TOOL SURFACE (name — contract — tier):
P0 (build first; lessons §5 order — trio + ready + search before everything):
1. `hylla_search` — hybrid keyword+vector search over summaries/content/qualified-idents; facets: kind, language, imports, file-path prefix; `mode: keyword|vector|hybrid`; `token_budget`; scoped + binding-filtered; truncation reported.
2. `hylla_imports_find` — reverse lookup: import path → importing nodes/artifacts (SPEC §5.9 committed tool).
3. `hylla_query_nodes` — structured filter (kind, language, enrichment_status, file prefix) with cursor paging.
4. `hylla_read_node` — full node by id incl. content (never-fabricated FilePath fallback preserved).
5. `hylla_read_artifact` — artifact meta + node/edge/coverage counts.
6. `hylla_neighbors` — one-hop edges + deduped neighbor ids; direction + relation_kind filter; tunneled.
7. `hylla_enrichment_context` — node text + CONTAINMENT children + ready verdict + sorted unsummarized (port as-is, on batch reads).
8. `hylla_submit_summary` — persist agent summary; refused with deterministic first-offender until children complete; provenance `agent-submitted@v1`.
9. `hylla_submit_concepts` — mint corpus-scope concept nodes + expresses edges; v2 adds a per-concept `summary` field (killer-feature quality: concepts must carry real summaries as embed/judge input) + evidence node validation.
10. `hylla_enrichment_ready` — dep-leveled batch {level, node_ids, remaining} from the ready-queue scheduler; encodes the eligibility policy (anonymous blocks ineligible).
11. `hylla_ingest` — structural ingest (repo | pdf | doc) under scope; returns counts + pointer to enrichment_ready; NO inline sampling enrichment.
P1 (graphify parity + killer-feature read side):
12. `hylla_graph_path` — shortest path between two node ids, relation-kind filterable, tunneled.
13. `hylla_graph_stats` — node/edge counts by kind/language, enrichment coverage, per-artifact + corpus.
14. `hylla_hotspots` — global degree/centrality god-nodes, scoped, top-N.
15. `hylla_concept_groups` — list corpus concepts (label, summary, member count, domains) / expand one group's members + analogous-to links.
16. `hylla_link_candidates` — embeddings-prefilter cross-domain concept pairs (per-model threshold from config) returned FOR the agent to judge. 17. `hylla_submit_links` — agent-judged analogous-to edges minted with provenance+confidence. (Pair mirrors the proven enrichment pull/submit pattern; a server-side LLM-judge fast path is an open question below.)
18. `hylla_debrief_run` / 19. `hylla_debrief_list` — port bounded-BFS GraphGroup + suggested_next + Unknowns unchanged; expose max_hops/max_nodes as params with the v1 defaults (2/50).
P2:
20. `hylla_vuln_drift` — manifest-vs-lock JOIN (port as-is).
21. `hylla_vuln_ingest` — SARIF ingest (OSV-Scanner/govulncheck/zizmor/trivy) into vuln.* nodes for the cross-surface JOIN (decided product constraint; new in v2).

MODULE LAYOUT: `src/{lib.rs, scope.rs, registry.rs, error.rs, view.rs, filter.rs (§1.1.16), tools/{search.rs, read.rs, analytics.rs, enrich.rs, concepts.rs, ingest.rs, link.rs, debrief.rs, vuln.rs}}` — one `#[tool_router]` impl block per tools/ module, merged in lib.rs.

CRATES: rmcp 2.x (VERIFIED), serde/serde_json, schemars, thiserror, tokio (all certain). Search-index candidates depend on the storage decision: DGraph v25 native fulltext+vector indexes (no extra crate) vs turso-fork path needing tantivy (keyword) + a vector index (UNVERIFIED which: usearch / sqlite-vec / hnsw_rs). Embedding client = OpenAI-compatible Ollama endpoint: plain `reqwest` is sufficient; `async-openai` is a candidate but UNVERIFIED for the Ollama-compat path. DOC GEN: `hylla mcp tools --json` dumps the registry; docs + advertised schemas both derive from it (kills doc drift by construction).
```

### Open questions

- link_corpus judge topology: agent-driven pair (hylla_link_candidates + hylla_submit_links, consistent with the enrichment trio) vs server-side LLM judge using the config-key Ollama/Haiku path vs BOTH — which ships in v2 MVP?
- Search index home: rely on the storage backend's native indexes (DGraph v25 fulltext+vector) or build an engine-owned sidecar index (tantivy + vector crate) that works identically over DGraph AND the turso fork? This decides whether hylla_search is blocked on the storage-subsystem choice.
- Per-spawn config transport for §1.1.7/§1.1.16: is one stdio server PROCESS per agent spawn (tuple via env/flags at spawn) acceptable, or must one long-lived server serve multiple differently-scoped sessions (tuple via session/initialize params)? The registry design differs materially.
- Tool-count budget: single hylla_search with a mode param (lower tools/list token cost) vs the three SPEC-named tools hylla.search.keyword/.vector/hybrid — which does §1.1.7 favor in your reading?
- Does hylla_submit_concepts REQUIRE a per-concept summary field in v2 (killer-feature quality protocol says concepts need real summaries), accepting that it breaks the v1 agent workflow prompts?
- Do any external consumers exist that justify carrying the hylla_skill_* aliases into v2, or is the clean break confirmed?
- Is §1.1.16 graph-nav tunneling (filtered-intermediate traversal + cycle detection) required for v2 MVP, or deferrable until the first consumer actually sets kinds_allow/deny?
- enrichment_ready batch sizing: fixed page size, token-budgeted batches, or level-at-a-time regardless of size (a level can be thousands of nodes on a 7k-node artifact)?

---

## debrief-engine

The debrief subsystem's core bets are validated: a deterministic, LLM-free engine that returns a connected GraphGroup plus auditable suggested_next leads and explicit unknowns ran live on real data, and the provider-not-verdict contract, TOML recipe layer with fail-loud validation, and explicit elision reporting are all worth carrying to Rust essentially as-is. The biggest defects are inherited silent caps: both debrief scope seams (oneHop edge reads and the flat artifact node read) still hit the dgraph adapter's silent `first: 100` default — the exact landmine class the lessons doc flags, unfixed by the recent pagination-drain commit — and the BFS silently truncates at its node cap while recording edges whose endpoints were never read, violating its own documented invariant. The Class-A story collapses on inspection: the only analyzer is Go-only with DeadCode/Leak/Security as literal no-ops, Class A is refused over MCP without a parser, both shipped recipes are Class B, and the decided SARIF-join direction supersedes in-process checks — so the check pipeline should be dropped and 'deterministic findings' redefined as graph-query projections. Extensibility is the other change axis: scope keys are compiled-in switch constants unvalidated at load, traversal bounds are unreachable from the wire, debrief_list exposes bare names, triggers are inert, and the SPEC'd Agent-Skill wrapper emission was never built. The v2 sketch is a pure `hylla-debrief` domain crate (Recipe with optional question + declared projections, GraphGroup with truncation reporting, pure ranked/capped suggest_next) behind a ScopeProvider registry whose providers carry param schemas — which is also how debriefs compose with the new search tools via a search-seeded scope provider. Open questions center on whether the A/B enum survives as schema, whether skill-wrapper emission (and thus triggers) is MVP, and the param-override/ranking-config policy.

### KEEP

- **Provider-not-verdict contract (§1.1.20): debrief = deterministic gather + question + explicit UNKNOWNS, never a judgment** — This is the product's identity and it held up live — the engine has zero LLM calls anywhere in internal/debrief; the consumer agent renders the verdict. It's what makes the surface trustworthy and cheap.
  - evidence: internal/debrief/recipe.go:14-18 (package doc), engine.go:272-281 (Class B returns bundle+question only), SPEC.md:44 (§1.1.20)
- **GraphGroup + bounded-BFS neighborhood scope + deterministic SuggestNext (high_fan_in / unenriched / cross_artifact_concept / unconfirmed_edge)** — This is the part that ran for real and produced value: connected subgraph + auditable leads on live data (RUST_REWRITE_LESSONS.md:99-100 lists 'debriefs (bounded-BFS GraphGroup + deterministic suggested_next)' among proven-ahead-of-graphify features). SuggestNext is a pure fold — same group in, same leads out — which makes it property-testable and honest.
  - evidence: internal/debrief/group.go:182-225 (pure SuggestNext), internal/mcp/neighborhood_scope.go:87-167 (bounded BFS with unknowns), docs/RUST_REWRITE_LESSONS.md:99-100
- **Token budget with EXPLICIT elision report (Elided/BudgetTokens/UsedTokens), never silent truncation of the bundle** — The anti-overload contract is load-bearing for agent consumers and the elision-report shape is exactly the 'truncation is reported in the result' v2 rule the lessons doc demands.
  - evidence: internal/debrief/engine.go:366-392 (buildBundle), engine.go:170-181 (Elision struct), docs/RUST_REWRITE_LESSONS.md:52-53
- **Recipes as validated TOML config in .hylla/debriefs/ — fail-loud Validate, duplicate-name rejection, absent-dir-is-ok, unknown-recipe-is-hard-error** — Consumer-extensible without recompiling, and every malformed-config path fails loud at load rather than degrading silently. The validation matrix (Class A needs checks + no question; Class B needs question; positive budget mandatory) is exactly the right posture.
  - evidence: internal/debrief/recipe.go:169-211 (Validate), recipe.go:232-244 (NewRecipeSet dup check), loader.go:36-64 (LoadRecipes)
- **Unknowns as first-class output — unreadable neighbor ids surfaced, never pruned** — An honest group beats a clean-looking one; the agent reasons over declared holes. Cheap to keep, high trust value.
  - evidence: internal/mcp/neighborhood_scope.go:104-118 (readInto records unknowns), internal/debrief/engine.go:145-148 (DebriefResult.Unknowns)
- **Scope-gated wire surface: every debrief tool call requires (artifact_id, branch); the recipe names WHAT to gather, the call names WHERE** — Keeps the recipe portable across artifacts while every graph read stays scoped (§1.1.16). The per-call Engine construction bound to the caller's ref is the right composition.
  - evidence: internal/mcp/debrief.go:59-69 (debriefRunInput embeds scope), debrief.go:196-233 (per-call seam bound to in.ref())
- **Wire-name discipline: hylla_debrief_* from day one, 'skill' reserved for the harness layer** — The staged rename + alias gate worked but cost effort; v2 starts clean with debrief names only.
  - evidence: docs/RUST_REWRITE_LESSONS.md:131-132, SPEC.md §6.13 rename note

### CHANGE

- **Silent 100-row caps under BOTH debrief scope seams — the exact landmine class the lessons doc flags, still live here** — The neighborhood BFS's oneHop calls QueryEdges with no Limit, and storageScopeQuery calls QueryNodes with no Limit; the dgraph adapter injects `first: 100` when Limit<=0. So a hub node with >100 edges in one direction silently loses neighbors, and artifact-orientation on the 7,230-node repo bundles at most the first 100 nodes. Commit b620d48 drained pagination only in agent_tools.go — the debrief paths were NOT fixed.
  - **v2:** Storage trait reads are cursor-draining by default; `limit` is an explicit opt-in and any truncation lands in the result as a Truncation report (mirroring Elision). The BFS's own max_nodes/max_hops become the ONLY bounds, applied knowingly and reported.
  - evidence: internal/mcp/tools.go:213-238 (oneHop, no Limit), internal/mcp/debrief.go:332 (QueryNodes, no Limit), internal/adapters/storage/dgraph/query.go:42 + query_edges_test.go:154-159 (`first: 100` default), git show b620d48 (only agent_tools.go touched), docs/RUST_REWRITE_LESSONS.md:48-53
- **BFS node-cap truncation is silent, and edges can dangle against the documented invariant** — When len(group.Nodes) >= maxNodes, readInto skips the neighbor with no record anywhere — violating §6.13 'reports what was elided'. Separately, edges are recorded BEFORE their far endpoints are read, so a capped/unknown endpoint leaves a dangling edge, contradicting group.go's doc claim that 'each connects two nodes that are both present in Nodes' — and SuggestNext's in-degree then counts edges to phantom nodes.
  - **v2:** GraphGroup carries `truncation: Option<Truncation>{ max_nodes, dropped_frontier }`; edge recording happens after endpoint resolution (or dangling edges are moved into unknowns with a reason). Property test: every edge endpoint ∈ nodes ∪ unknowns.
  - evidence: internal/mcp/neighborhood_scope.go:101-103 (silent skip at cap), neighborhood_scope.go:138-146 (edges recorded before readInto), internal/debrief/group.go:22-24 (doc claim)
- **Scope keys are compiled-in string constants dispatched by a switch in the MCP handler; recipe scope keys are not validated at load time** — Adding a scope requires editing internal/mcp (the 'artifact'/'neighborhood' switch), defeating the 'recipes are config, not code' promise at the seam level. A typo'd scope in a TOML loads fine and only fails at run time via ErrUnknownScope. This blocks the composition v2 needs (search-seeded scopes).
  - **v2:** A ScopeRegistry (HashMap<String, Arc<dyn ScopeProvider>>) built at server construction; LoadRecipes validates every recipe.scope.key against the registry (fail loud at load). Providers declare a params schema so new scopes (search, community, path) plug in without touching the tool handler.
  - evidence: internal/mcp/debrief.go:205-220 (hardcoded switch), internal/mcp/debrief.go:321 + neighborhood_scope.go:18 (scopeKey constants), internal/debrief/loader.go (no scope-key validation)
- **Per-call traversal parameters (max_hops/max_nodes) are unreachable from the wire; defaults 2/50 hardcoded** — ScopeRequest carries MaxHops/MaxNodes but debriefRunInput exposes only recipe + start_node, and handleDebriefRun passes only Key+StartNodeID — an agent can never widen or narrow the pull.
  - **v2:** Recipes carry scope-param DEFAULTS in TOML ([scope.params] max_hops=2 max_nodes=50); the tool input takes an optional `params` object merged over the defaults with per-provider schema validation. Determinism preserved: the effective params echo back in the result.
  - evidence: internal/mcp/debrief.go:61-69 (input shape), debrief.go:230-233 (only Key+StartNodeID threaded), internal/mcp/neighborhood_scope.go:23-26 (defaults)
- **Wire payload duplicates every summary twice and the token budget only governs half of it** — A neighborhood run serializes GraphGroup.nodes[].summary AND items[].evidence containing the identical summary text (contextItemsFromGroup copies n.Summary), while the budget is enforced only on items — the un-budgeted group carries the same bytes anyway, defeating the anti-overload contract.
  - **v2:** Budget the WHOLE serialized result. Items become node-refs + only evidence that differs from the node's summary; group node summaries are the single copy, elided (first-sentence fallback) under budget pressure with the elision report covering both halves.
  - evidence: internal/mcp/neighborhood_scope.go:195-205 (contextItemsFromGroup duplicating Summary), internal/mcp/debrief.go:242-269 (newDebriefRunOutput serializes both), internal/debrief/engine.go:366-392 (budget only over ContextItems)
- **hylla_debrief_list returns bare names — no class, question, scope key, params, budget, or triggers** — An agent cannot know that neighborhood-investigation requires start_node without a failed call; progressive disclosure (SPEC §6.13 'summary → node-refs → full content') never reached the recipe-discovery surface.
  - **v2:** debrief_list returns full recipe cards: {name, scope_key, params_schema, question, budget, triggers, description}. This is also the substrate for Agent-Skill wrapper emission.
  - evidence: internal/mcp/debrief.go:35-37 (Recipes []string only), .hylla/debriefs/neighborhood-investigation.toml (start_node requirement invisible)
- **Triggers are inert: parsed, stored, never surfaced anywhere — and the SPEC'd Agent-Skill markdown wrapper emission was never built** — grep shows Triggers consumed only by the loader; they don't even appear in debrief_list output. SPEC §6.13 promises optional Agent-Skill wrapper emission as the consumer-harness discovery path; zero code exists for it. Inert config is documented doc-drift risk.
  - **v2:** Keep triggers ONLY if wrapper emission ships: a `hylla debrief emit-skills <dir>` command rendering SKILL.md wrappers (name, when-to-fire from triggers, the MCP call to make) from the recipe cards — this dovetails with the planned 'hylla-ingest' Claude Code plugin packaging (lessons §5). If emission is deferred, drop triggers from the v2 recipe schema until it lands.
  - evidence: grep over internal/: Triggers only in loader.go:75-113 + recipe.go:150-152; no Agent-Skill/SKILL.md emission code anywhere (grep empty); SPEC.md §6.13 'Consumer integration'; docs/RUST_REWRITE_LESSONS.md:135-138
- **SuggestNext has no ranking or cap — 'unenriched' fires per non-enriched node** — On the real unenriched repo (7,230 structural nodes), a 50-node neighborhood yields ~50 unenriched suggestions: the lead list degenerates to 'everything'. It worked live on the fully-enriched papers, which masked this. highFanInThreshold=2 is also a magic constant that only makes sense at max_nodes=50.
  - **v2:** Suggestions carry a score; fixed reason-priority ordering (unconfirmed_edge > cross_artifact_concept > high_fan_in > unenriched), a per-reason cap, and a total cap (recipe-configurable). Keep the projection pure and deterministic — ranking is still a fold.
  - evidence: internal/debrief/group.go:203-216 (per-node unenriched flag, no cap), group.go:99-103 (threshold constant), docs/RUST_REWRITE_LESSONS.md:145-146 (7,230 unenriched nodes)
- **Debrief scopes must compose with the v2 search tools (the #1 product gap)** — Today the only entry point is a known node id or a whole artifact. The lessons doc makes keyword+vector search the first v2 tool; debriefs become dramatically more useful when a scope can be SEEDED by search ('investigate <query>' → top-k seed nodes → bounded expansion → group + leads).
  - **v2:** A `search` ScopeProvider (params: query, k, expand_hops) reusing the same index as hylla_search; optionally a `community`/`concept-group` provider. Debriefs are then macros over search+expand+suggest — one tool call for what is otherwise a 5-call agent loop.
  - evidence: docs/RUST_REWRITE_LESSONS.md:55-59 (NO SEARCH is the #1 gap), 106-113 (graphify parity table: query_graph/shortest_path/god_nodes all v2 requirements)

### DROP

- **The in-process Class-A check pipeline: internal/check.Pipeline + lang.Analyzer (Lint/Vet/DeadCode/Leak/Security) and the parserScopeQuery that re-parses the whole artifact per debrief call** — It never earned its place. The only analyzer is Go-only; DeadCode/Leak/Security are literal no-ops (go_analyzer.go:188-202) and Lint/Vet are missing-doc-comment + blank-import trivia. Class A is refused outright over MCP without a parser (ErrClassAUnsupported, debrief.go:23), both shipped recipes are Class B, and the decided v2 direction is SARIF ingest + cross-surface JOIN — 'don't reimplement scanners' (CLAUDE.md product constraints, RUST_REWRITE_LESSONS vuln slice). Class-A-as-static-analysis dies; deterministic findings in v2 come from graph queries over ingested SARIF findings + structure (vuln-drift is the proven exemplar). parserScopeQuery's parse-everything-per-call design (debrief.go:398-420) is also wasteful and dies with it.
- **The hylla_skill_* alias tools, WithSkills option, and the alias gate** — Pure Go-era migration scaffolding (server.go:275-282, 109-114). v2 is a clean break — ship hylla_debrief_* only; the alias-gate PATTERN is worth remembering for future renames, but no v1 client base exists to keep compatible.
- **The rigid Class A/B enum as the recipe's structural discriminant (RecipeClass with mutually-exclusive Checks-XOR-Question validation)** — With the check pipeline gone, the A/B split stops describing implementation reality: every v2 debrief is 'deterministic gather (+ deterministic projections like suggest_next or vuln-drift) + optional question'. A recipe with no question IS Class A; with a question it's Class B — the enum becomes derivable, not declared, and the Checks/Question exclusivity rules (recipe.go:191-209) evaporate. The CONCEPT of two finding classes stays in docs/SPEC as taxonomy; the code shape simplifies to Option<String>. (Flagged as an open question since it amends SPEC §6.13 wording.)
- **Trigger as a schema field IF Agent-Skill wrapper emission is deferred (conditional drop — see open questions)** — Inert, never-surfaced config is the doc-drift failure mode the lessons doc warns about (RUST_REWRITE_LESSONS.md:86-89). Triggers should exist exactly when something consumes them.

### V2 design sketch

```
CRATE LAYOUT (workspace members; MCP layer thin over a pure domain crate, mirroring the Go split that worked):

- `hylla-debrief` — pure domain, no storage/MCP deps:
```rust
pub struct Recipe {
    pub name: String,
    pub description: String,                 // NEW: shown on debrief_list cards + skill wrappers
    pub scope: ScopeSpec,                    // { key: String, defaults: JsonMap } — validated against registry at load
    pub question: Option<String>,            // Some => semantic (old Class B); None => deterministic
    pub projections: Vec<ProjectionName>,    // deterministic folds to run over the group: "suggest_next", "vuln_drift", ...
    pub budget: TokenBudget,                 // NonZeroU32 max_tokens — unbudgeted recipes unrepresentable
    pub triggers: Vec<Trigger>,              // only if emit-skills ships (open question 2)
}

pub struct GraphGroup {
    pub nodes: Vec<GroupNode>,               // id, label (NEW — names not ids, FE lesson), kind, summary, enrichment_status
    pub edges: Vec<GroupEdge>,               // source, target, relation_kind, confidence_tier
    pub unknowns: Vec<Unknown>,              // { id, reason: UnreadableNode | DanglingEndpoint }
    pub truncation: Option<Truncation>,      // { max_nodes, dropped_frontier } — cap hits are REPORTED
}
// invariant (property-tested): every edge endpoint ∈ nodes ∪ unknowns

pub struct Suggestion { pub node_id: String, pub reason: SuggestReason, pub score: f32 }
pub fn suggest_next(g: &GraphGroup, cfg: &SuggestConfig) -> Vec<Suggestion>;  // pure, deterministic, capped+ranked

pub struct Debrief {                          // single result shape replaces the A/B union
    pub recipe: String,
    pub group: GraphGroup,
    pub suggested_next: Vec<Suggestion>,
    pub question: Option<String>,
    pub items: Vec<ContextItem>,             // node-refs + evidence ONLY where it differs from node summary
    pub elision: Elision,                     // { elided, budget_tokens, used_tokens } over the WHOLE payload
    pub effective_params: JsonMap,            // echo of merged scope params (determinism/audit)
}
```

- `hylla-debrief` scope seam (the ScopeQuery successor, made extensible):
```rust
pub trait ScopeProvider: Send + Sync {
    fn key(&self) -> &'static str;
    fn params_schema(&self) -> schemars::Schema;   // surfaced on debrief_list for progressive disclosure
    fn gather(&self, ctx: ScopeCtx<'_>, params: &JsonMap)
        -> impl Future<Output = Result<Scope, ScopeError>> + Send;  // native async-in-trait; use `async_trait` if dyn dispatch needed
}
pub struct ScopeRegistry(HashMap<&'static str, Arc<dyn ScopeProvider>>);
// LoadRecipes(dir, &registry) fails loud on unknown scope key AND on unknown TOML fields (serde deny_unknown_fields)
```
Built-in providers: `neighborhood` (bounded BFS via cursor-draining storage-trait reads — no silent first:100 anywhere), `artifact` (flat, cursor-drained), `search` (query/k/expand_hops seeded from the v2 keyword+vector index — the composition with the new search tools), later `community`/`path`.

- `hylla-mcp` — tool handlers over the official Rust MCP SDK (`rmcp`, modelcontextprotocol/rust-sdk — crate name/maturity UNVERIFIED, confirm latest stable before committing):
  - `hylla_debrief_list` → full recipe cards {name, description, scope_key, params_schema, question, projections, budget, triggers}.
  - `hylla_debrief_run` → { artifact_id, branch, recipe, params?: object } — params merged over recipe defaults, schema-validated per provider; returns `Debrief` with budget enforced over the whole serialized payload.
  - No hylla_skill_* aliases.
- `hylla-cli` — `hylla debrief emit-skills <dir>` renders Agent-Skill SKILL.md wrappers from the recipe cards (triggers become when-to-fire text) — this is where the reserved 'skill' term lives, per SPEC §6.13. Ship only if open question 2 says yes.

CRATES: serde + toml (recipe files; toml is the canonical Rust TOML crate), serde_json + schemars (param schemas), thiserror (fail-loud error taxonomy: UnknownRecipe/UnknownScope/InvalidParams as distinct variants matching the Go sentinel-error discipline). Token estimation: keep chars/4 heuristic (it only budgets, never truncates content mid-item); tiktoken-rs exists but is model-specific and likely unnecessary (UNVERIFIED fit for Ollama-served models). petgraph NOT needed — the BFS is 60 lines over the storage trait.

TESTS: suggest_next + budget-elision as pure-function property tests (proptest: determinism under shuffle, cap respected, edge-endpoint invariant); BFS + scope providers against real DGraph testcontainers (the concurrency/pagination bug class was only ever caught by real infra — lessons §1).

MIGRATION NOTE: the two shipped Class-B recipes (.hylla/debriefs/artifact-orientation.toml, neighborhood-investigation.toml) port to the new schema by adding [scope.params] defaults and projections=["suggest_next"]; both survive unchanged in spirit.
```

### Open questions

- Class taxonomy: may v2 collapse the Recipe struct's A/B discriminant into `question: Option<String>` + declared deterministic projections (amending SPEC §6.13's 'two finding classes' from a structural enum to documentation taxonomy)? The in-process Class-A check pipeline is dead either way (no-op analyzers + SARIF-join decision) — the question is only whether the enum survives in the schema.
- Agent-Skill wrapper emission (`hylla debrief emit-skills`): in v2 MVP scope or deferred? This decides whether `triggers` stays in the recipe TOML schema (keep only if emission ships; otherwise drop the inert field until it does).
- Scope-param override policy: should per-call `params` be allowed to override recipe defaults freely (flexible, but two calls to the same recipe can differ), be clamped by recipe-declared maxima (e.g. max_nodes ceiling per recipe), or be fixed per recipe (maximally deterministic)?
- suggested_next ranking: fixed global reason-priority + caps baked into the engine, or per-recipe weights/caps in the TOML ([suggest] table)? Per-recipe config is more powerful but grows the recipe surface.
- Should debriefs eventually SUBSUME the read-side tool surface (hylla_search / hylla_neighbors as thin built-in recipes, shrinking the tool count) or stay a separate macro layer over always-present primitive tools? Affects how many tools a consumer sees on connect.
- Token budgeting: is chars/4 acceptable for v2 (budget-accounting only, never content truncation), or do you want real tokenizer counts — and if so, against which tokenizer given the Ollama-served model mix?

---

## checks-gdd

The checks+GDD subsystem splits cleanly into a proven half and a speculative half. Proven: the dep-drift vuln JOIN ran live end-to-end (two-surface dep nodes, storage-separate DriftChecker port, deterministic client-side JOIN, MCP tool), and the GDD dual-write coordinator round-tripped a real edit (file-first two-phase commit via bage, WAL, drift-vs-conflict taxonomy, loud drift on re-ingest failure) — both designs port to Rust traits essentially 1:1. Speculative: the per-language Analyzer framework delivered 3 commodity lint checks out of a 5-category interface (DeadCode/Leak/Security are no-ops at go_analyzer.go:187-200), its registry is bypassed by its only production consumer (debrief.go:217 hardcodes GoAnalyzer), and the SARIF-INGEST half that SPEC §6.12 itself calls the real strategy ('Hylla NEVER reimplements a scanner') was never written — only SARIF emit exists. The v2 verdict is to invert: SARIF ingest of commodity scanners (OSV-Scanner first) becomes the primary checks pathway, native checks shrink to language-agnostic graph queries behind a flat GraphCheck trait, and the whole per-language analyzer layer is dropped. GDD survives bage's removal because the coordinator only ever consumed a narrow seam — region-anchored edits, content-hash drift gates, prepare/commit/rollback with WAL — which is a small hylla-edit Rust crate, and Rust's in-process tree-sitter makes the deferred incremental (EditResult-driven) re-ingest actually reachable, replacing v1's whole-directory re-ingest with a wall-clock version stamp. Key fixes carried by construction: server-side kind filtering + cursor-drained reads in the drift query (v1 fetched every current node of the artifact), fail-loud out-of-range edit resolution, and the two SARIF spec traps (startLine>=1, file:// URIs) kept as tests. The main forks only the dev can settle: whether Hylla runs scanners or only ingests their output, whether the CFG/dead-code native pack stays committed for v2, and how much MVP priority agent-facing GDD editing deserves versus the search gap.

### KEEP

- **Falsifiable finding contract: every finding carries rule + message + reasons[] (>=1) with optional location, validated at the pipeline boundary before emit.** — This is the explainable-by-construction invariant (SPEC §6.12) and it is cheap, enforced, and real — Pipeline.Run aborts loudly on any invalid finding instead of silently dropping it. In Rust it gets stronger: validate-at-construction with a non-public constructor makes invalid findings unrepresentable.
  - evidence: internal/lang/analyzer.go:96-107 (Finding.Validate), internal/check/pipeline.go:108-116 (fail-loud on invalid finding)
- **SARIF 2.1.0 as the canonical findings interchange format, with the careful edge-case handling already learned: region omitted when startLine==0 (spec-invalid otherwise), file:// URI conversion, schema URI pinned to SchemaStore.** — SARIF is the correct interchange both directions — emit for Hylla-native findings AND ingest for commodity scanners. The Go emit code encodes two non-obvious SARIF spec traps (§3.28.4 startLine>=1, §3.4.2 URI-not-path) that v2 should carry as tests even if a serde library handles serialization.
  - evidence: internal/check/sarif.go:79-97 (Region pointer + omitempty rationale), sarif.go:113-139 (findingToResult mapping), sarif.go:24-33 (schema constants)
- **The entire dep-drift vuln JOIN design: two-surface dep nodes (one node per manifest entry, one per deduped lock entry), DriftChecker as a port SEPARATE from StoragePort, client-side JOIN grouped by (name, ecosystem), three drift kinds (version-mismatch / missing-lock / orphan-lock), deterministic (Module, Kind) sort, mandatory (artifact_id, branch) scope gate, and the hylla_vuln_drift MCP projection.** — This is the one piece of §6.12 that ran live end-to-end (lessons doc: 'all three drift kinds + cross-branch isolation proven; the JOIN executed live over real fixture manifests'). The design choices are all defensible: emitting data-only nodes and JOINing at query time keeps the builder pure; keeping DriftChecker off StoragePort avoids rippling every storage implementer; ecosystem in the group key prevents false cross-ecosystem joins; deterministic sort makes output testable.
  - evidence: docs/RUST_REWRITE_LESSONS.md:43-44; internal/ingest/dep_builder.go:6-11 (why two surfaces), internal/ports/drift.go:75-104 (port isolation rationale + scope gate), internal/adapters/storage/dgraph/drift.go:139-236 (sort-before-group determinism, group-by-(name,ecosystem)), internal/mcp/vuln.go:69-91
- **GDD coordinator architecture: FILE-FIRST two-phase dual-write (prepare -> commit -> reingest), file is the source of truth, rollback only on commit failure (errors joined so neither cause is lost), and a re-ingest failure after a committed file surfaces as LOUD drift — the file is never resurrected to stale bytes.** — Live-proven round-trip (ULTRACODE_STATUS.md:89: 'LIVE-PROVEN end-to-end... graph<->file, no drift is real'). The ordering invariant ('the projection never leads the truth') and the drift-vs-conflict error split (re-ground vs re-resolve, distinct caller actions) are the load-bearing semantics. The coordinator is also seam-pure — it depends on two tiny interfaces (fileEditor, reIngester), zero storage/parser deps — so it ports to Rust generics 1:1.
  - evidence: internal/gdd/coordinator.go:116-165 (Apply flow + errors.Join + drift-not-rollback), coordinator.go:38-62 (seam interfaces), internal/gdd/errors.go:15-27 (ErrConflict/ErrDrift semantics), cmd/hylla/edit.go:209-226 (actionable recovery hints per kind)
- **Fail-loud edit ergonomics from the CLI layer: out-of-range --line rejected before the editor can silently clamp to EOF; drift/conflict errors translated to actionable recovery hints ('re-run to re-ground' vs 're-read and retry').** — The silent-clamp was a real bug found and fixed during live proving (ULTRACODE_STATUS.md:92 'Out-of-bounds --line now FAILS LOUD (fixed: was silently clamping to EOF)'). This class of pre-validation belongs in v2's edit layer by construction.
  - evidence: cmd/hylla/edit.go:161-203 (line-count validation, ErrLineOutOfRange sentinel), ULTRACODE_STATUS.md:89-93
- **Machine-readable error taxonomy for edit failures (branch on kind, never string-match).** — The Go version needed bage.KindOf plus sentinel wrapping to get this; Rust gets it natively with a thiserror enum — the contract carries over, the machinery evaporates.
  - evidence: internal/gdd/errors.go:29-45 (classifyFileErr on bage.KindOf, explicitly 'NEVER on string matching')

### CHANGE

- **Invert the checks architecture: SARIF INGEST of commodity scanners becomes the PRIMARY checks pathway; Hylla-native checks shrink to language-agnostic GRAPH QUERIES over the already-ingested graph (topology: fan-in/out, god-node, complexity-by-node-counts; dep-drift; later dead-code reachability over calls/implements edges).** — The SPEC's own philosophy (§6.12: 'Hylla NEVER reimplements a scanner') was contradicted by what got built: the emit-only pipeline with hand-written Go lint checks landed, while the SARIF-ingest half (govulncheck/OSV/zizmor/hadolint/Trivy) was never written — zero code hits for any of those tools. Meanwhile the three checks that DO exist (missing-package-doc, missing-decl-doc, blank-import) are commodity linter territory, and blank-import even documents its own known false-positive class. The differentiator per SPEC and per the lessons doc is the cross-surface JOIN, not detection.
  - **v2:** One `SarifIngestor` that lands external findings as vuln.Finding/check.Finding nodes with `affects` edges to dep.Module nodes (match by module@version / purl) or file/decl nodes (match by path + region overlap), plus a small set of `GraphCheck` trait impls that run pure graph queries through the storage trait. No per-language analysis code in Hylla at all — tree-sitter extraction (ingest subsystem) feeds the graph; checks read the graph.
  - evidence: SPEC.md:1773 (commodity SARIF-ingest set, never built — grep for govulncheck/osv/trivy/zizmor/hadolint over internal/+cmd/ returns nothing); internal/lang/go_analyzer.go:187-200 (DeadCode/Leak/Security all no-op); go_analyzer.go:139-142 (documented blank-import false positives)
- **Replace the 5-method per-language Analyzer interface (Lint/Vet/DeadCode/Leak/Security) + Registry with a flat `GraphCheck` trait: `name()`, `doc()`, `run(store, scope) -> Vec<Finding>`.** — The fixed 5-category shape was speculative structure: 3 of 5 categories were never implemented in the only concrete analyzer, and the Registry/DefaultRegistry machinery is bypassed in the one production consumer — mcp/debrief.go hardcodes `[]lang.Analyzer{lang.NewGoAnalyzer()}` instead of using the registry. A check is just a named function over the graph; categories become metadata (a tag), not interface methods that force no-op stubs.
  - **v2:** trait GraphCheck { fn name(&self) -> &'static str; fn tags(&self) -> &[CheckTag]; async fn run(&self, store: &dyn Storage, scope: &ArtifactRef) -> Result<Vec<Finding>>; } — registered in a plain Vec at server construction; the debrief layer composes them by name.
  - evidence: internal/lang/analyzer.go:121-150 (5 mandatory methods), internal/mcp/debrief.go:217 (registry bypassed, analyzer hardcoded), internal/lang/registry.go:30 (DefaultRegistry singleton with no production caller found)
- **Dep-surface builders go multi-ecosystem with real parsers: Cargo.toml/Cargo.lock and package.json/lockfiles alongside go.mod/go.sum, behind one `ManifestParser` trait emitting the same DepEntry{name, version, surface, ecosystem} shape.** — v1 hand-parsed go.mod/go.sum with bufio because golang.org/x/mod wasn't in go.mod (the file says so itself and recommends replacing with modfile.Parse). A Rust-hosted Hylla will primarily face Cargo and npm ecosystems; the DepNodeExt shape already carries `ecosystem` so the data model is ready — only the parsers are Go-only.
  - **v2:** trait ManifestParser { fn ecosystem(&self) -> Ecosystem; fn parse_manifest(&self, bytes) -> Result<Vec<DepEntry>>; fn parse_lock(&self, bytes) -> Result<Vec<DepEntry>>; } — impls backed by `cargo_toml` + `cargo-lock` crates (UNVERIFIED exact crate names/maintenance), toml/serde_json directly as fallback; keep the v1 lock-dedup rule (one node per distinct name@version) per ecosystem.
  - evidence: internal/ingest/dep_builder.go:13-20 (hand-parsing admission + x/mod recommendation), dep_builder.go:166-171 and 239-244 (Ecosystem field already generalized)
- **GDD graph leg: replace full-parent-DIRECTORY re-ingest with single-file re-ingest at minimum, and design for incremental re-ingest via tree-sitter edit/changed-ranges from day one; replace the time.Now().Unix() version stamp with the real artifact versioning scheme.** — The v1 reIngester re-ingests filepath.Dir(path) — the whole directory — for a one-line edit, and stamps version from the wall clock at editor construction. Both are acknowledged MVP shortcuts (coordinator.go: 'Incremental, EditResult-driven re-ingest... is a separate drop; the seam here takes the changed path so that future swap is a re-implementation of the reIngester'). In Rust, tree-sitter is in-process (native bindings, no CGO), so the EditResult -> InputEdit -> changed_ranges path that Go+bage deferred becomes genuinely reachable.
  - **v2:** trait ReIngester { async fn reingest(&self, path: &Path, results: &[EditResult]) -> Result<()>; } — EditResult carries old/new byte ranges; the impl maps them to tree_sitter::InputEdit, re-parses with the old tree, diffs changed node IDs, and upserts only affected nodes. Full-file re-parse remains the fallback impl behind the same trait.
  - evidence: cmd/hylla/edit.go:80-87 (filepath.Dir re-ingest), edit.go:147 (version: time.Now().UTC().Unix()), internal/gdd/coordinator.go:18-23 (deferred incremental plan)
- **GDD file leg without bage: build a small `hylla-edit` crate providing exactly the surface the coordinator consumed from bage — region-anchored edits with content-hash drift gates, two-phase prepare(WAL intent)/commit(atomic write under per-file lock)/rollback, EditResult write-back contract, and a Conflict/Drift/Other error enum.** — bage is a Go library and is gone in a full-Rust rewrite. But the coordinator only ever consumed a narrow slice of it: Prepare/Commit/Rollback, Edit{Region, NewText}, FileAnchor (raw-hash drift), ResolveRange (line->byte region), KindOf taxonomy, and per-file locking. That slice is a week-scale Rust crate, not a bage port — Hylla does NOT need bage's 20-grammar parsing for the edit leg (the graph leg's tree-sitter handles parsing).
  - **v2:** struct Region { path, byte_range, expected_content_hash }; struct Edit { region, new_text }; trait FileEditor { fn prepare(&self, edits) -> Result<Plan, EditError>; fn commit(&self, plan) -> Result<Vec<EditResult>, EditError>; fn rollback(&self, plan) -> Result<(), EditError>; } with enum EditError { Conflict, Drift, Io(...) } (thiserror). Commit = write temp + fsync + atomic rename (tempfile::NamedTempFile::persist — crate verified real) under an advisory per-file lock (fd-lock, UNVERIFIED best choice); Plan intent journaled to a WAL dir before any write. Line-based resolution reads live bytes and validates bounds before staging (carry the fail-loud out-of-range rule).
  - evidence: internal/gdd/coordinator.go:38-49 (the exact consumed seam), cmd/hylla/edit.go:186-192 (ResolveRange usage — the only resolution primitive used), errors.go:36-45 (the taxonomy to reproduce as an enum)
- **Fix the drift DQL fetch: v1 fetches ALL current rows for the artifact (no kind filter server-side) and filters `dep.` prefix client-side; on the 7,230-node repo artifact this pulls the whole graph slice to find a few dozen dep nodes.** — The v1 rationale ('bounded by the number of dep nodes... typically hundreds') is wrong as written — the query has no kind filter, so it is bounded by ALL current nodes of the artifact, and the lessons doc's #1 harvested bug class is exactly silent read-scope surprises. In v2 the storage trait should take a kind-prefix (or exact-kind) predicate server-side, and reads must be cursor-drained per the no-silent-caps rule.
  - **v2:** DriftChecker impl queries store.query_nodes(scope, KindFilter::Prefix("dep."), Cursor::DrainAll) — kind filtering is a first-class trait parameter, and the JOIN logic (sort -> group by (name, ecosystem) -> classify 3 kinds -> sort output) ports verbatim as pure Rust.
  - evidence: internal/adapters/storage/dgraph/drift.go:53-61 (DQL has no kind filter), drift.go:43-47 (client-side prefix rationale), drift.go:12-13 (the 'typically hundreds' claim), docs/RUST_REWRITE_LESSONS.md:49-53 (silent-limit landmine + cursor-drain rule)

### DROP

- **The per-language Analyzer framework as a whole: the 5-method interface with mandatory no-op stubs, lang.Registry + DefaultRegistry singleton, NoopAnalyzer, and NewPipelineFromRegistry.** — It never earned its structure. Only one concrete analyzer exists; 3 of its 5 methods are no-ops pending 'later drops' that never came; the registry is unused by the one production consumer (debrief.go:217 hardcodes the analyzer list); and the framework's premise — Hylla walks per-language ASTs to find issues — contradicts SPEC §6.12's own 'never reimplement a scanner' classification. v2 checks are graph queries + SARIF ingest; neither needs a per-language analyzer contract.
- **The three Go-native lint/vet checks: missing-package-doc, missing-decl-doc, blank-import.** — They are (a) commodity — staticcheck/revive/golangci-lint cover them and emit SARIF, which v2 ingests; (b) Go-specific in a Rust rewrite whose first dogfood target is a Rust codebase; (c) heuristic with self-documented false positives (go_analyzer.go:139-142: driver-registration blank imports are idiomatically correct and always flagged). If doc-coverage checks matter to Hylla, they re-emerge naturally as a graph query ('decl nodes with empty Doc field') — no AST walker needed.
- **The check.Pipeline runner type itself (fixed category order, analyzers-in-registration-order loop).** — It exists to iterate the 5-category interface being dropped. What survives is its two behaviors — validate-every-finding-loudly and deterministic ordering — which move into the Finding constructor and a sort on (rule, location) respectively. A dedicated pipeline struct over a Vec<Box<dyn GraphCheck>> is a for-loop, not a subsystem.
- **bage as a dependency of the edit path (Editor, ResolveRange, FileAnchor, KindOf), and the CGO/zig-cc integration burden that came with it.** — Full-Rust decision makes it unavailable, but the harvest is favorable anyway: the coordinator consumed such a narrow slice of bage that reproducing it in Rust (see change #5) is cheaper than any FFI bridge, and it drops the known bage liabilities the CLAUDE.md itself flags (CSS false-positive, TS arrow-const bugs, 20-grammars-not-21 coverage gaps) from the edit-critical path.
- **The single-line --line/--new-text CLI edit as the primary GDD surface.** — It was the round-trip PROOF vehicle, not a usable editing interface — one line, one file, exact-text replacement only. v2's consumers are agents over MCP; the CLI form can return later as a thin wrapper if wanted. (The coordinator semantics underneath it are KEEP.)

### V2 design sketch

```
Crate layout (workspace members, names illustrative):

- `hylla-findings` — the shared finding + SARIF interchange.
  ```rust
  pub struct Finding { rule: String, message: String, reasons: Vec1<String>, location: Option<SourceLocation> }
  // Vec1 = non-empty vec (vec1 crate, UNVERIFIED) or a private ctor: Finding::new(rule, msg, reasons, loc) -> Result<Finding, FindingError>
  pub struct SourceLocation { file_path: Utf8PathBuf, start_line: Option<NonZeroU32>, byte_range: Option<Range<usize>> }
  pub fn to_sarif(tool: &str, findings: &[Finding]) -> sarif::Sarif;          // emit
  pub fn from_sarif(doc: &sarif::Sarif) -> Result<Vec<ExternalFinding>>;       // ingest
  ```
  Crate: `serde-sarif` for the SARIF 2.1.0 model (exists on crates.io per my knowledge — used by clippy-sarif tooling — but version/maintenance UNVERIFIED; verify before committing). Carry the two Go-learned SARIF traps as unit tests: never emit region with startLine 0; artifactLocation.uri is a file:// URI.

- `hylla-checks` — native checks as graph queries + the SARIF ingest check.
  ```rust
  #[async_trait]
  pub trait GraphCheck: Send + Sync {
      fn name(&self) -> &'static str;                 // stable kebab-case, becomes SARIF ruleId prefix
      fn tags(&self) -> &[CheckTag];                  // Topology | Deps | DeadCode | External — metadata, not methods
      async fn run(&self, store: &dyn Storage, scope: &ArtifactRef) -> anyhow::Result<Vec<Finding>>;
  }
  pub struct SarifIngestor<'a> { store: &'a dyn Storage }
  impl SarifIngestor<'_> {
      // Lands one check.Finding node per SARIF result; edges:
      //   affects -> dep.Module      (match by module@version / purl from OSV-style results)
      //   affects -> file/decl node  (match by path, then region-overlap against decl byte ranges)
      // Unmatched results land on the artifact root with an `unanchored: true` facet — reported, never dropped.
      pub async fn ingest(&self, scope: &ArtifactRef, doc: &sarif::Sarif, provenance: ToolProvenance) -> Result<IngestReport>;
  }
  ```
  First pack: `DepDriftCheck` (wraps DriftChecker), `TopologyCheck` (fan-in/out, god-node — pure edge-degree queries), SARIF ingest for OSV-Scanner first (cross-ecosystem, covers Cargo+npm+Go in one tool). Dead-code reachability is a later GraphCheck over calls/implements edges — no per-language code required because the graph already holds the edges.

- `hylla-deps` — manifest/lock surface builders.
  ```rust
  pub enum Surface { Manifest, Lock }
  pub struct DepEntry { name: String, version: String, surface: Surface, ecosystem: Ecosystem }
  pub trait ManifestParser { fn ecosystem(&self) -> Ecosystem; fn parse_manifest(&self, b: &[u8]) -> Result<Vec<DepEntry>>; fn parse_lock(&self, b: &[u8]) -> Result<Vec<DepEntry>>; }
  ```
  Node ID scheme carries over: `<file-rel>#dep/<name>@<version>` (proven collision-free per artifact). Impls: Cargo (`cargo_toml` + `cargo-lock` crates — UNVERIFIED), Go (port the v1 hand-parser; it is 150 lines and battle-tested), npm/pnpm (serde_json + pnpm yaml). Lock dedup rule per ecosystem (Go: strip `/go.mod` suffix) lives in the impl.

  ```rust
  #[async_trait]
  pub trait DriftChecker { async fn dep_drift(&self, scope: &ArtifactRef) -> Result<Vec<DriftFinding>>; }
  pub enum DriftKind { VersionMismatch, MissingLock, OrphanLock }
  pub struct DriftFinding { module: String, ecosystem: Ecosystem, manifest_version: Option<String>, lock_version: Option<String>, kind: DriftKind }
  ```
  Option<String> replaces v1's empty-string-means-absent convention. Impl fetches with a server-side kind filter (KindFilter::Prefix("dep.")) + cursor drain, then the v1 JOIN verbatim: sort rows by (name, surface, version), group by (name, ecosystem), classify, sort output by (module, kind). Stays a separate trait from Storage (v1 rationale holds).

- `hylla-edit` — the bage-replacement file leg (no parsing dependency).
  ```rust
  pub struct Region { pub path: Utf8PathBuf, pub byte_range: Range<usize>, pub expected_hash: blake3::Hash }  // anchor = content hash of live file (blake3 crate: verified real)
  pub struct Edit { pub region: Region, pub new_text: String }
  pub struct EditResult { pub path: Utf8PathBuf, pub old_range: Range<usize>, pub new_range: Range<usize> }   // feeds tree_sitter::InputEdit
  #[derive(thiserror::Error)] pub enum EditError { #[error("conflict: ...")] Conflict{..}, #[error("drift: ...")] Drift{..}, #[error(transparent)] Io(#[from] std::io::Error) }
  pub trait FileEditor {
      fn prepare(&self, edits: &[Edit]) -> Result<Plan, EditError>;     // resolve + stage + journal WAL intent; mutates nothing
      fn commit(&self, plan: Plan) -> Result<Vec<EditResult>, EditError>; // re-verify hash under per-file lock, atomic tmp+rename
      fn rollback(&self, plan: Plan) -> Result<(), EditError>;
  }
  pub fn resolve_line(src: &[u8], line: NonZeroU32) -> Result<Range<usize>, ResolveError>; // fail-loud out-of-range (carry the v1 clamp-bug fix)
  ```
  Crates: `tempfile` (persist = atomic rename; verified real), `blake3` (verified real), per-file advisory locking via `fd-lock` (UNVERIFIED as best option). WAL = one intent file per Plan in a wal dir, removed on commit/rollback.

- `hylla-gdd` — the coordinator, ported 1:1.
  ```rust
  pub struct Coordinator<E: FileEditor, R: ReIngester> { editor: E, reingester: R }
  #[async_trait] pub trait ReIngester { async fn reingest(&self, path: &Utf8Path, results: &[EditResult]) -> anyhow::Result<()>; }
  pub enum GddError { Conflict(EditError), Drift(anyhow::Error), CommitFailed{ commit: EditError, rollback: Option<EditError> }, Other(anyhow::Error) }
  impl Coordinator { pub async fn apply(&self, edit: GraphEdit) -> Result<Vec<EditResult>, GddError> {
      // 1 prepare (fail = classified, nothing written)
      // 2 commit  (fail = rollback best-effort; both errors carried in CommitFailed)
      // 3 reingest(path, results) — fail = GddError::Drift, FILE STAYS (source of truth), caller re-converges
  }}
  ```
  ReIngester impls: v0 = full-file re-parse + node upsert; v1 = incremental via tree_sitter InputEdit + changed_ranges (the `tree-sitter` Rust crate is the reference implementation's own binding — verified real). Both behind the same trait, exactly as the Go seam intended.

- MCP surface (in the server crate): `hylla_vuln_drift` (unchanged shape: findings sorted, Option-versions serialized as omitted), new `hylla_ingest_sarif` (scope + sarif doc or path + tool provenance -> IngestReport incl. unanchored count), new `hylla_edit` MCP tool wrapping Coordinator::apply for agent-driven edits (input: path + region-or-line + new_text; output: EditResults + drift/conflict classification).

Debrief coupling note: because v2 Class-A checks read the graph (not raw parsed files), the v1 wart where Class-A debriefs hard-fail without a wired parser (mcp/debrief.go:190-192 ErrClassAUnsupported) disappears structurally — the debrief engine composes GraphChecks through the storage trait only.
```

### Open questions

- Scanner execution boundary: does v2 Hylla SHELL OUT to run OSV-Scanner/cargo-audit/etc. (SPEC §6.12 says 'a wrapped external tool is just a check that shells out and parses SARIF') or ONLY ingest SARIF files the consumer's harness produced? The second is cleaner vs §1.1.14 ('Hylla never runs tests') and avoids bundling scanner binaries, but makes auto-fire debriefs weaker. Which side?
- Native-check ambition for v2 MVP: is the SPEC §6.12 first pack (dead-code RTA reachability, CFG acquire/release leak-pairing, source→sink BFS) still committed, or do we descope v2 to topology + dep-drift + SARIF ingest and treat CFG/tier-2 analysis as post-MVP? None of the CFG machinery was ever built in Go, so carrying the commitment is a large new Rust lift, not a port.
- Vuln findings as graph NODES (check.Finding kind + affects edges, persisted, versioned, re-ingested on each scan) vs a query-time overlay that JOINs a SARIF artifact against the graph without persisting findings? Persisted nodes enable the cross-surface JOIN queries and history, but create a staleness/reconciliation problem when the scanned commit moves.
- Which manifest/lock ecosystems must v2 dep-drift cover at MVP: Cargo only (dogfood), Cargo+Go (parity with v1 proof), or Cargo+Go+npm/pnpm? Each is a ManifestParser impl; the JOIN is ecosystem-generic already.
- GDD edit surface priority: is agent-driven editing over MCP (hylla_edit tool) actually a v2 MVP feature, or is GDD demoted to 'keep the coordinator + re-ingest convergence for Hylla's own writes' with no external edit API until the read-side (search, debriefs) is competitive? The lessons doc ranks search as the #1 gap; GDD-edit consumed real v1 effort for a proof nobody drives daily.
- Anchor granularity for edit drift gates: v1 bage anchored on whole-file raw_hash; should v2 hash only the edited region's bytes (finer, fewer spurious drift rejections when unrelated parts of the file changed) or keep whole-file (simpler, catches any concurrent write)? Affects the Region/expected_hash shape.

---

## cli-config

The Go CLI+config layer is small, disciplined, and mostly worth keeping in shape if not in substance: the fail-loud 3-layer config loader (internal/config/config.go:102-118), the serve/mcp alias with strict stdout-is-protocol/stderr-is-human separation (cmd/hylla/serve.go:34-36,139), the transport-injected server seam that made in-memory MCP tests possible (serve.go:83), and the injected command seams all port directly to Rust traits. The two real defects are observability and fragmentation: `hylla ingest` reports zero counts because Runner.Ingest returns only error (ingest.go:161-169, runner.go:134), and the HYLLA_* env contract is split across three uncoordinated readers — config package, raw os.Getenv in link_corpus.go:250-299 for HYLLA_EMBED_*, and ui/main.go with a conflicting HYLLA_DGRAPH_CONNECT_TIMEOUT_SEC integer variant. V2 fixes both by construction: one hylla-config crate as the sole env/file reader with an explicit alias table for the frozen var names, and typed per-command Reports (human + --json) with truncation always surfaced per the no-silent-caps lesson. SPEC §3.1.15's 7-layer cascade was ~3/7 built and the dogfood campaign never missed the rest, so I recommend a provenance-tracking 5-layer engine (adding system TOML + CLI flags) with L3-L6 reserved but unimplemented — a dev ruling. The universal 0.80 embed threshold demonstrably failed (zero edges minted; 0.60 hand-calibrated) and becomes a per-model config map. Crate calls: clap 4 derive is safe; figment-vs-config-rs, rmcp's in-memory transport support, humantime_serde, and secrecy are flagged UNVERIFIED. The all-night stdio-driver property is preserved as an explicit acceptance test: spawn the binary with env-only config and drive initialize/list/call over pipes.

### KEEP

- **Fail-loud layered config semantics: defaults -> optional TOML file (missing = OK, malformed = hard error) -> env overrides (unset = OK, unparseable = hard error) -> Validate before return; never a half-populated Config.** — This exact discipline caught real operator errors during dogfood and matches SPEC §1.1.5 fail-loud. It is the single best-designed part of the Go config package and ports 1:1 to Rust.
  - evidence: internal/config/config.go:102-118 (Load pipeline), config.go:124-131 (ErrNotExist no-op vs decode error), config.go:164-189 (env fail-loud)
- **The serve/mcp alias + stdout protocol purity contract: `hylla serve` (alias `mcp`) reserves stdout exclusively for MCP JSON-RPC frames; all human/status output goes to stderr.** — This is the property that let scripts drive the server over stdio all night during the dogfood campaign (LESSONS §6: `bin/hylla serve` over stdio, env in .mcp.json). One stray stdout byte corrupts the handshake — the discipline is load-bearing.
  - evidence: cmd/hylla/serve.go:34-36 (contract comment), serve.go:121-127 (status writer = os.Stderr), serve.go:139 (Aliases: ["mcp"])
- **Transport-injected server construction: server build+run is generic over the transport, so tests drive the full MCP server over in-memory transports while production uses stdio.** — serveOverTransport(ctx, storage, transport, recipes) is exactly why the MCP surface was unit-testable without a live wire; serve_test.go exercises the real server over sdkmcp.NewInMemoryTransports(). In Rust this becomes a function generic over the SDK transport trait — keep the seam verbatim.
  - evidence: cmd/hylla/serve.go:83 (serveOverTransport signature + rationale comment), cmd/hylla/serve_test.go:198,233,270,299,357
- **Consumer-side command seams (ingestFunc/serveFunc/editSeam): each subcommand's RunE drives an injected function so flag parsing + config load + wiring are testable without DGraph.** — Every cmd/hylla test relies on it; it kept the CLI package honest. In Rust this is the same pattern: subcommand run functions take a trait object or fn pointer for the production action.
  - evidence: cmd/hylla/ingest.go:55 (ingestFunc), serve.go:27 (serveFunc), edit.go:58 (editSeam)
- **The env-var contract verbatim for the frozen names: HYLLA_DGRAPH_ENDPOINT, HYLLA_LOG_LEVEL, HYLLA_DEBRIEFS_DIR, HYLLA_EMBED_BASE_URL, HYLLA_EMBED_MODEL, HYLLA_EMBED_API_KEY, HYLLA_EMBED_THRESHOLD, HYLLA_UI_STORAGE — plus the both-or-neither fail-loud rule for partial HYLLA_EMBED_BASE_URL/MODEL config.** — .mcp.json, the e2e-headless harness, and the dev's muscle memory all encode these names; the live dogfood stack was configured entirely through them. The partial-config check (exactly one of base_url/model set = error, never silent fallback) prevented a real misconfiguration class.
  - evidence: internal/config/config.go:165-188; internal/mcp/link_corpus.go:246-253 (both-or-neither), 276-299; ui/main.go:608-611
- **The `.hylla/` local-state directory convention: `.hylla/config.toml` (DefaultPath), `.hylla/debriefs/`, `.hylla/blobs`.** — One project-local dotdir for config + debrief recipes + blob substrate is clean, git-trackable where intended (SPEC §1.1.15: project TOML is git-tracked by design), and already what all tooling expects.
  - evidence: internal/config/config.go:223 (DefaultPath), config.go:75 (DebriefsDir default), cmd/hylla/ingest.go:28 (blobStoreDir)
- **Execution-time default ingest version = current Unix timestamp, with explicit --version override detected via flag-changed check.** — Preserves the forward-only monotonic version invariant even when a command object is reused; the Changed("version") pattern (clap: Option<i64> + unwrap_or_else at run time) is the correct shape.
  - evidence: cmd/hylla/ingest.go:141-143,176-178
- **Human-duration strings in config ("10s" parsed as a duration), not raw integers.** — Operators write durations, not nanoseconds/seconds-as-int; the Go file schema deliberately made ConnectTimeout a string. Rust: humantime-style serde on Duration fields, in both TOML and env.
  - evidence: internal/config/config.go:83-91 (fileSchema comment), config.go:144-149,175-181
- **Debrief recipes as declarative files loaded at serve startup: missing dir = OK (tools simply absent), malformed recipe = fail loud; empty set = tools not registered.** — This optional-but-fail-loud loading shape worked live and matches SPEC §6.13. The 'nil/empty set means tools absent, not error' contract keeps the server usable on a fresh checkout.
  - evidence: cmd/hylla/serve.go:54-63 (LoadRecipes wiring), serve.go:99-104 (WithDebriefs no-op contract)

### CHANGE

- **Ingest observability: `hylla ingest` prints only an 'ingesting' notice and 'ingest complete <ref>' — zero node/edge/file counts. Runner.Ingest returns only error.** — Live finding: after ingesting 7,230 nodes the operator learns nothing from the CLI. Combined with the no-silent-caps lesson (LESSONS lines 50-53: truncation must be reported in the result), v2 must return a typed report from ingest and render it.
  - **v2:** Ingest returns `IngestReport { files_parsed, files_fallback, files_skipped, nodes_written, edges_written, by_kind: BTreeMap<NodeKind,u64>, duration, warnings }`; CLI renders it human-styled by default and as one JSON object under a global `--json` flag. Long runs emit NDJSON progress events to stderr so agents can watch.
  - evidence: cmd/hylla/ingest.go:161-169 (only two Notice calls), internal/ingest/runner.go:134 (func (r *Runner) Ingest(...) error)
- **Env/config fragmentation: three uncoordinated env surfaces — internal/config handles 5 vars; internal/mcp/link_corpus.go reads HYLLA_EMBED_* via raw os.Getenv at tool time; ui/main.go reads its own set including the INCONSISTENT `HYLLA_DGRAPH_CONNECT_TIMEOUT_SEC` (integer seconds) vs config's `HYLLA_DGRAPH_CONNECT_TIMEOUT` (duration string).** — The same logical setting has two names and two formats depending on binary; embed settings are invisible to `Config` and untestable through the config loader. In v2 (Tauri FE + one core) this must be one loader consumed everywhere.
  - **v2:** Single `hylla-config` crate is the ONLY os env reader. All HYLLA_* vars resolve through it; `EmbedConfig` becomes first-class Config fields; the Tauri shell consumes the same crate. Retire `HYLLA_DGRAPH_CONNECT_TIMEOUT_SEC` — one duration-string var everywhere.
  - evidence: internal/mcp/link_corpus.go:250-299 (raw Getenv), ui/main.go:626-629 (_SEC integer variant), ui/main.go:608-653 (parallel storage selection)
- **Blob store root is a hardcoded const in the CLI (`blobStoreDir = ".hylla/blobs"`, CWD-relative) while the UI has its own HYLLA_BLOBS_ROOT env var.** — The lossless blob substrate location is real operational state (raw PDFs + page renders landed there in dogfood) but is unconfigurable from the CLI and configured differently in the UI.
  - **v2:** `blobs_root: PathBuf` as a Config field (default ".hylla/blobs") with `HYLLA_BLOBS_ROOT` override, shared by CLI ingest, MCP server, and Tauri.
  - evidence: cmd/hylla/ingest.go:26-28 (const + CWD-relative caveat comment), ui/main.go:679-684 (HYLLA_BLOBS_ROOT)
- **Config layering scope: Go built 3 layers (defaults -> project TOML -> env); SPEC §3.1.15 specifies 7 (L0 defaults, L1 ~/.hylla/config.toml, L2 project, L3 [graphs.<key>], L4 DGraph mirror, L5 shadow, L6 per-spawn tuple).** — The 3 built layers were sufficient for the entire dogfood campaign. L4 mirror/L5 shadow/L6 tuple have zero implementation and no demonstrated demand yet; L1 system TOML and CLI-flag overrides are cheap and genuinely missing (per-user default DGraph endpoint currently requires per-repo TOML or env).
  - **v2:** Build a 5-layer pragmatic cascade at launch: defaults -> ~/.hylla/config.toml -> <repo>/.hylla/config.toml -> HYLLA_* env -> CLI flags. Keep the merge engine layer-ordered and provenance-tracking so [graphs.<key>] (L3) and the DGraph mirror (L4) can slot in later without API change. Add `hylla config show` printing effective config WITH per-key provenance (which layer won).
  - evidence: SPEC.md:481-540 (§3.1.15 table + bootstrap discipline), internal/config/config.go:6-18 (only 3 layers documented/built)
- **Embed threshold: HYLLA_EMBED_THRESHOLD is a single universal env float defaulting to 0.80.** — The 0.80 default minted ZERO edges on qwen3-embedding:8b (all cosines 0.39-0.69); 0.60 was hand-calibrated post-hoc. Lessons doc is explicit: thresholds are per-model config, never universal constants.
  - **v2:** `[embed] thresholds` = per-model map in TOML (`[embed.thresholds] "qwen3-embedding:8b" = 0.60`); HYLLA_EMBED_THRESHOLD kept only as an explicit override for the active model. Unresolved threshold for a model in use = fail loud, per the models.<algo_id> §7.7 rule.
  - evidence: internal/mcp/link_corpus.go:215 (0.80 default comment), docs/RUST_REWRITE_LESSONS.md:62-67,139-140
- **Output layer: laslig Printer (human-only Notices/KV blocks) with no machine-readable mode.** — laslig is a Go crate (dropped with Go); more importantly the CLI has NO --json anywhere, so agents driving the CLI parse styled prose. v2 CLI is agent-first.
  - **v2:** A `Report` trait per command output type (serde::Serialize + a `render_human(&mut impl WriteColor)` impl); global `--json` flag flips rendering. Styled human output via anstream+owo-colors (UNVERIFIED crate preference). stderr-only rendering under `serve`.
  - evidence: cmd/hylla/root.go:14-19 (laslig-only discipline), no --json flag anywhere in cmd/hylla/
- **`hylla edit` CLI shape: flag-driven single-line replacement (--file --line --new-text) wrapping the GDD dual-write coordinator.** — The single-line-only, all-required-flags shape is an MVP artifact awkward for humans and redundant for agents (who should use an MCP edit tool). The VALUABLE parts are the coordinator seam, the sentinel-error UX (ErrDrift/ErrConflict -> actionable recovery hints), and the out-of-range pre-check before bage clamps.
  - **v2:** Carry the GDD edit primitive to the MCP tool surface first; if a CLI peer survives, it takes region specs (line ranges / anchors), not a single --line. Port classifyEditErr's drift/conflict message contract verbatim as typed errors with recovery hints.
  - evidence: cmd/hylla/edit.go:154-156 (ErrLineOutOfRange sentinel), edit.go:209-226 (classifyEditErr hints), edit.go:325-331 (single-line flag surface)

### DROP

- **fang + cobra + laslig (the entire Go CLI framework stack) and the 'never fmt.Println' rule as stated.** — Go-specific by definition (full Rust rewrite is decided). The underlying disciplines survive in new form: fang's styled-help role -> clap's help; laslig's role -> the Report trait; the discipline becomes 'never println! for user output, always the Reporter'.
- **HYLLA_DGRAPH_CONNECT_TIMEOUT_SEC (ui/main.go integer-seconds variant).** — Duplicate of HYLLA_DGRAPH_CONNECT_TIMEOUT with a conflicting format; one duration-string var, one loader. (ui/main.go:626-629)
- **OLLAMA_BASE_URL / OLLAMA_* env fallback in the embeddings client resolution.** — Two names for the same setting invites the half-configured states the code already has to guard against; dev decided embeddings are OpenAI-compatible Ollama endpoints configured explicitly — HYLLA_EMBED_* is sufficient and unambiguous. (internal/mcp/link_corpus.go:269-278)
- **The `version` subcommand as a separate hand-built command with laslig KV rendering.** — clap's `#[command(version)]` gives `--version`/`-V` for free from Cargo metadata + build-time git hash (e.g. via a build script); a bespoke subcommand + printer is pure ceremony. Keep printing a build/commit stamp — drop the hand-rolled command. (cmd/hylla/version.go:14-34)
- **SPEC §3.1.15 layers L4 (DGraph ProjectConfig mirror), L5 (ShadowConfig), L6 (per-spawn tuple) as v2 launch scope.** — Zero of these were built in Go and nothing in the dogfood campaign needed them; SPEC itself defers validation and names L4.5 as post-MVP. Reserve the layer numbers in the merge engine's design, do not implement at launch. (SPEC.md:481-540; nothing in internal/config implements them)

### V2 design sketch

```
WORKSPACE LAYOUT
```
crates/
  hylla-config/     # the ONLY crate that reads std::env / config files
  hylla-cli/        # bin "hylla": clap tree, Reporter, wiring only
  hylla-core/ hylla-storage/ hylla-mcp/ ...   # other subsystems
```

CONFIG CRATE (hylla-config)
```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]           // fail loud on typo'd keys (stricter than Go v1)
pub struct Config {
    pub dgraph: DgraphConfig,
    pub log_level: LogLevel,            // enum Debug|Info|Warn|Error — parse-don't-validate
    pub debriefs_dir: PathBuf,          // default ".hylla/debriefs/"
    pub blobs_root: PathBuf,            // default ".hylla/blobs"   (NEW: unified w/ UI)
    pub embed: EmbedConfig,             // NEW: first-class, no raw getenv anywhere else
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DgraphConfig {
    pub endpoint: String,               // "localhost:9080"
    pub pool_size: NonZeroUsize,        // >0 enforced by type
    #[serde(with = "humantime_serde")]  // "10s" in TOML AND env (UNVERIFIED crate name)
    pub connect_timeout: Duration,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EmbedConfig {
    pub base_url: Option<Url>,
    pub model: Option<String>,
    pub api_key: Option<SecretString>,        // secrecy crate (UNVERIFIED) — never Debug-printed
    pub thresholds: BTreeMap<String, f64>,    // per-MODEL, e.g. "qwen3-embedding:8b" = 0.60
}

pub struct Provenance(BTreeMap<String, Layer>);   // keypath -> winning layer
pub enum Layer { Default, SystemToml, ProjectToml, Env, Flag }

impl Config {
    /// defaults -> ~/.hylla/config.toml -> <repo>/.hylla/config.toml -> HYLLA_* env -> flags.
    /// Missing file = OK; malformed file/env = Err. Never returns a half-populated Config.
    pub fn load(project_file: Option<&Path>, flags: &CliOverrides)
        -> Result<(Config, Provenance), ConfigError>;
    pub fn validate(&self) -> Result<(), ConfigError>;  // cross-field: embed base_url/model both-or-neither
}
```
Layering engine: figment (Serialized defaults -> Toml::file -> Toml::file -> custom env provider -> flags) OR config-rs — UNVERIFIED preference, figment's provider model fits the provenance requirement better but verify it can report which layer won per key; hand-rolling the merge over `toml` + `serde` (like Go v1 did with pointer-field fileSchema) is a fine fallback and keeps the frozen env names exact. The frozen env contract (HYLLA_DGRAPH_ENDPOINT, HYLLA_DGRAPH_POOL_SIZE, HYLLA_DGRAPH_CONNECT_TIMEOUT, HYLLA_LOG_LEVEL, HYLLA_DEBRIEFS_DIR, HYLLA_BLOBS_ROOT, HYLLA_EMBED_BASE_URL/MODEL/API_KEY/THRESHOLD, HYLLA_UI_STORAGE) is an EXPLICIT alias table, not a mechanical prefix-split (underscore-in-field-name vars like POOL_SIZE break naive splitting).

CLI CRATE (hylla-cli), clap 4 derive (clap itself is safe to assert; styling extras UNVERIFIED):
```rust
#[derive(Parser)]
#[command(name = "hylla", version, about = "...")]
struct Cli {
    #[arg(long, global = true)] json: bool,
    #[arg(long, global = true, default_value = ".hylla/config.toml")] config: PathBuf,
    #[command(subcommand)] cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    Ingest(IngestArgs),
    #[command(visible_alias = "mcp")] Serve(ServeArgs),   // keep the alias verbatim
    Config(ConfigCmd),   // `hylla config show` — effective config + per-key provenance
}

#[derive(Args)]
struct IngestArgs {
    path: PathBuf,
    #[arg(long)] artifact: String,
    #[arg(long, default_value = "")] branch: String,
    #[arg(long)] version: Option<i64>,   // None -> Utc::now().timestamp() at RUN time
}
```
Command seams as in Go: `run_ingest(ctx, &Config, args, &dyn Ingestor) -> Result<IngestReport>` where `Ingestor` is a trait; tests inject a fake, production wires storage+parser.

OUTPUT CONTRACT
```rust
pub trait Report: Serialize {
    fn render_human(&self, w: &mut dyn WriteColor) -> io::Result<()>;
}
// --json => serde_json::to_writer(stdout, &report); else render_human(stdout).
pub struct IngestReport {
    pub artifact: String, pub branch: String, pub version: i64,
    pub files_parsed: u64, pub files_fallback: u64, pub files_skipped: u64,
    pub nodes_written: u64, pub edges_written: u64,
    pub by_kind: BTreeMap<String, u64>,
    pub duration_ms: u64,
    pub warnings: Vec<String>,      // incl. any truncation, per the no-silent-caps rule
}
```
This closes the live observability gap (Go Runner::Ingest returned only error). Long ingests additionally stream NDJSON progress events on stderr.

SERVE / STDIO TESTABILITY (mirrors Go serveOverTransport, cmd/hylla/serve.go:83)
```rust
// stdout carries ONLY JSON-RPC frames; Reporter under serve is pinned to stderr.
pub async fn serve_over<T: /* SDK transport trait */>(
    storage: Arc<dyn StoragePort>,
    transport: T,
    recipes: Option<RecipeSet>,     // None/empty => debrief tools absent, not error
) -> Result<()>;
```
MCP SDK: rmcp (modelcontextprotocol/rust-sdk) — UNVERIFIED that its transport abstraction supports an in-memory duplex pair; if not, test over a spawned child process pipe (the all-night stdio-driver scripts prove that path works and MUST stay drivable: `hylla serve` on a fresh shell with env-only config is the acceptance test). Keep both test tiers: in-process transport-pair tests AND a script-level stdio smoke (spawn binary, initialize, list tools, one round-trip).

MISC: version stamping via build-script git hash into `clap::command!(version)`; durations via humantime_serde (UNVERIFIED exact crate); URLs via url crate; secrets via secrecy (UNVERIFIED).
```

### Open questions

- Cascade scope ruling: is the pragmatic 5-layer cascade (defaults / ~/.hylla TOML / project TOML / env / flags) acceptable for v2 launch, with SPEC §3.1.15's L3 [graphs.<key>], L4 DGraph mirror, L5 shadow, and L6 spawn-tuple explicitly deferred — or must any of those ship in v2.0?
- Does `hylla edit` survive as a CLI subcommand at all in v2, or does GDD edit move exclusively to the MCP tool surface (CLI peer added later if wanted)?
- Env-var freeze vs cleanup: OK to (a) retire HYLLA_DGRAPH_CONNECT_TIMEOUT_SEC in favor of the duration-string HYLLA_DGRAPH_CONNECT_TIMEOUT everywhere, and (b) drop the OLLAMA_* fallback so HYLLA_EMBED_* is the only embeddings env surface? Both break existing .mcp.json/ui launch scripts.
- Machine-readable contract shape: is a single final `--json` object per command sufficient, or do you want NDJSON progress events (stderr) during long ingests so agents can watch live? (Design sketch assumes both.)
- CLI framework/styling: clap 4 derive assumed as the baseline — do you want a fang-equivalent styled-help layer (extra dep) or is stock clap help fine?
- Per-model embed thresholds: confirm the config home `[embed.thresholds] "<model>" = <f64>` with fail-loud when the active model has no threshold (mirroring SPEC §7.7 models.<algo_id> resolution), HYLLA_EMBED_THRESHOLD as explicit override only.
- Config file strictness: Go v1 silently ignored unknown TOML keys; sketch proposes serde deny_unknown_fields (typo'd key = hard error). Confirm you want the stricter behavior.

---

## fe-postmortem

The Go/Wails FE proved the product surface (artifact nav → graph → node detail → concepts → drift → page images) but failed at real scale the first day real data hit it: a 7,230-node artifact met a grid layout with full-path labels, a search that substring-scans a capped node fetch, and a GraphForArtifact that silently truncates to the DGraph adapter's default first:100 while its own metadata claims completeness. Almost all of the pain was infrastructure-specific to Wails+Astro (per-route binding injection, trailingSlash saga, 4348-vs-34917 false-PASS trap, Xvfb/webkit2_41/tmpfs e2e scaffolding) and dies with the move to Tauri — but the disciplines it forced (live-backend-only e2e, single loader seam, typed DTO contract, alert-element error checks) are the keepers. The v2 IPC contract must be a superset of the 10 bindings: real indexed search, first-class corpus scope, server-side LOD/aggregation graph queries, batch reads, ingest commands with progress events (v1's IngestProgressBar was never wired to anything), and stats/community endpoints. The graph view must be rebuilt around decl-level default granularity, block folding, force/cluster layout on Canvas/WebGL, and name-not-id labels with a 5-10k-node performance budget. E2E on Tauri has a verified path: WebdriverIO + @wdio/tauri-service (macOS via embedded provider) or tauri-driver on Linux, plus the proven fallback of serving the same FE API over an axum dev server and driving it with Playwright against the real core and real store. The single biggest process lesson: never validate the FE against empty/fixture states — the fake-storage seed contained only ArtifactMeta, so every view rendered a plausible empty state and tests passed vacuously until dogfood day.

### KEEP

- **Live-backend-not-mock e2e rule, stated as a false-PASS guard in config** — This rule is what eventually caught the binding-less empty-state trap; the Tauri FE has the identical failure mode (webview without IPC renders plausible empty states).
  - evidence: ui/frontend/playwright.config.ts:3-11 ('the bare Astro port renders binding-less pages that produce false-PASS empty-state coverage'); CLAUDE.md Playwright section; screenshot corpus-concepts-live.png shows live data actually flowing
- **Single data-loader seam: all consumers import loadGraph/loadNeighbors/loadNodeDetail/loadArtifacts/loadConcepts/loadDrift/loadNodePageImage from one module, never the IPC binding directly** — Made the mock↔live swap, SSR safety, and test stubbing one-file concerns; ports directly to a typed invoke-wrapper module in Tauri.
  - evidence: ui/frontend/src/lib/graph-data.ts:163-200 (loadGraph 'single swap seam' contract), :253-416 (remaining loaders)
- **Typed DTO wire contract with explicit camelCase JSON names and windowing metadata (total vs returned counts) surfaced in the UI** — The GraphMetadataDTO + window bar is exactly the 'truncation is reported in the result' v2 rule already in miniature; keep the shape, fix the lie (see CHANGE).
  - evidence: ui/types.go:88-121 (GraphMetadataDTO/GraphDTO); ui/frontend/src/components/GraphCanvas.tsx:609-614 (window status bar)
- **Full feature list to carry over: artifact list/picker, graph deep links (?artifact=&branch=), node detail panel (kind/summary/content/docstring/provenance + concept slug/domain), enrichment-status dimming, analogous-to distinct edge styling, drift panel, lossless page images as data URIs, corpus-concepts scope, a11y (keyboard nav, role=button nodes, aria progressbar)** — All of these ran live during dogfood and are product surface, not Wails baggage. The analogous-to styling and enrichment dimming visualize the two core product invariants (killer feature + summary gate).
  - evidence: GraphShell.tsx:44-51 (deep links), types.go:288-325 (NodeDetailDTO incl. conceptSlug/Domain), types.go:58-62 + GraphCanvas.tsx:74-83,564-574 (enrichment dimming), GraphCanvas.tsx:424-430 (analogous-to dashed accent), types.go:334-354 (DriftFindingDTO), ui/main.go:539-571 (NodePageImage data-URI), GraphShell.tsx:35-36 (__corpus__@concepts)
- **Fail-loud config parsing at the app boundary (no silent fallback on malformed env)** — newStorage's log.Fatalf-on-bad-value discipline prevented a class of 'why is it using defaults' debugging; carry into the Tauri Rust setup (config parse errors abort with named key + value).
  - evidence: ui/main.go:592-656 (newStorage: log.Fatalf on malformed HYLLA_DGRAPH_POOL_SIZE / unrecognized HYLLA_UI_STORAGE, explicit [[fail-loud-always]] comments)
- **Error-surface contract: every island renders [role=alert][data-tone=error] on IPC failure, and QA checks for those elements rather than console.error** — SolidJS createResource swallows thrown errors; the DOM-visible error contract is the only reliable e2e assertion and applies unchanged to any reactive FE framework.
  - evidence: GraphCanvas.tsx:616-624; NodeDetailPanel.tsx:50-55 (state() derives 'error' from resource); CLAUDE.md live-backend rule paragraph
- **Graceful-degradation semantics for optional capabilities (drift → empty list, page image → empty string, never an error)** — Let the FE ship against backends of varying capability; keep the semantics but make capability explicit in the API rather than a Go type-assertion (see CHANGE on contract).
  - evidence: ui/main.go:495-501 (DriftChecker type-assert → non-nil empty slice), :556-559 (NodePageImage returns "" when no blob/DocExt)

### CHANGE

- **IPC/API contract: expand the 10 bindings (Ping, GetArtifact, ListArtifacts, GraphForArtifact, SearchNodes, NodeDetail, Neighbors, ConceptsForArtifact, DriftForArtifact, NodePageImage) into a superset with search, LOD graph queries, batch reads, ingest+events, and stats** — The 10 cover browse-only flows. Missing and painfully felt: real search, ingest from the FE (ingestion.astro + IngestProgressBar exist but the bar is prop-only — 'No Wails imports, no service calls' — nothing ever emits progress), corpus scope as a first-class call (today a magic '__corpus__'@'concepts' ref through GraphForArtifact), any aggregate/stats view, and batch node fetch (Neighbors does O(N) ReadNode round-trips).
  - **v2:** See v2_design 'FeApi' trait: adds search_nodes (indexed keyword+vector, scored, cursored), graph_view (kind/granularity/LOD params, server aggregation), read_nodes (batch), corpus_concepts, ingest_start/ingest cancel + 'ingest://progress' events, graph_stats, communities/god-nodes, enrichment_coverage.
  - evidence: ui/main.go:125-571 (all 10 bindings); IngestProgressBar.tsx:2-6 ('Pure SolidJS SFC. No Wails imports, no service calls'); GraphShell.tsx:35-36 (magic corpus ref); ui/main.go:346-359 (O(N) ReadNode loop with 'batch read port method is deferred' comment)
- **Search: replace substring-over-capped-fetch with core-side indexed search** — SearchNodes fetches at most searchNodesCap=500 nodes (and the DGraph adapter defaults Limit<=0 to first:100 elsewhere) then substring-filters ID+Summary in the UI host process; on the 7,230-node artifact a natural-language query returns nothing (screenshot: 'No results found for "how does hylla entry work?"'). Score is hardcoded 1.0.
  - **v2:** FE search is a thin call to the core's keyword+vector index (the search-first MCP surface from RUST_REWRITE_LESSONS §2); results carry real scores, kind facets, and a truncation flag; the FE never filters. SPEC §5.9 commitments (imports facet, qualified-ident tokens) ride the same endpoint.
  - evidence: ui/main.go:205 (searchNodesCap=500), :232 (Limit: searchNodesCap), :237-244 (substring filter); types.go:233-235 (Score fixed 1.0); internal/adapters/storage/dgraph/query.go:42-46 (defaultQueryLimit=100); Screenshot 2026-07-06 at 17.41.04.png; docs/RUST_REWRITE_LESSONS.md §2 'NO SEARCH is the #1 product gap'
- **Graph data query: GraphForArtifact silently truncates AND its metadata lies about it** — It calls QueryNodes/QueryEdges with no Limit, so the adapter's silent first:100 default applies, then computes TotalNodeCount = len(returned slice) — the window bar can never show truncation because returned==total by construction. On the 7,230-node artifact the FE silently saw 100 nodes.
  - **v2:** V2 'no silent caps' rule at the API layer: reads are cursor-drained or explicitly windowed; totals come from a count query, not the returned slice; truncation is a first-class response field the FE must render (the window-bar component already exists to receive it).
  - evidence: ui/main.go:191-195 (NodeQuery{ArtifactRef: ref} with no Limit); dgraph/query.go:42-46 (default 100); ui/types.go:205-210 (TotalNodeCount: len(nodes) computed from the truncated slice); RUST_REWRITE_LESSONS §2 first bullet
- **Graph view: replace double-grid layout + last-segment labels with decl-level default granularity, block folding, force/cluster layout, and name-not-id labels** — The backend assigns grid x/y (column-major in an 800x500 box), then the FE throws those away and applies its own tiered grid; labels are full Core.ID paths truncated to the last path segment, which renders anonymous blocks as bare numbers and collapses into an unreadable wall at ~100 nodes (visible in corpus-concepts-live.png: labels overflow node boxes and overlap). Everything above file granularity was noise.
  - **v2:** Layout is purely FE-side (force/cluster in a web worker, WebGL/Canvas renderer); DTO carries no x/y but does carry separate id, displayName, qualifiedPath, and granularity fields; default view is decl-level with anonymous blocks folded into their parent (server-side eligibility mirror of the enrichment 'anonymous blocks are ineligible trivia' policy); concept groups render as visual communities (hulls/colors). Performance budget in v2_design.
  - evidence: ui/types.go:137-179 (server grid), GraphCanvas.tsx:94-185 (layoutTiered REPLACES backend coords — comment at :96-101 admits the wall-of-noise), :128-132 (lastSegment), :598-600 (label render); corpus-concepts-live.png; RUST_REWRITE_LESSONS §2 'FE at real scale'
- **Fake-storage seeding: eliminate the empty-seed trap** — HYLLA_UI_STORAGE=fake seeds ONLY ReadArtifactResult (ArtifactMeta) — QueryNodes/QueryEdges/search all return zero rows, so every view renders a plausible empty state and Playwright passed vacuously for weeks; e2e-headless.sh and playwright.config.ts both DEFAULT to fake. The lessons doc names this: 'the FE was only ever validated against empty/fixture states until real data hit it.'
  - **v2:** No behavioral fake at all: the dev/e2e storage path is the real store seeded with a small REAL ingested fixture (a tiny repo + a short PDF, checked-in ingest output or a mage-style seed target), consistent with the repo-wide real-data-fixtures-only test policy. If a no-DB dev mode must exist, it fails loud on data routes instead of returning empty.
  - evidence: ui/main.go:641-651 (FakeStorage with only ReadArtifactResult populated); e2e-headless.sh:28 (default fake; the earlier version didn't even export it — fixed in 44c03cc, git diff d4e62c8..44c03cc); playwright.config.ts:60 (HYLLA_UI_STORAGE || 'fake'); RUST_REWRITE_LESSONS §2
- **Error propagation across IPC: typed error envelope instead of stringified sentinels** — The Go side carefully defines errors.Is sentinels (ErrInvalidSearchQuery etc.) but Wails serializes errors to message strings, so the FE can only string-match; the FE also silently falls back to mock fixtures when bindings are absent (loadGraph → mockGraph), which is the other half of the false-empty-state trap.
  - **v2:** Tauri commands return Result<T, FeError> where FeError is a serde-tagged enum {kind, message, detail}; the FE switches on kind. When the IPC bridge is unreachable the FE renders a hard error, never a fixture fallback — fixtures live only in component tests.
  - evidence: ui/main.go:28-54 (six sentinel errors), graph-data.ts:195-199 (silent mockGraph fallback in the production loader)
- **Interaction model: click-to-select / click-again-to-expand** — Overloaded gesture is undiscoverable and easy to trigger accidentally; expansion also merges into a grid strip to the right of the current layout, worsening the wall.
  - **v2:** Explicit affordances: select on click, expand via node context action / double-click / detail-panel button; expansion re-runs incremental layout, not append-to-the-right.
  - evidence: GraphCanvas.tsx:302-328 (handleNodeActivate dual behavior), :219-252 (mergeSubgraph rightward grid placement)

### DROP

- **The entire Wails devserver/AssetServer e2e scaffolding: port-34917 devserver, 4348 Astro proxy, trailingSlash:'always' canonicalization, Xvfb + webkit2_41 build tag, tmpfs-staged builds, wails dev -s** — All of it exists to work around Wails injecting window.go bindings only into directory-index responses and only alongside a native GTK window (astro.config.mjs:10-17 documents the /graphs vs /graphs/ binding-less saga; e2e-headless.sh:1-19 documents Xvfb/webkit2_41/EAGAIN-35 workarounds). Tauri's asset protocol + invoke() has no per-route injection and no devserver-window coupling; none of this ports.
- **Astro static multi-page + islands architecture and the @hylla/stil design system dependency** — Dev decision: FE built from scratch, no stil. Beyond that, the multi-route static build is what created the per-route binding-injection failure class and forces island-to-island signal plumbing (GraphShell exists solely to co-locate islands, GraphShell.tsx:3-6); a graph explorer is naturally a single-page app with client routing.
- **Server-assigned layout coordinates in the graph DTO (X/Y fields)** — Dead weight: the FE demonstrably discards them (GraphCanvas.tsx layoutTiered comment 'REPLACES the backend coordinates'); layout is a presentation concern and coupling it to the wire format blocks the force/cluster renderer. types.go:64-68,137-179.
- **Mock-fixture fallback branches inside production loaders (loadGraph → normalGraph, loadConcepts → mockConceptGraph, stub artifacts list)** — The silent mock fallback is the mechanism of the false-PASS empty-state disaster; in v2 the absence of the IPC bridge is a rendered error, and fixtures are imported only by tests. graph-data.ts:195-199, :327-335, :357-359.
- **Ping binding as a product API** — It was a milestone-1 wiring smoke check (ui/main.go:123-127); Tauri wiring is verified by any real command in the e2e suite. A health/version command may exist but as part of the FeApi surface, not a vestigial pong string.
- **Capability discovery via Go interface type-assertion (storage.(ports.DriftChecker))** — Go-specific idiom (ui/main.go:495-501) with no Rust analogue worth emulating; v2 declares capabilities explicitly (a capabilities() command or per-endpoint 'unavailable' result kind) so the FE can hide panels instead of inferring from empty responses.

### V2 design sketch

```
## Crate/module layout
- `hylla-fe-api` (crate): the FE contract, defined ONCE and shared by (a) the Tauri command shim and (b) an axum dev server used for Playwright e2e. Serde DTOs + an async trait over the core:

```rust
#[async_trait]
pub trait FeApi: Send + Sync {
    async fn list_artifacts(&self) -> Result<Vec<ArtifactSummary>, FeError>;
    async fn get_artifact(&self, r: ArtifactRef) -> Result<ArtifactMeta, FeError>;
    // Graph reads — server-side granularity/LOD, cursor-honest
    async fn graph_view(&self, q: GraphViewQuery) -> Result<GraphView, FeError>;
    async fn neighbors(&self, r: ArtifactRef, node: NodeId, dir: Direction, opts: NeighborOpts) -> Result<GraphView, FeError>;
    async fn read_nodes(&self, r: ArtifactRef, ids: Vec<NodeId>) -> Result<Vec<NodeDetail>, FeError>; // batch — kills the O(N) ReadNode loop
    async fn node_detail(&self, r: ArtifactRef, id: NodeId) -> Result<NodeDetail, FeError>;
    async fn node_page_image(&self, r: ArtifactRef, id: NodeId) -> Result<Option<BlobPayload>, FeError>;
    // Search — real index, never FE-side filtering
    async fn search(&self, q: SearchQuery) -> Result<SearchPage, FeError>; // keyword+vector, scored, cursored, `truncated: bool`
    // Concepts / corpus — first-class, no magic "__corpus__" ref
    async fn corpus_concepts(&self, opts: ConceptViewOpts) -> Result<GraphView, FeError>;
    async fn concepts_for_artifact(&self, r: ArtifactRef) -> Result<GraphView, FeError>;
    // Analytics (graphify-parity read side)
    async fn graph_stats(&self, r: Option<ArtifactRef>) -> Result<GraphStats, FeError>;
    async fn hotspots(&self, r: Option<ArtifactRef>, limit: u32) -> Result<Vec<NodeRank>, FeError>;
    async fn drift(&self, r: ArtifactRef) -> Result<Vec<DriftFinding>, FeError>;
    async fn enrichment_coverage(&self, r: ArtifactRef) -> Result<EnrichmentCoverage, FeError>; // drives dimming legend + progress
    // Ingest — command + event stream
    async fn ingest_start(&self, req: IngestRequest) -> Result<IngestRunId, FeError>;
    async fn ingest_cancel(&self, id: IngestRunId) -> Result<(), FeError>;
    async fn capabilities(&self) -> Result<Capabilities, FeError>; // replaces Go type-assertion probing
}
```

- Key data shapes:
```rust
pub struct GraphViewQuery {
    pub scope: GraphScope,            // Artifact(ArtifactRef) | Corpus
    pub granularity: Granularity,     // Package | File | Decl(default) | Block(explicit opt-in)
    pub kinds: Vec<KindFilter>,       // code.* / doc.* / concept.* / dep.*
    pub cursor: Option<Cursor>,
    pub limit: Option<u32>,           // None = drain; Some = explicit truncation, echoed back
}
pub struct GraphView {
    pub nodes: Vec<GraphNode>,        // id, display_name, qualified_path, kind, summary?, enrichment_status, community_id?, folded_child_count
    pub edges: Vec<GraphEdge>,        // id, source, target, relation_kind, provenance_tier ("analogous-to" gets distinct render)
    pub truncated: bool, pub total_nodes: u64, pub total_edges: u64, // totals from COUNT queries, never len(returned)
    pub next_cursor: Option<Cursor>,
}
#[derive(Serialize)] #[serde(tag = "kind")]
pub enum FeError { InvalidRef{..}, NotFound{..}, Storage{..}, Unavailable{capability: String}, .. }
```
- NO x/y in the wire format. Layout is FE-side.
- `hylla-tauri` (bin): thin `#[tauri::command]` wrappers over `Arc<dyn FeApi>`, plus events: `app.emit("ingest://progress", IngestProgress{run_id, phase, processed, total})` (v1's prop-only IngestProgressBar finally gets a producer). TS types generated from the Rust DTOs — candidate: `tauri-specta`/`specta` or `ts-rs` (UNVERIFIED which is currently maintained-best; verify at build time).
- `hylla-fe-devserver` (bin, dev/test only): axum exposing the same `FeApi` as JSON + SSE for progress events, against the REAL core + real store. This is the Rust reincarnation of the proven 34917 devserver trick and the Playwright target.

## Graph-view requirements (the do-not-repeat-the-disaster list)
1. Default granularity = decl-level; anonymous blocks folded into parents with a fold badge (folded_child_count), expandable on demand — mirrors the enrichment eligibility policy.
2. Labels = display_name (identifier), never id/qualified path; full path in tooltip + detail panel. Anonymous blocks never label as bare numbers because they never render unfolded by default.
3. Force-directed/clustered layout in a web worker (or Rust-side layout command); communities/concept-groups rendered as colored clusters or hulls; analogous-to edges keep the distinct dashed-accent treatment.
4. Renderer: Canvas/WebGL, not SVG DOM — the v1 SVG-with-DOM-event-handlers approach cannot hold 5-10k nodes. Candidate: sigma.js + graphology (WebGL, 10k+ nodes) — UNVERIFIED current-latest; alternatives cosmograph, d3-force+canvas. Picking is a dev/orchestrator design call.
5. Performance budget (acceptance-test it against the real 7,230-node hylla artifact from the dogfood run): first paint of default decl-level view < 2s; pan/zoom at 60fps at 5k rendered nodes; select/hover via GPU picking or spatial index, not per-node DOM listeners; expansion is incremental layout, not append-right.
6. Truncation honesty in the UI: the window bar renders whenever truncated=true; it can no longer be lied to because totals come from count queries.
7. Enrichment dimming, kind legend, keyboard accessibility (roving focus over a virtual list of visible nodes + canvas-adjacent a11y tree) carry over as requirements.

## E2E strategy (live-backend rule preserved)
- Primary (verified via docs/web, 2026): WebdriverIO + `@wdio/tauri-service` — works on Windows/Linux/macOS; macOS natively via the embedded provider (`tauri-plugin-wdio-webdriver`). Raw `tauri-driver` covers only Linux (WebKitWebDriver) + Windows (Edge Driver); macOS has NO Apple-provided WKWebView driver. Third-party macOS options exist (CrabNebula's tauri-driver npm; danielraffel/tauri-webdriver). Sources: https://v2.tauri.app/develop/tests/webdriver/ , https://webdriver.io/docs/desktop-testing/tauri/platform-support/ , https://docs.crabnebula.dev/plugins/tauri-e2e-tests/ , https://github.com/danielraffel/tauri-webdriver
- Layered defense (port of what actually worked): the `hylla-fe-devserver` + Playwright lane drives the SAME FE bundle + SAME FeApi against the real core and a real seeded store in the devcontainer — no Xvfb, no webview quirks — while the wdio lane runs the true in-webview pass on macOS/CI. Chromium ≠ WKWebView caveat carries over verbatim: keep a manual macOS visual smoke at milestones.
- Test-data rule: e2e always runs against a real store seeded with a small REAL ingested fixture (mini repo + short PDF). `@tauri-apps/api/mocks` mockIPC is allowed ONLY in component/unit tests, never as e2e verdict evidence.
- Keep the DOM error contract: every failure path renders [role=alert][data-tone=error]; QA asserts on element presence, not console output.
- Devcontainer infra note: the macOS bind-mount EDEADLK/EAGAIN(-35) hostility hits any node toolchain (pnpm/vite), not Wails specifically — either keep tmpfs-staged FE builds or run FE dev natively on the host.
```

### Open questions

- Process topology: does the Tauri app link the Rust core in-process (each app instance owns a store connection), or talk to the same long-running hylla server/daemon the MCP agents use? This decides where ingest-progress events originate and whether FE and agents can watch the same ingest run.
- E2E primary platform: is CI Linux-devcontainer-first (tauri-driver/WebKitWebDriver + the axum/Playwright lane) with macOS wdio as a manual/milestone lane, or macOS-first via @wdio/tauri-service embedded provider? Affects which harness gets built first.
- Is the FE read-only + ingest, or should it also expose agent-driven enrichment controls (e.g. kick off / watch a summary fleet, approve concepts)? v1 had an ingestion page with an unwired progress bar; SPEC §9.3 says ingest is power-user-only in the desktop app.
- SPA framework for the from-scratch FE: keep SolidJS (team code/knowledge ports; createResource pitfalls known) or switch (React/Svelte/Leptos)? Dev call — 'no stil' was decided but the framework wasn't stated.
- Graph renderer sourcing: accept a JS WebGL dependency (sigma.js/graphology-class) vs hand-rolled Canvas/WebGL renderer; and should force layout run in a FE web worker or Rust-side behind an IPC command?
- Should per-artifact concept view and corpus concept view merge into one graph surface with a scope switcher (v1 had both ConceptView island AND the corpus scope hack), or stay separate routes?
- Does the Tauri FE need offline/no-store operation at all? If yes, what does it show (v1's fake path is being dropped) — a bundled demo fixture DB, or a hard 'connect a store' gate?

---

## spec-delta

The SPEC's conceptual core survived contact with reality remarkably well: the killer-feature stack (enforced bottom-up summaries + child-completeness gate + one-global-concept-node + provenance-carrying analogy edges), the hexagonal port seam, lossless page-spine ingestion, forward-only versioning, and the deterministic-provider identity were all exercised live during the 2026-07-06/07 dogfood and should carry into SPEC v2 near-verbatim as Rust traits. Three areas are hard-invalidated by evidence: MCP sampling as the production LLM default (unavailable in Claude Code — agent-driven tool calls are the real protocol), label-only embeddings with universal thresholds (degenerate; v2 mandates prefilter+LLM-judge, concept summaries, per-model thresholds), and the absence of search (§5.9 was spec'd but unbuilt and is the #1 product gap — v2 promotes search-first plus graphify-parity read tools to invariants, alongside a new no-silent-caps invariant born from the first:100 bug). A large fraction of the SPEC (~40% by volume) is either Go-toolchain-specific (§1.1.2/1.1.12/1.1.19/§2/§8.5), stil/Wails/lykta consumer contracts voided by the Tauri decision, or elaborate never-exercised machinery (per-spawn dynamic-schema tuple, 7-layer cascade, mode-2 shadows, the entire Båge dual-write band — the last now structurally broken because Båge is a Go library a Rust binary cannot link). The no-SQLite invariant §1.1.13 must be formally rescinded since the decided turso fork is SQLite-lineage. The proposed SPEC v2 keeps the mission, graph model, execution model, and quality bars; regenerates §2 from the proven 18-tool surface as the parity baseline; adds five new invariants (no-silent-caps, search-first, agent-driven enrichment protocol, per-model thresholds, generated tool docs); and parks the GDD-edit band behind an explicit dev fork on Båge's future. Twelve decision forks remain that only the dev can settle, the biggest being Båge's fate, mode-2 shadow retention, and the vector-index home.

### KEEP

- **§1.1.21 + §6.3 child-completeness gate — enforced bottom-up hierarchical summaries with the hylla_enrichment_context / hylla_submit_summary tool pair, scoped to CONTAINMENT edges** — Proven live: the gate REFUSED both doc-root summaries while 4 page summaries were missing, then accepted once filled; 136 haiku summaries + 2 doc roots landed through the tools
  - evidence: docs/RUST_REWRITE_LESSONS.md:20-28; SPEC.md:46 (§1.1.21), SPEC.md:1271-1278 (§6.3 gate)
- **§1.1.18 + §4.10 as amended — ONE global physical concept node per slug at corpus scope (Q2), slug immutable, external_refs never join keys** — Proven live: two artifacts writing the same slug collapsed onto ONE node via idempotent uid-upserts on the identity triple (real-DGraph integration test + live run). The Q2 amendment text is already in SPEC (SPEC.md:43, :893); v2 keeps the amended reading and deletes the superseded per-artifact-rows scaffolding prose
  - evidence: docs/RUST_REWRITE_LESSONS.md:29-31; SPEC.md:893
- **§4.1 + §4.1.1 + §6.7.8 edge contract — algo_provenance, numeric confidence, confidence_tier (EXTRACTED/INFERRED/AMBIGUOUS), provenance.source_attribution, plus the 6 flat enrichment_* scalar predicates (no JSON blob)** — Exercised live: 3 analogous-to edges minted INFERRED with llm-pairwise-analogy@v0 provenance + recorded confidence; enrichment_status drove the gate and scheduler; flat-predicate rule held (no bytes/JSON in DGraph)
  - evidence: docs/RUST_REWRITE_LESSONS.md:33-36; SPEC.md:649-689 (§4.1/§4.1.1)
- **§6.6.6 lossless + multimodal doc ingestion — Layer 0 original bytes / Layer 1 page images / Layer 2 derived extraction, content-addressed BlobStore at .hylla/blobs/<sha256>, doc.Doc→doc.Page spine, refs-not-bytes in the graph** — Proven live: 136 real pages round-tripped through pdfium render + per-page text; page text grounded high-quality summaries. Keep verbatim (swap tool names: go-pdfium → Rust pdfium binding)
  - evidence: docs/RUST_REWRITE_LESSONS.md:17-19; SPEC.md:1379-1405
- **§1.1.5 / §3.1.4 hexagonal ports → Rust traits 1:1; §2.10 StoragePort SEMANTICS (fail-loud NotFound sentinels never nil-nil, caller-supplied versions, all-or-nothing validation + typed partial-failure batch result, no port-level backend config)** — 'Never regretted' — the seam let one pipeline run against real DGraph, observation fakes, and now maps directly onto Rust traits over DGraph or the turso fork. The Go interface text is rewritten as a trait; the invariants carry verbatim
  - evidence: docs/RUST_REWRITE_LESSONS.md:14-16,128-129; SPEC.md:240-299
- **§3.1.1 / §3.1.2 / §3.1.2.1 / §3.1.13+§3.7 — ArtifactRef=(artifact_id,branch) foundation key, version_start/version_end time-travel, snapshot-vs-optional-release-label, forward-only ingest** — Exercised by every live ingest (3 artifacts, 7,230+ nodes) and by cross-branch isolation in the drift JOIN tests; forward-only versioning + identity-triple upserts explicitly flagged as carry-over
  - evidence: docs/RUST_REWRITE_LESSONS.md:43-44,128-129; SPEC.md:407-409,598-605
- **§8.1 real-testcontainers-only test policy (no behavioral mocks; fakes only as real-data providers; real Ollama/Haiku LLM seam, never a fake model)** — The de-fake sweep kept tests honest; DGraph aborted-txn retry and idempotent upserts were latent production bugs ONLY real testcontainers caught. Port to testcontainers-rs against pinned dgraph/standalone:v25.3.5
  - evidence: docs/RUST_REWRITE_LESSONS.md:37-42; SPEC.md:1933-1939
- **§6.12 + §6.13 — SARIF-shaped check pipeline, vuln-as-cross-surface-JOIN (ingest OSV/govulncheck/zizmor/hadolint/Trivy, never reimplement), and the deterministic debrief recipe layer with hylla_debrief_run/list** — Drift JOIN proven live (all three drift kinds + cross-branch isolation over real manifests); debrief tools + bounded-BFS GraphGroup + deterministic suggested_next shipped and are ahead of graphify. v2 keeps them, minus the skill-alias staging
  - evidence: docs/RUST_REWRITE_LESSONS.md:43-44,97-101; SPEC.md:1760-1804; docs/investigation-layer-design-2026-06-15.md:101-134
- **§7.1/§7.2/§7.5 execution model — ready-queue (never level-serial), SCC collapse, enrichment_ineligible dep-satisfaction, bounded pools with loud ceiling warnings, writes-never-block-reads, abort-retry on fresh txn** — The internal scheduler is exactly the dep-leveled bottom-up policy the agents needed (validated by LESSONS §2); mutateWithAbortRetry validates the §7.5/§6.7.6.2 retry discipline. Semantics carry to tokio + a Storage trait retry contract
  - evidence: docs/RUST_REWRITE_LESSONS.md:37-39,72-76; SPEC.md:1812-1846,1881-1896
- **§1.1.20 deterministic-provider-not-harness, §1.1.4 primitives-not-policy, §1.1.14 never-runs-tests, §1.1.1 stdio-only, §1.1.8 0.x forever, §1.1.9 Apache-2.0 forever, §5.4 config-mutation-never-on-MCP** — The provider/harness split is the load-bearing product identity and survived the dogfood intact (debriefs return findings+unknowns, never verdicts); the rest are cheap, falsifiable, uncontradicted invariants
  - evidence: SPEC.md:44 (§1.1.20), SPEC.md:1040-1046 (§5.4); docs/investigation-layer-design-2026-06-15.md:10-36
- **§6.9 hierarchical-ID generation (ta-inspired, stable-slug-on-first-encounter, same-title disambiguation)** — Exercised by the live doc ingest (page/section IDs for two real papers); the stable-slug rule is the operational ground for §1.1.18
  - evidence: SPEC.md:1696-1712; docs/RUST_REWRITE_LESSONS.md:144-149 (live artifact IDs)
- **§6.7.5 locator-bundle contract — byte-range + region_hash + two-file-hash (raw=offset gate, normalized=drift classifier) with the shared normalization rule** — Never falsified and parser-independent by design (provable via write→store→read round-trip); it is the prerequisite for any future edit path regardless of who owns the parser in Rust. Keep as declared contract with xxhash64 unchanged
  - evidence: SPEC.md:1519-1562

### CHANGE

- **§6.3.1 LLM seam — 'MCP-sampling adapter is the production default'** — INVALIDATED live: MCP sampling is NOT available in Claude Code (fail-loud confirmed); the consumer-subscription path must be plain agent-driven tool calls. Dev has also decided embeddings run via OpenAI-compatible Ollama endpoints
  - **v2:** Two traits stay (ChatModel::generate, Embedder::embed) but the DEFAULT enrichment path is the agent-driven tool trio (context/submit_summary/submit_concepts); the OpenAI-compat client (Ollama /v1) is the default first-party adapter for embeddings + judge calls; MCP sampling is demoted to an optional fast path behind a capability probe. Embeddings become a persisted, indexed surface (not transient inside the judge)
  - evidence: docs/RUST_REWRITE_LESSONS.md:23-28,68-71; SPEC.md:1284-1298
- **§5.9 search semantics + §6.4 — spec'd commitments (keyword search, imports facet, beating grep) were never built; NO SEARCH is the #1 product gap** — hylla_query_nodes filters by kind only; FE search is substring over first-100-of-7,230 nodes; natural-language queries return nothing. The section's CONTENT is right; its sequencing (late) is invalidated
  - **v2:** Promote to a hard invariant: search-first MCP surface built in the first drops — keyword/fulltext index (tantivy) AND vector index over summaries+content from day one, plus the graphify-parity read tools as acceptance criteria: budgeted query_graph-style search, shortest_path, global god_nodes/centrality, concept-group listing with group summaries, graph_stats. Headline acceptance test = blind bake-off vs graphify on real code-understanding questions
  - evidence: docs/RUST_REWRITE_LESSONS.md:54-59,104-116; SPEC.md:1113-1120
- **§4.3.2 analogy algorithm — 'slug-match is the cheap floor; embedding-distance is Post-MVP'** — INVALIDATED: label-only embeddings + fixed 0.80 cosine threshold is the degenerate baseline (all 182 cross-domain cosines in 0.39–0.69 → zero edges; 0.60 hand-calibrated post-hoc; 'monogamy↔Monodromy' false cognate)
  - **v2:** Judge protocol = embeddings as PREFILTER + LLM pairwise verdict (both mandatory, not post-MVP); concept nodes MUST carry real summaries (not bare labels) as embed/judge input; thresholds are per-model config keys (models.<algo_id>.threshold cascade family extending §7.7), never universal constants; quality protocol: blind eval of minted-vs-rejected pairs, precision tracked at fixed candidate budgets
  - evidence: docs/RUST_REWRITE_LESSONS.md:60-67,118-124; SPEC.md:797-800
- **§4.11 LLM-driven concept extraction — the '6-step production flow' where Hylla's own LLM processes nodes** — Superseded by live experience + dev decision: 27 concepts + 175 expresses edges landed via agent-driven hylla_submit_concepts, not a Hylla-internal extraction loop
  - **v2:** Rewrite §4.11 around the agent-driven protocol: hylla_enrichment_context / hylla_submit_summary / hylla_submit_concepts as the FIRST-class write path (provenance recorded per submission), with the internal single-shot client as the self-hosted alternative. Add the new enrichment_ready tool: dep-leveled batches from the §7.1 ready queue + an eligibility policy (decls/files/packages summarizable; anonymous blocks ineligible trivia)
  - evidence: docs/RUST_REWRITE_LESSONS.md:23-28,72-76; SPEC.md:921-932
- **§2.10 QueryNodes / read-path contract — silent default limits** — The dgraph adapter's silent first:100 when Limit<=0 bit twice in one day (phantom-unsummarized children in the gate; FE search scanning 100 of 7,230). The spec never forbade it
  - **v2:** New hard invariant (§1.1.x, falsifiable): NO SILENT CAPS anywhere — reads are cursor-drained by default; explicit limit is the only truncation; truncation is always reported in the result. Trait shape enforces it: query_nodes returns Page{items, next_cursor, truncated} plus a stream_nodes default method that drains
  - evidence: docs/RUST_REWRITE_LESSONS.md:48-53; SPEC.md:270 (NodeQuery Limit/Cursor)
- **§1.1.13 no-SQLite invariant + §4.7 DGraph-only storage shape** — Directly contradicted by the dev decision: storage behind a trait targeting DGraph AND/OR a custom turso fork (turso/libSQL is SQLite-lineage). §1.1.13 as written forbids the decided v2 backend
  - **v2:** Rescind §1.1.13; replace with: 'storage is exclusively behind the Storage trait; backends = DGraph adapter + custom-turso adapter; no backend type leaks into core.' §4.7 becomes backend-neutral: the §4.1/§4.1.1 predicate semantics are the contract, each adapter owns its physical schema (DQL vs SQL/vector tables)
  - evidence: SPEC.md:38 (§1.1.13); standing-rules dev decision (turso fork)
- **§9.3 + §1.3/§1.4 FE consumer — Wails desktop (Astro/Solid + @hylla/stil) as architectural primary UI; §9.1 lykta TUI chain; §9.2 stil-swift** — Dev decision: FE = Tauri, built from scratch, NO stil design system. Also live-invalidated FE lessons: grid layout + full-path labels collapse at 100 nodes; FE was validated only against empty/fixture states until real data hit it
  - **v2:** §9.3 rewritten: Tauri v2 desktop app, greenfield UI (no stil/lykta/stil-solid deps), talking to the Rust core in-process (tauri::command) or via the same stdio MCP. KG-view requirements from the lessons become spec text: force-directed/clustered layout, decl-level default granularity with block folding, names not IDs, concept groups rendered as communities, continuous real-scale dogfood as a QA gate
  - evidence: docs/RUST_REWRITE_LESSONS.md:77-82; SPEC.md:2012-2033; standing-rules dev decision (Tauri, no stil)
- **Go-specific invariants + toolchain sections: §1.1.2 (go-tree-sitter CGO/zig cc), §1.1.12 (Go binary/CGO), §1.1.19 (log/slog), §2.9 (Logger port), §8.5/§2.7 (mage), §1.2.1-§1.2.3 tooling anchors, §2 current-tree inventory** — Full Rust rewrite decided — every Go-toolchain anchor is dead text. §2's inventory of the pre-rebuild Go tree is doubly stale (the polyglot Go build already replaced it)
  - **v2:** §1.1.2 → native Rust tree-sitter bindings (no CGO story needed); §1.1.12 → single static binary via musl (trivial in Rust); §1.1.19/§2.9 → tracing + tracing-subscriber behind a thin facade; §8.5 → cargo + just/xtask, clippy -D warnings, cargo-llvm-cov for the 70/90 floors; §2 REWRITTEN to inventory the PROVEN Go-build surface (the 18-tool MCP set incl. the enrichment trio + debriefs + vuln_drift) as the v2 parity baseline
  - evidence: SPEC.md:18,37,45,218-238,1963-1967
- **§6.5 language set + bage-reality gate; §6 'parser ownership lives in Båge (Go library, statically linked)' and the §6.7.6 dual-write coordinator that depends on it** — Båge is a Go library — a Rust Hylla cannot statically link it, so the parser-ownership decision (dev 2026-06-01) is voided by the Rust decision; the bage grammar census (20 grammars + text fallback, CSS false-positive, TS arrow-const, zero-node config surfaces) was the Go-era gate
  - **v2:** Hylla-rust owns tree-sitter directly via the native Rust crates (tree-sitter + per-language grammar crates); language set re-derived from crates.io grammar availability, not bage's census; config/vuln surfaces (YAML/TOML/Dockerfile/lockfiles) get dedicated CST walkers as spec'd. §6.7.6 GDD dual-write + mode-3 stack is parked pending the Båge fork decision (open question)
  - evidence: SPEC.md:1149 (parser ownership), 1314-1318 (bage gate), 1564-1622 (§6.7.6); docs/investigation-layer-design-2026-06-15.md:69-99
- **§6.6.6 PDF hierarchy — doc→page spine only** — Live-invalidated as sufficient: pdfium path yields doc→pages flat; markdown gets the §6.9 section chain but PDFs don't, so paper structure is invisible to navigation
  - **v2:** Add a REQUIRED heading/section layer between doc.Doc and doc.Page (heading detection from Layer-2 extraction, or a Docling/MinerU-class sidecar per the §6.6.2 spike); doc.Section becomes part of the PDF spine, not just markdown's
  - evidence: docs/RUST_REWRITE_LESSONS.md:83-85; SPEC.md:1391-1395
- **§2.11 Algorithm Registry — the CE-C2/CE-R6.3/CE-R6.4 sentinel-ownership ceremony prose** — The registry CONCEPT (name@semver identity, immutable entries, replayable flag, model_keypath, deprecation) is sound and feeds the validated provenance fields; the multi-paragraph chain-walk/wrap-with-%v ceremony is Go-process residue that was never exercised and doesn't translate
  - **v2:** Rewrite lean as a Rust trait: trait Algorithm { fn name(&self)->&str; fn semver(&self)->&str; fn entry(&self)->AlgorithmEntry; async fn run(&self, in:AlgorithmInput)->Result<AlgorithmOutput> } + registry with thiserror error enums (NotFound/AlreadyRegistered); one paragraph on sentinel ownership, drop the CE-* citations
  - evidence: SPEC.md:301-395
- **Doc-truth discipline (no v1 section exists)** — Doc drift was real and costly: ULTRACODE_STATUS/MCP_TOOLS lagged code repeatedly (stale 'not wired' claims, wrong tool surface)
  - **v2:** New §: MCP tool docs are GENERATED from the registered tool table (rmcp registry → markdown); status docs carry commit hashes; a CI check diffs generated vs committed docs
  - evidence: docs/RUST_REWRITE_LESSONS.md:86-89
- **§11 migration path + §11.10 drop sequence** — Written for the Go rebuild branch; the drop sequence was executed differently and is now history. The parity baseline is no longer 'existing tests keep passing' (Go tests don't port)
  - **v2:** §11 rewritten: parity baseline = the reproduction pointers (two arXiv artifacts + self-ingest, gate refusal/acceptance behavior, 27 concepts, 3 analogy edges, drift JOIN) re-achieved on Rust; first tools built = agent trio + enrichment_ready + search (explicitly FIRST, not last); packaging = a Claude Code skill/plugin ('hylla-ingest') wrapping ingest→summary fleet→concepts→link→verify, with the Go-era Workflow scripts as the harness-side reference implementation (they port unchanged)
  - evidence: docs/RUST_REWRITE_LESSONS.md:114-116,130-141,142-152; SPEC.md:2094-2198
- **§12.18 model-tiering belief** — Partially validated/invalidated: cheap-model hierarchical summaries VALIDATED (haiku, 136 pages, quality good); the '5–10 phrasing-variant vector cross-check' as stated is superseded by the calibrated judge protocol
  - **v2:** Update: tier-1 cheap summaries stated as validated; tier-2 mid-model concepts stated as validated (sonnet); the cross-check step replaced by the embeddings-prefilter + LLM-pairwise-judge protocol with per-model thresholds and precision-at-budget tracking
  - evidence: docs/RUST_REWRITE_LESSONS.md:118-124; SPEC.md:2228-2236

### DROP

- **§6.13/§1.1.20/§2.1 hylla_skill_* deprecated-alias machinery (alias gate, WithSkills, [skills] history notes)** — The rename is complete and v2 is greenfield — there are no external clients wired to old names on the Rust binary. LESSONS: keep wire-name discipline from day one; ship hylla_debrief_* only (plan alias gates for FUTURE renames, don't carry this one)
- **§3.2 (Go coupling problems left behind), §3.3 (drops of HTTP transport/dql package/interactive subcommand), §3.5 per-config-field migration, §11.5 HTTP-transport migration** — These sections exist to exorcise the pre-rebuild Go tree (mcp_*.go LOC counts, cobra groups, :7389 endpoint). The Go build already left them behind; in a Rust clean-slate they are history with no normative content. Replace §3.2 with the Go-BUILD lessons (silent caps, doc drift, label-only embeddings) as the new anti-pattern list
- **§5.5 Chat-LLM capability class over MCP (hylla.chat.completion / mcp_completion / progressToken schema-rewriting) + the Chat-LLM rows of §5.3** — Never built, never requested by any live consumer, and it cuts against §1.1.20 (the consumer harness already owns a model — Hylla proxying chat is redundant coupling, the same reasoning that killed charm.land/fantasy). The 4 chat Service methods existed only for the legacy Go TUI, which is itself dropped
- **§7.3 Decision-maker-LLM (DM-LLM) unit-boundary detection for non-code corpora, including its §7.3 falsifiable invariant** — Superseded by the shipped path: §6.6.6's page spine + Layer-2 extraction + the §6.9 ID scheme provided doc unit boundaries for two real papers with no DM-LLM; agent-driven enrichment makes a server-side boundary-LLM redundant. Cutting it also removes the models.dm_llm keypath example
- **§9.1 bubbletea TUI consumer chain + lykta styling adapter + §2.3 TUI screen inventory + §11.8 lykta-styling product phase** — The Go TUI does not port to Rust; dev decision replaces the FE stack with greenfield Tauri (no stil, and lykta is a Go/Charm artifact). A future ratatui TUI, if wanted, is a new consumer contract — not a carry-forward of the 42-method Service surface
- **§9.2 stil-swift / Apple-native consumer contract (as an MVP-adjacent section) and the §2030-2032 mobile-chrome/stil-solid sequencing + iOS payment-rule text** — All stil-ecosystem sequencing is void under the no-stil decision; Apple-native is speculative with zero built surface. The one durable nugget (App Store payment rule for any future iOS app) moves to a single line in §12 deferred
- **§2.1/§2.2/§2.4-§2.8 current-tree inventories (17 cobra subcommands, 16-tool registerTools line numbers, 38-method StoragePort, .goreleaser/.golangci artifacts)** — Inventory of a tree that no longer exists twice over (pre-rebuild Go main, then the polyglot Go build). v2 §2 is regenerated from the proven live surface; keeping stale line-anchored inventory is exactly the doc-drift failure mode LESSONS names

### V2 design sketch

```
SPEC v2 TABLE OF CONTENTS — per-section disposition (V=validated keep, C=changed, N=new, U=unexercised/flag-for-dev, D=dropped)

§1 Mission + invariants
  1.1 mission text — V (verbatim)
  1.1.1 stdio-only — V · 1.1.2 polyglot tree-sitter — C (native Rust bindings; no CGO/zig text) · 1.1.3 GDD primitives core — U (mode-2 shadow-metadata + graph_edit/shadow families NEVER built; dev decides keep-declared vs cut) · 1.1.4 primitives-not-policy — V · 1.1.5 hexagonal — V (traits 1:1) · 1.1.6 consumer gating — V principle / U machinery · 1.1.7 token-efficiency — SPLIT: (a)-(c) keep; dynamic per-spawn schema-generation UNBUILT → U · 1.1.8 0.x forever — V · 1.1.9 Apache-2.0 — V · 1.1.10 clean-slate-from-contracts — V (now Go→Rust) · 1.1.11 LSP-day-one — U (the Go build shipped a working graph WITHOUT LSP; §6.7.8 confidence-tiering carried the load — dev decides whether LSP stays an invariant or a Tier-A enhancement) · 1.1.12 single-binary — C (musl static; trivial) · 1.1.13 no-SQLite — D/REWRITE (contradicted by turso-fork decision; new text: storage only behind the Storage trait) · 1.1.14 never-runs-tests — V · 1.1.15 TOML-canonical config — V minus SQLite clause · 1.1.16 scope-gate on reads — V principle (kind filtering exercised) / U tunneling contract · 1.1.17 concurrent-by-construction — V (ready-queue + abort-retry validated; perf numbers stay as targets) · 1.1.18 slug stability + Q2 one-global-node — V (live-proven) · 1.1.19 logger — C (tracing, not slog) · 1.1.20 deterministic provider — V, with sampling framing rewritten (agent-driven default) · 1.1.21 killer feature + gate — V (live-proven)
  NEW invariants: 1.1.22 NO SILENT CAPS (cursor-drained reads; explicit limit only; truncation reported) · 1.1.23 SEARCH-FIRST (keyword+vector over summaries+content from day one; graphify-parity tools) · 1.1.24 AGENT-DRIVEN ENRICHMENT PROTOCOL is the default write path (context/submit_summary/submit_concepts/enrichment_ready) · 1.1.25 PER-MODEL THRESHOLDS (no universal similarity constants; models.<algo>.threshold cascade keys) · 1.1.26 GENERATED TOOL DOCS (docs from the registered tool table; status docs carry commit hashes)
  1.2 soft invariants — coverage floors keep (cargo-llvm-cov); 1.2.4 summary-policy rules keep-declared (U: fine-grained per-kind machinery unexercised — the live run summarized pages+roots only) · 1.3/1.4 — C (Tauri primary; Swift/Wails/lykta roadmap removed)

§2 Functional inventory — REGENERATED: the proven Go-build surface as parity baseline (18 MCP tools incl. hylla_enrichment_context/hylla_submit_summary/hylla_submit_concepts, hylla_debrief_run/list, hylla_vuln_drift, hylla_ingest, hylla_neighbors, hylla_query_nodes, hylla_read_node/artifact, hylla_link_corpus). 2.9 Logger — C (tracing facade). 2.10 Storage trait — C (semantics verbatim, Rust shape below). 2.11 AlgorithmRegistry — C (lean rewrite, CE-* ceremony dropped).

§3 Rebuild target — 3.1.1/3.1.2/3.1.2.1 V · 3.1.3 N-axis tuple — U (zero built; dev fork: full registry vs minimal {artifact_allow, kinds, tools_allow, tier}) · 3.1.15 7-layer cascade — U (never built; propose collapse to L0 defaults / L1 user TOML / L2 project TOML / L6 spawn flags, reserving L3-L5 names) · 3.2 — REPLACED by Go-build lessons anti-pattern list · 3.6/3.7 V · 3.8 shadow strategy — U (never built; tied to 1.1.3 fork)

§4 Graph + concept model — 4.1/4.1.1 V · 4.2/4.2.1/4.2.2 V + NEW: concept.Concept REQUIRES a summary field (judge input) · 4.3 V-lean · 4.3.2 C (prefilter+judge now; per-model thresholds) · 4.4-4.6 keep · 4.7 C (backend-neutral) · 4.8/4.9 U (hierarchies/concept-of-concept edges never exercised beyond analogous-to — keep declared) · 4.10 V (Q2 text final; scaffolding pruned) · 4.11 C (agent-driven protocol) · 4.12/4.13 keep · 4.14 re-review cadence — U (community open question per 12.17)

§5 MCP — 5.1-5.3 C/U (axes survive as config; tuple validation unbuilt) · 5.4 V · 5.5 D · 5.6 keep pattern · 5.7 U · 5.8 keep · 5.9 C→PROMOTED (search-first, graphify parity acceptance) · 5.10 dirty-overlay U · 5.11 keep · NEW 5.12: read-side analytics tools (search w/ token budget, shortest_path, god_nodes, concept_groups, graph_stats) — the graphify-parity table from LESSONS §3 verbatim as acceptance criteria

§6 Ingestion — 6.1 adapter contract V (as Rust trait) · 6.2 kind catalog keep (breadth aspirational) · 6.3 V (gate) + NEW enrichment_ready + eligibility policy · 6.3.1 C (agent-driven default; OpenAI-compat Ollama for embeddings; sampling optional) · 6.5 C (crates.io-derived language set; bage census retired) · 6.6/6.6.6 V + NEW PDF section layer · 6.7 dep model V-partial (dep.Module drift proven) · 6.7.5 V-declared · 6.7.6/.1-.4 + 6.7.7 + 6.11 — U/PARKED (Båge-is-Go voids the linkage; whole GDD-edit band pending dev fork) · 6.7.8 V (tiered edge sourcing) · 6.8 LSP tiers U (re-derive for Rust) · 6.9 V · 6.10 splitting U · 6.12 V-partial · 6.13 V minus aliases

§7 Execution — 7.1 V + agent exposure · 7.2 V (tokio) · 7.3 D · 7.4 keep · 7.5 V · 7.6 keep · 7.7 keep + threshold keypaths

§8 Quality bars — C toolchain (testcontainers-rs, just/xtask, clippy, cargo-llvm-cov); no-mocks + real-LLM-seam V; NEW: continuous real-scale FE dogfood gate

§9 Consumers — 9.1 D · 9.2 D (one-line iOS payment rule → §12) · 9.3 REPLACED: Tauri v2 greenfield (KG-view requirements from LESSONS) · 9.4 Tillsyn keep · 9.5 ta keep · 9.6 keep

§10 Cloud/auth — U (never exercised; keep declared, defer)
§11 Migration — REWRITTEN (Rust parity = live-dogfood reproduction; agent trio + enrichment_ready + search FIRST; hylla-ingest skill packaging; graphify bake-off acceptance)
§12 Deferred — keep; 12.13/12.14-12.16 re-anchored to the Båge fork; 12.17 community questions V; 12.18 C (tiering updated with validated data)

RUST DESIGN SKETCH (workspace `hylla/`):
crates: hylla-core (ArtifactRef{artifact_id,branch}, Version{start,end:Option}, NodeCore, Node{core, ext:NodeExt enum Code/Doc/Concept/Paper — enum replaces Go's 4 nullable pointers, kind↔ext mismatch unrepresentable}, Edge{source,target,relation_kind,algo_provenance,confidence,confidence_tier,metadata,version}, thiserror error enums) · hylla-storage (trait) · hylla-storage-dgraph · hylla-storage-turso · hylla-ingest (tree-sitter native + per-grammar crates; DocLoader for PDF/EPUB) · hylla-enrich (gate + ready-queue: tokio + petgraph tarjan_scc) · hylla-search (tantivy keyword; vector index — home TBD, see open Q) · hylla-mcp (stdio server) · hylla-cli (clap) · app/ (Tauri v2, TS frontend, no stil).

Key traits:
  #[async_trait] trait Storage: Send+Sync {
    async fn upsert_artifact(&self, r:&ArtifactRef, m:ArtifactMeta)->Result<(),StorageError>;
    async fn read_artifact(&self, r:&ArtifactRef)->Result<ArtifactMeta,StorageError>; // Err(NotFound), never Ok-default
    async fn write_nodes(&self, n:Vec<Node>)->Result<(),BatchError<Node>>; // validate-all-or-nothing, then concurrent fan-out; BatchError{succeeded,failed:Vec<(Node,StorageError)>}
    async fn write_edges(&self, e:Vec<Edge>)->Result<(),BatchError<Edge>>;
    async fn read_node(&self, r:&ArtifactRef, id:&str)->Result<Node,StorageError>;
    async fn query_nodes(&self, q:NodeQuery)->Result<Page<Node>,StorageError>; // Page{items,next_cursor:Option<Cursor>,truncated:bool}
    fn stream_nodes<'a>(&'a self, q:NodeQuery)->BoxStream<'a,Result<Node,StorageError>>; // default impl drains cursors — no-silent-caps by construction
    async fn upsert_concept(&self, slug:&str, seed:ConceptSeed)->Result<ConceptRef,StorageError>; // idempotent identity-triple upsert (Q2, proven mechanism)
  }
  trait ChatModel { async fn generate(&self, prompt:&str)->Result<String,LlmError>; } // + optional images:Vec<BlobRef> param reserved
  trait Embedder  { async fn embed(&self, inputs:&[String])->Result<Vec<Vec<f32>>,LlmError>; } // OpenAI-compat /v1 adapter (Ollama) = default
  trait BlobStore { async fn put(&self, bytes:&[u8], ct:&str)->Result<BlobRef>; async fn get(&self, r:&BlobRef)->Result<Bytes>; } // .hylla/blobs/<sha256>
  trait DocLoader { async fn load(&self, path:&Path)->Result<DocTree>; } // pdfium page render + Layer-2 extraction sidecar
Enrichment MCP contract (agent-driven, the FIRST tools built): enrichment_ready(artifact,level?,batch)->Vec<ReadyNode> (dep-leveled, eligibility-filtered) · enrichment_context(node_id)->{node, containment_children:[{id,summary}]} (children DRAINED, never capped — the exact bug class of the Go gate) · submit_summary(node_id, summary, model_id) (child-completeness gate) · submit_concepts(node_id, concepts:[{label,summary,slug?}], model_id) · link_corpus(config{embed_model, judge_model, threshold_key}) (prefilter+judge).

Crate candidates: CONFIDENT — tree-sitter (native Rust), tokio, petgraph, tantivy, clap, thiserror, serde, xxhash-rust, sha2/blake3, tauri v2, testcontainers (rs). MODERATE — rmcp (official Rust MCP SDK; verify current API/stdio-server maturity), pdfium-render (verify maintenance + rendering API), libsql crate for the turso fork (fork API is dev-owned → UNVERIFIED by definition). UNVERIFIED — dgraph-tonic (Rust dgraph gRPC client; maintenance status unknown — may need a thin tonic client generated from dgraph protos), vector-index crate if not backend-native (usearch / hnsw_rs — unverified), Tauri-side graph rendering lib (d3-force / cosmograph / sigma.js — unverified, dev taste).
```

### Open questions

- Båge fork: the parser-ownership + GDD dual-write design (§6/§6.7.6) statically links Båge as a Go library — impossible from Rust. Rewrite Båge in Rust, keep it as a subprocess/IPC sidecar, or fold parsing fully into hylla-rust and park the whole GDD-edit band (§6.7.6/.7, §6.11, mode 3) past v2 MVP?
- Mode-2 shadow-metadata + graph_edit.*/shadow.* tool families (§1.1.3, §3.8, DROP_19/20 scope) were never built in Go: keep as declared v2 contract, or cut from SPEC v2 entirely and reintroduce if GDD returns?
- §1.1.13 rescission scope: turso fork kills the no-SQLite invariant for graph storage — does any residue survive (e.g. 'no ad-hoc SQLite caches outside the Storage trait'), and is DGraph still the REFERENCE backend or does the turso adapter become primary with DGraph as compatibility target?
- Per-spawn N-axis tuple + dynamic schema-stripping (§1.1.7d, §3.1.3, §5.2, §5.7): commit the full open sub-axis registry in v2, or ship a minimal tuple (artifact_allow, kinds_allow/deny, tools_allow, tier) and reserve the rest as named future axes?
- §1.1.11 LSP-required-from-day-one: the Go build produced a useful graph with zero LSP (structural EXTRACTED + INFERRED tiers). Keep LSP as a hard invariant for Tier-A languages in v2, or demote to a precision enhancement behind the confidence_tier model?
- Vector index home: inside the storage backend (DGraph v25 HNSW / turso-fork vector support — capabilities unverified) vs a sidecar index (tantivy + HNSW crate) owned by hylla-search? Affects the Storage trait surface (does the trait carry vector_search()?).
- Config cascade: collapse 7 layers to 4 (L0 defaults / L1 user / L2 project / spawn flags) for v2, or keep the full L0-L6 shape (incl. L4 DGraph mirror + L5 shadow config) as declared contract?
- §1.2.4 summary-policy machinery (token floor, in_code_prose, per_kind, doc_files): keep the full 5-rule system, or reduce to the enrichment_ready ELIGIBILITY policy (decls/files/packages summarizable; anonymous blocks ineligible) that the live run actually needed?
- Tauri FE frontend stack: which JS framework (Solid was the Go-era choice but stil is gone — Solid/Svelte/React?) and which graph-rendering approach for force-directed layout at 7k+ nodes (canvas/WebGL lib vs custom)?
- suggested_next ownership (carried open from investigation-layer doc §7): Hylla-deterministic projection (recommended there) vs agent-derived — v2 debrief contract needs the ruling.
- Rust TUI: does any terminal surface survive (ratatui) or is v2 CLI + Tauri + MCP only? Determines whether a Service-layer-equivalent in-process consumer boundary is spec'd at all.
- §5.9 acceptance bar: is the graphify blind bake-off ('how does hylla entry work?' returns the right nodes) the formal MVP acceptance test, and against which corpus (self-ingest of the Rust repo vs the Go-era artifacts)?

---

## testing-strategy

The Go build's testing discipline was genuinely load-bearing: the real-testcontainers integration tier caught two latent production bugs (DGraph aborted-txn retry, idempotent upserts) that unit tests could not, and the coverage-floor + placeholder-test gate closed real bypass attempts (build-QA falsification R1 C30/C31 are cited in the magefile itself). But roughly half the machinery is Go-shaped scar tissue: ~200 lines of hand-rolled cover.out parsing with a directory-walk misattribution bug class that needed a DROP_5c fix, a 12-target mage shape that exists only for sibling-project parity, hand-maintained CI path filters that now reference three nonexistent paths (internal/cli/*, Justfile, magefiles/*), two `if: false` LLM jobs that have been inert ceremony for weeks, and env-guarded live-Ollama tests that never once ran in CI because nothing sets OLLAMA_* there. The fake policy is right in practice and wrong on paper: SPEC §8.1 has the correct taxonomy (real-data provider behind a port) while CLAUDE.md:186 says "NO fakes whatsoever" and forbids the very `Fake`-named types (FakeStorage, FakeBlobStore) the de-fake sweep deliberately sanctioned. V2 should port the proven substance — pinned dgraph/standalone:v25.3.5 via testcontainers-rs with a shared per-binary container, per-crate coverage floor, path-gated Docker tier — onto standard Rust tooling (nextest + cargo-llvm-cov + xtask), codify the fake taxonomy as a three-class rule proven by a shared storage contract-test suite run against BOTH adapters, and exploit the fact that flyta is embedded: if it runs in-process, the storage contract suite executes on every plain `cargo test`, making the fast tier vastly stronger than Go v1's ever was. One new Rust-specific hazard must be legislated: an env-guarded early-return test reports PASS (not SKIP) in Rust, so the Go `t.Skip` idiom silently converts "never ran" into green — tiers must use `#[ignore]` + nextest profiles instead.

### KEEP

- **Real-infra integration tier against pinned dgraph/standalone:v25.3.5 via testcontainers, ONE shared container per test binary (TestMain pattern), heavy containers serialized** — This tier is the single highest-ROI piece of the whole strategy — it found bugs nothing else could, and the shared-container + serialization choices were learned from real instability
  - evidence: docs/RUST_REWRITE_LESSONS.md:37-42 (aborted-txn retry + idempotent upserts 'latent production bugs caught by real testcontainers integration, not unit tests'); internal/adapters/storage/dgraph/integration_test.go:87-113 (TestMain shared container); magefile.go:673 (`-p 1` serialization: 'v25.3.5 never stabilizes under concurrent multi-container load')
- **Per-package(→per-crate) coverage floor at 70% with the testless-package carve-out AND placeholder-test detection (test files present but zero tests ran = hard fail)** — The placeholder detector closed an actual bypass (build-tag-excluded test files); the carve-out keeps types-only crates from blocking; the floor is SPEC-mandated
  - evidence: magefile.go:505-515 ('hasTests package with zero coverage rows is a placeholder-test bypass... Closes build-QA falsification R1 C31'); magefile.go:62 + SPEC.md:1938 ('Coverage floor: 70% per package')
- **Integration tier OFF the default deterministic gate, opt-in, with the fast gate (fmt+lint+unit+coverage) as the single canonical entry CI runs verbatim** — Deterministic-by-default kept the inner loop fast and CI honest — CI runs literally `mage ci`, the same command devs run; no CI-only script drift
  - evidence: magefile.go:104-118 (CI target), magefile.go:672-681 (Integration 'kept OFF the default `mage check` pipeline'); .github/workflows/ci.yml:119 ('run: mage ci')
- **Path-gated integration job in CI: Docker tier runs only when code/build files changed; docs-only pushes skip it** — The 45-min-budget DGraph tier not running on README pushes is the right economics; the gate condition itself (any *.go|go.mod|magefile|ci.yml) never rotted, unlike the fine-grained LLM filters
  - evidence: .github/workflows/ci.yml:72-77 (broad go_code glob), ci.yml:121-126 ('Runs only when Go/build code changed; docs-only pushes skip it')
- **The SPEC §8.1 fake taxonomy IN SUBSTANCE: real backends for storage semantics, contract-shape fakes as real-data providers only, observation-only recorders at service seams, never a behavior-simulating mock, never a fake LLM** — The de-fake sweep proved this taxonomy workable: 12 behavioral mocks stripped, storage semantics moved to real-DGraph tests, and the lessons doc lists the policy as proven-keep — only the WORDING is broken (see change)
  - evidence: docs/RUST_REWRITE_LESSONS.md:40-42 ('kept unit tests honest'); SPEC.md:1935 (dev decision 2026-06-14 taxonomy); ULTRACODE_STATUS.md:190 (de-fake sweep D1-D3, 'ALL 12 forbidden behavioral mocks stripped')
- **Two-layer guarding on the heavy tier (compile-time selector + env var) and pinned dependency versions in test infra** — The build-tag + HYLLA_INTEGRATION double gate prevented stray invocations from hanging on missing Docker; the container image pin made integration results reproducible
  - evidence: magefile.go:654-657 ('the env var is the second-layer gate'); internal/adapters/storage/dgraph/integration_test.go:99-108 (pinned image request)

### CHANGE

- **Hand-rolled coverage gate (cover.out parser + recursive WalkDir package attribution) → cargo-llvm-cov + cargo-nextest, floor enforced by a small xtask that parses llvm-cov JSON per crate** — The ~200-line parser had a whole misattribution bug class: coverageGate derives the package from the file's parent dir and packagesWithTests walks RECURSIVELY from walkRoot, so a per-package run against a parent dir sweeps in sibling/nested packages whose rows are absent from the single-package cover.out and misreports them as placeholder failures — the DROP_5c fix scoped the walk but the class survives (checkPkg on a dir with tested subpackages still misfires, since `go test ./pkg` is non-recursive while the walk is). Cargo's first-class `-p <crate>` selector plus llvm-cov's structured output kills the class by construction
  - **v2:** `cargo xtask cov` = `cargo llvm-cov nextest --json` → xtask asserts per-crate line coverage ≥ 70% for crates with ≥1 test, and fails any crate with src/ but zero tests listed by `cargo nextest list`. cargo-llvm-cov and nextest are verified, widely-used tools; the exact per-crate JSON schema fields are UNVERIFIED until first spike
  - evidence: magefile.go:157-164 (DROP_5c 5c.1.5 root-cause comment: sibling packages 'reported as placeholder-test failures because their coverage data is absent from the single-package cover.out'); magefile.go:462-466 (pkg = parent dir of file); magefile.go:541-564 (recursive WalkDir vs non-recursive go test target at :149)
- **Tier mechanism: `//go:build integration` + t.Skip env-guards → `#[ignore = "reason"]` attributes + nextest profiles; BAN dynamic env-guard early-returns as a written policy** — Rust has no t.Skip: an env-guarded test that returns early reports PASS, not SKIP — the Go idiom ported naively converts 'never executed' into permanent false-green, which is exactly how the live-Ollama tests already rotted (skipped forever, nobody noticed). #[ignore] makes the tier visible in every test report as 'N ignored'
  - **v2:** Default profile = plain tests; `--profile integration` runs `#[ignore = "docker"]` tests (nextest supports running ignored tests via a run-ignored option — exact flag spelling UNVERIFIED); `--profile live-llm` runs `#[ignore = "ollama"]` tests and xtask FAILS LOUD (not skip) if OLLAMA_BASE_URL is unset when that profile is explicitly requested
  - evidence: internal/adapters/llm/openaicompat/client_integration_test.go:23-26 (t.Skip guard on OLLAMA_BASE_URL); zero OLLAMA_* references in .github/workflows/ci.yml (grep confirmed) — these tests never ran in CI
- **Fake policy wording: reconcile CLAUDE.md's 'NO in-memory mock/fake test doubles whatsoever / type named Fake is FORBIDDEN' with the sanctioned FakeStorage/FakeBlobStore/observation-fakeTxn reality** — The letter contradicts practice: CLAUDE.md:186 forbids Fake-named types while internal/ports/storage_fake.go and blob_fake.go ship Fake-prefixed types the de-fake sweep explicitly blessed, and SPEC §8.1 says service tests MUST wire testcontainers while internal/service/*/... tests stand on FakeStorage. Every future agent re-derives this contradiction and either over-deletes or over-permits
  - **v2:** Single policy with a positive three-class taxonomy and a proof mechanism: (1) REAL backends — all storage/parse/LLM SEMANTICS live in tests against real adapters; (2) `Mem*` contract implementations (rename Fake→Mem) — permitted ONLY if the shared contract suite runs green against both the Mem impl and every real adapter, so faithfulness is proven not asserted; (3) observation-only recorders — preset returns + call capture, zero branching on input. FORBIDDEN: anything whose return value is computed from the input or scripted per-expectation. Service-layer tests may use class-2/3 at seams; the 'MUST wire testcontainers' sentence moves to adapter/contract scope where it's actually true
  - evidence: CLAUDE.md:186 vs internal/ports/storage_fake.go + internal/ports/blob_fake.go:1-7 ('It is NOT a behavioral mock') + ULTRACODE_STATUS.md:190 ('Only allowed residue: observation-only fakeTxn'); SPEC.md:1935 ('service-package tests MUST wire testcontainers-go') vs internal/service/search/search_test.go using FakeStorage
- **mage-only-never-raw-go rule → 'CI-equivalence via `cargo xtask` only; raw cargo permitted for inner loops'** — The Go rule existed because raw `go test` silently dropped race+coverage+vet that mage bundled. In Rust, `cargo test`/`cargo check` don't bypass safety (no race flag to forget; clippy/coverage are separate passes anyway), so a total ban buys nothing and costs friction. What must stay singular is the GATE: one command that is byte-identical locally and in CI
  - **v2:** `xtask` workspace member (matklad pattern, no extra tooling): `cargo xtask ci` = fmt --check + clippy --all-targets -D warnings + nextest default profile + cov floor + cargo-deny advisories (cargo-deny UNVERIFIED as a want, verified as a crate); `cargo xtask check -p <crate>` per-crate gate; `cargo xtask integration`; `cargo xtask live-llm`. CI job runs exactly `cargo xtask ci`
  - evidence: magefile.go:12-15 ('raw go test/go build/go vet is forbidden'); magefile.go:233 (the thing raw go test lost: -race -coverprofile -covermode=atomic); CLAUDE.md:179 vs magefile.go:124-129 also shows the arg-form doc drift (dot-slash vs bare form) that a thinner surface avoids
- **CI change-detection: hand-maintained per-file path lists → broad crate-level globs (or crate-graph derivation)** — The fine-grained LLM path filters rotted into pure fiction: ci.yml still matches Justfile, magefiles/*, internal/cli/fantasy_live_test.go and a dozen internal/cli/* paths — none of which exist in the tree (verified by ls). The broad go_code glob never rotted. Granularity that requires manual maintenance is granularity that lies
  - **v2:** Two filters only: `**.rs|Cargo.toml|Cargo.lock|xtask/**|.github/workflows/**` gates the Docker tier; everything else is always-run xtask ci (it's fast). If finer gating is ever needed, derive touched crates from `cargo metadata` in a script — never a hand-typed file list
  - evidence: .github/workflows/ci.yml:80,86 (stale path lists) vs `ls internal/cli` → 'No such file or directory', no Justfile in repo; contrast ci.yml:74 (broad glob, still accurate)
- **Live-LLM verification: from permanently-skipped env-guarded tests → an explicitly invocable tier that actually executes somewhere on a schedule** — The Ollama tests were written, guarded, and then never executed by any automated system — worse than absent, because they created the impression of coverage. The lessons doc's LLM findings (threshold miscalibration, false cognates) are exactly the kind of drift a periodically-running live tier would surface
  - **v2:** `cargo xtask live-llm` (fails loud without OLLAMA_BASE_URL) + a workflow_dispatch-plus-weekly-cron CI job that provisions Ollama with a small pinned model on the runner (feasibility/cost of model pull on GH-hosted runners is UNVERIFIED — see open question); test bodies assert per-model-config thresholds from config, never constants, per LESSONS §2
  - evidence: internal/adapters/llm/openaicompat/client_integration_test.go:23-26,54-57 (guards) + no OLLAMA_* in ci.yml; docs/RUST_REWRITE_LESSONS.md:60-67 (threshold/model behavior drift is real)

### DROP

- **The `if: false` llm-provider-live / llm-mcp-live CI jobs and their OPENAI_API_KEY secret plumbing** — Inert since the lean rebuild (the note at ci.yml:181-184 admits they 'predate the lean rebuild and assume... stale internal/cli/* paths'; both live steps are `if: false` at ci.yml:187,218). They cost a scheduled needs-edge and reader attention while verifying nothing. V2 policy: a CI job either runs or is deleted — `if: false` placeholders are forbidden; deferred work is an issue, not YAML
- **The canonical 12-target mage shape (Test/TestPkg/TestFunc/Race/RacePkg/Vet/VetPkg/Format/FormatFile/FormatCheck/Tidy + aliases) as a parity contract with sibling projects** — It existed so 'dispatched agents always know the gate name' across tillsyn siblings (magefile.go:5-9, 253-256) — a coordination-substrate artifact, not a testing need. Cargo/nextest provide per-test (`nextest run -E 'test(name)'`), per-crate (`-p`), and format/lint selection natively; v2 needs only the 4 xtask verbs. The Aliases map (magefile.go:39-53) and dual gofumpt/gofmt fallback (magefile.go:222-227) go with it — rustfmt is singular
- **Race-detector-always-on as a test-tier requirement** — Go's `-race` (magefile.go:233) has no Rust equivalent because safe Rust prevents data races at compile time. Do NOT reflexively substitute miri (doesn't support most real I/O, useless for tokio+network tests) or loom (only for hand-written sync primitives, which v2 shouldn't have). If a genuinely unsafe concurrent structure ever appears, add loom for that module only
- **HYLLA_INTEGRATION env var as a second gate layer in its Go form** — It existed to stop stray `go test -tags=integration` from hanging on missing Docker (magefile.go:654-657). In v2 the `#[ignore]` mechanism means stray `cargo test` never touches Docker tests at all; testcontainers-rs fails fast with a clear error when Docker is absent. The two-layer INTENT survives via #[ignore] + explicit profile; the env var itself is redundant
- **The wails/UI mage targets (UiDev/UiBuild) and Playwright-against-Wails discipline in their current form** — FE is decided to be Tauri built from scratch — the entire Wails port-34917 / AssetServer / e2e-headless apparatus (magefile.go:592-638, CLAUDE.md Playwright section) is dead. FE testing for Tauri is a separate subsystem's verdict; noting here only that no mage/xtask target should be ported for it

### V2 design sketch

```
WORKSPACE LAYOUT
```
hylla/                     # cargo workspace
  crates/
    hylla-core/            # domain types (ArtifactRef, Node, Edge, provenance)
    hylla-ports/           # traits only: StoragePort, BlobStore, ChatModel, Embedder
    hylla-storage-dgraph/  # dgraph adapter (dgo-equivalent over gRPC)
    hylla-storage-flyta/   # embedded flyta adapter (hylla-io/flyta)
    hylla-ingest/ hylla-mcp/ hylla-cli/
    hylla-test-support/    # dev-dependency crate: fixtures, container bootstrap, CONTRACT SUITES
  xtask/                   # gate runner (plain bin crate, matklad pattern)
```

TEST TIERS (three, all visible in reports)
1. default (`cargo test` / `cargo nextest run`): unit tests + Mem* contract tests + — if flyta is embeddable in-process — the FULL storage contract suite against flyta. No Docker, no network.
2. integration (`cargo xtask integration` → nextest `--profile integration`, runs `#[ignore = "docker"]` tests): storage contract suite + adapter-specific tests against pinned `dgraph/standalone:v25.3.5` via the `testcontainers` crate (testcontainers-rs — verified crate; a prebuilt DGraph module in `testcontainers-modules` is UNVERIFIED, plan on `GenericImage` + HTTP health wait, mirroring the Go TestMain). Shared container per test binary via `tokio::sync::OnceCell` in hylla-test-support; nextest test-group config caps DGraph-touching tests at concurrency 1 (ports the `-p 1` lesson).
3. live-llm (`cargo xtask live-llm`, `#[ignore = "ollama"]`): real Ollama chat+embed via OpenAI-compatible endpoint; fails loud if OLLAMA_BASE_URL unset when explicitly invoked.

CONTRACT SUITE — the mechanism that gives the turso/flyta backend equivalent proof
```rust
// hylla-test-support
pub async fn storage_contract_suite<S, F, Fut>(mk: F)
where S: StoragePort, F: Fn() -> Fut, Fut: Future<Output = S>
{ /* upsert idempotency (Q2 slug collapse), forward-only versioning,
     cursor-drain-no-silent-cap, containment-gate reads, concurrent-write retry */ }

// hylla-storage-flyta/tests/contract.rs
#[tokio::test] async fn flyta_contract() { storage_contract_suite(mk_flyta).await }   // tier 1 if embedded
// hylla-storage-dgraph/tests/contract.rs
#[tokio::test] #[ignore = "docker"] async fn dgraph_contract() { storage_contract_suite(mk_dgraph).await }
```
The suite MUST encode the two bugs real infra caught in v1 (aborted-txn retry under concurrent writers; idempotent identity-triple upsert) plus the no-silent-limit rule (LESSONS §2) as executable contract clauses — both adapters pass the same clauses or the trait is lying.

TRAIT SHAPE (storage port, illustrating the no-silent-cap rule as a type)
```rust
pub trait StoragePort: Send + Sync {
    fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> impl Future<Output = Result<(), StorageError>> + Send;
    fn query_nodes(&self, q: NodeQuery) -> impl Stream<Item = Result<Node, StorageError>> + Send; // cursor-drained; NodeQuery.limit: Option<NonZeroU32>, truncation reported via a final Truncated marker or a QueryOutcome
}
```
(dyn-dispatch across adapters may force `async_trait` or an enum over the two adapters — enum dispatch is fine for exactly-two backends.)

GATES (xtask verbs — no other verbs)
- `cargo xtask ci`: `cargo fmt --check` → `cargo clippy --all-targets --all-features -D warnings` → `cargo nextest run` → `cargo llvm-cov nextest --json` piped to the floor-checker → zero-test-crate check via `cargo nextest list --message-format json` (a crate with src/ and zero listed tests = fail; ports magefile.go:505-515 placeholder detection). cargo-llvm-cov and cargo-nextest are verified real, maintained tools; exact JSON field names UNVERIFIED until spike.
- `cargo xtask check -p <crate>`: clippy + nextest + cov floor scoped to one crate (`checkPkg` successor; no walk, no misattribution — cargo owns package identity).
- `cargo xtask integration` / `cargo xtask live-llm` as above.
- Coverage floor: 70% LINE coverage per crate, carve-out for test-less crates, recalibrate the number after the first real measurement (llvm-cov line ≠ Go statement coverage).

CI SHAPE (.github/workflows/ci.yml)
- job `ci` (always): rust-toolchain from rust-toolchain.toml, install nextest+llvm-cov (taiki-e/install-action — UNVERIFIED exact action name), run `cargo xtask ci`.
- job `integration` (path-gated: `**.rs|Cargo.*|xtask/**|.github/workflows/**`): `cargo xtask integration` on ubuntu-latest (Docker preinstalled), timeout 45m.
- job `live-llm` (workflow_dispatch + weekly cron only, never per-push): provision Ollama + tiny pinned model, `cargo xtask live-llm`. NO `if: false` anywhere, ever — deferred jobs are deleted and tracked as issues.

FAKE POLICY (single canonical text, lives in SPEC; CLAUDE.md links, never restates)
Class 1 REAL: all storage/parser/LLM semantics tested against real adapters (flyta embedded = tier 1; DGraph container = tier 2; Ollama = tier 3).
Class 2 MEM CONTRACT IMPL (`MemBlobStore`, `MemSlugRegistry` — `Mem` prefix, never `Fake`/`Mock`/`Stub`): full real-contract implementation over memory; permitted ONLY while the shared contract suite passes against it AND all real adapters.
Class 3 RECORDER: preset return values + call capture, zero input-dependent branching; service-seam tests only.
FORBIDDEN: scripted expectations, input-derived responses, fake models. Naming is enforced by a clippy-adjacent xtask grep (deny `Fake|Mock|Stub` identifiers).
```

### Open questions

- Is flyta (hylla-io/flyta) embeddable in-process for cargo test — i.e., can the storage contract suite run against it with no Docker and no server? This single fact decides whether the fast tier carries full storage-semantics proof (huge win) or both adapters live in the container tier.
- Coverage-floor granularity in Rust: per-CRATE 70% is the natural cargo-llvm-cov unit but is much coarser than Go's per-package floor (a big hylla-mcp crate could hide untested modules). Accept crate granularity, split crates finer to compensate, or invest in per-file floor parsing?
- Live-LLM CI reality: weekly cron with Ollama + a small model pulled on a GitHub-hosted runner (multi-GB pull each run, slow), a self-hosted runner with Ollama resident, or local-only (`cargo xtask live-llm` run by the dev before LLM-seam merges)? Cost/infrastructure call only you can make.
- How hard should the raw-cargo rule be? Proposed: 'merge gate = cargo xtask ci only; raw cargo free for inner loops.' If you want the old mage-style total ban for agent discipline reasons (agents forgetting clippy/coverage), say so — it changes the persona/CLAUDE.md text, not the xtask design.
- Should the 70% number itself carry over, or be re-baselined after the first llvm-cov measurement? Line coverage and Go statement coverage are not numerically comparable; blindly keeping 70 may be either toothless or punishing.
- The v1 falsification-QA rule 'every real CLI subcommand must have a co-located test with ≥1 TestX' — port as-is (the zero-test-crate check covers crates, not binaries' subcommands), or is per-subcommand test enforcement retired along with the cascade QA machinery?

---

## ops-devcontainer

The v1 devcontainer bind-mounts the entire parent Code/hylla tree at the same macOS path (devcontainer.json:13-14) to preserve bare-repo worktree linkage, the @hylla/stil file: dep, the ta sibling, and absolute paths in .mcp.json — and that single decision is the root cause of every infra fight logged in RUST_REWRITE_LESSONS.md §2: EDEADLK/EAGAIN(-35) on git reflog/index writes, pnpm state checks, and vite/rollup dep-optimizer chunk writes, all worked around with a fragile tmpfs symlink dance in e2e-headless.sh plus reflog-disabled commits and retry loops. DGraph was OOM-killed (exit 137) once because it runs inside docker-in-docker with zero configured memory limits (no mem_limit anywhere in magefile.go or devcontainer config). The pieces that genuinely earned their keep are: the pinned shared DGraph container with a named persistent volume, the Ollama-on-host convention (host.docker.internal:11434/v1 via env, per-model thresholds in config, never hardcoded), the pinned non-default dev port to avoid Wails-app collisions, the Xvfb+webkit2gtk headless harness concept, the PW_NO_WEBSERVER escape hatch + --no-sandbox Chromium flags, and the path-filtered unit/integration CI split with a real pinned dgraph/standalone:v25.3.5. For hylla-rs the fix is by construction, not mitigation: every write-heavy artifact (cargo target, cargo registry, node_modules/pnpm store, vite cache/outDir) moves onto named Docker volumes via env and config — never symlink hacks — and the v1 rationale for the whole-parent mount largely evaporates (stil is dropped, bage is now a Rust crate consumable as a git/registry dep). The biggest unsettled fork is whether Rust/Tauri dev should live primarily on the macOS host (native Tauri needs macOS for the real WKWebView app anyway) with the devcontainer demoted to Linux-CI-parity and agent sandboxing, or stay container-first with a clone-in-volume source tree.

### KEEP

- **Pinned, shared, long-lived DGraph container with a named persistent volume (hylla-dgraph / hylla-dgraph-data), managed by a product CLI command** — Data persisted across the whole dogfood campaign; 'docker start hylla-dgraph' restart recipe was the one piece of infra that never fought back; the `hylla dgraph start/stop/destroy --name` managed-instance pattern ports cleanly to the Rust CLI
  - evidence: docs/RUST_REWRITE_LESSONS.md:171 (stack recipe), docs/README_NOTES.md:71-97 (managed instance model, container/volume naming)
- **Ollama endpoint convention: server on the Mac host, reached from containers at http://host.docker.internal:11434/v1, injected via env (HYLLA_EMBED_BASE_URL), model + threshold as per-model config, never hardcoded** — Worked live for the qwen3-embedding:8b judge run; keeps GPU/models on the host where they perform; env-injection means the same binary runs host-side (localhost:11434) and container-side unchanged
  - evidence: .mcp.json hylla server env block (HYLLA_EMBED_BASE_URL=http://host.docker.internal:11434/v1, HYLLA_EMBED_MODEL, HYLLA_EMBED_THRESHOLD=0.60); RUST_REWRITE_LESSONS.md:139-140
- **Pinned NON-default dev-server port for the desktop app's dev harness** — Wails factory default 34115 collided with the dev's other Wails app; pinning 34917 let both coexist — the identical collision exists for Vite's default 5173 with any other Vite project, so hylla-rs should pin its own port
  - evidence: ui/frontend/playwright.config.ts:13-16
- **Containerized-browser hardening: --no-sandbox --disable-dev-shm-usage launch flags + a PW_NO_WEBSERVER-style escape hatch to reuse an out-of-band server** — Required for Chromium in an unprivileged devcontainer/CI; the escape hatch is what let the container run Playwright against the Xvfb-hosted live app when the default webServer command couldn't build in-container
  - evidence: ui/frontend/playwright.config.ts:27-31,39-45
- **Xvfb + WebKitGTK headless harness concept for driving the REAL desktop IPC surface in a Linux container** — Proven working (e2e-headless.sh header: 'Proven to work in the hylla devcontainer'); transfers directly to Tauri, which also uses webkit2gtk on Linux — tauri-driver/WebKitWebDriver under Xvfb is the v2 analog. The core lesson 'binding-less pages produce false-PASS empty-state' applies verbatim to Tauri mockIPC drift
  - evidence: ui/frontend/scripts/e2e-headless.sh:1-18,51-58; playwright.config.ts:3-11
- **CI shape: path-filtered change detection, fast deterministic unit lane, separate opt-in integration lane against real pinned dgraph/standalone:v25.3.5, ubuntu-latest runners** — Kept CI cheap while preserving the real-testcontainers-only policy that caught the aborted-txn and idempotent-upsert production bugs
  - evidence: .github/workflows/ci.yml:74-86 (path filters), :119 (mage ci), :150-153 (integration lane, pinned dgraph image); RUST_REWRITE_LESSONS.md:37-44
- **Best-effort WARN-don't-abort provisioning script style with an explicit verify block at the end** — post-create.sh always brought the container up even when one tool failed, and the verify block ('ta OK / hylla MISSING') made partial failure visible instead of silent
  - evidence: .devcontainer/post-create.sh:2-4,50-58
- **macOS visual smoke as an explicit separate host phase (container WebKitGTK ≠ WKWebView)** — Layered-defense caveat already institutionalized; identical for Tauri (WRY uses WKWebView on macOS, WebKitGTK on Linux)
  - evidence: .devcontainer/post-create.sh:14,44 (WARN text codifies it); CLAUDE.md Playwright section caveat

### CHANGE

- **Write-heavy build state on the bind mount → move ALL of it to named Docker volumes / container-local FS by configuration, not symlink hacks** — The -35/EDEADLK class hit exactly the write-hot paths (vite dep-optimizer, dist/ chunk writes, pnpm state, git index/reflog); v1's fix was a per-script tmpfs symlink dance with a copy-back step for go:embed — fragile and Wails-specific
  - **v2:** containerEnv: CARGO_TARGET_DIR=/build/target and CARGO_HOME on named volumes (cargo target dirs are multi-GB — use a volume, NOT tmpfs); pnpm store-dir on a volume + a dedicated volume mount over ui/node_modules; Vite build.outDir + cacheDir pointed at /build/ui via vite config so nothing hot ever touches the mount; go:embed copy-back disappears (Tauri bundles from the configured dist path, no embed-of-symlink constraint)
  - evidence: ui/frontend/scripts/e2e-headless.sh:39-49 (the dance being replaced); RUST_REWRITE_LESSONS.md:90-93
- **Whole-parent same-path bind mount → mount only what v2 actually needs** — The four stated justifications (devcontainer.json:12) mostly evaporate in v2: @hylla/stil is DROPPED (dev decision), bage is now a Rust crate consumed as a git/registry dependency ('no FFI, no sidecar' — RUST_REWRITE_LESSONS.md:147-150), and ta/cascade ceremony is retired; only bare-repo worktree linkage remains, and only if the worktree layout itself survives
  - **v2:** Either (a) mount just the hylla repo root (bare + worktrees) if host-side editing stays primary, with all build state volumed off per the previous item, or (b) clone-in-volume: source lives on a container volume, eliminating the EDEADLK class entirely at the cost of host-tool access — dev must pick (open question)
  - evidence: .devcontainer/devcontainer.json:12-14
- **DGraph with no memory limit inside DinD → explicit resource caps + documented Docker Desktop VM budget** — DGraph was OOM-killed (exit 137) because it competed unbounded with Go builds, webkit CGO links, and Chromium inside one VM allocation; grep found zero memory config in magefile.go or devcontainer files
  - **v2:** Run the long-lived dev DGraph with an explicit cap (e.g. docker run --memory=4g, or mem_limit in a compose-based devcontainer where DGraph is a sibling service, not ad-hoc DinD); document a minimum Docker Desktop VM budget (12-16GB recommended: rustc peaks + DGraph + WebKitGTK builds + Chromium); keep testcontainers-driven ephemeral DGraph for tests separate from the dev instance
  - evidence: RUST_REWRITE_LESSONS.md:93 (OOM-kill); .devcontainer/devcontainer.json:8 (docker-in-docker feature); empty grep for memory limits in magefile.go
- **Provisioning: ad-hoc go-install chain → Rust-first devcontainer features + Tauri Linux deps** — post-create.sh is Go/Wails-shaped (mage, wails CLI pin, webkit2gtk for Wails); v2 needs the Rust toolchain and Tauri's Linux dependency set instead
  - **v2:** features: ghcr.io/devcontainers/features/rust:1 + node:1 (FE tooling) + docker-in-docker (testcontainers) + github-cli; apt: build-essential pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev librsvg2-dev patchelf xvfb (standard Tauri v2 Linux list — exact package set UNVERIFIED against current Tauri v2 docs, re-check at scaffold time); post-create keeps the WARN+verify style; drop go/python features unless graphify tooling is retained
  - evidence: .devcontainer/post-create.sh:10-20 (current Go/Wails-specific provisioning)
- **Headless UI test harness: Xvfb+wails-devserver+Playwright → three-tier Tauri strategy** — The Wails AssetServer trick (real IPC bindings over a devserver WebSocket) has no direct Tauri equivalent; Tauri offers official IPC mocking and a WebDriver path instead, and the v1 lesson that binding-less pages false-PASS must be preserved as a hard gate
  - **v2:** Tier 1: vitest + @tauri-apps/api/mocks mockIPC (fast, no display); Tier 2: Playwright against vite dev with a fixture-backed IPC shim (structural checks in-container, --no-sandbox flags kept); Tier 3 (the gate): tauri-driver + WebKitWebDriver under Xvfb on Linux exercising REAL invoke() IPC — tauri-driver supports Linux/Windows, not macOS (UNVERIFIED for current Tauri v2 maturity — verify before committing to it as the CI gate); macOS visual smoke stays a host phase
  - evidence: ui/frontend/scripts/e2e-headless.sh (the harness being replaced); playwright.config.ts:3-11 (false-PASS lesson)
- **Ollama reachability: hardcoded-per-file host.docker.internal → one environment-derived convention with a compose extra_hosts fallback** — v1 got this right by env injection but only for the Mac-Docker-Desktop case; Linux hosts and CI have no host.docker.internal unless mapped
  - **v2:** Single rule: HYLLA_EMBED_BASE_URL is always explicit config/env; defaults documented as http://localhost:11434/v1 (host) and http://host.docker.internal:11434/v1 (container), with extra_hosts: ['host.docker.internal:host-gateway'] in the compose/devcontainer runArgs so the same URL works on Linux; CI integration lane either maps a runner-hosted Ollama the same way or skips embed-dependent tests via a capability flag
  - evidence: .mcp.json (HYLLA_EMBED_BASE_URL); RUST_REWRITE_LESSONS.md:139-140
- **CI toolchain lanes: mage ci / mage integration → cargo-native lanes with caching** — Same proven shape (path filters, unit vs opt-in integration, real pinned DGraph), different toolchain
  - **v2:** Jobs: lint (cargo fmt --check + clippy -D warnings), test (cargo nextest, unit), integration (opt-in/label-gated, testcontainers-rs spinning dgraph/standalone:v25.3.5 — same pin discipline), fe (pnpm vitest + tier-2 Playwright), tauri-build matrix (ubuntu + macos-14) via tauri-apps/tauri-action for release artifacts; rust cache via Swatinem/rust-cache (widely used; version UNVERIFIED)
  - evidence: .github/workflows/ci.yml:97-153 (current lane structure being ported)

### DROP

- **The tmpfs symlink dance in e2e-headless.sh (.astro/dist → /tmp symlinks + copy-back into a real dist dir for go:embed)** — Pure mitigation for (a) rollup writing through the macOS bind mount and (b) go:embed's inability to embed a symlink; v2 eliminates (a) by putting build outputs on volumes via vite config and (b) doesn't exist without go:embed (e2e-headless.sh:39-49)
- **Reflog-disabled commits and generic retry loops as standing practice** — Symptom management for the EDEADLK/EAGAIN(-35) class (RUST_REWRITE_LESSONS.md:93); v2 removes the cause (git either on host or on a volume-cloned tree) — carrying the workaround forward would mask regressions of the real fix
- **Wails-specific harness machinery: wails CLI install pin, -tags webkit2_41 build-tag logic, mage uiDev, the 34917 AssetServer/WebSocket-IPC bridge, PW_NO_WEBSERVER's specific wails-can't-build-in-container rationale** — Wails is gone with the Go build (post-create.sh:19-20, e2e-headless.sh:56-58, playwright.config.ts:39-48); only the abstract conventions survive (pinned port, escape hatch, headless-real-IPC gate) and those are captured under KEEP/CHANGE
- **Go 1.26 / Python 3.12 devcontainer features + mage/ta/hylla-go/graphify provisioning as core container contents** — Full-Rust decision; post-create.sh:16-37 provisions a toolchain the v2 repo won't have. Python/uv/graphify only returns if the dev keeps graphify as an agent tool during the rewrite (open question-adjacent, but default drop)
- **@hylla/stil sibling-mount resolution as a devcontainer requirement** — stil is explicitly dropped by dev decision (RUST_REWRITE_LESSONS.md:156-159); one of the four stated justifications for the whole-parent bind mount (devcontainer.json:12) disappears with it

### V2 design sketch

```
## hylla-rs dev-env architecture

**Principle: nothing write-hot ever touches the macOS bind mount.** Volumes by configuration, not symlinks.

### .devcontainer/ (compose-based)
```
.devcontainer/
  devcontainer.json      # service: dev, workspaceFolder on the (narrowed) mount
  docker-compose.yml     # services: dev, dgraph
  post-create.sh         # WARN+verify style, kept
```
docker-compose.yml sketch:
```yaml
services:
  dev:
    image: mcr.microsoft.com/devcontainers/base:bookworm
    volumes:
      - <hylla repo root only>:/workspaces/hylla        # or a named volume (clone-in-volume) — open question 1
      - hylla-cargo-home:/usr/local/cargo               # registry + git caches
      - hylla-build:/build                              # CARGO_TARGET_DIR + vite out/cache
      - hylla-node-modules:/workspaces/hylla/ui/node_modules
    environment:
      CARGO_TARGET_DIR: /build/target
      HYLLA_DGRAPH_ENDPOINT: dgraph:9080
      HYLLA_EMBED_BASE_URL: http://host.docker.internal:11434/v1
    extra_hosts: ["host.docker.internal:host-gateway"]   # Linux parity
    mem_limit: 10g
  dgraph:
    image: dgraph/standalone:v25.3.5
    mem_limit: 4g
    volumes: [hylla-dgraph-data:/dgraph]
    ports: ["9080:9080", "8080:8080"]
```
devcontainer.json features: rust:1, node:1, docker-in-docker:2 (testcontainers only — the dev DGraph is the compose sibling, so test containers can't OOM it), github-cli:1. apt in post-create: build-essential pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev librsvg2-dev patchelf xvfb (Tauri v2 Linux dep list — re-verify exact packages at scaffold time). Host guidance: Docker Desktop VM >= 12-16 GB.

### Vite/Tauri config (out-of-tree builds, replaces the symlink dance)
- vite.config.ts: `cacheDir: process.env.HYLLA_UI_CACHE ?? 'node_modules/.vite'`, `build.outDir: process.env.HYLLA_UI_DIST ?? 'dist'` → container sets both under /build/ui.
- tauri.conf.json `frontendDist` points at the same env-derived path.
- Pin a hylla-specific vite dev port (e.g. 34918) — same collision-avoidance convention as Wails 34917.

### Testing tiers (Rust/Tauri analog of the proven harness)
1. **vitest + @tauri-apps/api/mocks (mockIPC)** — fast unit/component, no display.
2. **Playwright vs `vite dev` + fixture-backed IPC shim** — in-container structural checks; keep `--no-sandbox --disable-dev-shm-usage` and a `PW_NO_WEBSERVER`-style reuse flag.
3. **Real-IPC gate: tauri-driver + WebKitWebDriver under Xvfb (Linux)** — the v2 answer to 'binding-less pages false-PASS'; UNVERIFIED maturity for Tauri v2, verify before making it the hard CI gate; if immature, fall back to a debug-build Tauri app under Xvfb with a WebSocket devtools bridge.
4. **macOS visual smoke on host** — WKWebView ≠ WebKitGTK, unchanged caveat.

### Rust-side crates (test/infra)
- `testcontainers` (testcontainers-rs) with `GenericImage("dgraph/standalone", "v25.3.5")` for the integration lane — crate exists and is standard; no dgraph-specific module expected (UNVERIFIED), GenericImage suffices.
- `cargo-nextest` as the CI test runner. `sccache` optional if cold-build times hurt (UNVERIFIED need).

### CI (.github/workflows/ci.yml, same proven shape)
- detect-changes job with path filters (port of ci.yml:74-86).
- lint: `cargo fmt --check` + `cargo clippy --all-targets -D warnings`.
- test: `cargo nextest run` (unit; no Docker needed).
- integration: label/opt-in gated; testcontainers-rs + pinned dgraph/standalone:v25.3.5; embed-dependent tests behind a capability flag (skip unless an Ollama endpoint env is provided).
- fe: pnpm vitest + tier-2 Playwright; tier-3 tauri-driver job on ubuntu under xvfb-run.
- build matrix: ubuntu-latest + macos-14 `cargo tauri build`; releases via tauri-apps/tauri-action (widely used; re-verify current version). Rust caching via Swatinem/rust-cache.

### Env conventions (single table, injected never hardcoded)
| var | host default | container default |
|---|---|---|
| HYLLA_DGRAPH_ENDPOINT | localhost:9080 | dgraph:9080 |
| HYLLA_EMBED_BASE_URL | http://localhost:11434/v1 | http://host.docker.internal:11434/v1 |
| CARGO_TARGET_DIR | (unset) | /build/target |
Per-model thresholds stay in config (RUST_REWRITE_LESSONS.md:66-67), never constants.

### DGraph ops
Port the `hylla dgraph start/stop/destroy --name` managed-instance CLI (README_NOTES.md:71-97) to the Rust CLI, adding `--memory` with a 4g default so the OOM-137 class is impossible by default.
```

### Open questions

- Source-tree placement for hylla-rs: keep a (narrowed) macOS bind mount so host editors/git work directly, or clone-in-volume to eliminate the EDEADLK/EAGAIN(-35) class entirely at the cost of host-tool access? With stil dropped and bage now a Rust crate, does anything still require the whole-parent same-path mount, and does the bare-root + worktree layout itself survive into the rewrite?
- Primary dev locus: is day-to-day Rust/Tauri development on the macOS host (native WKWebView app, zero mount pathology, Ollama at localhost) with the devcontainer demoted to Linux-CI-parity + sandboxed-agent runs — or does the container stay the primary dev seat as in v1?
- bage consumption mechanism: git dependency, path dependency to a sibling checkout (which resurrects the sibling-mount question), or a published registry crate?
- Docker daemon strategy: keep docker-in-docker (contained blast radius, but nested memory pressure caused the OOM) vs docker-outside-of-docker sharing the host daemon (containers survive rebuilds, better memory accounting, but agents can touch host containers)? And what total Docker Desktop VM memory budget is the dev willing to allocate (12-16 GB recommended)?
- Does CI's integration lane get a real Ollama endpoint (runner-hosted, small embed model) so embedding-dependent tests run in CI, or do those remain host-only/opt-in behind a capability flag?
- Is graphify (python/uv tooling) retained as the agents' code-understanding tool during the rewrite, keeping the python feature + uv in the devcontainer, or does hylla-rs dogfood itself early enough to drop it?
- If tauri-driver proves immature for Tauri v2 on the CI runner, is a fixture-backed IPC shim (tier 2) acceptable as the temporary gate, given the v1 lesson that binding-less surfaces produce false-PASS empty-states?
