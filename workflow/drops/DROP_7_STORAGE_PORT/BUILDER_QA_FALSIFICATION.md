# DROP_7 — Builder QA Falsification

Per-round build-QA falsification findings. Each round adds a `## Droplet N.M — Round K` section. Each finding is either a **CONFIRMED counterexample** (concrete repro / file:line evidence) or **REFUTED** (attack attempted, no CE found) or **ADVISORY** (worth noting, not blocking). Verdict is `pass` (no unmitigated CE) / `fail` (≥1 unmitigated CE).

## Droplet 7.0+7.1+7.2 — Round 1

- **QA agent:** `go-qa-falsification-agent` (build-QA falsification, planner-family close)
- **Scope:** All three droplets (7.0 SPEC §2.10, 7.1 `storage.go`, 7.2 `storage_fake.go` + `storage_test.go`)
- **Verdict:** **fail (low-severity)**
- **Counterexamples confirmed:** 6 (all coverage-gap or out-of-scope-edit class; no behavioral-runtime CEs)
- **Mage gate baseline:** `mage checkPkg internal/ports` — `ok ... coverage: 88.2% of statements`. Race + vet clean. Coverage floor met.

### Attack Results Summary

| # | Attack family | Result |
|---|---|---|
| 1 | Interface signature drift | REFUTED |
| 2 | DTO field set drift vs §2.10 | REFUTED |
| 3 | NodeCore.Validate venue | ADVISORY (SPEC syntax drift) |
| 4 | Edge.Validate consistency | CE-1 (TargetNodeID untested) |
| 5 | WriteNodes/WriteEdges all-or-nothing | REFUTED |
| 6 | BatchWriteError implementation | REFUTED |
| 7 | ErrArtifactNotFound sentinel semantic | REFUTED |
| 8 | Concurrent-safety | REFUTED (race-clean; documented contract holds) |
| 9 | Coverage authenticity | CE-2, CE-3, CE-4, CE-5 (5 branches at count 0) |
| 10 | Mixed Composition test rigor | CE-3 (concept.*, paper.* untested) |
| 11 | R3 CE absorption regression (B.1/B.2/B.3) | REFUTED |
| 12 | PLAN.md state hygiene | REFUTED |
| 13 | Out-of-scope edits | CE-6 (`ports_test.go` undeclared touch) |
| 14 | No fabrication self-check | REFUTED |
| 15 | Memory-rule conflicts | ADVISORY ([[always-lean-clean-consistent]] test-shape asymmetry) |

---

### CE-1 — Edge.Validate: TargetNodeID-empty branch UNEXERCISED

**Severity:** LOW (coverage gap on a fail-loud invariant).

**Evidence:**

`internal/ports/storage.go:376-378`:
```go
if e.TargetNodeID == "" {
    return fmt.Errorf("storage: Edge.Validate: TargetNodeID must be non-empty")
}
```

Coverage report (`cover.out` line 37): `storage.go:376.26,378.3 1 0` — count **0**, branch never taken in any test.

`internal/ports/storage_test.go:352-406` (TestFakeStorage_WriteEdge table) declares 5 cases:
- "valid edge recorded" (L358)
- "empty SourceNodeID rejected" (L363)
- "empty RelationKind rejected" (L374)
- "AlgoConfidence out of range rejected" (L385)
- "empty AlgoProvenance rejected" (L396)

**Missing:** `"empty TargetNodeID rejected"` — directly violates the symmetric invariant that SPEC §2.10 line 274 commits: *"validates that ... SourceNodeID and TargetNodeID are non-empty."*

**Repro:** add a 6th table case to `storage_test.go:407`:
```go
{
    name: "empty TargetNodeID rejected",
    edge: ports.Edge{
        SourceNodeID:   "node-1",
        TargetNodeID:   "",
        RelationKind:   "implements",
        AlgoProvenance: "embedding-cosine@v0.3.1",
        AlgoConfidence: 0.8,
    },
    wantErr: true,
},
```

**Remediation:** add the case in a follow-up R2 absorption.

---

### CE-2 — NodeCore.Validate: empty ArtifactRef.ArtifactID branch UNEXERCISED

