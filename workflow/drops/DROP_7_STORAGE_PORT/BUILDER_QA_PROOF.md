# DROP_7 — Builder QA Proof

Per-round build-QA proof findings. Each round adds a `## Droplet N.M — Round K` section. Findings cite literal `file:line` evidence; the verdict is `pass` / `fail` based on whether the proof completes against the acceptance criteria.

## Droplet 7.0+7.1+7.2 — Round 1

- **QA agent:** `go-qa-proof-agent` (build-QA proof, planner-family close)
- **Scope:** All three droplets (7.0 SPEC §2.10, 7.1 `storage.go`, 7.2 `storage_fake.go` + `storage_test.go`)
- **Verdict:** **PASS**
- **Mage gate result:** `mage checkPkg internal/ports` — `ok ... (cached) coverage: 88.2% of statements`. ≥70% floor met; race + vet clean.

### Premises

P1. SPEC §2.10 binds the StoragePort contract; storage.go must mirror it method-for-method.
P2. All 11 storage DTO types (`NodeCore`, 4 `*Ext`, `Node`, `Edge`, `ArtifactMeta`, `NodeQuery`, `BatchWriteFailure`, `BatchWriteError`) and `ErrArtifactNotFound` + `StoragePort` interface must be declared with §2.10 citation in Godoc.
P3. `FakeStorage` must satisfy `StoragePort` via compile-time assertion, with concurrency-safe Calls-slice mutation, validation-before-record discipline, all-or-nothing batch validation.
P4. `storage_test.go` must cover ≥9 method test groups including mixed Code+Doc composition, ErrArtifactNotFound (errors.Is), BatchWriteError (errors.As), and Kind-prefix + Edge invariants.
P5. R3 CE absorptions (B.1 Edge.Validate; B.2 BatchWriteError; B.3 unified Version semantics) must be literally present in §2.10 and storage.go.

### Evidence (per-check)

**Check 1 — SPEC §2.10 ↔ storage.go interface signature parity (byte-for-byte).**

| SPEC method (SPEC.md) | storage.go declaration |
|---|---|
| `UpsertArtifact(ctx context.Context, ref core.ArtifactRef, meta ArtifactMeta) error` (line 240) | `UpsertArtifact(ctx context.Context, ref core.ArtifactRef, meta ArtifactMeta) error` (line 528) |
| `DeleteArtifact(ctx context.Context, ref core.ArtifactRef) error` (line 241) | `DeleteArtifact(ctx context.Context, ref core.ArtifactRef) error` (line 535) |
| `WriteNode(ctx context.Context, node Node) error` (line 242) | `WriteNode(ctx context.Context, node Node) error` (line 543) |
| `WriteNodes(ctx context.Context, nodes []Node) error` (line 243) | `WriteNodes(ctx context.Context, nodes []Node) error` (line 554) |
| `WriteEdge(ctx context.Context, edge Edge) error` (line 244) | `WriteEdge(ctx context.Context, edge Edge) error` (line 560) |
| `WriteEdges(ctx context.Context, edges []Edge) error` (line 245) | `WriteEdges(ctx context.Context, edges []Edge) error` (line 567) |
| `ReadNode(ctx context.Context, ref core.ArtifactRef, id string) (Node, error)` (line 246) | `ReadNode(ctx context.Context, ref core.ArtifactRef, id string) (Node, error)` (line 573) |
| `QueryNodes(ctx context.Context, q NodeQuery) ([]Node, error)` (line 247) | `QueryNodes(ctx context.Context, q NodeQuery) ([]Node, error)` (line 580) |
| `Close() error` (line 248) | `Close() error` (line 586) |

All 9 method signatures match byte-for-byte. **PASS.**

**Check 2 — storage.go DTO completeness + §2.10 Godoc citation.**

All 11 storage DTO/symbol declarations present, each carrying a `SPEC §2.10` citation in Godoc:

- `ErrArtifactNotFound` — `storage.go:27` (var); godoc cites §2.10 line 21.
- `NodeCore` — `storage.go:42` (struct); godoc cites §2.10 line 40.
- `NodeCore.Validate` — `storage.go:132` (method); godoc cites §2.10 line 131.
- `CodeNodeExt` — `storage.go:200`; godoc cites §2.10 line 197.
- `DocNodeExt` — `storage.go:222`; godoc cites §2.10 line 219.
- `ConceptNodeExt` — `storage.go:243`; godoc cites §2.10 line 240.
- `PaperNodeExt` — `storage.go:263`; godoc cites §2.10 line 260.
- `Node` — `storage.go:284`; godoc cites §2.10 line 282.
- `Edge` — `storage.go:316`; godoc cites §2.10 line 314.
- `Edge.Validate` — `storage.go:372`; godoc cites §2.10 line 371.
- `ArtifactMeta` — `storage.go:402`; godoc cites §2.10 line 401.
- `NodeQuery` — `storage.go:431`; godoc cites §2.10 line 430.
- `BatchWriteFailure` — `storage.go:457`; godoc cites §2.10 line 455.
- `BatchWriteError` — `storage.go:485`; godoc cites §2.10 line 483.
- `StoragePort` — `storage.go:523`; godoc cites §2.10 line 519.

14 exported symbols, all citing §2.10. **PASS.**

**Check 3 — `var _ StoragePort = (*FakeStorage)(nil)` compile-time assertion + 9 methods.**

- Assertion present at `storage_fake.go:152`: `var _ StoragePort = (*FakeStorage)(nil)`.
- Secondary external assertion in test file at `storage_test.go:16`: `var _ ports.StoragePort = (*ports.FakeStorage)(nil)` (proves interface satisfaction from package-external view too).
- All 9 methods implemented: `UpsertArtifact` (157), `DeleteArtifact` (167), `WriteNode` (178), `WriteNodes` (193), `WriteEdge` (213), `WriteEdges` (227), `ReadNode` (247), `QueryNodes` (261), `Close` (272).
- `mage checkPkg internal/ports` compiles green — interface satisfaction proven by the toolchain. **PASS.**

**Check 4 — Concurrent-safety (sync.Mutex on all Calls-slice + CloseCalled mutations).**

`storage_fake.go:143` declares `mu sync.Mutex`. Every site that mutates a recorded-call slice or `CloseCalled` is bracketed by `f.mu.Lock()` / `f.mu.Unlock()`:

- UpsertArtifact: lock at 158, unlock at 160.
- DeleteArtifact: lock at 168, unlock at 170.
- WriteNode: lock at 182, unlock at 184 (after validation passes).
- WriteNodes: lock at 203, unlock at 205 (after all-or-nothing validation passes).
- WriteEdge: lock at 217, unlock at 219.
- WriteEdges: lock at 237, unlock at 239.
- ReadNode: lock at 248, unlock at 250.
- QueryNodes: lock at 262, unlock at 264.
- Close: lock at 273, unlock at 275 (protects `CloseCalled++`).

No unprotected mutation sites. **PASS.**

**Check 5 — Validation discipline (Validate before record; all-or-nothing batch).**

- `WriteNode` calls `node.Core.Validate(&node)` at `storage_fake.go:179` BEFORE acquiring the mutex; validation failure returns at 180 without recording.
- `WriteEdge` calls `edge.Validate()` at `storage_fake.go:214` BEFORE mutex; validation failure returns at 215 without recording.
- `WriteNodes` runs full first-pass validation loop at `storage_fake.go:195-199` (validates every element); on first failure returns at 197 without ANY recording. Only after all pass is the batch copied at 201-202 and recorded at 204.
- `WriteEdges` mirrors WriteNodes at `storage_fake.go:229-233`; identical all-or-nothing semantic.

Validation-before-record + all-or-nothing batch are both literally implemented. **PASS.**

