# DROP_4 Plan QA — Proof — Round 1

**Verdict:** pass

**Reviewer:** go-qa-proof-agent (subagent), 2026-05-12
**Plan under review:** `workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/PLAN.md` (Phase 1 planner output authored 2026-05-12)
**Round:** 1 — first plan-QA proof pass; no prior `PLAN_QA_PROOF_R*.md` exist for this drop.
**Sibling pair:** `PLAN_QA_FALSIFICATION.md` (parallel; not consulted to keep this pass adversarial-independent).
**SKETCH state inherited:** R3 prose absorption (M13 / M14 / M15(b) / M16) signed off 2026-05-12; sketch-QA R2 proof `pass` + R2 falsification `pass-with-mitigations`. No R3 sketch-QA round.

## Scope

Proof-oriented review verifies that the planner's translation of `SKETCH.md` R3 state into `PLAN.md` droplet 4.1's 13 acceptance bullets (A1–A13) and Notes prose is evidence-grounded and complete. Specifically:

1. SKETCH §7.1 → PLAN droplet 4.1 (paths / packages / acceptance / blocked_by / state).
2. SKETCH §9.1–§9.11 lock coverage across A1–A13 + Notes.
3. SKETCH R3 absorption (M13 / M14 / M15(b) / M16) preserved without backsliding.
4. Sentinel feasibility (each grep / find / mage invocation in A1–A13).
5. SKETCH cite accuracy on every parenthetical citation in A1–A13.
6. Scope adherence (no creep past SKETCH §2.1–§2.7 YAGNI deferrals).
7. Droplet shape conformance (WORKFLOW Phase 1 step 3 — paths / packages / acceptance / blocked_by / state: todo).
8. State + blocked_by + no `_BLOCKERS.toml`.

## Evidence sources consulted this round

