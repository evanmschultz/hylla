# DROP_4 SKETCH QA — Falsification — Round 2

**Verdict:** pass-with-mitigations

**Reviewer:** go-qa-falsification-agent (sketch-QA, round 2 — attacking R2-absorbed mitigations + new attack surface)
**Round:** 2
**Sketch under attack:** `workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/SKETCH.md` (R2 state, 2026-05-12)
**R1 verdict inherited:** `pass-with-mitigations` (7 confirmed, 4 refuted; R2 absorbed M1a / M2 / M3 / M5 / M7; M6 rejected; N1-N3 deferred; U1+U2 resolved/deferred).
**Sibling pass output:** `SKETCH_QA_PROOF_R2.md` (parallel; not consulted to keep this pass adversarial-independent).

---

## Summary

Attacking R2 finds three live counterexamples plus one inherited counterexample whose R2 mitigation is **structurally fine but materially incomplete**:

- **C13 (HIGH)** — §9.10 boundary lock is unenforced by any sentinel; the only "executable assertion" of the lock (§5 JSON silent-acceptance test) demonstrates the *failure surface* the lock is supposed to prevent, but does NOT demonstrate that callers correctly use the lock. Lock is godoc-only; "MUST NOT re-cast to `string` for re-trim" is unverifiable at QA time.
- **C14 (MED)** — §9.10 prescribes `strings.TrimSpace` at parse, but trimming a TOML-loaded string is **redundant** per `pelletier/go-toml/v2` semantics (TOML basic strings cannot contain unescaped leading/trailing whitespace inside the string literal; bare-key parsing strips its own surrounding whitespace). The lock either over-specifies the contract (creating cargo-cult trim calls) or signals that the lock conflates wire formats with different whitespace semantics (TOML vs JSON vs CLI flag values vs MCP params).
- **C15 (MED)** — §8.14's "future-drop sentinel-authoring discipline" prose is a humans-must-remember-to-update mechanism with no enforcement substrate. DROP_3 §8.2's count is already wrong post-DROP_4; nothing prevents DROP_5 from leaving §8.14's count of "6" in place and inheriting the same drift §8.14 was meant to close.
- **C5 (MED, inherited from R1, partially refuted by M5)** — §5's new JSON test bullet asserts what `encoding/json` already documents (stdlib unmarshal succeeds for any string into a `string`-aliased field). The test confirms documented Go stdlib behavior; it does NOT catch a plausible Hylla regression. The §9.10 contract's *real* failure mode (caller forgets to call `IsValid` post-parse) is not what this test exercises. M5 absorbs C5's surface but not its substance.

REFUTED (R2 mitigations land cleanly):

- **§9.11 lock-release (M7).** Re-reading DROP_3 PLAN.md line 82 verbatim, the lock's parenthetical _"(R2-mitigation M25 per plan-QA falsification C25 — axis-based scope lock, not name-based.)"_ supports DROP_4's reading. No precedent risk for other §3.2.A1b items.
- **§8.2 const-line-anchored regex (M2).** Walking the regex against the §3 const block character-by-character: matches all 3, rejects docstring noise. Well-formed.
- **§8.14 count value (file-count attack).** Verified via directory listing: `next/` currently has exactly 4 `.go` files (`magefile.go`, `cmd/hylla/main.go`, `internal/core/artifact_ref.go`, `internal/core/artifact_ref_test.go`). DROP_4 adds 2. Post-DROP_4 count = 6. The count itself is correct; only the *mechanism* of perpetuating it is wrong (C15).
- **Date sequence.** R2 header dates (`2026-05-12 R2 absorbed sketch-QA R1 mitigations`) line up with R1 dates and today's wall-clock (2026-05-12). U1 closes cleanly.

NEW Unknowns:

- **U3** — Whether `strings.TrimSpace` redundancy on TOML strings (C14) is a sketch-edit-now issue or a "first loader drop discovers it" issue. Routes to dev.

