# DROP_7 — StoragePort Interface

**State:** building
**Blocked by:** DROP_6.5 (closed 2026-05-18) — structural collapse established the clean module root (`github.com/evanmschultz/hylla`) that StoragePort imports from.
**Paths (expected):** `SPEC.md`, `internal/ports/storage.go`, `internal/ports/storage_fake.go`, `internal/ports/storage_test.go`
**Packages (expected):** `internal/ports` (`github.com/evanmschultz/hylla/internal/ports`)
**PLAN.md ref:** `PLAN.md` → `DROP_7_STORAGE_PORT` row (not yet in index — orchestrator adds at planning close)
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-19
**Closed:** —

## Scope

DROP_7 introduces the `StoragePort` interface into `internal/ports/` — the hexagonal boundary between Hylla's service layer and any storage backend. Per SPEC §11.10 and POLYGLOT XII.2, DROP_7 is **interface declaration only**: no concrete adapter ships here. The DGraph adapter lands in DROP_11. This drop sets the contract that DROP_11 implements, following the established flat-structure convention (DROP_5c CE-2): `storage.go` + `storage_fake.go` — NOT a `storage/` subdirectory. All new file symbols are new and not yet in the tree.

**SPEC pre-commit status (RESOLVED — Option A, droplet 7.0):** Droplet 7.0 authors SPEC §2.10 "Rebuild StoragePort specification" before builders proceed on 7.1. This mirrors the Logger precedent (SPEC §2.9 pre-committed in DROP_5b; DROP_6 built against it). Droplets 7.1 and 7.2 implement against §2.10 verbatim. See Notes.

## Planner

### Droplet 7.0 — Author SPEC §2.10 "Rebuild StoragePort specification"

- **State:** done
- **Paths:** `SPEC.md`
- **Packages:** N/A (markdown-only — no Go package touched)
- **Blocked by:** —
- **Mage gate:** none (markdown-only droplet; repo-wide `mage check` runs at DROP_7 close per Phase 6)
- **Acceptance:**
  - A7.0.1: `rg -n "^### 2\.10 " SPEC.md` returns exactly 1 match — the new §2.10 section exists.
  - A7.0.2: §2.10 names exactly 9 methods on `StoragePort`: `UpsertArtifact`, `DeleteArtifact`, `WriteNode`, `WriteNodes`, `WriteEdge`, `WriteEdges`, `ReadNode`, `QueryNodes`, `Close`.
  - A7.0.3: §2.10 references `internal/ports/storage.go` as port file and `internal/adapters/storage/dgraph/` as default adapter location (new; not yet in tree — both are DROP_7 and DROP_11 landing sites respectively). NO `StorageConfig` struct at port level — adapter constructors own their own config types.
  - A7.0.4: SPEC §2.6, §2.7, §2.8, §2.9 are untouched — §2.10 is inserted AFTER §2.9's content and BEFORE the `---` separator that precedes §3.
  - A7.0.5: SPEC §11.10 DROP_7 entry updated to reference §2.10 (mirrors how the DROP_6 entry references §2.9: "4. **DROP_6**: `Logger` port (slog-backed; §2.9 + §1.1.19)." — the DROP_7 entry should analogously include `§2.10`).
  - A7.0.6: `git diff --stat` after authoring shows zero `.go` files touched — markdown-only.

**Scope for §2.10 content (builder reference; mirrors §2.9 structure):**

§2.10 is a new subsection `### 2.10 Rebuild StoragePort specification` inserted after §2.9's closing content (after the `Cross-reference:` line, before the `---` separator before §3). It must cover:

1. **Port interface shape** — method names + signatures for the 9-method set:
   - `UpsertArtifact(ctx context.Context, ref core.ArtifactRef, meta ArtifactMeta) error` — artifact lifecycle; grounded in §3.1.1.
   - `DeleteArtifact(ctx context.Context, ref core.ArtifactRef) error` — artifact lifecycle; forward-only ingest per §3.1.13 does not prevent delete.
   - `WriteNode(ctx context.Context, node Node) error` — structural ingest (single-node path); concurrent-by-construction per §1.1.17.
   - `WriteNodes(ctx context.Context, nodes []Node) error` — batch write; concurrent-batchable per §1.1.17 (d). Adapter MAY fan-out to parallel DGraph mutations; serializing when batching is safe is a violation of §1.1.17 (d). Atomic semantic: validate every `Node` first via `Core.Validate()`; if ANY fails validation, write zero (no partial-success). After validation passes, concurrent fan-out across the batch is allowed per §1.1.17 (d). Partial-success is silent precedence — fail-loud.
   - `WriteEdge(ctx context.Context, edge Edge) error` — edge write (single); grounded in §4.1 edge contract.
   - `WriteEdges(ctx context.Context, edges []Edge) error` — batch edge write; concurrent-batchable per §1.1.17 (d); same serialization constraint as `WriteNodes`. Atomic semantic: validate every `Edge` first (equivalent to `Core.Validate()` for Node); if ANY fails validation, write zero (no partial-success). After validation passes, concurrent fan-out across the batch is allowed per §1.1.17 (d). Partial-success is silent precedence — fail-loud.
   - `ReadNode(ctx context.Context, ref core.ArtifactRef, id string) (Node, error)` — graph read; version-pinned default to current (`version_end IS NULL`) per §3.1.2. Returns `ErrArtifactNotFound` when absent — never nil without error.
   - `QueryNodes(ctx context.Context, q NodeQuery) ([]Node, error)` — scoped query by artifact_ref + kind + limit + cursor; grounded in §1.1.16 + §4.7.
   - `Close() error` — lifecycle; adapter cleanup.

2. **DTO types** referenced in the interface (placement in `internal/ports/storage.go`; flat-structure convention per DROP_5c CE-2):
   - `NodeCore` — universal predicates common to all node kinds (`ArtifactRef core.ArtifactRef`, `Version core.Version`, `Kind string`, plus §4.1 node-level predicates). Carries `Version core.Version` as part of node identity per §3.1.2 + §3.1.13 — every write commits a `version_start`. New; not yet in tree.
     - `Version core.Version` is caller-supplied: the caller commits to a specific `version_start` when writing; the port-implementation validates against §3.1.13 forward-only (rejects writes that rewind the `(ArtifactID, Branch, id)` triple to an earlier version) and returns an explicit error on rewind. Storage-assigning would conflict with §3.1.2 immutability — versions are part of identity, not metadata.
     - `NodeCore.Validate() error` method on the struct: validates `Kind` prefix matches the set extension-pointer on the enclosing `Node` (e.g. `Kind = "code.Block"` requires `CodeExt != nil` and other Exts nil). All port implementations MUST call `Validate()` before any write op. Validation failure returns an explicit error — never silently coerce.
   - `CodeNodeExt` — per-language-extension fields for `code.*` nodes (per §4.2.2 code-block decomposition pattern). Populated when `Core.Kind` starts with `"code."`; nil otherwise. New; not yet in tree.
   - `DocNodeExt` — per-kind extension fields for `doc.*` nodes (§4.2.1). Populated when `Core.Kind` starts with `"doc."`; nil otherwise. New; not yet in tree.
   - `ConceptNodeExt` — per-kind extension fields for `concept.*` nodes (§4.2.1). Populated when `Core.Kind` starts with `"concept."`; nil otherwise. New; not yet in tree.
   - `PaperNodeExt` — per-kind extension fields for `paper.*` nodes (§4.2.1). Populated when `Core.Kind` starts with `"paper."`; nil otherwise. New; not yet in tree.
   - `Node` — composition struct: `Core NodeCore` plus four optional extension-pointer fields (`CodeExt *CodeNodeExt`, `DocExt *DocNodeExt`, `ConceptExt *ConceptNodeExt`, `PaperExt *PaperNodeExt`). Mirrors §4.2.2's core + per-language extension pattern. Extension-pointer-set MUST match `Core.Kind` prefix; mismatch is an explicit error at boundary (per [[fail-loud-always]]). New; not yet in tree.
   - `Edge` — language-neutral graph edge DTO carrying `Version core.Version` as part of edge identity per §3.1.2 (source id, target id, relation_kind, algo_provenance, algo_confidence, algo_metadata, version window). Builder derives from SPEC §4.1 edge-level fields. New; not yet in tree.
     - `Version core.Version` is caller-supplied: same semantics as `NodeCore.Version` — the caller commits the `version_start`; the port-implementation enforces §3.1.13 forward-only and rejects rewinding writes with an explicit error. Storage-assigning would conflict with §3.1.2 immutability — versions are part of edge identity.
   - `ArtifactMeta` — metadata attached to an artifact at storage time. Builder derives from SPEC §3.1.1 + current-tree `core.ArtifactMetadata` reference shape. New; not yet in tree.
   - `NodeQuery` — query input for `QueryNodes` with committed minimum field set: `NodeQuery{ArtifactRef core.ArtifactRef, Kind string, Limit int, Cursor string}`. Grounded in §1.1.16 + §4.7. Future filters extend via sub-fields without breaking the interface. New; not yet in tree.
     - Future extension `AsOfVersion *core.Version` (historical-snapshot queries) is forward-compatible via non-breaking sub-field add per §1.1.16 + §4.7; NOT committed in DROP_7 minimum field set; nil default (= current state, `version_end IS NULL`) preserves today's behavior. Acknowledged here so callers know the capability is on the roadmap; explicit deferral routes [[fail-loud-always]]-style — the gap is intentional, not silent.