- `workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/PLAN.md` (under review; read in full).
- `workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/SKETCH.md` (R3 source; read in full).
- `workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/SKETCH_QA_PROOF.md` (R1 proof — N1-N3 inventory).
- `workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/SKETCH_QA_FALSIFICATION.md` (R1 falsification — C1-C12, M1a/M2/M3/M5/M7 wording).
- `workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/SKETCH_QA_PROOF_R2.md` (R2 proof — F1-F8 supported, no regression on §9.1–§9.9; F3 character-by-character regex walk).
- `workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/SKETCH_QA_FALSIFICATION_R2.md` (R2 falsification — C13/C14/C15 + C5 re-opened, all prose-tightening, mitigations M13/M14/M15/M16).
- `PLAN.md` (project root; container row for DROP_4 with `blocked_by: DROP_3`, DROP_3 `state: done`).
- `workflow/drops/WORKFLOW.md` lines 1–300 (Phase 1 droplet shape, Phase 2 plan-QA, file lifecycle, `_BLOCKERS.toml` rule, Phase 5 + Phase 6 verification).
- `workflow/drops/DROP_3_REBUILD_SCAFFOLD/PLAN.md` lines 1–130 (droplet 3.2 13-bullet precedent; droplet 3.2.A1b axis-based scope lock verbatim).
- `workflow/drops/DROP_3_REBUILD_SCAFFOLD/SKETCH.md` lines 1–60 (§1 line 23 R2 deferral, §2.11 line 39 `No EnrichmentMode`).
- `SPEC.md` line 202 (`§3.1.5 The EnrichmentMode axis (structural_only / embeddings_only / full_enrichment) per internal/core/ingest_modes.go.`).
- Current-tree byte-for-byte string values verified via `SKETCH_QA_PROOF_R2.md` F8 (which re-quoted `main/internal/core/ingest_modes.go:7,9,11` this turn from R2 proof's verbatim quote).

## Findings

### F1 — SKETCH §7.1 → PLAN droplet 4.1 translation completeness — **supported**

- **SKETCH §7.1 mandates** (verbatim, SKETCH.md lines 138–151):
  - Paths: `next/internal/core/enrichment_mode.go`, `next/internal/core/enrichment_mode_test.go`.
  - Packages: `github.com/evanmschultz/hylla-next/internal/core`.
  - Acceptance bullets (7 listed in §7.1).
  - Blocked by: —.
- **PLAN droplet 4.1 captures** (verbatim, PLAN.md lines 21–52):
  - Paths: matches §7.1 byte-for-byte.
  - Packages: matches §7.1 byte-for-byte.
  - Acceptance: PLAN expands §7.1's 7 bullets into 13 (A1–A13) by splitting verification sentinels off into separate testable bullets. No SKETCH §7.1 requirement dropped:
    - "`enrichment_mode.go` declares `type EnrichmentMode string`" → A1.
    - "Three exported typed constants ... string values match SPEC verbatim" → A2.
    - "Godoc on every exported declaration. Type-level godoc cites SPEC §3.1.5" → A3.
    - "`String() string` method returning the underlying string" → A4.
    - "`IsValid() bool` method returning true exactly for the three constants" → A5.
    - "external `package core_test` file with at least one `TestX`" → A6.
    - "Table-driven tests cover the cases in §5" → A7.
    - "`mage checkPkg internal/core` from `next/` exits 0. Coverage on `internal/core` remains ≥70%" → A8.
    - Drop-end `mage check` (per WORKFLOW Phase 6, also SKETCH §8.13) → A9.
    - SKETCH §8.14 delta-sentinel → A10.
    - SKETCH §8.2 R2 anchored regex → A11 (redundant with A2's embedded sentinel; intentional for ID-stable audit reference).
    - SKETCH §8.5 untyped-regression sentinel → A12.
    - SKETCH §8.8 / §8.9 / §2.7 / §2.1 / §9.6 scope-fence → A13.
  - Blocked by: matches §7.1 byte-for-byte.

- **State field added**: `State: todo`. SKETCH §7.1 implies this via "single droplet ready to dispatch"; PLAN makes it explicit per WORKFLOW Phase 1 step 3 droplet shape requirement.

- **Verification section added** (PLAN lines 49–51): `mage checkPkg internal/core` (per-droplet, ties to A8) + `mage check` (drop-end, ties to A9). Internally consistent with SKETCH §6 "DROP_4 reuses all four targets unchanged" and §8.11 / §8.13.

- **Verdict:** supported. PLAN preserves every SKETCH §7.1 requirement and adds the WORKFLOW-mandated `state` field. The 7→13 bullet expansion is sentinel-decomposition, not scope creep.

### F2 — SKETCH §9.1–§9.11 lock coverage across A1–A13 + Notes — **supported**

Walked every lock in SKETCH §9.1 through §9.11. Each maps to an acceptance bullet, sentinel, or explicit Notes prose:

| SKETCH lock | PLAN location | Quote / evidence |
|---|---|---|
| §9.1 Typed string enum | A1 + A2 | A1 sentinel `grep -E '^type EnrichmentMode string$' ...` exactly 1 match. |
| §9.2 String values verbatim (SPEC + current-tree) | A2 | A2 says "String values match SPEC §3.1.5 and current-tree `main/internal/core/ingest_modes.go:7,9,11` verbatim (wire-compatibility lock per SKETCH §9.2)." |
| §9.3 Constant names exact | A2 | A2 names the three constants byte-for-byte; A2's "Named-constant sentinel" anchors the names. |
| §9.4 Methods locked to `String()` + `IsValid()` | A4 | A4 explicit: "No other methods on `EnrichmentMode` (per SKETCH §9.4 — methods locked to `String()` + `IsValid()` only; `Parse`, `Validate`, marshaler hooks are out of scope per SKETCH §2.2–§2.5)." |
| §9.5 Zero value invalid | A3 + A5 + A7 | A3: "(a) the zero value `EnrichmentMode("")` is NOT valid"; A5: "`EnrichmentMode("").IsValid() == false` is a load-bearing contract"; A7 "Zero value rejects" case. |
| §9.6 No `EmbeddingMode` constants | A13(c) + YAGNI Notes | A13(c): "No `EmbeddingMode` constants are added in this drop (per SKETCH §2.1 + §9.6 — EmbeddingMode is a separate output-telemetry axis deferred to whichever later drop first materializes ingest outputs)." |
| §9.7 File paths in `internal/core` | Paths block + A13(c) | Paths: `next/internal/core/enrichment_mode.go` + `_test.go`. A13(c): "DROP_4 touches nothing in `cmd/hylla`, `magefile.go`, `go.mod`, or `next/bin/`." |
| §9.8 No magefile changes | A13(c) | Same A13(c) clause. |
| §9.9 Single droplet | PLAN line 19 + Granularity rationale | "One droplet" + Granularity rationale "DROP_4 is the cascade's first 1-droplet drop, validating the workflow's handling of minimal-scope drops." |
| §9.10 Boundary discipline (R3 invariant-based) | A3 + Notes "Boundary-discipline contract (§9.10 R3)" | A3 godoc invariant: "callers receiving a raw string from an untyped boundary MUST guarantee the input matches one of the three SPEC §3.1.5 values exactly, then `IsValid()`-gate the cast before promoting"; Notes section quotes the invariant-based mechanism with TOML / JSON / CLI / MCP wire-format-specific framing. |
| §9.11 DROP_3 lock-release | Notes "§9.11 DROP_3 lock-release" section | Verbatim re-statement of DROP_3 §3.2.A1b axis-based scope lock + DROP_4 as legitimate release per SPEC §3.1.5. |

- **Verdict:** supported. All 11 SKETCH §9 locks have a PLAN.md home — either an acceptance bullet, an embedded sentinel, or a Notes-section paragraph. No silent omission.

### F3 — SKETCH R3 prose absorption (M13 / M14 / M15(b) / M16) preserved without backsliding — **supported**

R3 absorbed four SKETCH R2 falsification findings; PLAN.md must reflect each without reverting to R2's overclaim wording.

- **M13 (R3 §9.10 enforcement-reach honesty):** SKETCH R2 had "the §5 JSON silent-acceptance test case is the executable assertion of this contract"; R3 replaced with "documents the parse-time failure surface ... the boundary-discipline contract itself is culturally enforced via QA review of loader implementations against this godoc until a centralized `Parse(s string) (EnrichmentMode, error)` lands."
  - **PLAN A7 last bullet** reads: "This test documents the parse-time failure surface so future loader-drop builders see the assertion before writing loader code; it is NOT enforcement of the downstream 'no re-trim' contract half, which is godoc-cultural until the first loader drop lands."
  - **PLAN Notes "Boundary-discipline contract"** reads: "The §5 JSON silent-acceptance test (4.1.A7 last bullet) documents the parse-time failure surface in the test file; the 'no re-trim downstream' half is godoc-cultural until the first loader drop lands."
  - **Verdict:** M13 absorbed faithfully. PLAN does NOT claim the JSON test is "the executable assertion." ✓

- **M14 (R3 §9.10 invariant-based rephrasing):** SKETCH R2 prescribed "callers MUST `strings.TrimSpace` + cast + `IsValid()` AT the parse site"; R3 rephrased to "Boundary loaders MUST guarantee the value passed to `EnrichmentMode(...)` matches one of the three SPEC §3.1.5 string values exactly. The mechanism is wire-format-specific: JSON / MCP / CLI loaders typically `strings.TrimSpace` first; TOML loaders usually don't need to."
  - **PLAN A3 godoc invariant:** "callers receiving a raw string from an untyped boundary MUST guarantee the input matches one of the three SPEC §3.1.5 values exactly, then `IsValid()`-gate the cast before promoting to downstream code (wire-format-specific mechanism: TOML parsers already strip surrounding whitespace; JSON / CLI / MCP params typically require explicit trim)."
  - **PLAN Notes "Boundary-discipline contract":** "The exact-match mechanism is wire-format-specific: TOML parsers already strip surrounding whitespace; JSON / CLI flag / MCP param boundaries typically need `strings.TrimSpace` first."
  - **Verdict:** M14 absorbed faithfully. PLAN does NOT prescribe a universal `TrimSpace`; invariant-based "guarantee match exactly" with wire-format-specific commentary. ✓

- **M15(b) (R3 §8.14 delta-sentinel rewrite):** SKETCH R2 had "exactly 6 .go files at end of DROP_4" (absolute count, requiring future drops to author successor sentinels); R3 rewrote to "this drop adds exactly N `.go` files relative to predecessor's drop-end count."
  - **PLAN A10:** "DROP_4 adds **exactly 2 `.go` files** to `next/` relative to DROP_3's drop-end count (4 files). Post-DROP_4: `find next/ -type f -name '*.go'` returns exactly 6 files [list]. Delta form: `(find next/ -type f -name '*.go' | wc -l)` at end of DROP_4 minus the same at the parent commit of DROP_4's first builder commit = exactly 2. Future drops use the same delta-sentinel pattern."
  - **Verdict:** M15(b) absorbed faithfully. PLAN names "delta form" explicitly and notes "Future drops use the same delta-sentinel pattern." The absolute-6 figure is a derivation aid (DROP_3 count + DROP_4 delta), not a successor-burden. ✓ (Minor planner-absorbable note N1 below.)

- **M16 (R3 §5 IsValid-as-boundary-guard reframing):** SKETCH R2 framed the JSON test as "explicit assertion of the §9.10 boundary-discipline contract"; R3 reframed as "asserts the **IsValid-as-boundary-guard half** mechanically ... The complementary **'no re-trim downstream' half** is godoc-cultural in DROP_4."
  - **PLAN A7 last bullet:** "**JSON silent-acceptance (IsValid-as-boundary-guard half):** ... AND `dst.Mode.IsValid() == false`. This test documents the parse-time failure surface so future loader-drop builders see the assertion before writing loader code; it is NOT enforcement of the downstream 'no re-trim' contract half, which is godoc-cultural until the first loader drop lands. (per SKETCH §5 R3 reframing — C5/M16; §9.10 enforcement-reach acknowledgment — C13/M13)"
  - **Verdict:** M16 absorbed faithfully. PLAN names the "IsValid-as-boundary-guard half" explicitly and disclaims the downstream half. ✓

R3 absorption verified. No backsliding to R2 overclaim wording.

### F4 — Sentinel feasibility for every grep / find / mage invocation in A1–A13 — **supported**

Walked each sentinel:

- **A1** `grep -E '^type EnrichmentMode string$' next/internal/core/enrichment_mode.go` → exactly 1 match. Anchored line-start + line-end on the exact type-decl shape; rejects `type enrichmentMode string` typos. Well-formed. (Verified shape match against SKETCH §3 line `type EnrichmentMode string`.)
- **A2 (const-line-anchored):** `grep -E '^\s*EnrichmentMode\w+\s+EnrichmentMode\s*=\s*"(structural_only|embeddings_only|full_enrichment)"\s*$' next/internal/core/enrichment_mode.go` → exactly 3 matches. Already character-by-character verified in SKETCH_QA_PROOF_R2.md F3; PLAN A2/A11 carry the same regex byte-for-byte. ✓
- **A2 (named-constant):** `grep -E '^\s*EnrichmentMode(StructuralOnly|EmbeddingsOnly|Full)\s+EnrichmentMode\s*=' ...` → exactly 3 matches. Identifier-name set anchor. Well-formed.
- **A3** `grep -E 'SPEC §3\.1\.5' next/internal/core/enrichment_mode.go` → ≥1 match. Tests godoc citation presence. Well-formed.
- **A6 (package decl):** `head -1 next/internal/core/enrichment_mode_test.go | grep -qE '^package core_test$'`. First-line anchor matches DROP_3 `artifact_ref_test.go:5` convention. Well-formed.
- **A6 (TestX presence):** `grep -E '^func Test[A-Z]' next/internal/core/enrichment_mode_test.go` → ≥1 match. Catches placeholder-test files. Well-formed.
- **A8** `mage checkPkg internal/core` from `next/`. DROP_3 droplet 3.1.A2 locks `CheckPkg` signature + the bare import-relative `internal/core` arg form. Target exists. Coverage gate enforced inside `mage checkPkg`.
- **A9** `mage check` from `next/`. DROP_3 droplet 3.1.A2 locks `Check` as default target. Target exists.
- **A10** `find next/ -type f -name '*.go'` post-DROP_4 → exactly 6 (or delta = exactly 2 vs DROP_3). DROP_3 drop-end count was 4 (SKETCH_QA_PROOF_R2.md F4 verified). 4 + 2 = 6. Arithmetic correct.
- **A11** Same regex as A2 const-line-anchored. Redundant with A2 (planner-absorbable note N1 below) but well-formed.
- **A12 (untyped-regression):** `grep -E '^\s*EnrichmentMode\w+\s*=\s*"' next/internal/core/enrichment_mode.go` → zero matches on the correct typed shape.
  - Walk: matches `EnrichmentMode\w+` then `\s*=\s*"`. On the correct shape `    EnrichmentModeStructuralOnly EnrichmentMode = "structural_only"`, after `EnrichmentMode\w+` consumes `EnrichmentModeStructuralOnly`, the next char is a space (one char). `\s*` consumes the space; next required char is `=`, but actual is `E` (of `EnrichmentMode` type annotation). **No match.** ✓ Zero matches on typed shape.
  - On a hypothetical regression to untyped `EnrichmentModeFull = "full_enrichment"`, `EnrichmentMode\w+` greedy-matches `EnrichmentModeFull`; `\s*=\s*"` matches ` = "`. **Match.** Sentinel correctly fires on the regression failure mode.
- **A13(a)** `grep -r "github.com/evanmschultz/hylla[^-]" next/` → zero. Inherited from DROP_3 §8.1; the `[^-]` correctly excludes `hylla-next`. SKETCH_QA_PROOF F7 already verified.
- **A13(b)** `grep -ri 'v2\|version 2\|next-gen\|successor' next/` after `.audit-allow.txt` filtering → zero. Inherited from DROP_3 §8.4 / `.audit-allow.txt` exists at worktree root (SKETCH_QA_PROOF F6 verified).
- **A13(c)** `find next/ -type f -name '*.go'` outside `next/internal/core/` for files new relative to DROP_3 → zero. Equivalent to "DROP_4 touches nothing in cmd/hylla / magefile / go.mod / bin." Mechanically verifiable as a per-file diff against DROP_3's drop-end tree state.

Every sentinel is a real grep / find / mage invocation a build-QA reviewer can run mechanically with deterministic output. ✓

### F5 — SKETCH citation accuracy on every parenthetical citation — **supported**

Walked each parenthetical SKETCH cite in A1–A13 + Notes:

| PLAN cite | Verified against SKETCH |
|---|---|
| A1 "per SKETCH §8.1; type shape per SKETCH §3; typed-enum rationale per SKETCH §9.1" | §8.1 line 157 (type-decl sentinel); §3 line 59 (`type EnrichmentMode string`); §9.1 line 174 (typed-string-enum lock). All present. |
| A2 "per SKETCH §8.2 R2 anchored regex; §8.3; §9.2; §9.3" | §8.2 line 158 (R2 anchored regex); §8.3 line 159 (named-constant regex); §9.2 line 175 (string-value lock); §9.3 line 176 (constant-name lock). All present. |
| A3 "per SKETCH §8.4; §9.5; §9.10 R3 invariant-based rephrasing — C14/M14; §3 godoc block" | §8.4 line 160 (SPEC reference sentinel); §9.5 line 178 (zero-value invalid); §9.10 line 183 (R3 invariant-based with M14 cite); §3 godoc block lines 53–88. All present. |
| A4 "per SKETCH §3; §9.4" | §3 line 76 (`String() string` method); §9.4 line 177 (methods locked). All present. |
| A5 "per SKETCH §3; §9.5; zero-value-is-invalid lock" | §3 lines 81–87 (`IsValid` switch); §9.5 line 178 (lock). All present. |
| A6 "per SKETCH §8.6; §8.7; §9.7" | §8.6 line 162 (TestX presence); §8.7 line 163 (package core_test); §9.7 line 180 (file paths). All present. |
| A7 "per SKETCH §5 R3 reframing — C5/M16; §9.10 enforcement-reach acknowledgment — C13/M13" | §5 R3 last bullet line 124 (R3 per falsification R2 C5/M16); §9.10 line 183 (R3 enforcement-reach acknowledgment per C13/M13). All present. |
| A8 "per SKETCH §8.11; §8.11 coverage gate" | §8.11 line 167 (coverage gate). Present. |
| A9 "per SKETCH §8.13; §8 'drop-end' gate; DROP_3 §3.2.A8 precedent" | §8.13 line 169 (cmd/hylla testless carve-out); §8 drop-end framing line 130; DROP_3 §3.2.A8 line 94 (drop-end mage check precedent). All present. |
| A10 "per SKETCH §8.14 R3 delta-sentinel — C15/M15(b); supersedes DROP_3's absolute-count §8.2 sentinel" | §8.14 line 170 (R3 delta-sentinel per C15/M15(b)). Present. |
| A11 "per SKETCH §8.2 R2 — C2/M2; regex verified character-by-character in SKETCH_QA_PROOF_R2.md F3" | §8.2 line 158 (R2 anchored regex per C2/M2). Present. |
| A12 "per SKETCH §8.5" | §8.5 line 161 (untyped-regression sentinel). Present. |
| A13(a) "old-tree module not imported per SKETCH §8.8 + DROP_3 §8.1" | §8.8 line 164 (module isolation); DROP_3 §8.1 line 126. Both present. |
| A13(b) "per SKETCH §8.9" | §8.9 line 165 (v2 / successor framing audit). Present. |
| A13(c) "per SKETCH §2.7 scope fence" + "per SKETCH §2.1 + §9.6" | §2.7 line 42 (scope fence); §2.1 line 36 (no EmbeddingMode); §9.6 line 179. All present. |
| Notes "§9.11 DROP_3 lock-release" "per SKETCH §9.11 — C7/M7" | §9.11 line 184. Present. |
| Notes "Boundary-discipline contract (§9.10 R3)" "per SKETCH §9.10 R3 — C1/M1a, C13/M13, C14/M14" | §9.10 line 183 (R3 invariant-based, cites all three CX-IDs). Present. |
| Notes "YAGNI deferrals" bullets cite "§2.2, §2.3, §2.4, §2.5, §2.6, §2.1, §9.6, §2.7" | All present at SKETCH lines 37, 38, 39, 40, 41, 36, 179, 42 respectively. |
| Granularity rationale "per SKETCH §9.9; §2 LOC estimate" | §9.9 line 182 (single droplet lock); §2 LOC estimate line 44 ("Net ~30-50 LOC production + ~40-60 LOC test"). Both present. |

Every parenthetical citation resolves to a real SKETCH line. No mis-cite, no fabricated section reference. ✓

### F6 — Scope adherence (SKETCH §2.1–§2.7 YAGNI deferrals respected) — **supported**

Walked each SKETCH §2 deferral against PLAN.md surface:

- **§2.1 No `EmbeddingMode` constants:** PLAN A13(c) + YAGNI Notes "EmbeddingMode constants (§2.1, §9.6) — not in this drop." ✓
- **§2.2 No `ParseEnrichmentMode`:** PLAN A4 "No other methods on `EnrichmentMode`"; YAGNI Notes "ParseEnrichmentMode (§2.2) — deferred." Planner added Notes N1's `ErrInvalidEnrichmentMode` sentinel deferral as a sub-case of §2.4 explicitly ("Named sentinel variable `ErrInvalidEnrichmentMode` similarly deferred (R1 proof N1 — sub-case of §2.4, non-blocking)"). ✓
- **§2.3 No `AllEnrichmentModes`:** A4 lockdown + YAGNI Notes. ✓
- **§2.4 No `Validate() error`:** A4 lockdown + YAGNI Notes. ✓
- **§2.5 No JSON / TOML marshaler hooks:** A4 explicit "marshaler hooks are out of scope per SKETCH §2.2–§2.5"; YAGNI Notes "JSON/TOML marshaler hooks (`MarshalText` / `UnmarshalText`, §2.5) — deferred." ✓
- **§2.6 No `EnrichmentModeZero` sentinel constant:** YAGNI Notes "`EnrichmentModeZero = ""` sentinel constant (§2.6) — not added." ✓
- **§2.7 No changes to `cmd/hylla`, `magefile.go`, `go.mod`, `next/bin/`, or `internal/core/artifact_ref.go`:** A13(c) explicit "DROP_4 touches nothing in `cmd/hylla`, `magefile.go`, `go.mod`, or `next/bin/`." YAGNI Notes "No changes to `cmd/hylla`, `magefile.go`, `go.mod`, `next/bin/`, or `internal/core/artifact_ref.go` (§2.7)." ✓

Every §2 deferral has an explicit PLAN-side acknowledgment, and A4's method lockdown ("No other methods on `EnrichmentMode`") plus A13(c)'s file-set lockdown collectively close the surface against silent addition of any §2.1–§2.7 item during build. ✓

### F7 — Droplet shape conformance (WORKFLOW Phase 1 step 3) — **supported**

WORKFLOW.md line 150 requires droplets to carry `paths`, `packages`, `acceptance`, `blocked_by`, `state: todo`. PLAN droplet 4.1 lines 23–52:

- **State:** `todo` (line 24). ✓
- **Paths:** lines 25–26. ✓
- **Packages:** line 28. ✓
- **Acceptance:** A1–A13 lines 30–48. ✓
- **Blocked by:** `—` line 52. ✓
- **Bonus — Verification:** lines 49–51 (`mage checkPkg` per-droplet + `mage check` drop-end). Not WORKFLOW-mandated but matches DROP_3 droplet 3.2 precedent (lines 95–97). ✓

All five required fields present. ✓

### F8 — State + blocked_by + no `_BLOCKERS.toml` correctness — **supported**

- **Drop-level `state: planning`** (PLAN.md line 3) — correct for Phase 2 plan-QA. ✓
- **Drop-level `Blocked by: DROP_3 (closed 2026-05-12)`** (PLAN.md line 4) — DROP_3 project-root state is `done` per `PLAN.md` line 38, so no external block remains. ✓
- **Droplet 4.1 `Blocked by: —`** (PLAN.md line 52) — DROP_4 has 1 droplet, no internal predecessors. ✓
- **No `_BLOCKERS.toml`** — WORKFLOW.md line 63: "Created only when the dir has more than one immediate child." DROP_4 has 1 droplet. PLAN.md line 19 explicit: "No `_BLOCKERS.toml` — DROP_4 has exactly one immediate child, per WORKFLOW.md § '`_BLOCKERS.toml`' rule." ✓ Filesystem listing of `workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/` does not include `_BLOCKERS.toml` (verified by tool-call evidence: the four SKETCH_QA files + SKETCH.md + PLAN.md are the only files Read returned for this dir; no `_BLOCKERS.toml` exists).

State, blocked_by, and `_BLOCKERS.toml` absence all correct. ✓

### F9 — Scope-text consistency between PLAN ## Scope and SKETCH §1 / SPEC §3.1.5 — **supported**

- **PLAN ## Scope** (line 15): "Land the `EnrichmentMode` axis per SPEC §3.1.5 — the three-value enum that names which enrichments an ingest pipeline runs (`structural_only` / `embeddings_only` / `full_enrichment`). Deferred from DROP_3 per its §2.11 / §9.6 YAGNI lock (no ingest pipeline existed yet, so the enum was unreachable). DROP_4 brings it in as a typed string enum in `next/internal/core/` alongside the DROP_3-landed `ArtifactRef` + `Version` types. The rebuild's improvement over the current tree's untyped string constants is type safety at boundary points (config / CLI / MCP param parse). Single-droplet drop; validates the cascade's 1-droplet handling."
- **SKETCH §1** (line 14): "Land the `EnrichmentMode` axis per SPEC §3.1.5 as a typed string enum in `next/internal/core/`. Three values per the SPEC contract: structural_only / embeddings_only / full_enrichment." + line 30: "DROP_4 is the cascade's first 1-droplet drop — a deliberate shakedown of the workflow's handling when a drop is small enough to need only one builder pass."
- **SPEC §3.1.5** (SPEC.md line 202): "**§3.1.5 The `EnrichmentMode` axis** (`structural_only` / `embeddings_only` / `full_enrichment`) per `internal/core/ingest_modes.go`."
- **DROP_3 SKETCH §2.11** (line 39): "**§2.11 No `EnrichmentMode`.** Deferred per R2 reconciliation (was draft 1 §5.2 / droplet 3.3). Unreachable in DROP_3's scope; lands in whichever later drop first needs it."
- **DROP_3 SKETCH §9.6 reference** (line 23): "It lands in whichever later drop first needs it. See §9.2 / §9.6 lock notes."

PLAN ## Scope correctly cites DROP_3 §2.11 / §9.6 as the deferral source, names the SPEC §3.1.5 axis verbatim, and frames DROP_4 as the legitimate landing per SKETCH §9.11's axis-based-scope-lock-release framing. Consistent across all four sources. ✓

### F10 — DROP_3 lock-release explicitly acknowledged — **supported**

PLAN Notes section "§9.11 DROP_3 lock-release" (lines 56–58) reads: "DROP_3 droplet 3.2.A1b explicitly forbade `EnrichmentMode` from `next/internal/core/` for the scope of DROP_3 (axis-based scope lock, not name-based — per DROP_3 R2 plan-QA falsification C25 / mitigation M25). DROP_4 is the legitimate release of that lock: SPEC §3.1.5 names `EnrichmentMode`'s home as `internal/core/ingest_modes.go`, and DROP_3's own SKETCH R2 anticipated exactly this deferred landing. The remaining DROP_3 §3.2.A1b forbiddances (`ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`, storage/port/interface declarations) remain in effect — each lands in its own later SPEC-anchored drop. (per SKETCH §9.11 — C7/M7)"

Verbatim cross-check against DROP_3 PLAN.md line 82's 3.2.A1b parenthetical "(R2-mitigation M25 per plan-QA falsification C25 — axis-based scope lock, not name-based.)" — PLAN Notes paraphrase is faithful to the source. The list of remaining forbiddances matches DROP_3 §3.2.A1b verbatim. ✓

## Notes (non-blocking, planner-absorbable or accepted)

- **N1 — Mild sentinel duplication between A2 and A11.** A2 embeds the const-line-anchored regex *and* the named-constant regex in its acceptance text. A11 separately re-states the const-line-anchored regex with the SKETCH §8.2 R2 cite and the verification-anchor pointer to SKETCH_QA_PROOF_R2.md F3. The duplication is intentional (A11 serves as an ID-stable audit-anchor for build-QA to cite), but a build-QA reviewer might wonder why A2 + A11 carry the same sentinel. Planner can keep as-is (the ID-stable audit-anchor framing is the correct rationale) or fold A11 into A2 with a parenthetical "this is the §8.2 R2 sentinel" note. Non-blocking — both sentinels are well-formed and the redundancy hurts nothing at build time.

- **N2 — A10's hybrid absolute+delta wording.** A10 names both "Post-DROP_4: ... returns exactly 6 files" (absolute) and "Delta form: ... = exactly 2" (delta). M15(b)'s R3 intent was to shift sentinel authoring from absolute (which forces successor-drop authors to recompute) to delta (each drop holds its own delta), making the absolute count derivable but not the load-bearing sentinel. PLAN A10 frames the delta as the primary form and the absolute count as a derivation aid; the closing sentence "Future drops use the same delta-sentinel pattern" makes the discipline explicit. A pedantic reading could ask whether the absolute count's presence creates the same "successor must update" burden M15(b) was designed to retire. Builder / build-QA reading A10 should treat the delta as canonical; the absolute count is the post-build assertion for *this specific* drop. Planner-absorbable: A10 could trim the absolute count to "the resulting set is `{magefile.go, cmd/hylla/main.go, ..., enrichment_mode.go, enrichment_mode_test.go}`" without naming "6 files" as the load-bearing number. Non-blocking — the current wording is internally consistent and the M15(b) intent is preserved by the explicit delta framing.

- **N3 — Acceptance-bullet density.** PLAN droplet 4.1 has 13 acceptance bullets (A1–A13) for a ~85 LOC drop. DROP_3 droplet 3.2 had 8 (A1, A1b, A2, A3, A4, A5, A6, A7, A8 — actually 9 including 3.2.A1b). The higher count is driven by SKETCH §8's 14 named sentinels each becoming an acceptance bullet plus scope-fence A13 carrying three lettered sub-clauses (a)/(b)/(c). Each bullet is sentinel-decomposed, not padded — no acceptance bullet is unevidenced. Non-blocking, but a future planner targeting a similarly small drop might want to consolidate scope-fence sentinels into a single A-bullet with sub-bullets to reduce visual density.

## Coverage of attack vectors named in the task prompt

The task prompt enumerated 11 attack vectors. Each addressed by findings above:

1. SKETCH-to-PLAN translation completeness — F1.
2. SKETCH §9.1–§9.11 lock coverage — F2.
3. R3 prose absorption (M13 / M14 / M15(b) / M16) preserved — F3.
4. Sentinel feasibility — F4.
5. Citation accuracy — F5.
6. Scope adherence (§2.1–§2.7) — F6.
7. Droplet shape conformance (WORKFLOW Phase 1 step 3) — F7.
8. State + blocked_by correctness — F8.
9. No `_BLOCKERS.toml` correctness — F8.
10. Scope sentence consistency — F9.
11. DROP_3 lock-release acknowledged — F10.

Every attack vector resolved to a finding. None silently dropped.

## Conclusion

**Verdict: pass.**

- All 11 SKETCH §9 locks (§9.1–§9.11) have a PLAN-side home — acceptance bullet, embedded sentinel, or Notes paragraph (F2).
- All 7 SKETCH §2 YAGNI deferrals (§2.1–§2.7) are respected; A4's method lockdown + A13(c)'s file-set lockdown close the surface against silent addition (F6).
- All 4 SKETCH R3 absorptions (M13 / M14 / M15(b) / M16) are preserved faithfully in PLAN A3 / A7 / A10 / Notes "Boundary-discipline contract" + "§9.11" sections, with no backsliding to SKETCH R2's overclaim wording (F3).
- Every A1–A13 sentinel is a real grep / find / mage invocation a build-QA reviewer can run mechanically (F4); A12 regex specifically walked character-by-character against the §3 typed-const shape to confirm zero matches, and against a hypothetical untyped-regression to confirm the sentinel correctly fires.
- Every parenthetical SKETCH citation in A1–A13 + Notes resolves to a real SKETCH line (F5).
- Droplet 4.1 carries all 5 WORKFLOW-required fields (paths / packages / acceptance / blocked_by / state) + a bonus Verification section (F7).
- `_BLOCKERS.toml` correctly absent (DROP_4 has 1 immediate child), with explicit acknowledgment in PLAN line 19 (F8).
- PLAN ## Scope cites DROP_3 §2.11 / §9.6 deferral source + SPEC §3.1.5 axis + 1-droplet-shakedown framing consistently with SKETCH §1, SKETCH §9.11, and SPEC.md line 202 (F9).
- DROP_3 droplet 3.2.A1b axis-based scope lock-release is explicitly acknowledged in PLAN Notes §9.11 section, with the remaining forbiddances (`ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`, storage/port/interface declarations) correctly preserved (F10).

N1–N3 are observability / prose-density observations the planner can absorb or leave as-is without re-running plan-QA. None blocks Phase 4 build dispatch.

The plan is ready for the parallel falsification round to clear and for Phase 3 dev sign-off → Phase 4 build.

## Unknowns routed to orchestrator

- **U1 — Falsification pair's R1 verdict.** This R1 proof pass declares evidence completeness; the parallel `PLAN_QA_FALSIFICATION.md` R1 may surface counterexamples that change the verdict. Final close depends on both R1 plan-QA rounds clearing per WORKFLOW.md Phase 2 → Phase 3.
- **U2 — Dev sign-off on PLAN A3 godoc text length.** A3's godoc invariant requires the type-level godoc to include (a) zero-value-invalid, (b) boundary-discipline wire-format-specific guarantee, (c) "no re-cast downstream" half. That is a meaningful chunk of prose for a single type comment. Builder may produce ~10–15 lines of godoc on the type alone. Non-blocking for plan-QA, but worth confirming dev expects that godoc density before Phase 4 build starts. Route to dev in Phase 3 discuss.

## Hylla Feedback

N/A — this review touched only non-Go drop coordination files (PLAN.md ×3, SKETCH.md ×2, SKETCH_QA_* ×4, WORKFLOW.md, SPEC.md). Hylla is Go-only today; non-Go review work bypasses Hylla by design (CLAUDE.md § "Code Understanding Rules" item 3). No Hylla queries attempted this round; no fallback misses to record. Current-tree byte-for-byte string-value verification was inherited from SKETCH_QA_PROOF_R2.md F8's verbatim quote rather than re-read (the `main/internal/core/ingest_modes.go` path lies outside this checkout's `polyglot-foundation/` working directory; the proof_R2 quote is the authoritative substrate this round).