R1's still-live deferrals (M6 rejected, N1-N3 deferred) carry forward unchanged.

---

## 1. Counterexamples

### C13 — §9.10 boundary-discipline lock is godoc-only and has no sentinel-level enforcement (HIGH)

**Attack vectors covered:** Checklist item 1 (boundary-discipline lock enforceability) + checklist 6a (godoc landing).

**Claim under attack.** SKETCH §9.10 (NEW R2) declares a boundary-discipline contract: callers MUST trim + cast + `IsValid()` at parse, then MUST NOT re-cast to `string` for re-trim downstream. The sketch §9.10 final sentence claims: "The §5 JSON silent-acceptance test case is the executable assertion of this contract."

**Evidence (verbatim, SKETCH.md line 182).**

> §9.10 ... Downstream consumers receive typed `EnrichmentMode` and MUST NOT re-cast to `string` for re-trim or re-validation — the typed value is trusted once it crosses the parse boundary. ... Documented in godoc on the `EnrichmentMode` type. The §5 JSON silent-acceptance test case is the executable assertion of this contract.

**Failure case.** The §9.10 lock has TWO halves:

  (a) **Parse-time half:** "trim + cast + IsValid at parse." A boundary loader that forgets `IsValid()` fails this half silently. The §5 JSON test asserts that an invalid value `IsValid() == false` when manually constructed, but does NOT assert that any specific loader CALLED `IsValid` — there is no test of "loader X loads invalid input and rejects." That requires an actual loader, which DROP_4 explicitly defers (§2.2 deferred `Parse`).

  (b) **Downstream half:** "MUST NOT re-cast to `string` for re-trim." This half is **literally unverifiable** in DROP_4 because DROP_4 has zero downstream consumers in `next/`. The lock is forward-looking godoc only; the first downstream consumer that lands could write `strings.TrimSpace(string(mode))` (legal Go, ergonomic-looking, compile-clean) and the §9.10 lock would catch it only if a human QA-reviews against godoc.

The sketch's claim that the §5 JSON test is "the executable assertion" overstates the test's coverage. The test asserts a property of the type (json round-trip + `IsValid` returns false on `"foo"`); it does NOT assert callers obey the contract. The contract IS culturally enforced — which is fine — but §9.10 should say so, not claim executable coverage it does not have.

**Severity rationale.** HIGH because §9.10 was R2's load-bearing mitigation for C1 (the "consumers will rewrite the boundary pattern" failure mode), and the lock as-written gives R2 readers a false sense that the failure is now mechanically prevented when it is not.

**Recommended R3 mitigation (M13).** Tighten §9.10's last sentence to acknowledge the cultural-enforcement reality:

> The §5 JSON silent-acceptance test case documents the parse-time failure surface (typed `string`-alias unmarshals silently for invalid values) so that future loader-drop builders see the assertion in the test file before they write loader code; the boundary-discipline contract itself is culturally enforced via QA review of loader implementations against this godoc until a centralized `Parse(s string) (EnrichmentMode, error)` lands and absorbs the rule into code.

This costs ~2 lines of §9 prose and removes the false-coverage claim. Alternative: land `Parse` in DROP_4 (reverses §2.2 deferral, materially closes the gap). Sketch can decline this and accept M13's wording fix.

### C14 — `strings.TrimSpace` at parse is redundant for TOML and over-specified for the other wire formats (MED)

**Attack vector covered:** Checklist item 1 (is the trim itself necessary?).

**Claim under attack.** SKETCH §9.10 prescribes the boundary pattern as: `raw := strings.TrimSpace(s); mode := EnrichmentMode(raw); if !mode.IsValid() { ... }`.

