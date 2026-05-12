# DROP_4 — Builder QA Falsification

Append a `## Droplet N.M — Round K` section per QA round per WORKFLOW.md § "File Lifecycle" (append-not-overwrite for build-QA).

## Droplet 4.1 — Round 1

**Verdict:** `pass`

**Reviewer:** `go-qa-falsification-agent` (subagent), 2026-05-12, round 1.

**Implementation under attack:** commit `34c3519 feat(core): add EnrichmentMode typed enum` adding `next/internal/core/enrichment_mode.go` (51 LOC) + `next/internal/core/enrichment_mode_test.go` (139 LOC).

**Sibling pass output:** `BUILDER_QA_PROOF.md` round 1 (parallel; not consulted to keep this pass adversarial-independent).

**Attack budget:** the 18 attack vectors in the spawn prompt + the dedicated falsification-focus probes per `go-qa-falsification-agent` definition. Walked each below.

---

## 1. Counterexamples

**None CONFIRMED at sufficient severity to fail the droplet.** A single LOW-severity audit-hygiene observation surfaces (F1 below); no upstream mitigation needed because the same observation applies to every typed-string-alias enum in the rebuild and would be addressed by a project-level convention, not a DROP_4 rework. Cataloged for visibility, not as a blocker.

### F1 — No explicit compile-time `fmt.Stringer` assertion in the test file (LOW, accept-as-risk)

**Attack vector:** spawn prompt #7 (`fmt.Stringer` interface assertion).