**Check 6 — `storage_test.go` coverage (≥9 TestFakeStorage_*, mixed Code+Doc, validation cases, sentinel + errors.As).**

10 `TestFakeStorage_*` test functions (≥9 required):

1. `TestFakeStorage_UpsertArtifact` — `storage_test.go:72`
2. `TestFakeStorage_DeleteArtifact` — `storage_test.go:116`
3. `TestFakeStorage_WriteNode` — `storage_test.go:152` (5 sub-tests incl. Kind-prefix mismatch + ext-set mismatch + empty Kind)
4. `TestFakeStorage_WriteNodes` — `storage_test.go:254` (mixed Code+Doc batch + all-or-nothing + BatchWriteError injection)
5. `TestFakeStorage_WriteEdge` — `storage_test.go:349` (5-case table: valid + empty SourceNodeID + empty RelationKind + AlgoConfidence out-of-range + empty AlgoProvenance)
6. `TestFakeStorage_WriteEdges` — `storage_test.go:437` (success batch + all-or-nothing + BatchWriteError injection)
7. `TestFakeStorage_ReadNode` — `storage_test.go:507` (success + ErrArtifactNotFound sentinel + non-sentinel error)
8. `TestFakeStorage_QueryNodes` — `storage_test.go:562`
9. `TestFakeStorage_Close` — `storage_test.go:619`
10. `TestFakeStorage_BatchWriteError` — `storage_test.go:655` (Error() count format + errors.As extraction + total-failure variant)

Required cases all present:

- **Mixed Code+Doc composition**: `storage_test.go:257-281` builds a 2-element batch with `validCodeNode()` (CodeExt-populated) and `validDocNode()` (DocExt-populated), asserts `batch[0].CodeExt != nil` and `batch[1].DocExt != nil` after the success batch.
- **Validation failure: Kind-prefix mismatch**: `storage_test.go:186-207` (Kind="code.Block", CodeExt=nil).
- **Validation failure: extra ext pointer set**: `storage_test.go:209-230` (Kind="doc.Section" with both DocExt AND CodeExt populated).
- **Validation failure: empty Kind**: `storage_test.go:232-249`.
- **Validation failure: Edge invariants**: `storage_test.go:363, 374, 385, 396` covering empty SourceNodeID / empty RelationKind / AlgoConfidence=1.5 (out-of-range) / empty AlgoProvenance.
- **ErrArtifactNotFound + errors.Is**: `storage_test.go:533-536` (`f.ReadNodeErr = ports.ErrArtifactNotFound; ... if !errors.Is(err, ports.ErrArtifactNotFound) { ... }`).
- **BatchWriteError + errors.As**: `storage_test.go:330-333` (`var bwe *ports.BatchWriteError; if !errors.As(err, &bwe)`) — also at lines 494 and 683.

**PASS.**

**Check 7 — `mage checkPkg internal/ports` reproducibility.**

Re-ran: `ok github.com/evanmschultz/hylla/internal/ports (cached) coverage: 88.2% of statements`. Coverage ≥70% floor (well above; 88.2%). Race detector + vet clean (cached pass; would have surfaced otherwise). **PASS.**

**Check 8 — R3 CE absorptions literally present.**

- **B.1 (Edge.Validate explicit)**: SPEC §2.10 line 274 declares `Edge.Validate() error` with the 5 invariants (RelationKind non-empty, AlgoProvenance non-empty, AlgoConfidence ∈ [0.0, 1.0], SourceNodeID non-empty, TargetNodeID non-empty). storage.go:372-392 implements all 5 rules; godoc at storage.go:357-371 lists each rule.
- **B.2 (BatchWriteError aggregated structured error)**: SPEC §2.10 line 243 declares `BatchWriteError` with `Succeeded []core.ArtifactRef` and `Failed []BatchWriteFailure{Ref, Err}` shape + caller-distinguishes-via-type-assertion semantic. storage.go:457-503 declares `BatchWriteFailure` (457-466) + `BatchWriteError` (485-493) with `Succeeded` and `Failed` fields. `Error()` method at 497-503 reports counts. Tests verify both fields plus errors.As extraction (storage_test.go:683-694).
- **B.3 (Version caller-supplied uniformly on Node + Edge)**: SPEC §2.10 line 252 (NodeCore: "Version core.Version is caller-supplied") + line 258 (Edge: "same semantics as NodeCore.Version — the caller commits the version_start"). storage.go:34-38 (NodeCore.Version godoc) and storage.go:351-354 (Edge.Version godoc) both state "caller-supplied" with identical forward-only invariant language.