**Evidence.** `pelletier/go-toml/v2` parses TOML basic strings (`"foo"`) and literal strings (`'foo'`) per the TOML spec — neither permits unescaped whitespace at the string boundaries inside the literal; whitespace AROUND the assignment is consumed by the parser. So `enrichment_mode = "structural_only"` produces the string `"structural_only"` with no leading/trailing whitespace already. `encoding/json` similarly strips whitespace OUTSIDE the string literal but PRESERVES whitespace INSIDE quoted strings — `{"mode":" structural_only "}` would deserialize to `" structural_only "` (with the spaces). CLI flag values from `flag` / `pflag` similarly do not trim. MCP-tool parameters arrive as already-parsed JSON values, so behavior matches the JSON case.

**Failure case.** §9.10's "always trim at parse" is:

  (a) Redundant for TOML (the parser already stripped the relevant whitespace).
  (b) Necessary for JSON (a user could send `" full_enrichment "` in MCP params).
  (c) Necessary for CLI flags (`hylla --mode " full_enrichment "` survives shell quoting).
  (d) Over-specified: if a future Hylla extension introduces a wire format where leading/trailing spaces are SIGNIFICANT (unlikely for an enum, but possible for a "free-form name field"), the universal trim becomes a wire-incompatibility.

**Severity rationale.** MED because the lock's INTENT (defense against accidentally-padded input) is right, but the lock as-stated will produce cargo-cult `strings.TrimSpace` calls in TOML-loader code where they do nothing. A more careful spec would be "the boundary loader normalises raw input per its wire format's whitespace semantics" — JSON / CLI / MCP need trim; TOML usually does not.

**Recommended R3 mitigation (M14).** Rephrase §9.10 from prescriptive to invariant-based:

> Boundary loaders MUST guarantee the value passed to `EnrichmentMode(...)` matches one of the three SPEC §3.1.5 string values exactly. The mechanism is wire-format-specific: JSON / MCP / CLI loaders typically `strings.TrimSpace` first; TOML loaders usually don't need to because the parser already strips surrounding whitespace. Once the typed value is constructed and `IsValid()` returns true, downstream consumers MUST NOT re-cast to `string` for re-trim or re-validation.

This shifts the contract from "always call TrimSpace" to "guarantee the input is exact." Same outcome, no cargo-cult.

### C15 — §8.14's "future-drop sentinel-authoring discipline" is a humans-remember-to-update mechanism (MED)

**Attack vector covered:** Checklist item 4 (sentinel mechanism realism).

**Claim under attack.** SKETCH §8.14 (NEW R2) says:

> Future-drop sentinel-authoring discipline: any drop that lands new `.go` files updates the next drop's tree-shape sentinel count.

**Evidence (verbatim, SKETCH.md line 169).** Above quote, and the parenthetical citation `(R2 per falsification C3 / M3 — closes the "predecessor sentinel silently violated" gap.)`.

**Failure case.** §8.14 says "future drops update the next drop's count" but there is **no substrate** enforcing this:

  (a) No checklist in WORKFLOW.md Phase 7 (closeout) that says "if `.go` count changed, update next-drop SKETCH sentinel."
  (b) No closeout sentinel that diffs `find next/ -type f -name '*.go'` against an expected count and fails if not authored.
  (c) No `CLAUDE.md` rule that mandates sentinel succession.

So the §8.14 mechanism IS the same pattern §8.14 was designed to close — DROP_3 §8.2 said "exactly 4," DROP_4 SKETCH §8.14 succeeds it with "exactly 6," but if DROP_5 adds files, the responsibility to author "exactly N" is on DROP_5's sketch author, with zero process backstop. The R2 fix doesn't close the failure mode — it RE-NAMES it from "DROP_3 sentinel violated by DROP_4" to "DROP_4 sentinel violated by DROP_5."