**Failure case attempted.** A future builder renames `(EnrichmentMode).String()` to `(EnrichmentMode).ToString()`. The rebuild has no current consumer that takes `fmt.Stringer`, so the rename would not break compile. `TestEnrichmentMode_String` (test file lines 59-82) calls `tc.mode.String()` directly — it would fail to compile after the rename, catching the regression at the test layer. But the test exercises the method by name, not the interface; if a future refactor moved the `String()` method to a generated file or accidentally introduced a value-receiver vs pointer-receiver mismatch, the interface satisfaction could silently break while the test still compiled (e.g., method moves to `(*EnrichmentMode).String()` — pointer receiver — and `TestEnrichmentMode_String` still passes because Go's automatic address-taking on a struct field call resolves it, but `EnrichmentMode` as a value no longer satisfies `fmt.Stringer`).

**Concreteness check.** I could not construct a single-step counterexample where (a) the test still passes, (b) `fmt.Stringer` is silently broken, AND (c) the change is plausible during normal builder edits. The pointer-receiver scenario requires a deliberate receiver-mode flip on the only method `EnrichmentMode` exposes; A4 + A5 pin `(m EnrichmentMode) String()` and `(m EnrichmentMode) IsValid()` shapes verbatim. Build-QA falsification's job is concrete counterexamples, not speculative ones.

**Recommended mitigation (if dev wants belt-and-suspenders).** Add to `enrichment_mode_test.go`:

```go
var _ fmt.Stringer = EnrichmentModeStructuralOnly  // compile-time assertion
```

This is one line, zero runtime cost, and gives the interface satisfaction a compile-time anchor independent of the method's name. The same pattern would apply to every typed-string-alias enum the rebuild lands. Better landed as a project convention via the planning agent's next sweep than retroactively forced into DROP_4.

**Severity: LOW.** Accept-as-risk for round 1. No round-2 builder dispatch needed.

---

## 2. Attacks that did NOT land (REFUTED)

Walked each spawn-prompt attack vector. Each is either REFUTED with grounded evidence below, or REFUTED because the surface it attacks does not exist in DROP_4's implementation. Numbering aligns with the spawn prompt's enumeration.

### R1 — Hidden helper functions (spawn #1) — REFUTED

**Evidence.** Read of `next/internal/core/enrichment_mode.go` (51 lines, full file) shows only top-level declarations:
- `type EnrichmentMode string` (line 23).
- `const (...)` block with three typed constants (lines 26-36).
- `func (m EnrichmentMode) String() string` (line 40).
- `func (m EnrichmentMode) IsValid() bool` (lines 45-51).

No unexported helpers (`parseMode`, `validateMode`, `normalizeMode`, etc.), no package-level `init()`, no package-level `var`. The file is exactly the four declarations PLAN.md 4.1.A1b permits. Scope fence holds at code-byte level.

### R2 — String-cast trapdoor culturally enforced only (spawn #2) — REFUTED (acknowledged design)

**Evidence.** Yes, `core.EnrichmentMode("foo")` is a legal cast at any call site. This is the inherent property of typed string aliases in Go — `time.Weekday`, `tls.Version`, `encoding/json.Token` all share the same trapdoor. PLAN.md A3.b explicitly codifies the boundary-discipline contract in godoc; SKETCH §9.10 R3 acknowledges the contract is "godoc-cultural until the first loader drop lands." The `TestEnrichmentMode_JSONSilentAcceptance` test (test file lines 122-139) executes the IsValid-as-boundary-guard half mechanically.

**Counterexample attempt.** I tried to construct a path where DROP_4's *own* code silently promotes an invalid mode. None exists — DROP_4 ships only the type + 3 constants + String + IsValid. There are no consumers in this drop. The cultural-contract critique attaches to the FIRST LOADER DROP, not to DROP_4 itself.

### R3 — Coverage claim audit (spawn #3) — REFUTED

**Evidence.** Independently ran `mage checkPkg internal/core` from `next/` this turn. Stdout (verbatim): `ok  	github.com/evanmschultz/hylla-next/internal/core	(cached)	coverage: 100.0% of statements`. Exit 0. Coverage 100.0% on the package — well above the 70% hard floor (`next/magefile.go:37` `coverageThreshold = 70.0`). Builder's worklog claim is exact.

The package coverage covers both DROP_3's `artifact_ref.go` + `artifact_ref_test.go` AND DROP_4's two new files. The 100.0% figure is the package-level rollup; the new exported surface (3 constants + 2 methods + 1 type) is trivially fully covered by `TestEnrichmentMode_IsValid` (10 cases) + `TestEnrichmentMode_String` (3 cases) + `TestEnrichmentMode_StringCastRoundTrip` (3 cases) + `TestEnrichmentMode_JSONSilentAcceptance` (1 case).

### R4 — Boundary-discipline contract enforcement (spawn #4) — REFUTED (already accepted as cultural)

**Evidence.** SKETCH §9.10 R3 + PLAN.md A3.b/A3.c + Notes "Boundary-discipline contract (§9.10 R3)" all explicitly state the contract is godoc-cultural until the first loader drop lands. The plan-QA falsification round 1 (`PLAN_QA_FALSIFICATION.md`) attacked exactly this surface (C5/M16 reframing, C13/M13 enforcement-reach honesty, C14/M14 invariant-based rephrasing). The mitigation absorbed at R3 sketch-revision: PLAN.md acknowledges the limitation in plain English. No downstream consumers exist in DROP_4 to attack. The cultural-contract concern is appropriately deferred.

### R5 — JSON test isolation (spawn #5) — REFUTED

**Evidence.** `enrichment_mode_test.go` line 5: `package core_test` — external test package, matching `artifact_ref_test.go` convention per PLAN.md 4.1.A6. `encoding/json` import (test file line 8) is stdlib; no cross-package contamination concern.

**Attack on the `package core` vs `package core_test` choice.** An internal `package core` test could exercise unexported helpers — but there are none (R1 above). An external `package core_test` test exercises the public surface from a consumer's perspective, which is exactly what the boundary-guard test needs to assert. The choice is correct.

### R6 — Race-condition attack (spawn #6) — REFUTED

**Evidence.** `enrichment_mode.go` has zero shared state. The `EnrichmentMode` type is a value type aliased over `string`. No package-level `var`, no `init()`, no `sync.*` primitives needed. `String()` returns `string(m)` (line 40, pure conversion). `IsValid()` is a switch over the receiver value (lines 45-51, pure read). Test functions all use `t.Parallel()` correctly (test file lines 20, 45, 60, 75, 90, 104, 123). `mage checkPkg internal/core` includes `-race` (`next/magefile.go` Check function uses race-detector test mode) — exit 0 in R3 above implies no race detected.

### R7 — `fmt.Stringer` interface assertion missing (spawn #7) — F1 (LOW), REFUTED as a fail-droplet counterexample

See F1 in §1 above. The interface IS satisfied (value receiver `(m EnrichmentMode) String() string` matches `fmt.Stringer` exactly), but the test does not pin satisfaction with a compile-time `var _ fmt.Stringer = ...` assertion. LOW severity; accept-as-risk.

### R8 — TOML-loader hypothetical (spawn #8) — REFUTED

**Evidence.** Verified TOML basic string semantics via Context7 (`/burntsushi/toml`). The TOML spec: line-level surrounding whitespace (whitespace outside the quoted value on a `key = value` line) IS stripped by the grammar. Whitespace inside the quoted string `mode = "  full_enrichment  "` is preserved as part of the value.

The godoc text reads "TOML parsers already strip surrounding whitespace, so a TOML loader can skip trim." The "surrounding" here is grammatically ambiguous between "surrounding the line" (correct per spec) and "surrounding the value inside the quotes" (NOT correct per spec). A loader-drop builder reading this could mistakenly assume `mode = " full_enrichment "` would deliver `"full_enrichment"` after parse — but it would deliver `" full_enrichment "` (with the internal spaces preserved), and IsValid would correctly reject it.

**Why this does not land as a counterexample.** DROP_4 has NO TOML loader. The godoc clarification belongs in the first loader drop's review, when the actual loader exists to be ambiguous about. The PLAN.md author already anticipated this with the "wire-format-specific mechanism" framing — flagging the TOML phrasing now would be premature optimization on a not-yet-written loader.

**Hat-tip.** If a future loader-drop builder pastes a literal `"  full_enrichment  "` into a TOML fixture expecting it to parse to the valid mode, IsValid would (correctly) reject and the loader-drop's build-QA falsification would fire on the test. The cultural contract works as designed.

### R9 — Sentinel-grep counter-attack (spawn #9) — REFUTED

**Evidence.** Direct file reads of `enrichment_mode.go` (51 lines, full file) verified against every PLAN.md A1–A13 sentinel:

- **A1** `^type EnrichmentMode string$` — line 23 `type EnrichmentMode string` matches at column 0, exactly one line.
- **A2** const-line-anchored regex on `EnrichmentMode\w+\s+EnrichmentMode\s*=\s*"(structural_only|embeddings_only|full_enrichment)"` — lines 29, 32, 35 each match the anchor verbatim (verified by character-walk against file content).
- **A2** named-constant regex on `EnrichmentMode(StructuralOnly|EmbeddingsOnly|Full)` — lines 29 `EnrichmentModeStructuralOnly`, 32 `EnrichmentModeEmbeddingsOnly`, 35 `EnrichmentModeFull` match.
- **A3** `SPEC §3\.1\.5` — line 3 contains `per SPEC §3.1.5` (one match — godoc top-of-type).
- **A6** package decl `^package core_test$` — test file line 5 reads `package core_test` exactly.
- **A6** test-func presence `^func Test[A-Z]` — test file lines 19, 59, 89, 122 declare four `TestEnrichmentMode_*` functions.
- **A12** untyped-regression `^\s*EnrichmentMode\w+\s*=\s*"` — every const line (29, 32, 35) has the `EnrichmentMode` type annotation between name and `=`, so the regex's `\s*=\s*"` after the identifier does NOT match (next char after the identifier is `\s+EnrichmentMode`, not `\s*=`). Zero matches confirmed by inspection.
- **A13(a)** module isolation — `git diff 34c3519^ 34c3519` shows only `next/internal/core/*` and workflow markdown changed; no imports of `github.com/evanmschultz/hylla[^-]` introduced.
- **A13(b)** v2/successor audit — godoc text on the type, constants, and methods contains no `v2` / `version 2` / `next-gen` / `successor` literals.

Constructed mutant attempts and verified:

- **Mutant: drop the `EnrichmentMode` type annotation on a const line** (`EnrichmentModeFull = "full_enrichment"`). A2 anchored regex misses (no `EnrichmentMode` between name and `=`); A12 fires (matches `EnrichmentModeFull\s*=\s*"`). ✓ Sentinel pair catches the regression.
- **Mutant: misspell `Stringer` method name as `ToString`.** A4 fires via `TestEnrichmentMode_String` compile failure (`tc.mode.String()` no longer resolves). ✓ Test layer catches.
- **Mutant: add an `init()` function**. A4 says "No other methods on `EnrichmentMode`"; A1b says scope fence locks the file to enumerated symbols. Build-QA reading the diff catches; no automated grep gates this. ⚠ Could escape sentinels but not human review.

No mutant satisfies all sentinels while violating the intent. ✓

### R10 — Empty-string near-miss / Unicode whitespace (spawn #10) — REFUTED

**Evidence.** `IsValid()` is a switch over the receiver value (test file evidence backed by lines 45-51 of the implementation):

```go
switch m {
case EnrichmentModeStructuralOnly, EnrichmentModeEmbeddingsOnly, EnrichmentModeFull:
    return true
}
return false
```

Go switch on a string is exact-equality match. `"  "` (two spaces), `"\t"`, `" structural_only"` (U+00A0 NO-BREAK SPACE prefix), `"structural_only​"` (U+200B ZERO WIDTH SPACE suffix) — all fall through to `return false`. The test file's `{name: "leading_space", mode: core.EnrichmentMode(" structural_only"), valid: false}` (line 35) and `{name: "zero_value", mode: core.EnrichmentMode(""), valid: false}` (line 40) exercise the empty + whitespace edge cases at the table level.

Could a Unicode-normalization issue land an attacker-controlled "valid" value? No — Go strings are byte sequences, not normalized text. `"structural_only"` and the same characters expressed via NFD/NFC normalization variants would produce different byte sequences, all of which fall to `return false` unless they exactly match the constant. The boundary-guard contract holds.

**Why no test coverage for Unicode edge cases is needed.** The acceptance bullet 4.1.A7 enumerates 5 representative invalid values; adding NFD-normalized variants is over-testing. The switch's exact-equality semantics are documented by Go's `==` operator on strings — covered by stdlib reference doc, not by this drop.

### R11 — JSON-tag mismatch (spawn #11) — REFUTED

**Evidence.** Test harness uses `json:"mode"` (test file line 126). The test verifies the Go stdlib silent-acceptance behavior for typed string aliases — the JSON tag value (`"mode"`, `"enrichment_mode"`, `"EnrichmentMode"`) is orthogonal to whether `json.Unmarshal` validates the typed-string-alias value. Stdlib `encoding/json` accepts ANY string-shaped JSON value for ANY `json:"..."` tag if the destination type is a string-aliased type without a custom UnmarshalText/UnmarshalJSON method. The test's IsValid check on the populated struct is what matters; the tag is incidental.

Builder could have used `json:"enrichment_mode"` or `json:"EnrichmentMode"` and the test would still demonstrate the same boundary-guard behavior. The choice of `json:"mode"` matches PLAN.md A7's pinned example (lines 45-53 of PLAN.md). No drift.

### R12 — Method-set completeness (spawn #12) — REFUTED

**Evidence.** `EnrichmentMode` has exactly two methods, both with value receiver `(m EnrichmentMode)`:
- `String() string` (line 40) — satisfies `fmt.Stringer`.
- `IsValid() bool` (lines 45-51) — does not satisfy any stdlib interface.

`error` requires `Error() string`. `EnrichmentMode` has no such method, so it does not accidentally implement `error`. `encoding.TextMarshaler` requires `MarshalText() ([]byte, error)`. No such method. `encoding.TextUnmarshaler` requires `UnmarshalText([]byte) error`. No such method. `json.Marshaler` / `json.Unmarshaler` similar — none implemented.

Default JSON marshaling for typed string aliases routes through the stdlib's reflection path (no custom marshaler), which is the documented behavior the `TestEnrichmentMode_JSONSilentAcceptance` test exercises.

### R13 — Test-name conventions (spawn #13) — REFUTED

**Evidence.** Test function names from file:
- `TestEnrichmentMode_IsValid` (line 19) — `TestX_State_Expected` form: `TestEnrichmentMode` (subject) `_IsValid` (method exercised).
- `TestEnrichmentMode_String` (line 59) — same form.
- `TestEnrichmentMode_StringCastRoundTrip` (line 89) — `Test<Type>_<Behavior>` form.
- `TestEnrichmentMode_JSONSilentAcceptance` (line 122) — `Test<Type>_<Behavior>` form.

All four match the CLAUDE.md "TestFunc_State_Expected" convention. The trailing case-row names (`structural_only_valid`, `near_miss_full`, `zero_value`, etc.) are subtest names per Go's `t.Run` convention — independent of the function-name rule.

### R14 — Coverage carve-out interaction with REFINEMENTS.md C36 (spawn #14) — REFUTED

**Evidence.** REFINEMENTS.md C36 (verified via plan-QA falsification round 1 finding C36-local) names the magefile zero-statements failure mode: a package with `*_test.go` files but zero coverable statements fails with a misleading error. DROP_4's `internal/core` post-build state:
- `artifact_ref.go` (DROP_3-landed) — multiple statements (struct fields + `String()` method body).
- `enrichment_mode.go` (DROP_4) — type decl + 3 consts + `String()` (1 statement) + `IsValid()` switch (multi-statement).

Package `internal/core` has many coverable statements. `mage checkPkg internal/core` returned 100.0% — proves the gate fires correctly, not the C36 failure mode.

### R15 — Module isolation and audit allow-list (spawn #15) — REFUTED

**Evidence.** `.audit-allow.txt` (read this turn) contains 8 entries for known third-party version refs. None of DROP_4's added Go content (enrichment_mode.go + enrichment_mode_test.go) introduces text matching `v2 | version 2 | next-gen | successor`. The godoc on the type contains `SPEC §3.1.5`, three boundary-discipline clauses (A3.a/A3.b/A3.c), and the methods reference. No third-party version names appear. No allow-list update needed.

### R16 — Build-QA convergence with plan-QA mitigations (spawn #16) — REFUTED

**Evidence.** Plan-QA falsification round 1 issued 7 mitigations M30-M37. Verifying each landed in the build:

- **M30 (A7 JSON test fenced code block):** PLAN.md A7 last bullet now contains a fenced Go code block (lines 45-53). Build implements exactly: test file lines 122-139 use the fenced shape with `var dst harness`, `json.Unmarshal([]byte(\`{"mode":"foo"}\`), &dst)`, two assertions. ✓
- **M31 (A3 sample godoc block in `## Notes`):** PLAN.md `## Notes` § "Sample type-level godoc (A3-compliant)" (lines 92-119) contains a block with `(A3.a)`, `(A3.b)`, `(A3.c)` clause markers. Builder transcribed verbatim into `enrichment_mode.go` lines 3-22. ✓
- **M32 (Granularity rationale cites CLAUDE.md):** PLAN.md `## Notes` § "Granularity rationale" (line 89) reads "well within CLAUDE.md's atomic-droplet sizing (target ~80 LOC net typical, ~200 LOC soft ceiling, ≤3 files)." Cites CLAUDE.md, not "till-go atomic-droplet sizing." ✓
- **M33 (A8 90%/100% aspirational language removed):** PLAN.md A8 (line 43) reads "Per-package coverage for `github.com/evanmschultz/hylla-next/internal/core` remains ≥70% (hard floor per SPEC §1.2.1 and CLAUDE.md). `go vet` (inside the target) passes clean. **Verifier:** builder + build-QA at Phase 5." No "Target: ≥90% (trivially 100%)" wording. ✓
- **M34 (A7 String round-trip explicit enumeration):** PLAN.md A7 String round-trip bullet enumerates all three: `EnrichmentModeStructuralOnly.String() == "structural_only"`, `EnrichmentModeEmbeddingsOnly.String() == "embeddings_only"`, `EnrichmentModeFull.String() == "full_enrichment"`. Same for A4. Test file `TestEnrichmentMode_String` (lines 62-71) enumerates all three case rows explicitly — no "and similarly" trail-off. ✓
- **M35 (A11 withdrawn):** PLAN.md A11 (line 46) reads "*Withdrawn R2 (M35 per plan-QA falsification C35 = proof N1).* Original A11 was a byte-for-byte duplicate of A2's const-line-anchored regex sentinel ... No-op for builder acceptance." ✓
- **M36 (A9 Verifier line):** PLAN.md A9 (line 44) reads "**Verifier:** orchestrator at Phase 6 (NOT per-droplet build-QA — A8 is the per-droplet gate; A9 is the drop-end gate)." Phase-ownership explicit. ✓
- **M37 (4.1.A1b scope fence):** PLAN.md A1b (line 31) is a new bullet enumerating permitted symbols (`EnrichmentMode`, 3 constants, `String()`, `IsValid()`) and forbidding `ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`, `EmbeddingMode*`, `Parse`, `AllEnrichmentModes`, `Validate`, `ErrInvalidEnrichmentMode`, `EnrichmentModeZero`, marshaler hooks. Builder shipped exactly the permitted set; no forbidden symbol appears in the file. ✓

All 8 plan-QA mitigations absorbed faithfully. No regression to round-1 plan wording.

### R17 — WORKFLOW.md Phase 5 step 1 automated-gate-first (spawn #17) — REFUTED

**Evidence.** WORKFLOW.md line 191 mandates "Before LLM QA runs, the builder (last in the package) triggers `mage checkPkg <pkg>` for the touched Go package." `BUILDER_WORKLOG.md` `## Droplet 4.1 — Round 1` (lines 12-13) records:

> - **Mage targets run:**
>   - `mage checkPkg internal/core` (from `next/`) — exit 0, coverage: **100.0%**

Builder ran the gate before declaring done. The `git show 34c3519` confirms the State: todo → State: done flip on PLAN.md happened in the same commit as the implementation, AFTER mage returned exit 0. Phase 5 step 1 satisfied.

### R18 — Test side effects (spawn #18) — REFUTED

**Evidence.** `git status --short` (this turn) returns clean. No `cover.out`, `coverage.out`, `coverage.html`, or other coverage artifacts in the worktree. `.gitignore` lines 11 (`*.out`), 62 (`coverage.out`), 63 (`coverage.html`) cover the expected artifacts. The magefile coverage-gate logic (next/magefile.go around lines 250-294) reads `cover.out` but does not persist it as a tracked file — the file lives in `next/cover.out` and is gitignored via the `*.out` pattern.

---

## 3. Required attacks (build-QA per WORKFLOW.md Phase 5)

Per the spawn prompt: "since droplet 4.1 has no siblings, sibling-blocked-by and cycle attacks are vacuous. Verify the package-coverage-gate interaction is correct."

- **Sibling `blocked_by` between droplets sharing a file or package:** vacuous — DROP_4 has exactly 1 droplet.
- **Cycles in `blocked_by`:** vacuous — single-node graph, no edges.
- **Package-coverage-gate interaction:** verified via R3 + R14 above. Gate returned exit 0 with 100.0% coverage; package has non-zero statements; testless-carve-out does not fire (the package has `*_test.go` files); the C36 zero-statements bug does not apply.

All required attacks discharge.

---

## 4. Cascade-vocabulary attacks (post-Drop-3 methodology)

Per `~/.claude/agents/go-qa-falsification-agent.md` cascade-vocabulary attack family. Drop-4 cascade-shape inspection:

- **Droplet-with-children:** DROP_4's 4.1 has no children, is a leaf (droplet). Correct.
- **Segment path/package overlap without blocked_by:** N/A (no segments — 1 droplet drop).
- **Empty-blocked_by confluence:** N/A (no confluences).
- **Confluence with partial upstream coverage:** N/A.
- **Role/structural_type contradictions:** builder agent on droplet ✓; qa-proof/qa-falsification on droplet ✓.

No cascade-shape counterexamples land. DROP_4's tree shape is canonical-correct for a 1-droplet drop.

---

## 5. Spec-attack family (KindPayload-vs-final-code drift)

- **PLAN.md `paths` vs actual diff:** PLAN.md droplet 4.1 names `next/internal/core/enrichment_mode.go` + `next/internal/core/enrichment_mode_test.go`. `git diff 34c3519^ 34c3519 --name-only` returns exactly those two `.go` files (plus expected `BUILDER_WORKLOG.md` + `PLAN.md` state-flip metadata edits). No drift.
- **Acceptance criteria silently dropped:** all 13 A-bullets (A1, A1b, A2-A10, A12, A13) verified against the implementation in R9 + R16 above. A11 was withdrawn at planning and is documented as no-op. A9 is a Phase 6 orchestrator gate, not a droplet build-QA gate.
- **ContextBlocks constraint violated:** N/A (hylla does not use KindPayload yet — pre-Tillsyn-runtime).
- **DecisionLog gaps:** non-trivial decisions in `BUILDER_WORKLOG.md` `**Design choices:**` section: type shape, godoc transcription, single const block, IsValid switch, no scope expansion, test package choice, JSON test approach. Each named explicitly. No silent design decisions.

---

## 6. Shipped-but-not-wired attack family

DROP_4 ships `EnrichmentMode` as a type + 3 constants + 2 methods. The drop deliberately does NOT wire it to any consumer (no Parse, no AllEnrichmentModes, no marshaler hooks, no ingest pipeline, no CLI command, no MCP tool). This is the SKETCH §2 / §9 YAGNI lock — explicit deferral until the first loader-drop needs it.

**Is this the "schema-without-consumer" anti-pattern?** Per the falsification agent's "Shipped-But-Not-Wired Attack Family" — the anti-pattern is when a "shipped" claim implies wiring that doesn't exist. SKETCH §1 / PLAN.md `## Scope` correctly frame DROP_4 as landing the *type* + *boundary contract*, NOT as wiring it to consumers. The deferral is named (SKETCH §2.1-§2.7, PLAN.md `## Notes` YAGNI deferrals) and the future drop(s) where wiring lands is acknowledged ("the first loader drop that needs them"). This is the inverse of the Drop-3-droplet-3.20 anti-pattern: explicit deferral with anchor for future drops, not silent shipping of half a feature.

**REFUTED.** The deferral pattern is correctly handled.

---

## 7. Conclusion

**Verdict: pass.**

- Builder implementation matches PLAN.md A1-A13 byte-for-byte (R9, R16).
- mage gate green at 100% coverage (R3 independently verified).
- Phase 5 step 1 automated-gate-first satisfied (R17).
- All 18 spawn-prompt attack vectors REFUTED with grounded evidence.
- One LOW-severity observation (F1, missing compile-time `fmt.Stringer` assertion) — accept-as-risk, no round-2 dispatch needed; better landed as a project convention via the planning agent's next sweep.
- All 8 plan-QA mitigations (M30-M37) absorbed faithfully (R16).
- Cascade-vocabulary shape correct for a 1-droplet drop (§4 above).
- Spec-attack: zero drift between PLAN.md and final code (§5 above).
- Shipped-but-not-wired: explicit deferral, not silent half-feature (§6 above).

Recommended next phase: drop the parallel `BUILDER_QA_PROOF.md` round 1 verdict; both gates green → orchestrator commits `docs(drop-4): droplet 4.1 qa green` per WORKFLOW.md Phase 5 step 5, then advances to Phase 6 (drop-end `mage check` verification — A9).

---

## 8. Unknowns routed to orchestrator

- **U1.** Whether the LOW-severity F1 observation (compile-time `fmt.Stringer` assertion) should be filed as a refinement entry for the closeout-phase REFINEMENTS.md aggregation, or whether the planning-agent next-sweep should land a project-wide convention for typed-string-alias enums to standardize the test pattern. Recommend: closeout-phase entry, since it's not blocking and the rebuild has only one typed-string-alias enum today (`EnrichmentMode`) — premature to lift to a project convention before a second enum exists.
- **U2.** Whether plan-QA falsification's U2 (sample godoc location) and U3 (4.1.A1b positive whitelist) — both pre-build observations — were resolved in PLAN.md to dev satisfaction before Phase 4 build started. Reading the round-1 build (commit `34c3519`) suggests yes: A1b carries the positive whitelist + negative list per DROP_3 precedent (PLAN.md line 31), and the sample godoc lives in PLAN.md `## Notes` (not SKETCH). Routing only to confirm dev awareness on closeout.

---

## 9. Hylla Feedback

None — this review touched non-Go workflow files (PLAN.md, SKETCH.md, WORKFLOW.md, PLAN_QA_*.md, BUILDER_WORKLOG.md, .audit-allow.txt, .gitignore, CLAUDE.md) plus the two new Go files via Read tool (where the LSP / Hylla-go-graph would have been overkill for a single-file diff review). External-language semantics for the TOML whitespace claim resolved via Context7 `/burntsushi/toml` cleanly (one query, useful result). No Hylla queries attempted this round; no fallback misses to record.

---

End of build-QA falsification round 1.
