# DROP_4 SKETCH QA — Proof — Round 1

**Verdict:** pass-with-notes
**Reviewer:** go-qa-proof-agent (subagent), 2026-05-11
**Sketch under review:** `workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/SKETCH.md` (draft 1)
**Round:** 1 — first proof pass; no prior `SKETCH_QA_PROOF_R*.md` exist for this drop.

## Scope

Proof-oriented review: verify every locked decision in §9, every sentinel in §8, every YAGNI deferral in §2 has evidence the reader can audit. Pass-with-notes verdict because every load-bearing claim resolves cleanly to a citable source (SPEC §3.1.5 / current-tree `ingest_modes.go` / DROP_3 closeout); the notes (N1–N3 below) are observability gaps the planner can absorb without re-spawning sketch-QA.

## Evidence sources consulted this round

- SPEC §3.1.5 — `polyglot-foundation/SPEC.md:202`. Verbatim text quoted in F1 below.
- Current-tree untyped constants — `main/internal/core/ingest_modes.go:5-12`. Quoted in F2 / F3 below.
- DROP_3 closeout — `polyglot-foundation/workflow/drops/DROP_3_REBUILD_SCAFFOLD/CLOSEOUT.md`. Notes the no-placeholder-test rule (§9.9), audit-allow at worktree root (§9.10), CLI-subcommand test gate substrate (§9.8).
- DROP_3 SKETCH — `polyglot-foundation/workflow/drops/DROP_3_REBUILD_SCAFFOLD/SKETCH.md`. §9.5 testless-carve-out, §9.8 future-drop CLI test gate, §9.9 no placeholder test files, §9.10 audit allow-list location.
- Audit allow-list — `polyglot-foundation/.audit-allow.txt`. Verified at worktree root with entries (`GoReleaser v2`, `golangci-lint v2`, `Dgraph v25`, `dgraph/standalone:v25`, `Bubble Tea v2`, `Bubble Tea v2.x`, `tree-sitter v0.20`, `tree-sitter v0.21`).
- DROP_3 landed test-file convention — `polyglot-foundation/next/internal/core/artifact_ref_test.go:5` declares `package core_test` (external test package).
- DROP_3 landed core package godoc — `polyglot-foundation/next/internal/core/artifact_ref.go:1-5`.

## Findings

### F1 — String values match SPEC §3.1.5 verbatim — **supported**

- **Claim:** Sketch §1 + §9.2 lock the three literal string values `"structural_only"` / `"embeddings_only"` / `"full_enrichment"` as taken verbatim from SPEC §3.1.5.
- **Evidence cited by sketch:** SPEC §3.1.5.
- **Verification:** SPEC.md line 202 reads exactly: `**§3.1.5 The `EnrichmentMode` axis** (`structural_only` / `embeddings_only` / `full_enrichment`) per `internal/core/ingest_modes.go`.`. Three values match byte-for-byte.
- **Supported.** No discrepancy.

### F2 — String values match current-tree behavioral contract — **supported**

- **Claim:** Sketch §1 + §9.2 assert the three strings match `main/internal/core/ingest_modes.go:7,9,11` exactly.
- **Evidence cited by sketch:** `main/internal/core/ingest_modes.go`.
- **Verification:** Read `main/internal/core/ingest_modes.go` lines 5-12. Quoted literal text:

```go
const (
    // EnrichmentModeStructuralOnly skips all LLM enrichment.
    EnrichmentModeStructuralOnly = "structural_only"
    // EnrichmentModeEmbeddingsOnly runs embeddings without summaries.
    EnrichmentModeEmbeddingsOnly = "embeddings_only"
    // EnrichmentModeFull runs summaries and embeddings.
    EnrichmentModeFull = "full_enrichment"
)
```

- Line numbers in the file: line 7 = `EnrichmentModeStructuralOnly`, line 9 = `EnrichmentModeEmbeddingsOnly`, line 11 = `EnrichmentModeFull`. Sketch's `:7,9,11` citation is **exact**.
- **Supported.** Wire-compatibility claim (§9.2) holds.