**Severity rationale.** MED because the mechanism functions for THIS drop (DROP_4's count is verifiably 6 post-build) but does NOT prevent the same audit-trail gap from recurring at every future `.go`-file-adding drop. The R2 fix patches one instance of the leak, not the leak itself.

**Recommended R3 mitigation (M15).** Either:

  (a) Add a closeout-phase WORKFLOW.md substrate (preferred — single edit, durable): in WORKFLOW.md § "Phase 7 — Closeout," add a step "If the drop added or removed `.go` files, update the successor drop's tree-shape sentinel count in its SKETCH.md before opening that drop's Phase 0." Costs one paragraph in WORKFLOW.md.

  (b) Replace §8.14's hard count with a *delta* sentinel: "this drop adds exactly 2 `.go` files relative to the predecessor drop's drop-end count." This shifts the burden to the current drop's author (who has line-of-sight on the delta) instead of the successor drop's author. The current count remains derivable by composition without needing to re-author.

(b) is the lighter touch — single sketch edit, no WORKFLOW.md change. (a) is more durable. Sketch can pick one.

### C5 (inherited from R1) — §5 JSON test bullet asserts documented stdlib behavior, not Hylla-specific safety (MED — partially refuted by M5 but substance unchanged)

**Attack vector covered:** Checklist item 5 (JSON test value).

**Claim under attack.** SKETCH §5 R2 bullet (verbatim, lines 122-123):

> **JSON silent-acceptance reject (boundary safety).** `json.Unmarshal([]byte(`{"mode":"foo"}`), &dst)` against a struct with `Mode EnrichmentMode` field succeeds at parse (no error returned), AND `dst.Mode.IsValid() == false` on the populated struct. Proves the typed alias passes `encoding/json` unmarshal silently AND the `IsValid` boundary check catches the invalid value — the explicit assertion of the §9.10 boundary-discipline contract. (R2 per falsification C5 / M5.)

**Evidence (Go stdlib contract).** `encoding/json` documentation for `Unmarshal`: when unmarshaling a JSON string into a Go value whose underlying type is `string` (including named string types like `EnrichmentMode`), the unmarshal succeeds for any source string, returning no error. This is a stable, decade-old contract. The behavior is identical for `json.Unmarshal([]byte(`{"mode":"foo"}`), &dst)` regardless of whether `dst.Mode` is `string` or `EnrichmentMode`.

**Failure case (what the test does NOT catch).**

  (a) Future Go version change: extremely unlikely. The behavior is part of the documented `encoding/json` contract; Go's compatibility promise covers it.
  (b) Hylla regression to a wrong type: if a future builder accidentally re-types `EnrichmentMode` as `int`, the JSON unmarshal would FAIL (which the test would catch — but with a confusing error mode, since `IsValid()` would never run if unmarshal already errored).
  (c) Hylla regression to forgetting `IsValid`: this is the §9.10 contract's REAL target failure mode, and the proposed test does NOT exercise it. The test asserts properties of the TYPE; it does not assert that any caller correctly USES the type with `IsValid` validation post-unmarshal.

The test as-specified is essentially: "verify Go stdlib does what Go stdlib documents." This is low-value safety. The §9.10 contract claims this test is "the executable assertion of this contract" — but the test is an assertion of `encoding/json`'s contract, not Hylla's.

**Severity rationale.** MED because (a) M5 added the bullet in good faith to close C5; (b) the bullet does NOT add zero value (it documents the silent-acceptance failure surface in the test file, which is helpful for a future loader-drop reader); (c) but the bullet does NOT do what §9.10's "executable assertion" claim says.

**Recommended R3 mitigation (M16).** Reframe the test's purpose in §5 prose. Suggest:

> **§5.X JSON silent-acceptance failure-surface documentation (not safety enforcement).** A table-driven case that JSON-unmarshals `{"mode":"foo"}` into a struct field of type `EnrichmentMode` and asserts (a) unmarshal succeeds (Go stdlib contract — no Hylla protection), (b) the field equals `"foo"`, (c) `field.IsValid() == false` (Hylla protection — the `IsValid()` check the §9.10 lock requires loaders to invoke). Purpose: surfaces the silent-acceptance failure mode in the test file so future loader-drop builders see it before writing loader code. NOT a substitute for loader-level `IsValid()` discipline — once a centralized `Parse(s string) (EnrichmentMode, error)` lands, this test re-targets to the rejecting variant.

Same test code; clearer prose about what it asserts and what it doesn't. ~3 lines of edit.

---

### REFUTED — R2 mitigations that land cleanly

#### §9.11 lock-release (M7 absorption) — REFUTED

**Attack vector covered:** Checklist item 2 (lock-release precedent risk).

**Evidence (DROP_3 PLAN.md line 82, verbatim).**

> **3.2.A1b** — `internal/core` package surface contains **only** the symbols this drop declares: `ArtifactRef` (struct), `Version` (struct), `OpenVersionEnd` (const), and the methods listed in 3.2.A2 + optional helpers per YAGNI rulings below. No other exported or package-private types, no other exported funcs, no other exported vars. Specifically NOT permitted: `ArtifactKind`, `IngestMode`, `EnrichmentMode`, `Logger`, `ArtifactRefStore`, any storage / port / interface declarations. _(R2-mitigation M25 per plan-QA falsification C25 — axis-based scope lock, not name-based.)_

The parenthetical _"axis-based scope lock, not name-based"_ is explicit support for DROP_4's reading. "Axis-based" means the lock is keyed on the axis (e.g. the `EnrichmentMode` axis is locked OUT OF DROP_3's scope), and the lock releases when the axis lands on its natural drop. DROP_4 IS the natural drop for the `EnrichmentMode` axis (SPEC §3.1.5 names the symbol + file). §9.11's reading IS defensible.