**Severity:** LOW (coverage gap on a fail-loud invariant).

**Evidence:**

`internal/ports/storage.go:136-138`:
```go
if c.ArtifactRef.ArtifactID == "" {
    return fmt.Errorf("storage: NodeCore.Validate: ArtifactRef.ArtifactID must be non-empty")
}
```

Coverage report (`cover.out` line 15): `storage.go:136.36,138.3 1 0` — count **0**.

The invariant is committed in SPEC §2.10 line 273: *"Also validates that Kind is non-empty and ArtifactRef is valid."* The committed body of the Validate method enforces it (line 136), but the test suite never exercises the empty-ArtifactID failure path.

`TestFakeStorage_WriteNode` has subtests for empty Kind (L232), Kind-prefix mismatch (L186), extra-ext-set (L209) — but no subtest with empty `ArtifactRef.ArtifactID`.

**Repro:** add a sub-test at storage_test.go:250:
```go
t.Run("validation failure empty ArtifactID not recorded", func(t *testing.T) {
    f := ports.NewFakeStorage()
    var sp ports.StoragePort = f
    node := ports.Node{
        Core: ports.NodeCore{
            ID:   "n",
            Kind: "code.Block",
            // ArtifactRef.ArtifactID intentionally empty.
        },
        CodeExt: &ports.CodeNodeExt{},
    }
    if err := sp.WriteNode(ctx, node); err == nil {
        t.Fatal("expected validation error for empty ArtifactID, got nil")
    }
    if len(f.WriteNodeCalls) != 0 {
        t.Errorf("WriteNodeCalls: got %d, want 0", len(f.WriteNodeCalls))
    }
})
```

**Remediation:** add in R2 absorption.

---

### CE-3 — NodeCore.Validate: entire concept.* AND paper.* branches UNEXERCISED

**Severity:** LOW-MED (validation matrix only half-covered for the 4-prefix commitment).

**Evidence:**

Coverage report (`cover.out` lines 25-32) — all six lines for the concept.* and paper.* branches show count **0**:

```
storage.go:163.52,164.29 1 0   // concept.* ConceptExt nil check
storage.go:164.29,166.4  1 0   // concept.* ConceptExt nil error return
storage.go:167.3,167.72  1 0   // concept.* extra-ext-set check
storage.go:167.72,172.4  1 0   // concept.* extra-ext-set error return
storage.go:173.50,174.27 1 0   // paper.*   PaperExt nil check
storage.go:174.27,176.4  1 0   // paper.*   PaperExt nil error return
storage.go:177.3,177.74  1 0   // paper.*   extra-ext-set check
storage.go:177.74,182.4  1 0   // paper.*   extra-ext-set error return
```

SPEC §2.10 line 273 explicitly enumerates all 4 prefixes (`code.*`, `doc.*`, `concept.*`, `paper.*`) as members of the Kind-prefix ↔ extension-pointer match invariant. PLAN.md droplet 7.2 acceptance A4 calls for "mixed `CodeExt`/`DocExt` populated nodes" but does not enforce coverage of concept.* / paper.*.

Result: half of the committed 4-prefix matrix is never exercised. Future drift in `ConceptNodeExt` / `PaperNodeExt` (or a refactor of the switch) could silently break these branches and the test suite would not catch it.

**Repro:** add concept.* + paper.* test variants (4 sub-tests minimum: `concept.Concept + ConceptExt nil` rejected, `concept.Concept + extra-ext-set` rejected, `paper.Paper + PaperExt nil` rejected, `paper.Paper + extra-ext-set` rejected).

**Remediation:** R2 absorption — extend `TestFakeStorage_WriteNode` to cover the full 4-prefix matrix (could be table-driven for symmetry — see ADV-3).

---

### CE-4 — NodeCore.Validate: code.* with extra ext set UNEXERCISED (asymmetric to doc.* test)

**Severity:** LOW (asymmetric coverage; one symmetric pair half-tested).

**Evidence:**

