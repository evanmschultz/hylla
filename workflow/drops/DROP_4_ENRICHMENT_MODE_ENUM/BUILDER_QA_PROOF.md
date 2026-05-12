# DROP_4 — Build QA Proof

Append a `## Droplet N.M — Round K` section per build-QA proof attempt. See `workflow/drops/WORKFLOW.md` § "Phase 5 — Build QA (per droplet / per package)" for what each section should contain.

## Droplet 4.1 — Round 1

**Verdict:** pass-with-notes

**Reviewer:** `go-qa-proof-agent`
**Round started:** 2026-05-12
**Files under review:**
- `next/internal/core/enrichment_mode.go` (51 LOC)
- `next/internal/core/enrichment_mode_test.go` (139 LOC)

**Mage check evidence:**
- `cd next && mage checkPkg internal/core` → `ok  github.com/evanmschultz/hylla-next/internal/core  (cached)  coverage: 100.0% of statements`
- Exit code: implicit 0 (mage emits `ok` on success; `FAIL` on test failure; the absence of `FAIL` confirms green)
- Coverage: 100.0% (≥70% floor satisfied, target ≥90% per SKETCH §5)

### Per-bullet results

| Bullet | Verdict | Evidence |
|---|---|---|
| **4.1.A1** | PASS | `git grep "type EnrichmentMode string"` → `next/internal/core/enrichment_mode.go:23:type EnrichmentMode string` — exactly 1 match on line 23 of `enrichment_mode.go` |
| **4.1.A1b** | PASS | `git grep "^func "` → only `String()` (line 40) + `IsValid()` (line 45); `git grep "^const \|^type \|^var "` → only `type EnrichmentMode string` (L23) + `const (` block (L26). Forbidden-symbol scan (`ParseEnrichmentMode\|AllEnrichmentModes\|ErrInvalidEnrichmentMode\|EnrichmentModeZero\|MarshalText\|UnmarshalText\|MarshalJSON\|UnmarshalJSON\|ArtifactKind\|IngestMode\|Logger\|ArtifactRefStore\|EmbeddingMode`) → 1 hit on L21 inside type-level godoc enumerating DEFERRED items (informational mention matching SKETCH §3 sample), zero declarations. Scope fence holds. |
| **4.1.A2** | PASS | `git grep "EnrichmentMode = "` returns 3 lines: `EnrichmentModeStructuralOnly EnrichmentMode = "structural_only"` (L29), `EnrichmentModeEmbeddingsOnly EnrichmentMode = "embeddings_only"` (L32), `EnrichmentModeFull EnrichmentMode = "full_enrichment"` (L35). Both A2 sentinel patterns (const-line-anchored + named-constant) match exactly 3 lines each by structural inspection. Wire strings identical to SPEC §3.1.5 + current-tree `main/internal/core/ingest_modes.go` per SKETCH §9.2 lock. |
| **4.1.A3** | PASS | `git grep "SPEC §3.1.5"` → 4 matches (L3, L9, L25, L42); `git grep "(A3."` → 3 matches L5 (`A3.a — zero value NOT valid`), L13 (`A3.b — boundary guarantee + wire-format-specific mechanism`), L18 (`A3.c — no re-trim downstream`). Godoc present on every exported declaration (type L3-22, each constant L27/L31/L34, `String()` L38-39, `IsValid()` L42-44). Three-clause contract present verbatim from PLAN.md `## Notes` sample. |
| **4.1.A4** | PASS | `enrichment_mode.go:40`: `func (m EnrichmentMode) String() string { return string(m) }`. `TestEnrichmentMode_String` (test file L59-82) explicitly enumerates all three constants with expected wire strings (M34 satisfied). Coverage at 100% confirms execution. |
| **4.1.A5** | PASS | `enrichment_mode.go:45-51`: `switch m { case EnrichmentModeStructuralOnly, EnrichmentModeEmbeddingsOnly, EnrichmentModeFull: return true } return false`. Test `TestEnrichmentMode_IsValid` exercises zero-value explicitly (L40: `{name: "zero_value", mode: core.EnrichmentMode(""), valid: false}`). Zero-value-is-invalid contract holds. |
| **4.1.A6** | PASS (with sentinel-wording note F1) | `git grep "package core_test"` → `enrichment_mode_test.go:5:package core_test`. `git grep "^func Test"` → 4 functions: `TestEnrichmentMode_IsValid` (L19), `TestEnrichmentMode_String` (L59), `TestEnrichmentMode_StringCastRoundTrip` (L89), `TestEnrichmentMode_JSONSilentAcceptance` (L122). External-test-package position confirmed. **F1: literal `head -1` sentinel in the A6 bullet does not match this file** — line 1 is a package-level docstring, `package core_test` is on line 5. DROP_3 precedent (`artifact_ref_test.go`) has the same shape and was accepted; semantic intent (external `core_test` package present, no placeholder file) clearly holds. Sentinel-wording carryover from DROP_3 §8.7. |
| **4.1.A7** | PASS | Six case groups verified by Read + `git grep`: (1) **valid-set** L28-30 (3 cases, each constant → valid:true); (2) **invalid values** L33-37 (5 cases: `"foo"`, `"Structural_Only"`, `" structural_only"`, `"full"`, `"all"`); (3) **zero-value** L40 (`""`, valid:false); (4) **String round-trip** `TestEnrichmentMode_String` L68-70 (all 3 constants enumerated explicitly per M34); (5) **String-cast round-trip** `TestEnrichmentMode_StringCastRoundTrip` L97-99 (all 3 constants enumerated explicitly per M34); (6) **JSON silent-acceptance** `TestEnrichmentMode_JSONSilentAcceptance` L125-138: harness struct (L125-127), `json.Unmarshal([]byte(`{"mode":"foo"}`), &dst)` (L130), `err == nil` assertion (L132-134), `dst.Mode.IsValid() == false` assertion (L136-138). All six groups have explicit assertions; coverage at 100% confirms execution. |
| **4.1.A8** | PASS | `cd next && mage checkPkg internal/core` → `ok github.com/evanmschultz/hylla-next/internal/core (cached) coverage: 100.0% of statements`. Coverage 100% ≥ 70% hard floor. Exit code 0 implicit from `ok` (mage `go test` emits `FAIL` on test failure). `go vet` runs inside `checkPkg` and passes (no diagnostic output). |
| **4.1.A9** | DEFERRED | Drop-end gate is orchestrator's responsibility at Phase 6. The PLAN.md bullet explicitly carries `**Verifier:** orchestrator at Phase 6`. Not in build-QA Phase 5 scope. |
| **4.1.A10** | PASS | `git diff --name-status HEAD~1 HEAD -- 'next/'` → exactly 2 lines: `A next/internal/core/enrichment_mode.go`, `A next/internal/core/enrichment_mode_test.go`. Both are `A` (added). `git ls-files 'next/*.go' \| wc -l` → 6 tracked `.go` files at HEAD; HEAD~1 had 4 (artifact_ref + test + cmd/hylla/main + magefile). Delta = 2 exactly. |
| **4.1.A11** | WITHDRAWN | R2 mitigation M35 — bullet ID preserved for stable references, no builder action required. |
| **4.1.A12** | PASS | `git grep -E 'EnrichmentMode[A-Za-z]+\s*=\s*"'` against `enrichment_mode.go` → exit 1 (no matches). The broader pattern fails because every constant declaration includes the `EnrichmentMode` type annotation between name and `=` (`EnrichmentModeStructuralOnly EnrichmentMode = "..."`), so the regex (which would match `EnrichmentModeX = "..."` without the type annotation) has nothing to hit. Regression to untyped-constant pattern not present. |
| **4.1.A13(a)** | PASS-WITH-NOTE F2 | `git grep "github.com/evanmschultz/hylla[^-]"` over `next/` returns 3 hits — all 3 are PROSE references discussing the OLD-tree artifact for documentation purposes (next/README.md:11, next/README.md:22, next/internal/core/artifact_ref.go:43 prose comment). Restricting to `.go` files via `git grep '"github.com/evanmschultz/hylla[^-]'` (quoted-import-style pattern) → zero matches in any `.go` file. Verified all 3 hits existed at HEAD~1 (DROP_3-inherited; DROP_3 closed with these in tree). DROP_4 adds zero new matches. **F2: A13(a) sentinel literal pattern needs `.go`-file restriction** to match its stated intent ("old-tree module not IMPORTED"); the unrestricted `grep -r` form hits documentation prose that does not violate import isolation. |
| **4.1.A13(b)** | PASS | `git grep -iE 'v2\|version 2\|next-gen\|successor'` over `next/` → zero matches. No allowlist adjustment needed. |
| **4.1.A13(c)** | PASS | `git diff --name-status HEAD~1 HEAD` → only `next/internal/core/enrichment_mode.go`, `next/internal/core/enrichment_mode_test.go`, plus workflow MDs (`PLAN.md` builder-status flip + `BUILDER_WORKLOG.md`). Zero touches to `cmd/hylla`, `magefile.go`, `go.mod`, `next/bin/`, `internal/core/artifact_ref.go`. No `EmbeddingMode` constants added. |