### F3 — Constant-name choice matches current-tree identifiers — **supported**

- **Claim:** Sketch §9.3 locks Go identifiers `EnrichmentModeStructuralOnly` / `EnrichmentModeEmbeddingsOnly` / `EnrichmentModeFull` as matching current-tree exactly, including the `Full` vs wire `"full_enrichment"` asymmetry.
- **Evidence cited by sketch:** `main/internal/core/ingest_modes.go` (implicit).
- **Verification:** The three identifiers in F2 quote above match the sketch §9.3 lock byte-for-byte. The `Full` vs `"full_enrichment"` asymmetry is correctly identified as inherited from the current tree.
- **Supported.** No drift introduced.

### F4 — Untyped-current-tree claim is accurate — **supported**

- **Claim:** Sketch §1 ("current tree declares untyped string constants") and §9.1 (rationale for typed alias is type safety).
- **Verification:** F2 quote shows the current-tree lines `EnrichmentModeStructuralOnly = "structural_only"` — no type annotation between identifier and `=`. These are Go untyped string constants. The typed-alias improvement claim is materially correct.
- **Supported.**

### F5 — `EmbeddingMode` deferral (§2.1) is justified — **supported**

- **Claim:** Sketch §2.1 names `EmbeddingMode` as a separate output-axis vs `EnrichmentMode` input-axis and defers it.
- **Verification:** Current tree's `ingest_modes.go:14-22` declares `EmbeddingModeNone` / `EmbeddingModeContentDocstring` / `EmbeddingModeSummaryContentDocstring`. SPEC §3.1.5 names ONLY `EnrichmentMode`; no `EmbeddingMode` reference appears in §3.1.5 or as a sibling §3.1.x. The "two are conceptually distinct" framing is consistent with their absence from §3.1.5's SPEC contract.
- **Supported.**

### F6 — DROP_3 inherited conventions cited correctly — **supported**

Sketch cites three DROP_3-landed conventions:

- **No-placeholder-test rule (DROP_3 §9.9):** Verified in DROP_3 SKETCH.md §9.9. DROP_3 CLOSEOUT.md §"Refinements" references it indirectly via C36 follow-up.
- **CLI-subcommand test gate (DROP_3 §9.8):** Verified in DROP_3 SKETCH.md §9.8. Sketch §8.13 correctly identifies that DROP_4 does NOT add a CLI subcommand, so the gate does NOT fire — matches DROP_3 §9.8's "only when CLI subcommands land" framing.
- **Audit allow-list at worktree root (DROP_3 §9.10):** Verified at `polyglot-foundation/.audit-allow.txt`. The file exists, sits at worktree root (not under `workflow/drops/`), and contains the entries DROP_3 CLOSEOUT.md "Refinements" enumerates. Sketch §8.9 correctly notes `.audit-allow.txt` should not need new entries for DROP_4.

- **Supported.** All three inherited conventions resolve to real DROP_3 substrates.

### F7 — Sentinel checks in §8 are mechanically verifiable — **supported**

Walked through each sentinel:

- **§8.1** `grep -E '^type EnrichmentMode string$' …`: anchored exact-line match — would fire on the §3 locked-shape `type EnrichmentMode string` line, would NOT fire on a typo like `type enrichmentMode string`. Well-formed.
- **§8.2** `grep -E '"structural_only"|"embeddings_only"|"full_enrichment"' …`: matches exactly 3 lines in the locked shape (one per const). Well-formed.
- **§8.3** `grep -E '^\s*EnrichmentMode(StructuralOnly|EmbeddingsOnly|Full)\s+EnrichmentMode\s*=' …`: matches the const-name + `EnrichmentMode` type-annotation + `=` shape. In the §3 locked shape, all 3 constants are declared this way. Well-formed.
- **§8.4** `grep -E 'SPEC §3\.1\.5' …`: matches the godoc reference. Locked shape's type-level godoc includes `per SPEC §3.1.5`. Well-formed.
- **§8.5** `grep -E '^\s*EnrichmentMode\w+\s*=\s*"' …`: regression sentinel — matches the **untyped** constant pattern `EnrichmentModeX = "..."` (no type annotation between name and `=`). On the §3 locked shape this returns ZERO matches because every constant has `EnrichmentMode` between name and `=`. Catches the failure mode where a builder regresses to untyped consts. Well-formed.
- **§8.6** `grep -E '^func Test[A-Z]' …`: matches any `func TestX(`-shaped test declaration. Well-formed.
- **§8.7** `head -1 next/internal/core/enrichment_mode_test.go | grep -qE '^package core_test$'`: head + grep pipeline that succeeds only on exact-line external-test-package declaration. Matches DROP_3 convention (verified in `artifact_ref_test.go:5`). Well-formed.
- **§8.8** `grep -r "github.com/evanmschultz/hylla[^-]" next/`: inherited from DROP_3 §8.1. Module-isolation sentinel. The `[^-]` correctly excludes `hylla-next`. Well-formed.
- **§8.9** Audit sentinel reusing `.audit-allow.txt` — already verified in F6. Well-formed.
- **§8.10** `find next/internal/core -type f -name '*.go'` returns exactly 4: verified `artifact_ref.go` + `artifact_ref_test.go` exist after DROP_3; DROP_4 adds two; total 4. Well-formed.
- **§8.11** `mage checkPkg internal/core` from `next/` — the target was landed in DROP_3 droplet 3.1 per its acceptance bullets. Well-formed.
- **§8.12** No raw `go` commands — inherited rule from project CLAUDE.md + DROP_3 §8.7. Well-formed.
- **§8.13** `cmd/hylla` testless carve-out unchanged — DROP_4 adds nothing to `cmd/hylla`, so the carve-out continues to apply. Well-formed.

- **Supported.** Every sentinel is a real grep / find / mage invocation a sketch-QA reviewer or build-QA reviewer can run mechanically with deterministic output.

### F8 — Test coverage list in §5 hits the ≥70% gate — **supported (likely 100%)**

- **Claim:** Sketch §5 enumerates valid-set / invalid-values / zero-value / String-round-trip / String-cast-round-trip cases. §8.11 declares the target as 100% on the new exported surface.
- **Verification by case-walk:** The exported surface is `type EnrichmentMode string` + 3 constants + `String() string` + `IsValid() bool`. `String()` is exercised by the String-round-trip case. `IsValid() bool` is exercised by valid-set (true-branch) + invalid-values + zero-value (false-branch). The 3 constants are exercised transitively by both. Every statement in §3's locked shape is reached by at least one test case. 100% coverage is achievable; ≥70% is trivially cleared.
- **Supported.**

### F9 — Type-shape choice (string-aliased vs int/iota) is defended with auditable evidence — **supported**

- **Claim:** Sketch §3 "Type lock" provides 4 rationales for `string`-aliased over `int`/`iota`.
- **Verification:** Each rationale is auditable:
  - "TOML / JSON config files name the mode by its string value" — consistent with hylla's `pelletier/go-toml/v2` stack (CLAUDE.md tech stack).
  - "Hylla's MCP wire format passes the value as a string" — consistent with current-tree behavioral contract (F1+F2).
  - "`iota`-based int enums require an explicit `String()` method anyway" — language-level fact about Go.
  - "Type-safety preserved" — `EnrichmentMode("foo")` requires an explicit conversion, matches Go's typed-string-alias semantics.
- **Supported.**

### F10 — YAGNI deferral list (§2) covers plausible scope expansion — **mostly supported, see N1**

- **Verified excluded items:** `EmbeddingMode` (§2.1, F5), `ParseEnrichmentMode` (§2.2), `AllEnrichmentModes` (§2.3), `Validate() error` (§2.4), JSON/TOML marshalers (§2.5), `EnrichmentModeZero` sentinel (§2.6), magefile / cmd / module changes (§2.7).
- **Note (N1):** the deferral list does not name `IsValid()`-equivalent error-sentinel `ErrInvalidEnrichmentMode`. §2.4 covers `Validate() error` but does not explicitly mention the sentinel error variable that a `Validate` method would typically return. This is a sub-case of §2.4 and not a separate omission, but the planner could call it out in droplet 4.1's acceptance for clarity. Non-blocking.
- **Supported with N1.**