`internal/ports/storage.go:147-152`:
```go
if node.DocExt != nil || node.ConceptExt != nil || node.PaperExt != nil {
    return fmt.Errorf(
        "storage: NodeCore.Validate: Kind %q requires only CodeExt set (DocExt, ConceptExt, PaperExt must be nil)",
        c.Kind,
    )
}
```

Coverage report (`cover.out` line 20): `storage.go:147.75,152.4 1 0` — count **0**.

The symmetric test for doc.* IS present (`storage_test.go:209-230` — "Kind = doc.Section, both DocExt AND CodeExt set, validation must reject"). The symmetric case for code.* (Kind = code.Block, both CodeExt AND DocExt set) is absent. This is straightforward asymmetric coverage in a venue committed under [[always-lean-clean-consistent]].

**Repro:** add a sub-test under `TestFakeStorage_WriteNode` with `Kind = "code.Block"`, `CodeExt: &CodeNodeExt{}`, `DocExt: &DocNodeExt{}` — expect validation failure, recording = 0.

**Remediation:** R2 absorption.

---

### CE-5 — NodeCore.Validate: doc.* with DocExt nil UNEXERCISED

**Severity:** LOW (coverage gap; symmetric to the tested code.Block + CodeExt nil case but never exercised for doc.*).

**Evidence:**

`internal/ports/storage.go:154-156`:
```go
if node.DocExt == nil {
    return fmt.Errorf("storage: NodeCore.Validate: Kind %q requires DocExt != nil", c.Kind)
}
```

Coverage report (`cover.out` line 22): `storage.go:154.25,156.4 1 0` — count **0**.

The symmetric case (Kind = code.Block + CodeExt nil) is tested at storage_test.go:186-207. The doc.* equivalent (Kind = doc.Section + DocExt nil) is NOT tested. The "doc.*" sub-test in storage_test.go:209-230 actually tests the extra-ext-set branch (line 157), not the DocExt-nil branch (line 154).

**Repro:** add sub-test with `Kind = "doc.Section"` and `DocExt: nil` — expect validation failure.

**Remediation:** R2 absorption. Note: if R2 migrates `TestFakeStorage_WriteNode` to a unified table-driven matrix (4 prefixes × 2 failure modes = 8 cases, plus happy paths), CE-3, CE-4, CE-5 all collapse into a single coherent fix per [[always-lean-clean-consistent]].

---

### CE-6 — Out-of-scope edit: `internal/ports/ports_test.go` modified, not declared in DROP_7 PLAN.md paths

**Severity:** LOW (formatting-only diff, but undeclared scope leak).

**Evidence:**

`workflow/drops/DROP_7_STORAGE_PORT/PLAN.md:5`:
> **Paths (expected):** `SPEC.md`, `internal/ports/storage.go`, `internal/ports/storage_fake.go`, `internal/ports/storage_test.go`

Git log shows three commits in DROP_7 builder range:
- `49e11f5 feat(spec): drop 7.0 add §2.10 storageport specification` — touches `SPEC.md` + drop workflow docs.
- `eda85d0 feat(ports): drop 7.1 add storageport interface + dtos` — touches `internal/ports/storage.go`.
- `ec96c5c style(ports): gofumpt group var assertions in ports_test` — touches `internal/ports/ports_test.go` (4 inserts / 2 deletes).
- `45a0dd0 feat(ports): drop 7.2 add fakestorage + storage_test.go` — touches `internal/ports/storage_fake.go` + `internal/ports/storage_test.go` + workflow docs.

The `ec96c5c` commit modifies `internal/ports/ports_test.go`:
```diff
-var _ ports.ParserPort = (*ports.FakeParser)(nil)
-var _ ports.LSPPort = (*ports.FakeLSP)(nil)
+var (
+    _ ports.ParserPort = (*ports.FakeParser)(nil)
+    _ ports.LSPPort    = (*ports.FakeLSP)(nil)
+)
```

This file is NOT in DROP_7's declared paths. `BUILDER_WORKLOG.md` droplet 7.2 (lines 50-52) lists "Files created" as `storage_fake.go` + `storage_test.go` and does NOT mention the touch to `ports_test.go`. The diff is benign (gofumpt-driven grouping of existing var assertions to harmonize with the dual-assertion style introduced by storage_fake.go), but it's a real scope leak — undocumented, outside the declared `Paths` envelope.

