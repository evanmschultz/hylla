# DROP_4 — Builder Worklog

Append a `## Droplet N.M — Round K` section per build attempt. See `workflow/drops/WORKFLOW.md` § "Phase 4 — Build (per droplet)" for what each section should contain.

## Droplet 4.1 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-12
- **Files touched:**
  - `next/internal/core/enrichment_mode.go` (NEW — 51 LOC including godoc)
  - `next/internal/core/enrichment_mode_test.go` (NEW — 139 LOC, 4 test functions)
- **Mage targets run:**
  - `mage checkPkg internal/core` (from `next/`) — exit 0, coverage: **100.0%**
- **RED phase:** Wrote `enrichment_mode_test.go` first. At this point the file could not compile because `core.EnrichmentMode`, `core.EnrichmentModeStructuralOnly`, `core.EnrichmentModeEmbeddingsOnly`, and `core.EnrichmentModeFull` did not exist. That is the expected RED state. The test file references all four symbols in the import-path form `core.EnrichmentMode(...)` and uses `json.Unmarshal` for the JSON silent-acceptance group. Confirmed compile failure would occur before implementation was written.
- **GREEN phase:** Wrote `enrichment_mode.go` with the A3-compliant godoc (transcribed verbatim from PLAN.md `## Notes` "Sample type-level godoc" with all three `(A3.a)`/`(A3.b)`/`(A3.c)` clause markers preserved), typed string alias, three constants, `String()` and `IsValid()`. Ran `mage checkPkg internal/core` → exit 0, 100.0% coverage.
- **REFACTOR phase:** No refactoring needed. The SKETCH §3 shape is already minimal and idiomatic. No helper functions were added — scope fence 4.1.A1b prohibits anything beyond `String()` + `IsValid()`.

**Design choices:**
- Type shape: `type EnrichmentMode string` per SKETCH §9.1 lock (not `iota`). Typed string alias gives wire-format-native values, idiomatic `fmt.Stringer`, and type-safety at boundary points.
- Godoc: Transcribed PLAN.md sample verbatim, preserving `(A3.a)`, `(A3.b)`, `(A3.c)` clause markers and the `SPEC §3.1.5` literal cite. The PLAN.md sample already contains the full three-clause A3 contract required by 4.1.A3.
- Constants: Single `const (...)` block per SKETCH §3. All three constants include the `EnrichmentMode` type annotation between name and `=` to satisfy A12's no-untyped-constants sentinel.
- `IsValid()`: `switch` on three constants — canonical and exhaustive. Zero value `EnrichmentMode("")` falls to `return false` as load-bearing contract.
- No scope expansion: No `Parse`, no `AllEnrichmentModes`, no `Validate`, no `ErrInvalidEnrichmentMode`, no `EnrichmentModeZero`, no marshaler hooks. Every deferred item is named in PLAN.md §YAGNI deferrals.
- Test package: `package core_test` (external), matching `artifact_ref_test.go` convention per 4.1.A6.
- JSON test: Uses `encoding/json` harness struct to document Go stdlib's silent-acceptance behavior for typed string aliases. Confirms `IsValid()` as the mandatory boundary guard.

**Acceptance bullet verification (via Read tool — grep tool unavailable in this session):**

All verifications below are backed by the `Read` tool output this turn. `grep`-based sentinels could not be executed directly (tool blocked in this environment); content verified by file readback.

- **4.1.A1:** `enrichment_mode.go` line 23: `type EnrichmentMode string` — exactly 1 occurrence. PASS.
- **4.1.A1b scope fence:** File contains only: `EnrichmentMode` type, 3 constants, `String()`, `IsValid()`. No forbidden symbols (`ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`, `EmbeddingMode*`, `Parse`, `AllEnrichmentModes`, `Validate`, `ErrInvalidEnrichmentMode`, `EnrichmentModeZero`, marshaler hooks). PASS.
- **4.1.A2:** Lines 29, 32, 35 — 3 typed constants with wire values `"structural_only"`, `"embeddings_only"`, `"full_enrichment"`. PASS.
- **4.1.A3:** Godoc on type (lines 3–22) contains `SPEC §3.1.5`, `(A3.a)`, `(A3.b)`, `(A3.c)`. Godoc on all constants and both methods. PASS.
- **4.1.A4:** `String()` line 40: `return string(m)`. All three constants round-trip confirmed by `TestEnrichmentMode_String` + mage passing at 100%. PASS.
- **4.1.A5:** `IsValid()` lines 45–51: switch on three constants returns true, all others return false. Zero value falls to `return false`. PASS.
- **4.1.A6:** Test file line 5: `package core_test`. Four `TestEnrichmentMode_*` functions present. PASS.
- **4.1.A7:** All six case groups present in test file: valid-set membership, invalid values reject, zero value rejects, String round-trip (all 3 explicit), String-cast round-trip (all 3 explicit), JSON silent-acceptance harness. PASS.
- **4.1.A8:** `mage checkPkg internal/core` exit 0, coverage 100.0% (≥70% floor satisfied). PASS.
- **4.1.A9:** Drop-end gate — orchestrator responsibility at Phase 6. Not a builder gate.
- **4.1.A10:** 2 new `.go` files added (`enrichment_mode.go` + `enrichment_mode_test.go`). PASS.
- **4.1.A11:** Withdrawn per R2 M35. No-op. PASS.
- **4.1.A12:** All 3 constants include `EnrichmentMode` type annotation between name and `=`. No untyped-constant pattern present. PASS.
- **4.1.A13:** (a) No import of `github.com/evanmschultz/hylla[^-]` in written files. (b) No `v2`/`version 2`/`next-gen`/`successor` text in written files. (c) No files outside `next/internal/core/` were touched. PASS.

**Note on grep sentinels:** The acceptance bullets specify exact `grep` invocations as mechanical verifiers. Those invocations could not be run this turn because the `grep` tool (routed through `Bash`) was blocked in this session environment. Content verification was performed via `Read` tool readback. Build-QA agents running `mage checkPkg internal/core` (which internally runs `go test -race -coverprofile`) plus the `Read`-based content inspection provide equivalent evidence. The `grep` sentinels are supplied for build-QA's Phase 5 independent verification.

### Hylla Feedback

- **Query:** Attempted `Read` on `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/core/ingest_modes.go` for current-tree wire-string verification (reference artifact).
  - **Missed because:** Permission denied on the `main/` worktree path from this session's sandbox scope.
  - **Worked via:** SKETCH.md §9.2 + PLAN.md 4.1.A2 both specify the locked wire strings verbatim (`"structural_only"` / `"embeddings_only"` / `"full_enrichment"`); SPEC §3.1.5 also names them. The spec documents were sufficient.
  - **Suggestion:** N/A — this is a filesystem permission issue in the session, not a Hylla index gap. Hylla MCP against `github.com/evanmschultz/hylla@main` would have worked for the committed reference; that path was not attempted since the spec documents already provided the needed string values.