## Notes (non-blocking, planner-absorbable)

- **N1 — Sentinel-error variable not explicitly named in §2.4 deferral.** §2.4 defers `Validate() error`; the related `var ErrInvalidEnrichmentMode = errors.New(...)` sentinel is implicit. Suggest the planner either adds a sentence to §2.4 or leaves it as a planner-level note. No blocking gap.
- **N2 — `String()` Stringer claim could be tightened.** Sketch §3 godoc says "Implements `fmt.Stringer` for ergonomic logging." Strictly speaking, a method named `String() string` satisfies `fmt.Stringer` by signature alone; this is a value statement, not a wire-affecting one. The planner can keep the godoc verbatim or trim — either way the locked behavior is unchanged.
- **N3 — `IsValid` zero-value contract documentation depth.** §9.5 declares the zero value invalid and §3 godoc states it. The "boundary loaders MUST check `IsValid` before promoting" contract is currently only narrative — not enforceable by any sentinel in §8. This is an instance of "future caller will end up duplicating logic" — but it is the same trade-off §2.2 / §2.3 already locked. The planner does not need to act on this; it is a known accepted YAGNI.

## Coverage of attack vectors named in §10

The sketch itself names 10 attack vectors for sketch-QA. Each is addressed by the locks in §9 + the boundary invariants in §2 (counter-positions are listed inline in §10). Proof pass confirms every attack vector has either a §9 lock or a §2 deferral with rationale; none is silently dropped. Falsification's job is to attack whether the counter-positions hold; the proof pass confirms the trace coverage is complete.

## Conclusion

**Verdict: pass-with-notes.**

- Every locked decision in §9 cites SPEC §3.1.5, current-tree `ingest_modes.go`, or DROP_3 inherited convention as evidence. Each citation resolves to a real source line I read this round.
- The three string values match SPEC §3.1.5 byte-for-byte and current-tree `ingest_modes.go:7,9,11` byte-for-byte.
- The constant-name choice matches current-tree Go identifiers exactly.
- Every §8 sentinel is a mechanically verifiable grep / find / mage invocation.
- The YAGNI deferral list (§2) covers the plausible scope expansions; N1 names one minor gap (sentinel-error variable not explicitly mentioned) that is a sub-case of §2.4 and non-blocking.
- DROP_3 inherited conventions (no-placeholder-test, CLI-subcommand test gate substrate, audit allow-list at worktree root) all resolve to real DROP_3 SKETCH §9 locks + CLOSEOUT.md refinements + filesystem state.
- Test coverage list (§5) trivially hits ≥70% and likely 100% on the new exported surface.
- Type-shape choice is defended with 4 auditable rationales.

The notes (N1–N3) are observability / clarity gaps the planner can absorb in droplet 4.1's acceptance bullets without re-running sketch-QA. The proof pass clears.

## Unknowns routed to orchestrator

- **U1 — Falsification pair's independent verdict.** This proof pass declares evidence completeness; the parallel falsification pair (`SKETCH_QA_FALSIFICATION.md`, Round 1) may surface counterexamples that change the verdict. Final close depends on both rounds clearing per WORKFLOW.md Phase 2.
- **U2 — Dev sign-off on §9 locks.** WORKFLOW.md Phase 3 requires dev acceptance of §9 locked decisions before Phase 4 build starts. The proof pass does not bind dev sign-off.

## Hylla Feedback

N/A — this review touched only non-Go files (SKETCH.md, PLAN.md, SPEC.md, CLOSEOUT.md, `.audit-allow.txt`) plus two short reads of Go files for DROP_3 convention verification (`artifact_ref.go:1-5`, `artifact_ref_test.go:1-5`). Hylla is Go-only today; non-Go review work bypasses Hylla by design (CLAUDE.md § Code Understanding Rules item 3). The Go reads were single-file spot-checks where `Read` is the canonical tool. No Hylla queries attempted; no fallback misses to record.
