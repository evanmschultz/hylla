# DROP_4 Plan QA — Falsification — Round 1

**Verdict:** pass-with-mitigations

**Reviewer:** go-qa-falsification-agent (plan-QA, Round 1)
**Plan under attack:** `workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/PLAN.md` (planner Phase 1 output, single droplet 4.1 with A1–A13)
**Sketch lineage:** R3 (prose absorption of sketch-QA R2 M13 / M14 / M15(b) / M16 — no R3 sketch-QA round).
**Sibling pass output:** `PLAN_QA_PROOF.md` (parallel; not consulted to keep this pass adversarial-independent).
**Today:** 2026-05-12.

Falsification asks *"can I construct a case where this plan lets a wrong build through?"*. Counterexamples below name the exact PLAN.md line under attack, the literal-letter loophole, the implication if accepted unchanged, and either a recommended mitigation or an explicit-accept rationale. Numbering starts at `C30` (sketch-QA used C1–C16; DROP_3 plan-QA used C21–C29).

---

## 0. Required-attacks disposition (WORKFLOW.md Phase 2 step 1)

WORKFLOW.md Phase 2 step 1 names three mandatory attacks. DROP_4 has exactly one droplet, so most are vacuously discharged — verifying each:

- **Missing `blocked_by` between droplets sharing a file or package.** Vacuous — DROP_4 has one droplet (4.1). No siblings sharing a package or file. Verified by direct read of PLAN.md `## Planner` section (lines 21–52): exactly one `### Droplet 4.1 — ...` heading; no `### Droplet 4.2` or higher exists.
- **Cycles in `blocked_by`.** Vacuous — single-node graph has no edges, hence no cycle. PLAN.md droplet row `Blocked by: —` (line 52). Inter-drop blocking (DROP_4 blocked_by DROP_3) lives in project-root `PLAN.md` line 39 + this drop's header line 4; DROP_3 closed 2026-05-12, so the upstream edge is satisfied.
- **`_BLOCKERS.toml` / `PLAN.md` drift.** Vacuous — WORKFLOW.md line 63 (canonical schema rule): "Created only when the dir has more than one immediate child." DROP_4 has one child. PLAN.md line 19 explicitly states `No _BLOCKERS.toml — DROP_4 has exactly one immediate child, per WORKFLOW.md § "_BLOCKERS.toml" rule.` Verified via `ls workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/` (this turn): no `_BLOCKERS.toml` present. Correct application of the WORKFLOW.md rule.

All three required attacks discharge vacuously. No counterexample on the mandatory-attack axis.

---

## 1. Counterexamples (additional attack vectors per spawn prompt)

### C30 — A7 last bullet (JSON test) has literal-text-corruption: raw markdown contains escaped backticks (HIGH)

**PLAN.md line under attack:** 4.1.A7 last sub-bullet (`PLAN.md:42`), verbatim text:

> **JSON silent-acceptance (IsValid-as-boundary-guard half):** `json.Unmarshal([]byte(`+"`"+`{"mode":"foo"}`+"`"+`, &dst)` against a struct with `Mode EnrichmentMode` field succeeds with `nil` error (Go stdlib contract — typed `string` alias unmarshals silently without validation), AND `dst.Mode.IsValid() == false`. ...