**Precedent risk attack.** Could future drops use §9.11's wording as cover for releasing OTHER §3.2.A1b items prematurely? §9.11 explicitly says:

> The other DROP_3 §3.2.A1b forbiddances (`ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`, storage / port / interface declarations) remain forbidden in DROP_4; each lands in its own later drop on its own SPEC-anchored axis.

This is explicit precedent-fencing. Each axis releases only when its SPEC-anchored landing drop arrives. No general permission granted.

**REFUTED.** No mitigation needed. §9.11 absorbs M7 correctly.

#### §8.2 const-line-anchored regex (M2 absorption) — REFUTED

**Attack vector covered:** Checklist item 3 (regex correctness).

**Evidence (SKETCH §3 locked shape, lines 61-71).** The const block:

```go
const (
    // EnrichmentModeStructuralOnly skips all LLM enrichment. Ingest runs only the
    // structural parsing layer; no summaries, no embeddings.
    EnrichmentModeStructuralOnly EnrichmentMode = "structural_only"

    // EnrichmentModeEmbeddingsOnly runs embeddings without summaries.
    EnrichmentModeEmbeddingsOnly EnrichmentMode = "embeddings_only"

    // EnrichmentModeFull runs summaries and embeddings.
    EnrichmentModeFull EnrichmentMode = "full_enrichment"
)
```

**Regex walk against the `EnrichmentModeStructuralOnly` line.** §8.2 regex: `^\s*EnrichmentMode\w+\s+EnrichmentMode\s*=\s*"(structural_only|embeddings_only|full_enrichment)"\s*$`

- `^\s*` — line starts with optional leading whitespace. Line begins with 4 spaces of Go-canonical indentation. Matches.
- `EnrichmentMode\w+` — literal `EnrichmentMode` followed by `\w+` (one or more word chars). `EnrichmentModeStructuralOnly` matches (`StructuralOnly` is `\w+`).
- `\s+` — one or more whitespace. The space between identifier and type. Matches.
- `EnrichmentMode` — literal. Matches the type annotation.
- `\s*=\s*` — `=` with optional whitespace. Matches ` = `.
- `"(structural_only|embeddings_only|full_enrichment)"` — quoted alternation. Matches `"structural_only"`.
- `\s*$` — line ends with optional whitespace. Matches.