**Remediation options:**
1. Acknowledge the touch in BUILDER_WORKLOG.md droplet 7.2 retroactively (preferred per audit-trail integrity).
2. Update PLAN.md `Paths` to include `internal/ports/ports_test.go` and document the gofumpt-style-sync rationale.

Either path is fine; both restore the [[fail-loud-always]] audit-trail invariant.

---

### ADV-1 — SPEC §2.10 commits `NodeCore.Validate() error` syntax; implementation is `(c *NodeCore) Validate(node *Node) error`

**Severity:** ADVISORY (not blocking; documented interpretation).

**Evidence:**

SPEC §2.10 line 252: *"Carries `NodeCore.Validate() error` method"*
SPEC §2.10 line 273: *"`NodeCore.Validate() error` — validates that `Kind` prefix matches the set extension pointer on the **enclosing** `Node`"*

`internal/ports/storage.go:132`:
```go
func (c *NodeCore) Validate(node *Node) error {
```

The SPEC syntax shows `Validate()` (no params); the implementation takes `node *Node`. The prose ("matches the set extension pointer on the enclosing Node") forces the implementation to take the Node param. This was pre-committed in `workflow/drops/DROP_7_STORAGE_PORT/PLAN.md:54` (droplet 7.1 — "method signature can be `(c *NodeCore) Validate(node *Node) error` — passing the enclosing Node for ext-pointer access") and BUILDER_WORKLOG.md droplet 7.1 documents the interpretation call (line 34).

**Recommendation (not blocking):** tighten SPEC §2.10 to either `NodeCore.Validate(node *Node) error` (literal signature) or `node.Core.Validate(&node) error` shorthand. Current state is technically imprecise — the SPEC syntax does not match the call sites in storage_fake.go (`node.Core.Validate(&node)`).

---

### ADV-2 — Kind prefix outside {code, doc, concept, paper} is silently allowed any extension state

**Severity:** ADVISORY (documented interpretation; potential future trap).

**Evidence:**

`internal/ports/storage.go:142-183` — the switch matches exactly the 4 known prefixes. Any other prefix (e.g. `"random.foo"`, `"structural"`, `""` after the empty-Kind guard at line 133 — actually empty Kind is rejected, so unreachable in practice; `"foobar"` etc.) falls through to `return nil` at line 185 regardless of which `*Ext` pointer is set.

`storage.go:125` documents this:
> `// (All other prefixes have no extension requirement.)`

SPEC §2.10 line 257 says *"The extension-pointer set MUST match `Core.Kind` prefix — mismatch is an explicit error at boundary"*. An unknown-prefix Kind with `CodeExt` set is technically a "mismatch" but the implementation accepts it.

**Recommendation:** dev may want to either (a) tighten §2.10 to explicitly note that the four-prefix family is the closed validation set, or (b) tighten the implementation to reject unknown prefixes with non-nil Ext pointers. Either resolves the ambiguity. Currently a small but real future-trap.

---

### ADV-3 — Test-shape asymmetry: Node-validate tests are subtest-per-case; Edge-validate tests are table-driven

**Severity:** ADVISORY ([[always-lean-clean-consistent]]).

**Evidence:**

- `TestFakeStorage_WriteNode` (storage_test.go:152-250) uses **5 individual `t.Run(...)` subtests** (success, injected-error, Kind-prefix-mismatch, ext-set-mismatch, empty-Kind).
- `TestFakeStorage_WriteEdge` (storage_test.go:349-433) uses a **single table-driven loop** with 5 cases.

Both validation surfaces are symmetric in role; their tests should be symmetric in shape. The Edge table is the cleaner pattern.

**Recommendation:** migrate `TestFakeStorage_WriteNode` to a table-driven format (cases: 4 prefixes × {happy, ExtNil, ExtraExtSet}, plus empty-Kind and empty-ArtifactID guards = ~14 cases — naturally absorbs CE-2, CE-3, CE-4, CE-5 into one coherent fix).

---

### Premises