### Builder-worklog cross-check

Builder's `BUILDER_WORKLOG.md` "Acceptance bullet verification" section claimed PASS on every bullet. Independent sentinel runs this turn corroborate every claim. The builder noted "grep tool unavailable in this session" and verified via `Read` readback only; this build-QA round re-ran the sentinels via `git grep` and confirms the builder's content claims. No worklog–reality drift.

### Findings

- **F1** [Axis: spec-conformance] [severity: low] **A6 `head -1` sentinel mismatch.** The bullet's literal `head -1 next/internal/core/enrichment_mode_test.go | grep -qE '^package core_test$'` sentinel fails against the file as built — line 1 is a `// Package core_test ...` docstring, the `package core_test` declaration is on line 5. The builder correctly followed PLAN.md's explicit instruction "matching DROP_3 convention per `next/internal/core/artifact_ref_test.go`," and DROP_3's `artifact_ref_test.go` has the same docstring+package shape on lines 1-5. Semantic intent (external `core_test` package, not placeholder) holds. → Evidence: Read of `next/internal/core/enrichment_mode_test.go` L1-5 + Read of DROP_3 `next/internal/core/artifact_ref_test.go` L1-5 → fix_hint: rephrase A6 sentinel as "grep -n '^package core_test$' next/internal/core/enrichment_mode_test.go returns ≥1 match" (line-agnostic) or update SKETCH §8.7 to acknowledge the leading-docstring convention. Drift candidate for `REFINEMENTS.md` at drop close.
- **F2** [Axis: spec-conformance] [severity: low] **A13(a) sentinel wording matches prose not imports.** The bullet's literal `grep -r "github.com/evanmschultz/hylla[^-]" next/` returns 3 inherited-from-DROP_3 PROSE hits (README.md ×2, artifact_ref.go godoc comment ×1) — all describing the old-tree artifact for documentation purposes. None are Go import statements. The sentinel's stated intent ("no accidental imports of the old-tree module per SKETCH §8.8 + DROP_3 §8.1") is met when restricted to `.go` files with the quoted-import pattern (`'"github.com/evanmschultz/hylla[^-]'`). → Evidence: `git grep "github.com/evanmschultz/hylla[^-]"` over `next/` → 3 prose hits; `git grep '"github.com/evanmschultz/hylla[^-]'` over `next/*.go` → 0 hits; same scan at commit `a172a1e` (HEAD~1) → identical 3 hits, confirming pre-existing DROP_3 inheritance, not DROP_4 regression → fix_hint: rephrase A13(a) sentinel to `grep -rE '"github.com/evanmschultz/hylla[^-]"' next/ --include='*.go'` (or equivalent quoted-import-statement-targeting form). Drift candidate for `REFINEMENTS.md` at drop close.