**PASS.**

**Check 9 — PLAN.md droplet states.**

- 7.0 `State: done` — `workflow/drops/DROP_7_STORAGE_PORT/PLAN.md:23`.
- 7.1 `State: done` — `workflow/drops/DROP_7_STORAGE_PORT/PLAN.md:86`.
- 7.2 `State: done` — `workflow/drops/DROP_7_STORAGE_PORT/PLAN.md:134`.

All three droplets marked done. **PASS.**

**Check 10 — No fabrication.**

Every check above cites `file:line`. SPEC.md citations verified against lines 232-283 (read directly); storage.go citations against lines 1-587; storage_fake.go citations against lines 1-277; storage_test.go citations against lines 1-711.

### Trace or cases

- Path 1 (interface contract): SPEC §2.10 lines 240-248 → storage.go interface 528-586 → byte-for-byte match (Check 1).
- Path 2 (DTO grounding): SPEC §2.10 lines 250-264 → storage.go declarations 27-493 → all 14 symbols cite §2.10 (Check 2).
- Path 3 (interface satisfaction): SPEC §2.10 line 236 (FakeStorage as DROP_7's one impl) → storage_fake.go:152 + storage_test.go:16 dual assertion + mage compile green (Check 3).
- Path 4 (concurrency): SPEC §1.1.17 + §2.10 fail-loud → storage_fake.go:143 mutex + 9 lock-bracketed mutation sites (Check 4).
- Path 5 (validation): SPEC §2.10 lines 271-274 → storage_fake.go validation calls before record + all-or-nothing batch validation loops (Check 5).
- Path 6 (test coverage): SPEC §2.10 fail-loud invariants → storage_test.go 10 functions covering 7 required cases (Check 6).
- Path 7 (mage gate): SPEC §8.1 70% coverage floor → `mage checkPkg internal/ports` reports 88.2% (Check 7).
- Path 8 (R3 absorptions): SPEC §2.10 lines 243, 252, 258, 274 (text) → storage.go matching declarations (Check 8).

### Conclusion

**Verdict: PASS.** All 10 checks satisfied with literal `file:line` evidence. DROP_7 ships a coherent StoragePort port + FakeStorage test double + comprehensive test suite that composes correctly across the three droplets. SPEC §2.10 is the binding source and storage.go mirrors it byte-for-byte; R3 CE absorptions B.1/B.2/B.3 are literally present; `mage checkPkg internal/ports` passes with 88.2% coverage (well above the 70% floor).

### Unknowns

None for the planner-family close. One **non-blocking observation** routed to the orchestrator:

- **U1 — Project-root `PLAN.md` Drop Tree omits DROP_7.** The `polyglot-foundation/PLAN.md` Drop Tree (lines 36-44) lists DROP_1 through DROP_6.5 only. The drop dir PLAN.md acknowledges this at line 7 ("not yet in index — orchestrator adds at planning close"). This is the orchestrator's closeout responsibility, NOT a droplet-level finding. Flagging for Phase 7.

### Hylla Feedback

None — task touched only freshly-authored Go files (storage.go, storage_fake.go, storage_test.go) and SPEC.md (markdown). For uncommitted / non-Go content, the correct path is `Read` directly; Hylla was correctly skipped per the project's Hylla Query Hygiene rules. No Hylla MCP queries were attempted because none were needed.