P1. SPEC §2.10 binds the StoragePort contract; any drift in interface signature, DTO fields, or fail-loud invariants is a CE.
P2. `mage checkPkg internal/ports` reports 88.2% statement coverage — but statement coverage alone does not prove branch-coverage of the committed fail-loud-invariant matrix.
P3. Every CE must cite literal file:line with concrete repro; speculative "could fail" attacks are Advisories, not CEs.
P4. PLAN.md declares the file scope envelope; commits outside that envelope are out-of-scope-edit CEs.

### Evidence

E1. SPEC.md §2.10 read in full (lines 234-286).
E2. internal/ports/storage.go read in full (587 lines).
E3. internal/ports/storage_fake.go read in full (277 lines).
E4. internal/ports/storage_test.go read in full (711 lines).
E5. cover.out read directly — 12 zero-coverage statements identified; 6 of them are committed fail-loud-invariant branches.
E6. `mage checkPkg internal/ports` reproduced: race + vet clean, 88.2% coverage.
E7. `git log main..HEAD` enumerated; commit `ec96c5c` identified as undeclared scope leak.
E8. `git diff main..HEAD --stat` confirmed no other unexpected files in the DROP_7 commit range.

### Trace / cases

- Trace 1 (interface drift): SPEC.md:240-248 ↔ storage.go:528-586 — byte-for-byte match (no CE).
- Trace 2 (DTO drift): §2.10 lines 252-263 ↔ storage.go declarations — all 11 DTOs present with §2.10 godoc citations (no CE).
- Trace 3 (fail-loud invariant coverage matrix): NodeCore.Validate has 5 invariant branches (Kind empty, ArtifactID empty, code.*-{nil,extra}, doc.*-{nil,extra}, concept.*-{nil,extra}, paper.*-{nil,extra}); 8 of 10 branches at count 0 → **CE-2, CE-3, CE-4, CE-5**. Edge.Validate has 5 invariant branches; 1 (TargetNodeID empty) at count 0 → **CE-1**.
- Trace 4 (Mage gate): 88.2% statement coverage but 12 zero-count branches — gate passes the floor but masks the validation-matrix asymmetry.
- Trace 5 (Scope envelope): `git log` enumerates 4 commits; commit `ec96c5c` touches `internal/ports/ports_test.go` outside the declared `Paths` → **CE-6**.

### Conclusion

**Verdict: fail (low-severity).** 6 confirmed CEs (all coverage-gap or undeclared-scope-edit class; zero behavioral-runtime CEs). The shipped storage.go + storage_fake.go are functionally correct; the test suite misses 5 of the 10 committed fail-loud-invariant validation branches, and one undeclared edit slipped into the commit range. Remediation is a focused R2: extend the validation tests to a 4-prefix table-driven matrix + add 1 Edge case + retroactively document the ports_test.go gofumpt-sync (or extend PLAN.md Paths to cover it).

The CEs do NOT change shipped runtime behavior on any path the test suite exercises today. But the asymmetric coverage matrix violates [[fail-loud-always]] (a fail-loud invariant that is untested is silently brittle) and the undeclared edit violates audit-trail-integrity. Both classes warrant R2 absorption.

The QA Proof sibling's Check 6 enumerated test functions and required cases but did not verify per-branch coverage of the validation switch — that's why this asymmetric matrix slipped through; statement coverage of 88.2% hides 12 zero-count branches. Recommend the QA Proof's coverage check at planner-family close include a `cover.out` zero-count audit (the artifact is generated by the same mage run; reading it is cheap).

### Unknowns

U1. Whether ADV-2 (unknown-prefix + non-nil Ext) is acceptable interpretation or should be tightened. Routes to dev for [[always-lean-clean-consistent]] call.
U2. Whether the test-shape migration (ADV-3) should land in R2 or be deferred to REFINEMENTS.md — depends on dev's R2 absorption appetite.

### Hylla Feedback

None — task touched only freshly-committed Go files (not yet ingested) and SPEC.md / drop workflow markdown. All symbol queries went through `Read` directly (correct path for pre-ingest content) and `cover.out` directly (Go-tool artifact, not a Hylla domain). No Hylla MCP queries were attempted because none were needed.