3. **NO `StorageConfig` at port level** — adapter constructors carry their own concrete configuration. Putting DGraph-specific fields (address, schema path) into a port-level struct couples `internal/ports/` to DGraph — the exact §3.2.2 hexagonal anti-pattern. Logger's `LoggerConfig` does not transfer as precedent: its fields (Level/Output/AddSource/Component) are stdlib-generic; storage has no equivalent generic cross-adapter config surface. Adapter constructor signature (including config type) is deferred to DROP_11's planner — DROP_7 commits ONLY the port file location (`internal/ports/storage.go`) and the future adapter package path (`internal/adapters/storage/dgraph/`). The constructor's concrete shape is DROP_11's planner's call.

4. **Adapter locations (planted as future drop landing sites; new, not yet in tree):**
   - Default DGraph adapter: `internal/adapters/storage/dgraph/` — DROP_11 landing site per §11.10 POLYGLOT XII.2.
   - In-memory test adapter (if applicable): `internal/adapters/storage/memory/` — future drop landing site (separate from `FakeStorage` in `internal/ports/`; the in-memory adapter provides a richer implementation for integration tests without testcontainers).

5. **Cross-reference note** (mirrors §2.9's closing cross-ref): "Note: StoragePort SPEC text pre-committed in DROP_7; first implementation lands in DROP_11 (DGraph adapter) per POLYGLOT XII.2."

6. **Fail-loud invariants** to document in §2.10:
   - Any `WriteNode`/`WriteNodes` that attempts to write a node of a kind outside the caller's scope MUST return a structured error (per §1.1.16 write-op symmetric filtering). Same for `WriteEdge`/`WriteEdges`.
   - Forward-only ingest (§3.1.13): if `WriteNode`/`WriteNodes` detects an earlier version being re-written for the same `(ArtifactID, Branch, id)`, it MUST return a structured error. The adapter enforces; the interface enables by returning `error` on all write methods.
   - `Node.Core.Kind` prefix must match the set extension pointer: e.g. `Core.Kind = "code.Block"` requires `CodeExt != nil` and `DocExt == ConceptExt == PaperExt == nil`. The single canonical validation venue is `NodeCore.Validate() error` — both `FakeStorage` AND the future DGraph adapter MUST call `Validate()` before any write operation. Validation failure fails-loud at the port-implementation boundary with an explicit error — never silently ignore the inconsistency.
   - Missing artifact lookup MUST return `ErrArtifactNotFound`, never `nil, nil` (per [[fail-loud-always]]).
   - `WriteNodes` / `WriteEdges` MUST be all-or-nothing on validation failure: validate every item first via `Core.Validate()` (or Edge equivalent); if any fails, write zero. After validation passes, concurrent fan-out across the batch is allowed per §1.1.17 (d). Partial-success is silent precedence per [[fail-loud-always]].
   - `WriteNodes`/`WriteEdges` implementations MUST NOT serialize writes when concurrent fan-out is safe — §1.1.17 (d) falsifiable invariant.

7. **LLM-call-ledger deferral note**: "LLM-call-ledger persistence (current-tree `LLMCallLedgerWriter`) is deferred to a separate future `LLMLedgerPort`; it is NOT part of `StoragePort` scope."

### Droplet 7.1 — `StoragePort` interface + storage DTOs

- **State:** todo
- **Paths:** `internal/ports/storage.go`
- **Packages:** `github.com/evanmschultz/hylla/internal/ports`
- **Blocked by:** 7.0 (§2.10 must be authored before builder implements against it)
- **Acceptance:**
  - A1: `internal/ports/storage.go` exists and declares a `StoragePort` interface (new; not yet in tree) in `package ports`.
  - A2: The interface imports `context` and `github.com/evanmschultz/hylla/internal/core` for `core.ArtifactRef` — `ArtifactRef` is NOT redefined here; it lives in `internal/core/artifact_ref.go` (verified: committed, DROP_3).
  - A3: Storage-specific DTO types (`NodeCore`, `CodeNodeExt`, `DocNodeExt`, `ConceptNodeExt`, `PaperNodeExt`, `Node`, `Edge`, `ArtifactMeta`, `NodeQuery`) are declared in `storage.go` (new; not yet in tree). These are distinct from parser/LSP DTOs in `types.go`.
  - A4: Every exported symbol carries a Godoc comment citing SPEC §2.10 as the authoritative shape source (supporting refs: §3.1.1 ArtifactRef, §4.7 storage shape, §1.1.5 hexagonal).
  - A5: All `StoragePort` methods accept `ctx context.Context` as first parameter (concurrent-by-construction per §1.1.17).
  - A6: `mage checkPkg github.com/evanmschultz/hylla/internal/ports` passes with no build errors and ≥70% coverage floor met (note: coverage is measured package-wide including existing tests — this droplet alone has no test file; the floor is met by the package total after droplet 7.2 completes).
  - A7: `mage fix` produces no diff (gofumpt-clean).
  - A8: No import of any adapter package (`internal/adapters/*`) from `internal/ports` — hexagonal invariant §1.1.5.
  - A9: The `StoragePort` method set matches SPEC §2.10 verbatim. If the builder refined the method set while authoring §2.10 (droplet 7.0), this droplet implements the §2.10-committed shape — not the planner's pre-SPEC pseudocode.

**Interface design — SPEC §2.10 is the authoritative source (builder must read §2.10 before authoring):**

Droplet 7.0 pre-commits SPEC §2.10 "Rebuild StoragePort specification," which is the canonical interface shape. This droplet (7.1) implements §2.10 verbatim. The builder does NOT re-derive the method set independently; the builder reads §2.10 and implements what it specifies.

The current-tree `StoragePort` at `main/internal/ports/storage.go` has 38 methods covering structural writes, enrichment writes, LLM ledger, branching, and artifact lifecycle. The rebuild is clean-slate per SPEC §3 — the builder does NOT copy the 38-method surface. The rebuild's minimal interface was designed via §2.10 to cover only what DROP_11 (DGraph adapter) concretely needs, backed by SPEC invariants (§4.7, §3.1.1, §3.1.2, §3.1.13, §1.1.17). If the builder believes the §2.10 shape needs correction, the builder documents rationale in BUILDER_WORKLOG.md and routes to the orchestrator before deviating.

**Reference for §2.10 content (informational; §2.10 is the binding source):**

The 9-method set documented in §2.10. For quick reference:
- `UpsertArtifact`, `DeleteArtifact` — artifact lifecycle (§3.1.1 ArtifactRef, §3.1.13 forward-only).
- `WriteNode`, `WriteNodes` — singular + batch node ingest (§4.7 storage shape, §3.1.2 version_start/end; §1.1.17 (d) batch-concurrency invariant).
- `WriteEdge`, `WriteEdges` — singular + batch edge write (§4.1 edge contract; same §1.1.17 (d) invariant).
- `ReadNode`, `QueryNodes` — node read + scoped query (§3.1.2 version-pinned read; §1.1.16 + §4.7).
- `Close` — adapter lifecycle cleanup.

**DTO types to introduce (new; not yet in tree; §2.10 defines placement in `internal/ports/storage.go`):**

- `NodeCore` — universal predicates (§4.1 node-level fields) including `Version core.Version` field. Carries `version_start` for every write per §3.1.2 + §3.1.13.
- `CodeNodeExt`, `DocNodeExt`, `ConceptNodeExt`, `PaperNodeExt` — per-family extension structs per §4.2.1. Builder derives fields from the relevant SPEC kind tables.
- `Node` — composition: `Core NodeCore` + `CodeExt *CodeNodeExt` + `DocExt *DocNodeExt` + `ConceptExt *ConceptNodeExt` + `PaperExt *PaperNodeExt`. Extension-pointer-set must match `Core.Kind` prefix; boundary mismatch = explicit error.
- `Edge` — language-neutral edge DTO carrying `Version core.Version`. Builder derives from SPEC §4.1 edge-level fields per §2.10 guidance.
- `ArtifactMeta` — metadata attached to an artifact at storage time. Builder derives from SPEC §3.1.1 + current-tree `core.ArtifactMetadata` reference shape per §2.10 guidance.
- `NodeQuery` — committed minimum field set: `{ArtifactRef core.ArtifactRef, Kind string, Limit int, Cursor string}`. Grounded in §1.1.16 + §4.7.

**Fail-loud invariants (§1.1.16 + fail-loud-always rule; documented in §2.10):**
- Any write method that attempts to write a node/edge of a kind outside the caller's scope MUST return a structured error, not silently succeed or silently discard. The interface declares error returns; the DGraph adapter (DROP_11) enforces the filter.
- Forward-only ingest (SPEC §3.1.13): if `WriteNode`/`WriteNodes` detects an earlier version being re-written for the same `(ArtifactID, Branch, id)`, it must return a structured error. The adapter enforces; the interface enables by returning `error` on all write methods.
- `Node.Core.Kind` prefix must match the set extension pointer. Port implementations validate at boundary; mismatch returns an explicit error — never silently coerce or ignore.
- `ReadNode` for a missing artifact returns `ErrArtifactNotFound`, never `nil, nil`.
- `WriteNodes`/`WriteEdges` MUST NOT serialize writes when concurrent fan-out is safe (§1.1.17 (d)); the DGraph adapter (DROP_11) MUST fan-out batch mutations concurrently.

### Droplet 7.2 — `FakeStorage` test double + storage tests

- **State:** todo
- **Paths:** `internal/ports/storage_fake.go`, `internal/ports/storage_test.go`
- **Packages:** `github.com/evanmschultz/hylla/internal/ports`
- **Blocked by:** 7.1 (shared package; FakeStorage implements StoragePort from 7.1)
- **Acceptance:**
  - A1: `internal/ports/storage_fake.go` exists in `package ports` (not `ports_test`) — same convention as `FakeParser`, `FakeLSP`, `FakeLogger`. New; not yet in tree.
  - A2: `FakeStorage` (new; not yet in tree) satisfies `StoragePort` interface. Compile-time assertion in `storage_test.go`: `var _ ports.StoragePort = (*ports.FakeStorage)(nil)`.
  - A3: `FakeStorage` follows the existing fake pattern: configurable result fields per method + configurable error fields per method. Zero-value returns the Go zero for each result type. No silent coercion. Explicit no-mock — tests set fields before calling.
  - A4: `internal/ports/storage_test.go` exists in `package ports_test` with at least one `TestFakeStorage_*` table-driven test per `StoragePort` method (or per logical group of methods). Minimum test count: one per method (9 methods → ≥9 test functions or logical groups). Tests include at least one case with mixed `CodeExt`/`DocExt` populated nodes to exercise the composition pattern. New test file per the convention of keeping storage tests separate from the existing `ports_test.go` (which already covers FakeParser + FakeLSP).
  - A5: `mage checkPkg github.com/evanmschultz/hylla/internal/ports` passes race detector clean, `go vet` clean, ≥70% coverage floor.
  - A6: `mage fix` produces no diff.
  - A7: Every `FakeStorage` method documents that it ignores ctx and input params (naming them `_`) per established fake convention (FakeParser, FakeLSP pattern — verified in `parser_fake.go` line 29, `lsp_fake.go` lines 47-70).

**FakeStorage shape hint (planner-derived from FakeLSP pattern; new, not yet in tree):**

```
// FakeStorage is a configurable test double for StoragePort.
// In package ports so service-layer tests can import without circular deps.
type FakeStorage struct {
    // One result + error field pair per StoragePort method.
    UpsertArtifactErr  error
    DeleteArtifactErr  error
    WriteNodeErr       error
    WriteNodesErr      error
    WriteEdgeErr       error
    WriteEdgesErr      error
    ReadNodeResult     Node
    ReadNodeErr        error
    QueryNodesResult   []Node
    QueryNodesErr      error
    CloseErr           error
}
```

Builder adapts field names to the final 9-method set from 7.1. Tests must exercise both singular and batch write methods (`WriteNode` + `WriteNodes`; `WriteEdge` + `WriteEdges`), and must include test data using mixed extension types (e.g. one `Node` with `CodeExt` populated and one with `DocExt` populated) to exercise the composition pattern.

## Notes

### SPEC pre-commit — Option A resolved

The Logger's rebuild specification was pre-committed in SPEC §2.9 (during DROP_5b) before DROP_6 built the interface. Dev decision 2026-05-19: **Option A** — insert droplet 7.0 to author SPEC §2.10 "Rebuild StoragePort specification" before builders proceed on 7.1. Droplet 7.0 is the canonical resolution. Droplets 7.1 and 7.2 implement against §2.10 verbatim.

### `ArtifactRef` lives in `internal/core/`

Confirmed: `internal/core/artifact_ref.go` exists (DROP_3, committed). `StoragePort` methods accept `core.ArtifactRef` directly. `internal/ports/storage.go` imports `github.com/evanmschultz/hylla/internal/core` — this is a valid intra-module import per §1.1.5 hexagonal (ports may import core types; adapters may not import ports directly — direction is correct).

### DGraph adapter scope is DROP_11, not DROP_7

DROP_7 is interface-only. No `internal/adapters/storage/dgraph/` code. No testcontainers. No live DGraph. The FakeStorage (droplet 7.2) is the only concrete implementation DROP_7 ships. The DGraph adapter that implements StoragePort lands in DROP_11 per POLYGLOT XII.2 and SPEC §11.10.

### Flat-structure convention enforced

Per DROP_5c CE-2: all ports in `internal/ports/` at the flat level. No `internal/ports/storage/` subdirectory. Files: `storage.go`, `storage_fake.go`, `storage_test.go` — flat in `internal/ports/`.

### Verification target

Both droplets verify with:
```
mage checkPkg github.com/evanmschultz/hylla/internal/ports
```
Drop-end verify: `mage check` from worktree root after both droplets pass build-QA.