All 3 lines match by symmetry. Docstring lines (e.g. `// EnrichmentModeStructuralOnly skips ...`) do NOT match because `^\s*EnrichmentMode\w+` would have to be followed by `\s+EnrichmentMode\s*=`, but docstring lines start with `// ` and then identifier prose — the literal `EnrichmentMode` type annotation between two whitespace runs is not present.

**Edge cases attacked.**

  (a) Trailing comment on the const line (e.g. `EnrichmentModeFull EnrichmentMode = "full_enrichment" // todo`): rejected by the `\s*$` anchor. Builder would not write this; if they did, it would surface in QA.
  (b) Multi-const lines (e.g. `EnrichmentModeFull, EnrichmentModeFullEnrichment EnrichmentMode = "full_enrichment", "full_enrichment"`): not valid Go syntax for typed const declaration; rejected by compiler before the sentinel runs.
  (c) Different whitespace (e.g. tabs instead of spaces): `\s` matches `[ \t\n\r\f\v]`, so tab indentation also matches.

**REFUTED.** Regex is well-formed for the §3 locked shape. M2 absorbs C2 correctly.

#### §8.14 tree-count value (file-count verification) — REFUTED (separate from C15 mechanism attack)

**Attack vector covered:** Checklist item 4 (count verification).

**Evidence (direct directory listing via `ls -la`).** Verified:

- `next/magefile.go` — 12.3K — Go source. **Count: 1.**
- `next/cmd/hylla/main.go` — 1.4K — Go source. **Count: 2.**
- `next/internal/core/artifact_ref.go` — 5.3K — Go source. **Count: 3.**
- `next/internal/core/artifact_ref_test.go` — 4.1K — Go source. **Count: 4.**

Non-Go files NOT counted by `find -name '*.go'`:

- `next/bin/hylla` — compiled binary, not `*.go`.
- `next/cover.out` — coverage profile, not `*.go`.
- `next/go.mod` — module manifest, not `*.go`.
- `next/README.md` — markdown, not `*.go`.

Current count = 4. DROP_4 adds 2 (`enrichment_mode.go` + `enrichment_mode_test.go`). Post-DROP_4 count = 6. §8.14 value is correct.

**Potential drift attack.** Could `mage` ever write a `*.go` artifact (e.g. a generated `_gen.go`) that would inflate the count silently? Reading `next/magefile.go` lines 53-148 (`Build`, `Check`, `CheckPkg`, `Fix`): all four targets produce `bin/hylla` (binary), `cover.out` (text profile), or in-place file rewrites (gofmt/gofumpt). None generate `*.go` files. Mage targets do not add `*.go` artifacts in the current implementation.

**REFUTED.** The §8.14 numeric value is correct. The MECHANISM concern is separate (C15 above).

#### Date sequence consistency — REFUTED (U1 resolved forward)

**Attack vector covered:** Checklist item 9 (date sequence).

**Evidence (SKETCH.md line 3-4).**

> **Status:** draft 2 (R2 absorbed sketch-QA R1 mitigations 2026-05-12), authored 2026-05-12 by orch
> **R2 source:** sketch-QA Round 1 ... Unknowns U1 (date skew) resolved forward to 2026-05-12 for lineage consistency

Today's wall clock per system signal: 2026-05-12. Lineage: DROP_3 closed 2026-05-12 → DROP_4 PLAN.md started 2026-05-12 → SKETCH.md drafted 2026-05-12 → SKETCH_QA R1 2026-05-11 (per R1 file header) → SKETCH_QA R2 (this file) 2026-05-12. R1 sketch-QA falsification flagged U1 as a "future-dated by one day" concern when wall-clock was 2026-05-11; that concern resolves because wall-clock advanced to 2026-05-12.

**REFUTED.** U1 closes; dates are internally consistent.

#### Planner-readability of SKETCH R2 — REFUTED

**Attack vector covered:** Checklist item 10 (planner-readability).