**Failure case.** The string `` `+"`"+`{"mode":"foo"}`+"`"+` `` is Go-source quote-concatenation syntax (`backtick`+`"`"`+`backtick`) accidentally embedded in markdown prose. A builder reading the markdown source sees:

- The literal characters `` ` `` (U+0060 backtick), `+`, `"`, `` ` `` (U+0060), `"`, `+`, `` ` `` — three backticks plus two `+"` `+"` patterns surrounding the actual payload `{"mode":"foo"}`.
- Markdown renders this as inline-code segments separated by literal text. The CLI tool a builder uses (Read, Glob, Edit, etc.) sees the raw bytes.

A builder cannot literally paste `[]byte(`+"`"+`{"mode":"foo"}`+"`"+`,` into Go test code — it is not valid Go syntax. The intended Go expression is one of:

```go
json.Unmarshal([]byte(`{"mode":"foo"}`), &dst)    // raw string literal
json.Unmarshal([]byte(`+"`"+`{"mode":"foo"}`+"`"+`), &dst)   // gibberish — not parseable
```

The corruption came from how someone composed the markdown bullet: they wanted to write a Go raw-string-literal `` `{"mode":"foo"}` `` inside an inline-code span `` `...` ``, hit the nested-backtick problem, and produced this escape soup. SKETCH §5 (R3 source) reads cleanly: `` `json.Unmarshal([]byte(`{"mode":"foo"}`), &dst)` `` — but the PLAN.md author tried to render that inside another backtick span and broke it.

**Implication if accepted unchanged.** Build-QA falsification firing this round will see the raw text and either (a) recognize the intended Go expression and pass the bullet on intent (loose-reading; pollutes audit trail) or (b) attack the bullet as nonsense and force a R2 planner respin. A builder reading the bullet has to guess what Go code to write. The most likely guess is the SKETCH §5 R3 form `json.Unmarshal([]byte(\`{"mode":"foo"}\`), &dst)` — which is correct. But the bullet does not literally say that.

This is a load-bearing acceptance bullet for §9.10's "executable assertion" half. A garbled bullet undermines build-QA's ability to verify the specific assertion the SKETCH R3 absorption was supposed to land. Severity: HIGH because the test bullet is the *only* mechanically-checkable piece of §9.10's contract per SKETCH §9.10 R3, and a corrupted spec means the build-QA gate cannot fire cleanly on it.

**Recommended mitigation (M30).** Replace the last sub-bullet of A7 with a fenced Go code block that escapes the nesting cleanly:

> **JSON silent-acceptance (IsValid-as-boundary-guard half):** The test exercises:
>
> ```go
> var dst struct {
>     Mode core.EnrichmentMode `json:"mode"`
> }
> err := json.Unmarshal([]byte(`{"mode":"foo"}`), &dst)
> // assert err == nil (Go stdlib contract — typed string alias unmarshals silently)
> // assert dst.Mode.IsValid() == false (Hylla protection — boundary guard catches it)
> ```
>
> This test documents the parse-time failure surface so future loader-drop builders see the assertion before writing loader code; it is NOT enforcement of the downstream "no re-trim" contract half, which is godoc-cultural until the first loader drop lands. (per SKETCH §5 R3 reframing — C5/M16; §9.10 enforcement-reach acknowledgment — C13/M13)

Fenced block side-steps the inline-backtick nesting entirely. The two `// assert` comment lines pin the two assertions A7 wants without re-quoting them as inline-code spans.

### C31 — A3 mandates godoc prose not present in SKETCH §3's locked code shape (HIGH)

**PLAN.md line under attack:** 4.1.A3 (`PLAN.md:32`), verbatim text:

> Godoc on every exported declaration in `enrichment_mode.go` (type + each constant + `String` method + `IsValid` method). Type-level godoc **must** include the string `SPEC §3.1.5` (`grep -E 'SPEC §3\.1\.5' next/internal/core/enrichment_mode.go` returns ≥1 match) and must state that: (a) the zero value `EnrichmentMode("")` is NOT valid; (b) callers receiving a raw string from an untyped boundary MUST guarantee the input matches one of the three SPEC §3.1.5 values exactly, then `IsValid()`-gate the cast before promoting to downstream code (wire-format-specific mechanism: TOML parsers already strip surrounding whitespace; JSON / CLI / MCP params typically require explicit trim); and (c) downstream consumers MUST NOT re-cast the typed value to `string` for re-trim or re-validation — the value is trusted once it crosses the parse boundary. ...

Cross-reference SKETCH §3 locked-shape godoc (`SKETCH.md:53-58`), verbatim:

```go
// EnrichmentMode names which enrichments an ingest pipeline runs per SPEC §3.1.5.
// Three values are defined; any other value (including the zero value "") is invalid
// and MUST be rejected at boundary points via IsValid before being promoted to a
// trusted code path. The rebuild's typed alias improves on the current tree's
// untyped string constants (main/internal/core/ingest_modes.go) by making misuse
// a type error.
type EnrichmentMode string
```

**Failure case.** SKETCH §3's locked-shape type-level godoc contains:

- Claim (a) — "any other value (including the zero value `\"\"`) is invalid" ✓
- A boundary-points + IsValid mention ✓ (partial)
- The "rebuild improves on current tree" sentence (not required by A3)

SKETCH §3's locked-shape type-level godoc does NOT contain:

- The "wire-format-specific mechanism: TOML parsers already strip surrounding whitespace; JSON / CLI / MCP params typically require explicit trim" prose required by A3 claim (b)
- The "downstream consumers MUST NOT re-cast the typed value to `string` for re-trim or re-validation — the value is trusted once it crosses the parse boundary" prose required by A3 claim (c)

A builder copy-pasting SKETCH §3's locked-shape godoc verbatim into `next/internal/core/enrichment_mode.go` produces godoc that PASSES A3's "SPEC §3.1.5" sentinel + claim (a) but FAILS claims (b) and (c). Build-QA proof / falsification have to construct case-by-case reads of the godoc text to verify each claim (no mechanical sentinel for claim (b) or (c) — both are prose-level requirements).

SKETCH §9.10 R3 line (`SKETCH.md:183`) says "Documented in godoc on the `EnrichmentMode` type" — meaning §9.10's prose IS supposed to be in the godoc. So the contract IS that claims (b) and (c) land in godoc. The drift is between SKETCH §3's locked shape (incomplete) and §9.10's documented-in-godoc requirement (complete). PLAN.md A3 reflects §9.10's requirement; SKETCH §3 is the older starting shape that wasn't updated to absorb §9.10 R3 prose.

**Implication if accepted unchanged.** A naive builder treats SKETCH §3's locked shape as ground truth, ships matching godoc, and FAILS A3's claim-(b)/(c) coverage. Build-QA fires red on A3 (good — gate works), builder rewrites godoc to add the §9.10 prose, drop ships. Cost: one extra build-QA round + one extra builder round for prose A3 already required but SKETCH §3 didn't model. Avoidable if the planner had either (a) embedded the full §9.10 prose into a sample godoc block in the plan, or (b) called out the SKETCH §3 / §9.10 drift explicitly.

**Severity: HIGH** because A3 is the load-bearing godoc-contract bullet for §9.10 — the only mechanical leg of the §9.10 R3 contract that is NOT godoc-cultural is A7's JSON test, and A3 is the godoc leg. If A3's gate fires on prose drift, the cost is one rebuilder loop the plan could have prevented.

**Recommended mitigation (M31).** PLAN.md `## Notes` section adds a "Sample type-level godoc (A3-compliant)" subsection with the locked shape that satisfies claims (a)+(b)+(c). Example:

```go
// EnrichmentMode names which enrichments an ingest pipeline runs per SPEC §3.1.5.
// Three values are defined; any other value (including the zero value
// EnrichmentMode("")) is invalid (A3.a).
//
// Callers receiving a raw string from an untyped boundary MUST guarantee the
// input matches one of the three SPEC §3.1.5 values exactly, then IsValid()-
// gate the cast before promoting to downstream code (A3.b). The exact-match
// mechanism is wire-format-specific: TOML parsers already strip surrounding
// whitespace; JSON / CLI / MCP params typically require explicit trim.
//
// Downstream consumers MUST NOT re-cast the typed value to string for re-trim
// or re-validation — the value is trusted once it crosses the parse boundary
// (A3.c). See SKETCH §9.10 R3.
//
// The rebuild's typed alias improves on the current tree's untyped string
// constants (main/internal/core/ingest_modes.go) by making misuse a type
// error.
type EnrichmentMode string
```

Sample godoc lets the builder copy-paste correctly on round 1. The (A3.a) / (A3.b) / (A3.c) annotations in the prose make build-QA's verification trivially mechanical (grep for each anchor) and remove ambiguity about which sentence covers which sub-claim.

Alternative (lighter touch): add a single sentence to A3: "Sample type-level godoc satisfying claims (a)/(b)/(c) is in SKETCH §3's locked shape **plus** the §9.10 R3 prose; SKETCH §3's draft 1 godoc alone does NOT satisfy claims (b) and (c)." Names the gap without producing the sample.

### C32 — "Granularity rationale" cites uncodified sizing convention (MED — mirrors DROP_3 C28)

**PLAN.md line under attack:** `## Notes` § "Granularity rationale" (`PLAN.md:76`), verbatim:

> One droplet, well within the till-go atomic-droplet sizing (1–4 code blocks, ≤120 LOC production). Production estimate: ~35 LOC including godoc. Test estimate: ~50 LOC (table-driven, six case groups). Total: ~85 LOC across 2 files. DROP_4 is the cascade's first 1-droplet drop, validating the workflow's handling of minimal-scope drops. (per SKETCH §9.9; §2 LOC estimate)

**Failure case.** The phrase "till-go atomic-droplet sizing (1–4 code blocks, ≤120 LOC production)" cites a sizing convention this project does not codify. Verified against the two canonical droplet-sizing sources:

- **CLAUDE.md line 27** (verified this turn): "**Drops and Droplets** ... Target: one source file + its co-located test, a few blocks of change (~80 LOC net typical, ~200 LOC soft ceiling, ≤3 files)."
- **WORKFLOW.md** (verified this turn): contains "droplet" definitions but no "1–4 code blocks, ≤120 LOC production" phrasing.

The PLAN.md `Notes` invokes "till-go" — that is a reference to upstream Tillsyn's go-flavored agent sizing, NOT to hylla's codified rule. Hylla's rule is CLAUDE.md's "~80 LOC net typical, ~200 LOC soft ceiling, ≤3 files." The two rules give different upper bounds (80/200 LOC net vs 120 LOC production-only) and different file caps (≤3 files vs unstated).

This is the same anti-pattern DROP_3 plan-QA C28 caught and the planner removed: a "convention" invented inside PLAN.md `Notes` that is not codified in CLAUDE.md or WORKFLOW.md. DROP_3 closeout `REFINEMENTS.md` did not record this as a refinement — DROP_3 simply struck the carve-out. DROP_4 re-introduces a variant of the same pattern under a different name ("till-go atomic-droplet sizing" vs DROP_3's "WORKFLOW droplet-sizing convention").

**Implication if accepted unchanged.** Repeats the DROP_3 C28 lesson: a "Granularity rationale" that cites a not-here-codified convention sets precedent for future drops to bootstrap larger droplets by invoking the same out-of-spec convention. The current drop is small enough that the convention is unnecessary — ~85 LOC across 2 files is comfortably within CLAUDE.md's "~80 LOC net typical, ≤3 files" without any carve-out invocation.

**Severity: MED** because the rationale is decorative for DROP_4 (~85 LOC fits CLAUDE.md's rule without any special pleading) but establishes a precedent that grows the planner's discretion over droplet sizing in future drops.

**Recommended mitigation (M32).** Rewrite the "Granularity rationale" to cite CLAUDE.md's actual rule:

> One droplet. Per CLAUDE.md § "Drops and Droplets": "Target: one source file + its co-located test, a few blocks of change (~80 LOC net typical, ~200 LOC soft ceiling, ≤3 files)." DROP_4 ships 2 files (production + test) at ~85 LOC net total — comfortably under both the typical and soft-ceiling targets, no carve-out needed. DROP_4 is the cascade's first 1-droplet drop, validating the workflow's handling of minimal-scope drops. (per SKETCH §9.9)

Removes the uncodified-convention citation, names the actual rule, and demonstrates the drop is within bounds without invoking any special accounting. Matches the DROP_3 R2 rewrite of the same anti-pattern (PLAN.md `Notes` § "Granularity rationale" R2 form).

### C33 — A8 "Target: ≥90% (trivially 100%)" is aspirational, not enforceable (MED)

**PLAN.md line under attack:** 4.1.A8 (`PLAN.md:43`), verbatim:

> `mage checkPkg internal/core` from `next/` exits 0. Per-package coverage for `github.com/evanmschultz/hylla-next/internal/core` remains ≥70% (hard floor per SPEC §1.2.1 and CLAUDE.md). **Target: ≥90% (trivially 100% on the new exported surface given the §5 test cases).** `go vet` (inside the target) passes clean.

**Failure case.** "Target: ≥90% (trivially 100%)" is rhetorical — the word "Target" reads as aspirational, not as a gate. The mage `coverageGate` (verified this turn at `next/magefile.go:37` constant `coverageThreshold = 70.0` and line 286 check `pct < coverageThreshold`) enforces only 70%. A builder ships 75% coverage on the exported surface (e.g., omits the `EnrichmentMode("Structural_Only")` mixed-case rejection case from A7's invalid-values list — `IsValid` switch covered, `String()` covered, just fewer table rows) and:

- A8 first clause passes (≥70% — yes, 75% > 70%).
- A8 "Target: ≥90%" — informational. No mechanical fail.
- A7 must independently verify the specific named cases are present (which it does — see C34 below on A7's exact wording).

So a builder who hits 75% coverage and omits some named A7 cases passes A8 but fails A7. The two bullets gate different things. But the "Target: ≥90% (trivially 100%)" phrasing inside A8 sounds like a gate without being one, and creates audit-trail ambiguity: a build-QA agent reads A8, sees "Target 90%", checks whether coverage hit 90%, and either fires falsely red ("you said 90% target") or shrugs ("Target is aspirational").

**Implication if accepted unchanged.** Low-grade audit-trail noise. The 70% floor IS the gate; the 90% / 100% commentary should either be a gate or be removed. If the planner wanted to gate 90% for this small package (which is feasible — `IsValid` switch + `String` method are trivially 100%-coverable), the bullet should say so unambiguously: "coverage on the new exported surface (the `EnrichmentMode` type, `String()` method, `IsValid()` method, three constants) is **exactly 100%** post-A7 test cases."

**Severity: MED** because the failure mode is audit noise, not an incorrect build. But the bullet's wording invites build-QA-vs-builder argy-bargy over whether 90% is a gate.

**Recommended mitigation (M33).** Pick one of:

- **(a) Make 100% a hard gate on the new surface:** rewrite A8's last sentence: "Coverage on the new `EnrichmentMode` exported surface (type + 3 constants + `String` method + `IsValid` method) is **exactly 100%** after A7's test cases land. Verify via `go test -coverprofile=cover.out ./internal/core && go tool cover -func=cover.out | grep enrichment_mode.go` showing 100.0% for each new function row."
- **(b) Drop the aspirational language:** rewrite A8 to "Per-package coverage for `internal/core` remains ≥70% (hard floor). DROP_4's new exported surface is trivially 100%-coverable given A7's test cases; the gate is 70%."

(a) is the tighter mitigation; (b) is the lighter touch. The current wording is the worst of both — sounds like a gate, isn't one.

### C34 — A7 "and similarly for the other two constants" trails off the same way DROP_3 C21 attacked (LOW-MED)

**PLAN.md line under attack:** 4.1.A7 "String round-trip" sub-bullet (`PLAN.md:40`), verbatim:

> **String round-trip:** `EnrichmentModeFull.String() == "full_enrichment"` (and similarly for each of the three constants).

Also 4.1.A4 (`PLAN.md:33`): "`EnrichmentModeFull.String() == "full_enrichment"` (and similarly for the other two constants)."

**Failure case.** "And similarly for each of the three constants" / "and similarly for the other two constants" — the same trail-off DROP_3 plan-QA C21 attacked on `hylla CLI` substring-vs-exact: a builder reading A7's "String round-trip" sub-bullet can ship:

- One test row exercising `EnrichmentModeFull.String() == "full_enrichment"`.
- Skip the other two constants on the grounds that "similarly" is informational, not mandatory.

Build-QA reading A7 strictly would attack — but the bullet's literal text only mandates the `Full` constant; the parenthetical "and similarly for each of the three constants" reads as guidance, not specification. The DROP_3 C21 mitigation was to replace "literal string `hylla CLI`" with "stdout output is exactly the line `hylla CLI` followed by a single newline" — exact, unambiguous. A7's String round-trip bullet inherits the same pattern of "trail-off via similarly."

**Implication if accepted unchanged.** A builder ships String round-trip tests for only `EnrichmentModeFull` and skips the other two. Build-QA falsification reads A7 and attacks; builder rewrites; cycle costs one round. The valid-set-membership bullet immediately above A7's String round-trip sub-bullet uses the inverse pattern: "each of `EnrichmentModeStructuralOnly`, `EnrichmentModeEmbeddingsOnly`, `EnrichmentModeFull` returns `true` from `IsValid()`" — enumerates all three explicitly. The String round-trip bullet should do the same.

**Severity: LOW–MED** because the bullet is unambiguous in spirit (any reasonable reader knows all three constants are required) but a literal-letter loophole exists. The mitigation cost is trivial — two extra commas in the bullet text.

**Recommended mitigation (M34).** Rewrite the String round-trip sub-bullet of A7:

> **String round-trip:** `EnrichmentModeStructuralOnly.String() == "structural_only"`, `EnrichmentModeEmbeddingsOnly.String() == "embeddings_only"`, and `EnrichmentModeFull.String() == "full_enrichment"`.

Apply the same expansion to 4.1.A4's "and similarly for the other two constants":

> `EnrichmentModeStructuralOnly.String() == "structural_only"`, `EnrichmentModeEmbeddingsOnly.String() == "embeddings_only"`, and `EnrichmentModeFull.String() == "full_enrichment"`. Implements `fmt.Stringer`.

Enumerates all three explicitly. No bullet redundancy (each remains its own gate); just the ambiguity removed.

### C35 — A2 and A11 are duplicate sentinels with drift risk (LOW)

**PLAN.md lines under attack:** 4.1.A2 (`PLAN.md:31`) and 4.1.A11 (`PLAN.md:46`).

A2 (excerpt): "Const-line-anchored sentinel: `grep -E '^\s*EnrichmentMode\w+\s+EnrichmentMode\s*=\s*"(structural_only|embeddings_only|full_enrichment)"\s*$' next/internal/core/enrichment_mode.go` returns exactly 3 matches."

A11: "Const-line-anchored regex (§8.2 R2 tightened form) returns exactly 3 matches: `grep -E '^\s*EnrichmentMode\w+\s+EnrichmentMode\s*=\s*"(structural_only|embeddings_only|full_enrichment)"\s*$' next/internal/core/enrichment_mode.go`. Anchoring prevents docstring evolution from inflating the count above 3."

**Failure case.** A2 and A11 are the same `grep` invocation under different bullet labels. Byte-for-byte identical regex (verified by character comparison this turn). If a future drop edits one (e.g., adjusts the regex to handle a fourth constant or tightens the anchor) and forgets the other, build-QA reads two bullets that disagree on the regex form — both gates would fire, but one would be testing the stale regex.

This is the "same fact in two places" anti-pattern. PLAN.md should have ONE canonical sentinel per fact. A2 is the natural home (it's adjacent to the constant declarations); A11 should either be removed or rewritten as a reference to A2.

**Implication if accepted unchanged.** No build-time failure. Audit-trail / maintainability risk only — if a future drop edits one bullet, the other goes stale silently.

**Severity: LOW** because both bullets are factually correct today and both produce the same gate.

**Recommended mitigation (M35).** Either:

- **(a) Strike A11** — A2 already contains the const-line-anchored sentinel. A11's "regression-prevention rationale" sentence can fold into A2 as a final sub-clause.
- **(b) Rewrite A11 to reference A2:** "The const-line-anchored regex required by A2 (above) prevents docstring evolution from inflating the count above 3; build-QA verifies the sentinel exactly once."

(a) is the cleaner mitigation. The "(per SKETCH §8.2 R2 — C2/M2; regex verified character-by-character in SKETCH_QA_PROOF_R2.md F3)" anchor citation in A11 is useful context — fold it into A2's citation list when collapsing.

### C36 (note: not a magefile-C36 reference — using next free C-ID; clarified below) — A9 ownership phase ambiguity: builder or orch? (MED)

**Numbering note.** REFINEMENTS.md lists a "C36" referring to a magefile coverage-gate zero-rows error. This is a DIFFERENT C36 in this plan-QA review's local numbering — the review's counter increments from C30 and reaches C36 here. To disambiguate: this CX attacks PLAN.md A9; REFINEMENTS.md's "C36" is the magefile coverage issue. Future Plan-QA R2 should pick a different local-CX label if confusion is a risk.

**PLAN.md line under attack:** 4.1.A9 (`PLAN.md:44`), verbatim:

> Drop-end cumulative `mage check` from `next/` exits 0 with the full rebuild tree state (post-4.1 + DROP_3-inherited). Covers `internal/core` per-package coverage gate (≥70%) and `cmd/hylla` testless-carve-out (unchanged; DROP_4 adds no CLI subcommand). Per WORKFLOW.md Phase 6 drop-end verification. (per SKETCH §8.13; §8 "drop-end" gate; DROP_3 §3.2.A8 precedent)

**Failure case.** A9 is a droplet-4.1 acceptance bullet (the bullet lives under the `### Droplet 4.1 — ...` section, line 21). A8 is "per-droplet verification: `mage checkPkg internal/core` from `next/`" — runs during Phase 5 build-QA. A9 is "drop-end cumulative `mage check`" — per WORKFLOW.md Phase 6, run by the orchestrator AFTER all droplets pass build-QA.

For a 1-droplet drop, A8 and A9 are temporally adjacent — the builder runs `mage checkPkg` at Phase 5 end; the orch runs `mage check` at Phase 6 start, immediately after. But the OWNERSHIP differs:

- A8: builder runs, builder's BUILDER_WORKLOG.md records, build-QA verifies.
- A9: orchestrator runs, drop-level state advances, NOT verified by per-droplet build-QA.

A9 listed as a droplet 4.1 acceptance bullet implies build-QA on droplet 4.1 should verify it. But WORKFLOW.md Phase 5 line 191 says "before LLM QA runs, the builder ... triggers `mage checkPkg <pkg>` for the touched Go package" — Phase 5 is per-package, not full-tree. Phase 6 line 206 says "Orch (or builder, by spawn) runs `mage check` from the primary worktree."

So when does A9's gate actually fire?

1. Build-QA on 4.1 (Phase 5) — but build-QA per WORKFLOW.md only checks `mage checkPkg`, not `mage check`. If build-QA includes A9 in its verification, it requires running `mage check` from within build-QA's read-only review — that contradicts the QA-agent role boundary (QA agents don't run builders' verification targets).
2. Orchestrator at Phase 6 — yes, but then A9 isn't really a *droplet* acceptance bullet; it's an *orchestrator* gate. Putting it under droplet 4.1 conflates two phases.

**Implication if accepted unchanged.** Build-QA reads A9 as a droplet acceptance gate and either (a) attempts to run `mage check` from inside the QA review (off-pattern for QA agents) or (b) marks A9 as "verified at Phase 6 by orch, not by me" — fine, but then the bullet should explicitly say so. DROP_3's 3.2.A8 (verified this turn at `DROP_3_REBUILD_SCAFFOLD/PLAN.md:94`) used the same phrasing: "Drop-end cumulative `mage check` ... Per WORKFLOW.md Phase 6." DROP_3 build-QA closed without surfacing the phase-ownership ambiguity, so the precedent is "include the bullet as a droplet acceptance, verify at Phase 6, build-QA records it as 'pending Phase 6'."

DROP_3's choice works in practice but pushes the verification gate outside the droplet-QA boundary. The plan should either (a) explicitly note A9 is a Phase 6 orch verification, not a droplet build-QA gate, OR (b) require the builder to also run `mage check` at end-of-Phase-5 (folding A9 into the builder's run, not the orch's).

**Severity: MED** because the phase-ownership ambiguity is a real role-boundary question and the bullet's current phrasing is consistent with DROP_3's precedent (which closed cleanly) but doesn't explicitly resolve who runs the check.

**Recommended mitigation (M36).** Add a Verifier line to A9:

> **4.1.A9** — Drop-end cumulative `mage check` from `next/` exits 0 ... Per WORKFLOW.md Phase 6 drop-end verification. **Verifier:** orchestrator at Phase 6 (NOT per-droplet build-QA). Build-QA on 4.1 marks A9 as "pending Phase 6 orch verification" rather than running `mage check` itself. (per SKETCH §8.13; DROP_3 §3.2.A8 precedent)

Names the verifier role explicitly so build-QA doesn't attempt to run the gate.

Alternative: split A9 into two bullets — A8b ("builder runs `mage check` from `next/` at end-of-Phase-5; result recorded in BUILDER_WORKLOG.md") + A9 ("orch re-runs `mage check` at Phase 6 for drop-end verification"). Two gates, not one. More robust but more bullets.

### Smaller findings (no severity escalation; no separate CX numbers)

- **A6 sentinel CWD implicit.** A6's `head -1 next/internal/core/enrichment_mode_test.go | grep -qE '^package core_test$'` doesn't specify the working directory. Inferred to be project worktree root `/Users/evanschultz/.../polyglot-foundation/`. DROP_3 build-QA established the convention (verified — A6 is identical-shape to DROP_3 §8.7 sentinel). Non-blocking; the convention is durable.
- **A13(b) audit allow-list path.** `grep -ri 'v2\|version 2\|next-gen\|successor' next/` after filtering through `.audit-allow.txt` — the allow-list is at worktree root (verified at `/Users/evanschultz/.../polyglot-foundation/.audit-allow.txt` this turn, containing 8 entries: GoReleaser v2, golangci-lint v2, Dgraph v25, dgraph/standalone:v25, Bubble Tea v2, Bubble Tea v2.x, tree-sitter v0.20, tree-sitter v0.21). The SKETCH §3 locked-shape godoc + A3 godoc requirements do not contain any of `v2`, `version 2`, `next-gen`, `successor`, so the audit should pass clean without new allow-list entries. Non-blocking; flagged as Unknown U1 for residual godoc-prose drift risk during build.
- **A6 + A7 imports.** A7's last bullet implies `encoding/json` import; A6 mandates `package core_test`. CLAUDE.md and SKETCH do not explicitly bless `encoding/json` import in core_test, but it's stdlib — universally permitted. Non-blocking. (Reading SKETCH §5 R3 closely: the JSON case is explicitly named, so the import is implicitly authorized.)
- **A7 invalid-values list interpretation.** "at least `EnrichmentMode("foo")`, `EnrichmentMode("Structural_Only")`, `EnrichmentMode(" structural_only")`, `EnrichmentMode("full")`, `EnrichmentMode("all")` each return `false`" — "at least" makes these 5 mandatory and more permissible. Reading is unambiguous. Non-blocking.
- **A7 String-cast round-trip applies to all three constants.** "`EnrichmentMode("full_enrichment") == EnrichmentModeFull`" — same trail-off pattern as C34, but the symmetric case is less load-bearing (Go's typed-alias semantics make this trivially true for all three). Builder could test one and ship; build-QA could attack; cost = one round. Could fold into C34's mitigation. Non-blocking on its own.

---

## 2. Attacks that did NOT land (REFUTED)

### §9.11 DROP_3 lock-release transcription — REFUTED

PLAN.md `Notes` § "§9.11 DROP_3 lock-release" (PLAN.md:58) transcribes SKETCH §9.11 faithfully. Verified byte-for-byte against SKETCH §9.11 (line 184) and DROP_3 PLAN.md line 82:

- DROP_3 §3.2.A1b lock characterization ("axis-based scope lock, not name-based") matches DROP_3 source verbatim.
- Other forbiddances correctly preserved: PLAN.md `Notes` lists `ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`, storage/port/interface declarations — matches DROP_3 source.
- A4 enforces "No other methods on `EnrichmentMode`"; A13(c) enforces "No `EmbeddingMode` constants"; SKETCH §3 + §4 ship only the EnrichmentMode type. No silent over-release.

**REFUTED.** No mitigation required.

### YAGNI fence (Parse / AllEnrichmentModes / Validate / marshaler / EnrichmentModeZero / EmbeddingMode) — REFUTED

PLAN.md `Notes` § "YAGNI deferrals" (PLAN.md:64-72) enumerates all 6 deferral items from SKETCH §2:

- §2.2 ParseEnrichmentMode — covered ✓
- §2.3 AllEnrichmentModes — covered ✓
- §2.4 Validate + sentinel error variable — covered ✓
- §2.5 JSON/TOML marshaler hooks — covered ✓
- §2.6 EnrichmentModeZero sentinel — covered ✓
- §2.1 EmbeddingMode — covered ✓
- §2.7 No changes to cmd/hylla/magefile/go.mod/bin — covered ✓

A4 fences method additions explicitly: "No other methods on `EnrichmentMode` (per SKETCH §9.4 — methods locked to `String()` + `IsValid()` only; `Parse`, `Validate`, marshaler hooks are out of scope per SKETCH §2.2–§2.5)." A13(c) fences `EmbeddingMode` constants. Each SKETCH §2.x item has a corresponding PLAN.md fence.

Could a builder rationalize adding any deferred item? A4 explicitly locks methods; adding `Parse` or `Validate` violates A4. A13 fences EmbeddingMode + the file-scope. A2 anchors the const declarations exactly. The YAGNI fence is mechanically tight.

**REFUTED.** No mitigation required.

### Sentinel-grep correctness (A1, A2, A3, A6, A10, A11, A12, A13) — REFUTED

Walked each sentinel's regex against SKETCH §3's locked code shape character-by-character:

- **A1** `^type EnrichmentMode string$` — matches `type EnrichmentMode string` at column 0, rejects type-alias variants and lowercased identifiers. Well-formed.
- **A2 anchored** `^\s*EnrichmentMode\w+\s+EnrichmentMode\s*=\s*"(structural_only|embeddings_only|full_enrichment)"\s*$` — character-walk verified by SKETCH_QA_PROOF_R2.md F3 + re-verified this round. Matches the 3 const lines; rejects godoc / type-decl / switch lines.
- **A2 named-constant** `^\s*EnrichmentMode(StructuralOnly|EmbeddingsOnly|Full)\s+EnrichmentMode\s*=` — exact name fence; matches 3 lines.
- **A3 SPEC cite** `SPEC §3\.1\.5` — exact pattern; matches the locked-shape godoc line citing SPEC §3.1.5.
- **A6 package decl** `^package core_test$` — exact-line external test package match.
- **A6 test-func** `^func Test[A-Z]` — matches any `func TestX(` declaration.
- **A10 file count** `find next/ -type f -name '*.go' | wc -l` — counts `.go` files; delta-form sentinel verifies 2-file addition. (SKETCH_QA_PROOF_R2.md F4 verified.)
- **A11** — duplicate of A2 anchored (see C35 — drift risk, not regex incorrectness).
- **A12 regression** `^\s*EnrichmentMode\w+\s*=\s*"` — fires when a builder writes `EnrichmentModeX = "..."` without the `EnrichmentMode` type annotation. On the locked shape, zero matches (each const has `EnrichmentMode` type annotation between name and `=`). Catches untyped-constant regression.
- **A13(a) module isolation** `grep -r "github.com/evanmschultz/hylla[^-]" next/` — `[^-]` correctly excludes `hylla-next`. Inherited from DROP_3 §8.1.
- **A13(b) v2/successor** `grep -ri 'v2\|version 2\|next-gen\|successor' next/` after `.audit-allow.txt` filter — case-insensitive, alternation. Could match unintended godoc prose (e.g., "successor SPEC drops") — Unknown U1 if a future builder writes such prose.

**REFUTED.** All sentinels mechanically well-formed.

### C36 magefile coverage-gate interaction — REFUTED

REFINEMENTS.md C36 (verified this turn at `REFINEMENTS.md:22`) names the zero-statements-package failure mode in `next/magefile.go:268-289`: a package with `*_test.go` files but zero coverable statements (e.g., a `package codes` with only `const OK = 1`) FAILS with a misleading "no test functions ran" error.

Does DROP_4 trigger C36? Verified:

- `next/internal/core/enrichment_mode.go` will have `IsValid()` (a switch + return, multiple statements), `String()` (a return, 1 statement), type declaration, 3 constants. Statement count > 0.
- `next/internal/core/artifact_ref.go` (DROP_3-landed, verified directly at `artifact_ref.go:54-59`): `String()` method has `if r.Branch == "" { return r.ArtifactID } return r.ArtifactID + "@" + r.Branch` — multiple statements.
- Package `internal/core` after DROP_4: well-populated with executable statements. Coverage gate operates correctly.

C36 does NOT fire on `internal/core` post-DROP_4.

**REFUTED.** No mitigation required.

### DROP_3 lock-release sufficiency (other forbiddances preserved) — REFUTED

A4 fences methods to `String` + `IsValid` only. A13(c) fences `EmbeddingMode` constants. PLAN.md `Notes` § "§9.11 DROP_3 lock-release" (line 58) explicitly preserves `ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`, storage/port/interface declarations as still-forbidden. A13(c)'s prose lists exactly these as "EnrichmentMode is a separate output-telemetry axis deferred to whichever later drop first materializes ingest outputs" — wait, that's the EmbeddingMode fence, not the other-forbiddance fence. Re-reading A13(c) precisely:

> (c) `find next/ -type f -name '*.go'` contains no files outside `next/internal/core/` that are new relative to DROP_3 — DROP_4 touches nothing in `cmd/hylla`, `magefile.go`, `go.mod`, or `next/bin/` (per SKETCH §2.7 scope fence). No `EmbeddingMode` constants are added in this drop (per SKETCH §2.1 + §9.6 — EmbeddingMode is a separate output-telemetry axis deferred to whichever later drop first materializes ingest outputs).

A13(c) covers EmbeddingMode + file-scope. The other forbiddances (`ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`) are NOT explicitly fenced in any PLAN.md A-bullet. They're fenced by:

- The `Paths:` list (line 24-26) — only `enrichment_mode.go` + `_test.go` created.
- A4 — methods locked to `String` + `IsValid`.
- The `Notes` § "§9.11 DROP_3 lock-release" prose preserves them in narrative.

Could a builder add `type ArtifactKind string` to `enrichment_mode.go` itself? A2's anchored regex would not fire on `ArtifactKind` (different name prefix). A12's regression sentinel only catches `EnrichmentModeX = "..."`. A4 only restricts methods. A1 only requires `type EnrichmentMode string` exists — doesn't fence other types. A13(c) only fences EmbeddingMode + file scope.

So a builder could add `type ArtifactKind string` + 3 constants in the same file and still pass every A-bullet. The `Notes` § "§9.11" narrative says "remain forbidden in DROP_4" but no A-bullet enforces it.

This is the same anti-pattern DROP_3 plan-QA C25 caught and added DROP_3 3.2.A1b to fix. DROP_4 inherits DROP_3 3.2.A1b's lock per `Notes` narrative, but does NOT have an equivalent A-bullet enforcing it within DROP_4's scope.

Hmm — this is a real finding. Let me upgrade this from REFUTED to CONFIRMED as a new counterexample.

### Upgrade to C37 — DROP_4 lacks an A-bullet enforcing the DROP_3 3.2.A1b "no other types" lock in DROP_4's scope (MED)

**PLAN.md lines under attack:** `## Planner` § "### Droplet 4.1" acceptance bullets A1-A13. No bullet fences `ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`, or storage/port/interface declarations from being newly introduced in DROP_4's `enrichment_mode.go` file.

**Failure case.** A builder reading PLAN.md sees:

- `Notes` § "§9.11 DROP_3 lock-release" preserves `ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`, storage/port/interface as still-forbidden — but this is in `## Notes` prose, not an acceptance bullet.
- No A-bullet directly enforces "no other types added to `internal/core` in this drop."

Constructions that pass every A-bullet literally:

- **`type ArtifactKind string` + constants in `enrichment_mode.go`.** Builder argues: "the file is named `enrichment_mode.go` but I added `ArtifactKind` here because the SPEC names it as a sibling axis to `EnrichmentMode`." A1 passes (declares `EnrichmentMode`). A2's anchored regex matches only `EnrichmentMode...` prefixed identifiers — `ArtifactKindX = "..."` does not trigger A2. A4 locks methods on EnrichmentMode (says nothing about types other than EnrichmentMode having methods). A13(c) fences EmbeddingMode + file scope, not other types.
- **`type IngestMode int` + constants.** Same shape.
- **`type ArtifactRefStore interface { Get(ArtifactRef) }` minimal interface.** Same shape. Interface name not on any fence.
- **`type Logger interface { ... }`.** Same shape.

DROP_3 closed the analog gap by introducing 3.2.A1b (verified this turn at `DROP_3_REBUILD_SCAFFOLD/PLAN.md:82`): "`internal/core` package surface contains **only** the symbols this drop declares: ArtifactRef, Version, OpenVersionEnd ... Specifically NOT permitted: `ArtifactKind`, `IngestMode`, `EnrichmentMode`, `Logger`, `ArtifactRefStore`, any storage / port / interface declarations." Note that DROP_3's 3.2.A1b explicitly named EnrichmentMode as forbidden in DROP_3 (the lock §9.11 releases for DROP_4).

DROP_4 needs a parallel 4.1.A1b naming the symbols DROP_4 is permitted to add (`EnrichmentMode` type + 3 constants + `String` method + `IsValid` method) and the symbols still forbidden in DROP_4's `internal/core` additions.

**Implication if accepted unchanged.** A well-intentioned builder reads SPEC §3.1 and emits a helper type (`ArtifactKind`, `IngestMode`, `Logger`, etc.) "to scaffold the next drop's dependencies." DROP_4 ships with un-bullet-locked types in `internal/core`. Drop-end build-QA might catch it if the reviewer reads `Notes` § "§9.11" prose closely, but the A-bullets don't fire automatically. The drop ships a drift from `Notes` narrative.

**Severity: MED** because the failure mode is realistic (DROP_3 C25 was the same construction) and the mitigation cost is one extra A-bullet.

**Recommended mitigation (M37).** Add 4.1.A1b (mirroring DROP_3 3.2.A1b's shape):

> **4.1.A1b** — `next/internal/core/enrichment_mode.go` contains **only** the symbols DROP_4 declares: `EnrichmentMode` (typed string), `EnrichmentModeStructuralOnly` / `EnrichmentModeEmbeddingsOnly` / `EnrichmentModeFull` (3 typed constants), `(EnrichmentMode).String()`, `(EnrichmentMode).IsValid()`. No other exported or package-private types, no other exported funcs, no other exported vars. Specifically NOT permitted in `next/internal/core/enrichment_mode.go` (per the DROP_3 §3.2.A1b axis-based scope lock that remains in effect for DROP_4 — `Notes` § "§9.11" preserves): `ArtifactKind`, `IngestMode`, `EmbeddingMode`, `Logger`, `ArtifactRefStore`, any storage/port/interface declarations. _(Mirrors DROP_3 3.2.A1b. Closes the "scope-creep-by-rename-into-the-new-file" gap.)_

Build-QA falsification then has a direct gate to attack against. A builder adding `ArtifactKind` to `enrichment_mode.go` trips 4.1.A1b immediately.

---

## 3. Plan-QA-specific axis attacks (atomic decomposition, parallelization)

### Atomic-decomposition sizing

PLAN.md droplet 4.1: 2 files (`enrichment_mode.go` + `_test.go`), ~85 LOC total (35 production + 50 test). Within CLAUDE.md's "~80 LOC net typical, ~200 LOC soft ceiling, ≤3 files." Under-decomposed risk: could be split into "land type + constants + String + tests for the easy 3 cases" + "land IsValid + tests for invalid set + JSON test"? Mechanically possible, but the package's compile unit is one — splitting requires `blocked_by` ordering between two droplets and serializes the build. Single-droplet is the right call for a small, type-internal-cohesion change. **No counterexample on decomposition.**

### Acceptance-criteria verifiability

A1, A2, A6, A10, A11, A12, A13(a), A13(b) — mechanically verifiable via grep / find / wc. ✓
A3 — godoc text presence (A3.a / A3.b / A3.c) — prose-grep, not mechanical. (See C31.) ⚠
A4, A5 — type-shape + method-shape; verifiable by reading the file. ✓
A7 — table-driven test cases; each case must produce at least one assertion. Prose-spec, not mechanical-grep. ⚠ (See C30, C34.)
A8 — mage exit + coverage gate. ✓
A9 — mage check at Phase 6. ⚠ (See C36 phase-ownership.)
A13(c) — EmbeddingMode fence + file-scope fence. Mechanically verifiable via diff. ✓

Two prose-spec bullets (A3, A7) inherit verifiability limitations — the sample-godoc mitigation (M31) would make A3 fully mechanical; the fenced-code-block A7 fix (M30) makes A7 mechanical.

### Spec-attack family (KindPayload-vs-code drift)

Pre-build, not applicable. No build commit yet.

### Cascade-tree shape

DROP_4 is a 1-droplet drop. WORKFLOW.md doesn't forbid 1-droplet drops; SKETCH §9.9 explicitly notes DROP_4 validates the cascade's 1-droplet handling. **No counterexample on cascade-tree shape.**

---

## 4. Inherited sketch-QA counterexample status check

R3 prose absorption resolved sketch-QA R2 C13/C14/C15/C5(R2 re-open). PLAN.md mirrors:

- **C13 / M13 (godoc-cultural enforcement honesty)** — PLAN.md A7 last bullet (the JSON test) says: "This test documents the parse-time failure surface so future loader-drop builders see the assertion before writing loader code; it is NOT enforcement of the downstream 'no re-trim' contract half, which is godoc-cultural until the first loader drop lands." Matches M13 wording. **Absorbed.**
- **C14 / M14 (wire-format-specific TrimSpace)** — PLAN.md A3 / `Notes` § "Boundary-discipline contract (§9.10 R3)" says: "The exact-match mechanism is wire-format-specific: TOML parsers already strip surrounding whitespace; JSON / CLI flag / MCP param boundaries typically need `strings.TrimSpace` first." Matches M14 invariant-based phrasing. **Absorbed.**
- **C15 / M15(b) (delta-sentinel)** — PLAN.md A10: "Delta form: `(find next/ -type f -name '*.go' | wc -l)` at end of DROP_4 minus the same at the parent commit of DROP_4's first builder commit = exactly 2. Future drops use the same delta-sentinel pattern." Matches M15(b) delta form. **Absorbed.**
- **C5 R2-reopened / M16 (IsValid-as-boundary-guard half reframing)** — PLAN.md A7 last bullet labels the assertion as "JSON silent-acceptance (IsValid-as-boundary-guard half)." Matches M16 reframing. **Absorbed.**

R1 sketch-QA's 5 mitigations (M1a, M2, M3, M5, M7) all absorbed earlier; verified in PLAN.md A2 / A3 / A10 / Notes § "§9.11". **All R1+R2 sketch-QA absorptions land in PLAN.md.**

---

## 5. Hylla Feedback

N/A — this review touched only non-Go files (PLAN.md, SKETCH.md, SKETCH_QA_*.md ×4, WORKFLOW.md, CLAUDE.md, SPEC.md, project-root PLAN.md, REFINEMENTS.md, `.audit-allow.txt`, DROP_3 PLAN.md / PLAN_QA_FALSIFICATION.md) plus targeted Go reads for evidence verification (`next/internal/core/artifact_ref.go`, `next/internal/core/artifact_ref_test.go`, `next/magefile.go`). The Go reads were single-file spot-checks where `Read` is the canonical tool per CLAUDE.md § Code Understanding Rules item 3. No Hylla queries attempted this round; no fallback misses to record.

One ergonomic observation (not a miss, not a product gap): plan-QA review work specifically benefits from `Read` + `Grep` over Hylla — the question is usually "what does the plan text say + how does it map to SKETCH text," not "what depends on this and what's the blast radius." Hylla's call-site graph is over-coverage for plan-text review. Workflow-fit observation only; no Hylla feedback entry warranted.

---

## 6. Verdict

**pass-with-mitigations.**

PLAN.md droplet 4.1's decomposition is structurally sound (single droplet, scope correctly fenced via `Notes` narrative + most A-bullets, sketch-QA R3 absorption faithfully transcribed). The required-attacks (WORKFLOW.md Phase 2 step 1: sibling `blocked_by` / cycles / `_BLOCKERS.toml` drift) discharge vacuously for a 1-droplet drop. SPEC §3.1.5 contract preserved; DROP_3 §9.11 lock-release correctly characterized.

Seven CONFIRMED counterexamples (C30–C36(local) + C37) attack the bullet wording:

- **HIGH:** C30 (A7 backtick-escape corruption — the JSON test bullet contains literal Go-source-quote-concatenation gibberish), C31 (A3 mandates godoc prose not present in SKETCH §3's locked code shape — SKETCH-vs-PLAN drift, builder copying SKETCH §3 verbatim fails A3).
- **MED:** C32 (uncodified "till-go atomic-droplet sizing" convention cited — same anti-pattern as DROP_3 C28), C33 (A8 "Target ≥90%" is aspirational, not gated), C36-local (A9 phase-ownership ambiguity — droplet bullet vs orch Phase 6 gate), C37 (no A-bullet enforces "no other types in `enrichment_mode.go`" — DROP_3 3.2.A1b analog missing).
- **LOW–MED:** C34 (A7 "and similarly" trail-off, DROP_3 C21 analog), C35 (A2 + A11 duplicate sentinels with drift risk).

No counterexample requires redesigning the drop. All seven counterexamples are acceptance-bullet wording fixes — total estimated edit cost: ~6 lines of replacement (M30 fenced code block + M34 enumerated constants), ~10 lines of new bullet (M31 sample godoc block + M37 4.1.A1b), and ~5 lines of striking/rewording (M32 / M33 / M35 / M36).

**Recommended next action.** Orchestrator brings C30, C31, C37 to dev as HIGH-priority planner R2 work; C32, C33, C36-local as MED-priority; C34, C35 as LOW-MED bundle-with-anything-else. M30+M31+M37 are the load-bearing edits; M32+M33+M36 are precedent-hygiene and audit-clarity; M34+M35 are cosmetic-but-helpful.

---

## 7. Unknowns

- **U1.** Whether A3's godoc prose (claims (b) + (c)) will inadvertently use any word matched by the A13(b) audit sentinel (`v2 | version 2 | next-gen | successor`). The SKETCH §3 locked-shape godoc + the §9.10 R3 prose required by A3 do not appear to contain any of these strings. But a builder authoring godoc may rephrase ("the rebuild's successor invariant..." — would trigger). Route to dev: should `.audit-allow.txt` pre-emptively add an entry, or should the builder be warned in A3 prose to avoid these words?
- **U2.** Whether the locked-shape godoc sample in C31's M31 mitigation should be embedded into PLAN.md `## Notes` (durable) or into the SKETCH (re-locks SKETCH §3 with R4 prose absorption). Both have merit; orchestrator + dev decide. Recommend PLAN.md `## Notes` — lighter touch, avoids opening another sketch-QA round.
- **U3.** Whether 4.1.A1b (C37's M37) should also include a positive-whitelist clause naming the file's permitted symbols, or only the negative-list of forbidden symbols. DROP_3 3.2.A1b combined both ("contains **only** ... Specifically NOT permitted ..."). Recommend mirror DROP_3 exactly for precedent consistency.

---

End of plan-QA falsification round 1.