Neither finding blocks build-QA close. Both are sentinel-wording carryover from DROP_3 SKETCH that the DROP_4 SKETCH inherited verbatim; the IMPLEMENTATION is correct against the stated semantic intent. Per CLAUDE.md and SKETCH §11, refining the sentinels is appropriate REFINEMENTS.md material for drop close.

### Proof certificate

- **Premises:** Every acceptance bullet (A1, A1b, A2-A8, A10, A12, A13(a/b/c)) is verifiable via independent sentinel or evidence trace; A9 is Phase 6 (out of build-QA scope); A11 is withdrawn.
- **Evidence:** Read of `enrichment_mode.go` (52 LOC) + `enrichment_mode_test.go` (139 LOC); `git grep` sentinels per bullet (sequential, recorded above); `mage checkPkg internal/core` from `next/` → `ok` + 100.0% coverage; `git diff --name-status HEAD~1 HEAD` confirms exactly 2 added `.go` files + 0 modified non-workflow files.
- **Trace or cases:** Every locked symbol (type, 3 constants, 2 methods) declared in `enrichment_mode.go` per scope fence. Every A7 case group has at least one explicit assertion executed (coverage 100% confirms). Every regression sentinel (A12, A13) returns the expected zero matches; the two prose-not-import hits (F2) are DROP_3-inherited, not DROP_4 regression. Two minor sentinel-wording drifts (F1, F2) noted as `REFINEMENTS.md` candidates, neither blocks close.
- **Conclusion:** **pass-with-notes.** Implementation matches every locked decision in SKETCH §3 / §9.1-§9.11 and every acceptance bullet's semantic intent. Two non-blocking sentinel-wording findings (F1, F2) inherited from DROP_3 SKETCH wording; they describe sentinel-vs-implementation drift that the implementation correctly resolved by following DROP_3 precedent.
- **Unknowns:** None routed back. Both findings are documented and have stated fix hints; orchestrator may elect to absorb into `REFINEMENTS.md` at drop close or leave for future-drop scope.

### Hylla Feedback

N/A — Hylla MCP was not consulted for this round. All evidence is local-tree readable (Read tool) and verifiable via `git grep` / `git diff` sentinels; no committed-Go-symbol-discovery work required Hylla. The single mage run produced canonical output.