**Evidence walk.** A planner subagent filling droplet 4.1 needs:

- **Paths** — §7.1 names them exactly: `next/internal/core/enrichment_mode.go`, `next/internal/core/enrichment_mode_test.go`.
- **Package** — §7.1 names it: `github.com/evanmschultz/hylla-next/internal/core`.
- **Acceptance bullets** — §7.1 enumerates 7 bullets cleanly; §8 sentinels (14 of them) provide mechanical verification; §5 enumerates 6 test cases. No ambiguity between §3 / §5 / §7 / §8 — they reference each other consistently (the type shape in §3 corresponds to the §8.1-§8.5 sentinels; the §5 test cases correspond to the §7.1 "table-driven tests cover the cases in §5" bullet).
- **Blocked by** — §7.1 says `—` (none). DROP_3 closed, package exists, module exists.

**REFUTED.** A planner can extract droplet 4.1 with no ambiguity. §11.4 is satisfied by SKETCH R2.

---

## 2. Process observation (carry-forward from R1, non-blocking)

R1 §2 raised the SKETCH-phase-on-a-1-droplet-drop question. R2 did not address it (correctly — it is an orchestrator-level decision, not a sketch-content matter). Carry forward as ROUTED to dev: "Is SKETCH the right phase for a 1-droplet drop?" Still open. Not blocking this round.

R2 ran a full sketch-QA cycle on a drop targeted to produce ~70 LOC of Go code. The cost of running the SKETCH phase on small drops is now visibly substantial: SKETCH.md ~210 lines, R1 proof ~150 lines, R1 falsification ~290 lines, R2 proof + R2 falsification ~ similar magnitudes. ~9 LLM invocations for ~70 LOC. The dev should decide whether DROP_5 onward inherits the SKETCH phase by default or whether a small-drop carve-out is appropriate. Not a falsification finding against THIS sketch.

---

## 3. Inherited R1 counterexamples — status check

- **C1 (HIGH, REFUTED at sketch level by M1a / §9.10)** — Substrate exists; new attack C13 surfaces a different gap (godoc-only enforcement). Carry into C13.
- **C2 (MED, REFUTED by M2 / §8.2 rewrite)** — Verified clean in this round. CLOSED.
- **C3 (MED, REFUTED by M3 / §8.14 numeric value)** — Verified clean in this round on count; mechanism gap surfaces as C15. CLOSED at content, OPEN at mechanism.
- **C5 (MED, partially absorbed by M5 / §5 bullet)** — Bullet exists; substance gap surfaces here. RE-OPENED at MED with refinement M16.
- **C6 (MED, REJECTED — M6 three-call-threshold)** — M6 rejection documented in §4 SKETCH header. Carries forward as a known accepted-risk. CLOSED-AS-ACCEPTED.
- **C7 (HIGH, REFUTED by M7 / §9.11)** — Verified clean in this round. CLOSED.
- **C8-C12 (REFUTED in R1)** — No reattack warranted. CLOSED.
- **U1 (date skew)** — Resolved forward (wall-clock advanced). CLOSED.
- **U2 (where `Parse` lives)** — Deferred to first loader drop. Carries forward unchanged.

R2 fresh counterexamples: **3 (C13, C14, C15)**. R1 inherited still-live: **1 (C5 re-opened with M16)**. R1 inherited closed: **5 (C1, C2, C3-content, C7, C8-C12)** + **1 carry-forward-accepted-risk (C6/M6)** + **1 carry-forward-deferred (U2)**.

---

## 4. Hylla Feedback

N/A — this review touched only non-Go workflow files (SKETCH.md, SKETCH_QA_PROOF.md, SKETCH_QA_FALSIFICATION.md, PLAN.md ×2, WORKFLOW.md, CLAUDE.md, SPEC.md) plus three short Go reads for verification (`main/internal/core/ingest_modes.go` for current-tree reference, `next/internal/core/artifact_ref.go:1-30` for godoc-style confirmation, `next/magefile.go` for `mage` target inspection). Hylla is Go-only today; the Go reads were targeted single-file spot-checks where `Read` is the canonical tool. No Hylla queries attempted this round; no fallback misses to record.

One potential improvement worth surfacing (NOT a miss this turn, but a pattern observation across sketch-QA rounds): when SKETCH-QA reviews need to verify "X exists in current-tree", the existing pattern is `Read main/internal/...` rather than `hylla_node_full(artifact=hylla@main, ...)`. Hylla queries would carry the same information but with the structural-dep graph attached. For sketch-QA work specifically — where the question is usually "what does the current tree look like at this exact location," not "who depends on this and what's the blast radius" — `Read` is materially faster and lower-context-cost than spinning up a Hylla query. This is a workflow-fit observation, not a Hylla product gap.

---

## 5. Verdict

**pass-with-mitigations.**

R2 absorption of R1 mitigations is structurally sound for M2 (regex), M3 (count), M7 (lock-release). M1a (§9.10 boundary lock) and M5 (§5 JSON test) are STRUCTURALLY ABSORBED but MATERIALLY INCOMPLETE — both close R1's named failure surface (boundary discipline + silent-acceptance documentation) but R2's prose overstates the enforcement strength of both, creating a false confidence gap that R3 should close with prose tightening (M13, M16).

R2 ALSO introduces a new attack surface (C14, C15) that R1 did not predict:

- C14: `strings.TrimSpace` prescription in §9.10 is over-specified for TOML's wire semantics.
- C15: §8.14's "future-drop sentinel-authoring discipline" is humans-remember-to-update with no substrate.

Recommended R3 cycle (minimal — ~5-10 lines of SKETCH edit total):

1. Tighten §9.10's "executable assertion" claim per M13 (acknowledges cultural enforcement).
2. Rephrase §9.10 from "always TrimSpace" to invariant-based per M14.
3. Choose §8.14 substrate: WORKFLOW.md closeout step OR delta-sentinel rewrite per M15.
4. Reframe §5 JSON test prose per M16 (documentation, not enforcement).

After R3 absorption, the planner can consume SKETCH for Phase 1 PLAN.md fill-in.

Severity profile after R2:

- **HIGH (1, new):** C13.
- **MED (3 total, 2 new + 1 re-opened):** C14, C15, C5 (re-opened with M16).
- **REFUTED (R2 mitigations cleanly absorbed):** §9.11 lock-release, §8.2 regex, §8.14 count value, date sequence, planner-readability.
- **REFUTED (R1 carry-forward):** C2, C3-content, C7, C8-C12.
- **CLOSED-AS-ACCEPTED (R1 carry-forward):** C6/M6 (three-call threshold rejected).
- **DEFERRED:** U2 (Parse location), N1-N3 (R1 proof notes).

R2 does not enter Phase 1 (planner) without absorbing **at least** C13 (the false-coverage claim is the most load-bearing prose gap). C14, C15, C5 (re-opened) are MED and should land too. The §9.11 absorption is clean; M7 closes correctly.

---

## 6. Unknowns routed to orchestrator

- **U3.** Whether the `strings.TrimSpace`-at-parse prescription in §9.10 should be edited NOW (M14 — sketch prose fix before Phase 1) or DEFERRED until the first loader drop discovers the TOML redundancy in practice. Route to dev: a sketch-prose fix has low cost and prevents cargo-cult; deferral keeps SKETCH lean but risks the first loader-drop builder copy-pasting the redundant trim. Recommend the prose fix.

R1 carry-forward unknowns:

- **U2.** Where `Parse(s string) (EnrichmentMode, error)` lands (internal/core vs the first loader package). Deferred to first loader drop. Not a sketch-blocker.

R1 notes (N1-N3) remain deferred-as-non-blocking per R1 verdict; no R3 action required of them.

---

End of falsification round 2.
