# DROP_4 — EnrichmentMode enum (SKETCH)

**Status:** draft 3 (R3 prose absorption of sketch-QA R2 findings 2026-05-12), authored 2026-05-12 by orch
**R3 source:** sketch-QA Round 2 proof `pass` (8 findings all supported, no regression on R1 §9.1-§9.9 locks) + falsification `pass-with-mitigations` (3 fresh CXs C13/C14/C15 + 1 R1-inherited re-opened C5/M16, all prose-tightening). R3 absorbs M13 (tighten §9.10's "executable assertion" claim to acknowledge the test covers half of the contract only), M14 (rephrase §9.10 from prescriptive `strings.TrimSpace` to invariant-based wire-format-specific mechanism), M15(b) (rewrite §8.14 as a self-contained delta-sentinel — "this drop adds exactly N `.go` files relative to predecessor"), M16 (reframe §5 JSON test bullet to honestly name the IsValid-as-boundary-guard half it asserts). No R3 sketch-QA round: re-attacking prose-tightening with another full QA round is the disproportionate-cost trap surfaced by R2 falsification's process observation (~1100 lines QA artifact for ~70 LOC intended Go). Carry-forward: U2 (where `Parse` lives) still deferred to first loader drop; U3 (TrimSpace fix-now vs defer) resolved fix-now per M14.
**R2 source:** sketch-QA Round 1 proof `pass-with-notes` (3 non-blocking notes N1-N3, all deferred) + falsification `pass-with-mitigations` (7 confirmed counterexamples, 4 refuted). R2 absorbed 5 mitigations: M1a (§9.10 boundary-discipline lock per C1), M7 (§9.11 DROP_3 §3.2.A1b lock-release acknowledgment per C7), M2 (tightened §8.2 const-line-anchored regex), M3 (§8.14 tree-shape successor sentinel — superseded by R3 M15(b) delta-sentinel rewrite), M5 (§5 JSON silent-acceptance test — reframed by R3 M16). Rejected at R2: M6 quantitative "three-call threshold" rule. Proof N1-N3 deferred. Unknowns U1 (date skew) resolved forward to 2026-05-12.
**Audience:** dev (R2 locks signed off) + the planner subagent that fills `PLAN.md` Phase 1
**Source contracts:** `SPEC.md` §3.1.5 (the `EnrichmentMode` axis); inherited DROP_3 locks (`next/` module shape, `internal/core` package, `mage check` + `mage checkPkg <pkg>` gates, "no placeholder test files" rule, `.audit-allow.txt` at worktree root); DROP_3 droplet 3.2.A1b axis-based scope lock (released here per §9.11)
**Branch context:** `polyglot-foundation/` worktree; rebuild root at `next/`; old tree at branch root is reference-only

---

## §1. Goal

Land the `EnrichmentMode` axis per SPEC §3.1.5 as a **typed string enum** in `next/internal/core/`. Three values per the SPEC contract:

- `structural_only`
- `embeddings_only`
- `full_enrichment`

After DROP_4:

- `next/internal/core/enrichment_mode.go` declares `type EnrichmentMode string` + three exported typed constants.
- An `IsValid()` method lets callers reject invalid values at boundary points.
- A `String()` method renders the underlying string.
- Table-driven tests cover the valid + invalid + zero-value cases.
- `mage checkPkg internal/core` passes with the package's coverage at or above the ≥70% floor (target 100% on the new file's exported surface).

The rebuild's improvement over the current tree (`main/internal/core/ingest_modes.go`) is type safety. The current tree declares untyped string constants (`const EnrichmentModeFull = "full_enrichment"`), which allows any `string` to be passed where an enrichment mode is expected. The rebuild's named type `EnrichmentMode` makes invalid passes a compile error at the type-checker layer and lets boundary loaders (TOML / CLI / MCP param parse) call `IsValid()` on raw input before promoting.

DROP_4 is the cascade's **first 1-droplet drop** — a deliberate shakedown of the workflow's handling when a drop is small enough to need only one builder pass.

## §2. Boundary invariants — what DROP_4 deliberately does NOT do

Each excluded item is its own later drop. Naming them here resolves "why not include X" attacks at sketch-QA cleanly.

- **§2.1 No `EmbeddingMode` constants.** The current tree's `main/internal/core/ingest_modes.go` bundles `EnrichmentMode*` (3 values) with `EmbeddingMode*` (3 values: `""`, `content_docstring`, `summary_content_docstring`). SPEC §3.1.5 names only the `EnrichmentMode` axis. The two are conceptually distinct — `EnrichmentMode` is an **input** axis (what to run during ingest); `EmbeddingMode` is an **output** axis (what was produced, surfaced as telemetry). The rebuild lands them in separate drops. `EmbeddingMode` belongs in whichever later drop first materializes ingest outputs (likely alongside the storage adapter that persists embeddings).
- **§2.2 No `ParseEnrichmentMode(s string) (EnrichmentMode, error)` function.** Deferred to whichever drop first ingests user-provided strings into an `EnrichmentMode` (config / CLI flag / MCP param). YAGNI for DROP_4: nothing in `next/` consumes user strings yet. Callers in the meantime construct via `EnrichmentMode("structural_only")` + `IsValid()`.
- **§2.3 No `AllEnrichmentModes() []EnrichmentMode` slice.** Deferred to whichever drop first needs enumeration for help text / TUI dropdowns. Same YAGNI rationale as §2.2.
- **§2.4 No `Validate() error` method.** A caller that wants an error wraps `IsValid()`. One less LOC; one fewer surface to test. `IsValid() bool` is idiomatic for type-membership questions in Go; `Validate() error` reads as "do something potentially side-effecting," which `IsValid` is not.
- **§2.5 No JSON / TOML marshaler hooks** (`MarshalText` / `UnmarshalText`). Standard `string`-aliased types already marshal as JSON strings + TOML strings by default. Custom marshaler hooks would let us reject invalid values *at parse time*, but that couples the enum to encoding/json + pelletier/go-toml/v2 import paths — adapter concern, not core concern. When a config loader needs strict parse-time rejection, that drop adds the hooks (likely co-located with the config-loader implementation, not in `internal/core`).
- **§2.6 No fourth `EnrichmentModeZero = ""` sentinel constant.** The zero value `EnrichmentMode("")` is documented as invalid and `IsValid()` returns false for it. Adding a named constant for "this is the invalid zero" violates Go enum conventions — the bare zero-value-is-invalid pattern is idiomatic (`time.Time{}.IsZero()`, `uuid.Nil`-style sentinels are the exceptions, not the rule, and they exist because callers need a stable invalid-but-non-zero value, which we do not).
- **§2.7 No changes to `cmd/hylla`, `magefile.go`, `go.mod`, `next/bin/`, or `internal/core/artifact_ref.go`.** DROP_4 adds two files (`enrichment_mode.go` + `_test.go`) and touches nothing else. Existing DROP_3 surface stays as-is.

Cumulative: DROP_4 contains one new file + its test. Net ~30-50 LOC production + ~40-60 LOC test.

## §3. Type shape — typed string enum

Locked shape (§9.1):

```go
package core

// EnrichmentMode names which enrichments an ingest pipeline runs per SPEC §3.1.5.
// Three values are defined; any other value (including the zero value "") is invalid
// and MUST be rejected at boundary points via IsValid before being promoted to a
// trusted code path. The rebuild's typed alias improves on the current tree's
// untyped string constants (main/internal/core/ingest_modes.go) by making misuse
// a type error.
type EnrichmentMode string

// EnrichmentMode constants — exactly these three values are valid per SPEC §3.1.5.
const (
    // EnrichmentModeStructuralOnly skips all LLM enrichment. Ingest runs only the
    // structural parsing layer; no summaries, no embeddings.
    EnrichmentModeStructuralOnly EnrichmentMode = "structural_only"

    // EnrichmentModeEmbeddingsOnly runs embeddings without summaries.
    EnrichmentModeEmbeddingsOnly EnrichmentMode = "embeddings_only"

    // EnrichmentModeFull runs summaries and embeddings.
    EnrichmentModeFull EnrichmentMode = "full_enrichment"
)

// String returns the underlying string value. EnrichmentMode("foo").String() == "foo".
// Implements fmt.Stringer for ergonomic logging / error messages.
func (m EnrichmentMode) String() string { return string(m) }

// IsValid reports whether m is one of the three SPEC §3.1.5 modes. The zero value
// EnrichmentMode("") is NOT valid; callers consuming raw strings (config / CLI /
// MCP params) MUST check IsValid before passing to downstream code.
func (m EnrichmentMode) IsValid() bool {
    switch m {
    case EnrichmentModeStructuralOnly, EnrichmentModeEmbeddingsOnly, EnrichmentModeFull:
        return true
    }
    return false
}
```

LOC estimate: ~35 lines including godoc. Plus test file ~50 lines (table-driven covering valid set + invalid examples + zero value + `String()` round-trip).

**String-value lock:** the three literal strings `"structural_only"` / `"embeddings_only"` / `"full_enrichment"` are taken verbatim from SPEC §3.1.5 and match the current-tree behavioral contract (`main/internal/core/ingest_modes.go:7,9,11`). Hylla's MCP `hylla_ingest` API already accepts these strings as the `enrichment_mode` parameter; changing them would break wire compatibility with any consumer that has already learned the API.

**Type lock:** the underlying type is `string` (not `int` or `iota`). Rationale:

- TOML / JSON config files name the mode by its string value, not an integer.
- Hylla's MCP wire format passes the value as a string.
- `iota`-based int enums require an explicit `String()` method anyway to render the human form, and a separate `Parse` to round-trip — net more code for the same behavior with worse debugging (you cannot just `fmt.Println(mode)` and see `"full_enrichment"`).
- Type-safety against passing arbitrary strings is preserved: callers cannot pass a bare `"foo"` literal where `EnrichmentMode` is expected without an explicit `EnrichmentMode("foo")` conversion, which is a deliberate boundary cast.

## §4. Tree shape

```
next/
└── internal/
    └── core/
        ├── artifact_ref.go            # unchanged from DROP_3
        ├── artifact_ref_test.go       # unchanged from DROP_3
        ├── enrichment_mode.go         # NEW — type + 3 constants + String + IsValid
        └── enrichment_mode_test.go    # NEW — table-driven tests
```

Two new files. No new directories. No new packages. No new magefile targets. No changes outside `next/internal/core/`.

## §5. Test coverage

Table-driven test fixtures should cover at minimum:

- **Valid set membership.** Each of `EnrichmentModeStructuralOnly`, `EnrichmentModeEmbeddingsOnly`, `EnrichmentModeFull` returns `true` from `IsValid()`.
- **Invalid values reject.** Bare string `"foo"` cast to `EnrichmentMode`, mixed case `"Structural_Only"`, leading-space `" structural_only"`, near-miss `"full"`, near-miss `"all"` — all return `false`.
- **Zero value rejects.** `EnrichmentMode("").IsValid() == false`. The zero value is invalid; this is a load-bearing contract for boundary loaders.
- **String round-trip.** `EnrichmentModeFull.String() == "full_enrichment"` for each of the three constants.
- **String-cast round-trip.** `EnrichmentMode("full_enrichment") == EnrichmentModeFull` (constants are not stripped of their alias type — equality through string-cast must work because boundary loaders will type-cast raw strings).
- **JSON silent-acceptance reject (boundary safety).** `json.Unmarshal([]byte(`{"mode":"foo"}`), &dst)` against a struct with `Mode EnrichmentMode` field succeeds at parse (no error returned — Go stdlib default for typed-string aliases without custom `UnmarshalText` / `UnmarshalJSON`), AND `dst.Mode.IsValid() == false` on the populated struct. Asserts the **IsValid-as-boundary-guard** half of §9.10: a wire-format that accepts arbitrary strings (here `encoding/json`) cannot silently inject an invalid `EnrichmentMode` because the boundary loader's `IsValid()` check catches it. The complementary "no re-trim downstream" half of §9.10 is godoc-cultural until the first loader drop lands and can exercise downstream consumers in-context. (R3 per falsification R2 C5 / M16 reframing R2's M5 wording.)

Coverage target: 100% on the new file's exported surface (3 constants + 2 methods + the type itself = 100% is trivial to hit with the cases above).

## §6. Magefile — no changes

DROP_3 landed `mage build`, `mage check`, `mage checkPkg <pkg>`, `mage fix` per its §6 + §9.5. DROP_4 reuses all four targets unchanged. Per-droplet verification during build-QA is `mage checkPkg internal/core` from `next/`; drop-end verification is `mage check` from `next/`.

If the magefile needs hardening (per DROP_3's deferred C32-C36 items in `REFINEMENTS.md`), that is a separate later drop (the candidate (e) skipped at DROP_4 scope pick). DROP_4 explicitly does NOT touch the magefile.

## §7. Droplet decomposition

**One droplet.** No `blocked_by` (DROP_3 closed; `internal/core` package exists; module + magefile exist).

### §7.1 Droplet 4.1 — `EnrichmentMode` typed enum

- **Paths:** `next/internal/core/enrichment_mode.go`, `next/internal/core/enrichment_mode_test.go`
- **Packages:** `github.com/evanmschultz/hylla-next/internal/core`
- **Acceptance:**
  - `enrichment_mode.go` declares `type EnrichmentMode string`.
  - Three exported typed constants named `EnrichmentModeStructuralOnly`, `EnrichmentModeEmbeddingsOnly`, `EnrichmentModeFull` with string values `"structural_only"`, `"embeddings_only"`, `"full_enrichment"` respectively.
  - Godoc on every exported declaration. Type-level godoc cites SPEC §3.1.5.
  - `String() string` method returning the underlying string.
  - `IsValid() bool` method returning true exactly for the three constants.
  - `enrichment_mode_test.go` is an external `package core_test` file with at least one `TestX` function (per the DROP_3 "no placeholder test files" rule).
  - Table-driven tests cover the cases in §5.
  - `mage checkPkg internal/core` from `next/` exits 0. Coverage on `internal/core` remains ≥70% (target ≥90%; trivially 100% on the new exported surface).
- **Blocked by:** —

## §8. Acceptance criteria + sentinel checks

Sketch-QA + build-QA can verify these mechanically:

- **§8.1 Type declaration.** `grep -E '^type EnrichmentMode string$' next/internal/core/enrichment_mode.go` returns exactly 1 match.
- **§8.2 String values match SPEC verbatim — const-line-anchored.** `grep -E '^\s*EnrichmentMode\w+\s+EnrichmentMode\s*=\s*"(structural_only|embeddings_only|full_enrichment)"\s*$' next/internal/core/enrichment_mode.go` returns exactly 3 matches anchored on the const-line shape. The const-line anchor prevents docstring evolution (godoc mentioning the strings in prose) from inflating the count above 3. (R2 per falsification C2 / M2 — round-1 regex `'"structural_only"|"embeddings_only"|"full_enrichment"'` matched anywhere in the file and was fragile to docstring authoring.)
- **§8.3 Three exported constants of the typed alias.** `grep -E '^\s*EnrichmentMode(StructuralOnly|EmbeddingsOnly|Full)\s+EnrichmentMode\s*=' next/internal/core/enrichment_mode.go` returns exactly 3 matches.
- **§8.4 SPEC reference present.** `grep -E 'SPEC §3\.1\.5' next/internal/core/enrichment_mode.go` returns ≥1 match.
- **§8.5 No raw `string` aliasing into untyped constants.** `grep -E '^\s*EnrichmentMode\w+\s*=\s*"' next/internal/core/enrichment_mode.go` returns zero matches — meaning no constant is declared as untyped string (each must include the `EnrichmentMode` type annotation between the name and `=`). Catches the "regressed back to untyped consts like current tree" failure mode.
- **§8.6 No placeholder test file.** `enrichment_mode_test.go` contains at least one `func TestX(` declaration. (`grep -E '^func Test[A-Z]' next/internal/core/enrichment_mode_test.go` returns ≥1 match.) Enforces the DROP_3 §9.9 "no placeholder test files" lock.
- **§8.7 External `core_test` package.** `head -1 next/internal/core/enrichment_mode_test.go | grep -qE '^package core_test$'`. External package matches the convention used by `artifact_ref_test.go` for boundary-of-API testing.
- **§8.8 Module isolation preserved.** `grep -r "github.com/evanmschultz/hylla[^-]" next/` continues to return zero matches (no accidental imports of the old-tree module).
- **§8.9 No `v2` / successor framing leaked in.** The worktree-root audit (§DROP_3 §8.4 mechanism) continues to return zero unallowed matches. `.audit-allow.txt` should not need new entries (nothing in DROP_4 mentions third-party version refs).
- **§8.10 Tree-shape delta.** `find next/internal/core -type f -name '*.go'` returns exactly 4 files at end of DROP_4 (`artifact_ref.go`, `artifact_ref_test.go`, `enrichment_mode.go`, `enrichment_mode_test.go`). Confirms only 2 files added.
- **§8.11 Per-package coverage gate.** `mage checkPkg internal/core` exits 0 from `next/` and the printed coverage for the package is ≥70%. Target: ≥90% (trivially 100% on the new exported surface).
- **§8.12 No raw `go` commands.** `mage`-based verification only, per the inherited DROP_3 §8.7 sentinel.
- **§8.13 `cmd/hylla` testless-carve-out unchanged.** `cmd/hylla` still has no `*_test.go` files and `mage check` still passes via the coverage-gate carve-out for testless packages (per DROP_3 §9.5 / §9.8). DROP_4 does NOT add a CLI subcommand, so the CLI-subcommand test gate does NOT fire.
- **§8.14 Tree-shape delta-sentinel.** DROP_4 adds **exactly 2 `.go` files** to `next/` relative to its predecessor's drop-end count. Verifiable as: `(find next/ -type f -name '*.go' | wc -l)` at end of DROP_4 minus the same command at the parent commit of DROP_4's first builder commit equals exactly 2. The 2 new files are `internal/core/enrichment_mode.go` + `internal/core/enrichment_mode_test.go`. Self-contained per drop — no reference to absolute predecessor counts (DROP_3's "exactly 4 .go files" sentinel referenced its own drop-end and does not need to be inherited by successors). Future drops use the same delta-sentinel pattern with their own N: "DROP_K adds exactly N `.go` files relative to DROP_K-1." (R3 per falsification R2 C15 / M15(b) — replaces R2's absolute-count successor sentinel with self-contained delta form.)

## §9. Locked decisions — Round 1 (2026-05-12) + Round 2 (2026-05-12) + Round 3 prose absorption (2026-05-12)

- **§9.1 Typed string enum** — LOCKED: `type EnrichmentMode string` with three typed constants. Rationale: type safety at boundary points (config / CLI / MCP param parse). Current tree's untyped string constants permit any string through; rebuild can do better with zero extra LOC. See §3 for the full shape.
- **§9.2 String values match SPEC + current-tree behavioral contract** — LOCKED: `"structural_only"` / `"embeddings_only"` / `"full_enrichment"` taken verbatim from SPEC §3.1.5 and matching `main/internal/core/ingest_modes.go` exactly. Wire-compatibility with any Hylla MCP `hylla_ingest` consumer that has already learned the API is preserved.
- **§9.3 Constant names** — LOCKED: `EnrichmentModeStructuralOnly` / `EnrichmentModeEmbeddingsOnly` / `EnrichmentModeFull`. Matches current-tree Go identifiers exactly; the suffix is the Go-side conventional CamelCase rendering of the wire string. The asymmetry (`Full` vs the wire `"full_enrichment"`) is preserved from the current tree.
- **§9.4 Methods landed** — LOCKED: `String()` + `IsValid()`. Nothing else. `Parse`, `AllEnrichmentModes`, `Validate`, JSON/TOML marshaler hooks are out of scope per §2.2-§2.5.
- **§9.5 Zero value is invalid** — LOCKED: `EnrichmentMode("").IsValid() == false`. No named `EnrichmentModeZero` constant. Boundary loaders MUST check `IsValid` before promoting a raw string. Documented in godoc on the type.
- **§9.6 No `EmbeddingMode` constants in this drop** — LOCKED: per §2.1. `EmbeddingMode` is a separate output-telemetry axis; lands in whichever later drop first materializes ingest outputs.
- **§9.7 File paths** — LOCKED: `next/internal/core/enrichment_mode.go` + `_test.go`. Same package as `artifact_ref.go`. External `package core_test` test file (matches DROP_3 convention).
- **§9.8 No magefile changes** — LOCKED: DROP_4 reuses DROP_3's `build` / `check` / `checkPkg` / `fix` unchanged. Magefile hardening for C32-C36 is a separate later drop.
- **§9.9 Single droplet** — LOCKED: one builder pass. No sub-drops; no parallel builders. Validates the cascade's 1-droplet handling.
- **§9.10 Boundary discipline — raw-string promotion happens at parse, not downstream** — R2 lock (per falsification C1 / M1a), R3 rephrased (per falsification R2 C13 / M13 + C14 / M14): callers that receive a raw `string` from an untyped boundary (TOML config field, CLI flag value, JSON body, MCP tool param) MUST guarantee the input matches one of the three valid §3 values exactly, then `IsValid()`-gate the cast, then promote the validated `EnrichmentMode` value to downstream code. The exact-match mechanism is **wire-format-specific**: TOML's parser already strips surrounding whitespace per the TOML spec, so `strings.TrimSpace` at the TOML boundary is redundant; bare-byte boundaries (CLI argv, MCP tool param strings, HTTP body bytes) typically need explicit trim before cast. Downstream consumers receive typed `EnrichmentMode` and MUST NOT re-cast to `string` for re-trim or re-validation — the typed value is trusted once it crosses the parse boundary. Rationale: keeps the `Parse` function deferral (§2.2) safe by codifying the call pattern every boundary loader implements until a centralized `Parse` lands in a later drop. Documented in godoc on the `EnrichmentMode` type. **Enforcement reach:** the §5 JSON silent-acceptance test asserts the **IsValid-as-boundary-guard half** mechanically (a wire format accepting arbitrary strings cannot silently inject an invalid `EnrichmentMode` once the boundary loader's `IsValid()` check is in place). The complementary **"no re-trim downstream" half** is godoc-cultural in DROP_4 because no downstream consumers exist yet to test against; it gains mechanical enforcement when the first loader drop lands and can exercise typed-value-flow in-context.
- **§9.11 DROP_3 droplet 3.2.A1b lock release — `EnrichmentMode` lands in `internal/core` as scheduled** — NEW R2 (per falsification C7 / M7): DROP_3 droplet 3.2.A1b (PLAN.md line 82) forbade `EnrichmentMode` (and `ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`, any storage / port / interface declarations) from `internal/core` for the scope of DROP_3, noting the lock was an "axis-based scope lock, not name-based" mitigation per its R2 plan-QA falsification. DROP_3's intent was to keep its workflow shakedown narrow; the lock was scoped to DROP_3's drop-end state only. DROP_4 is the legitimate "later drop that re-introduces `EnrichmentMode` per SPEC §3.1.5" — exactly the path DROP_3's axis-based scope lock anticipated. No SPEC change, no contract violation. The other DROP_3 §3.2.A1b forbiddances (`ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`, storage / port / interface declarations) remain forbidden in DROP_4; each lands in its own later drop on its own SPEC-anchored axis.

## §10. What sketch-QA should attack

When the sketch-QA pair fires (proof + falsification), useful attack vectors:

- **Type-shape choice**: is `string`-aliased the right enum shape, or should it be `int`/`iota` with a `String()` method + a parse function? (§3 rationale should hold; falsification can attack the trade-off list and the YAGNI deferrals.)
- **Zero-value-is-invalid**: does declaring the zero value invalid create surprise for callers who construct `var m EnrichmentMode` and pass it through code expecting a valid mode? (Mitigation: §9.5 documents this in godoc on the type. Falsification can attack whether the godoc is sufficient or whether a panic-on-zero invariant is needed somewhere.)
- **Missing `Parse`** (§2.2 deferred): does the absence of `ParseEnrichmentMode` force every boundary caller to write the same `mode := EnrichmentMode(raw); if !mode.IsValid() { return err }` pattern, which itself is a smell? (Counter: that pattern is two lines and lives in the loader package; centralizing it in `core` without an actual loader present is YAGNI. Falsification can press whether the first loader-drop will end up duplicating logic.)
- **Missing `AllEnrichmentModes`** (§2.3 deferred): same question for enumeration consumers (help text / TUI / completion). Counter: same YAGNI rationale.
- **No JSON/TOML marshaler hooks** (§2.5 deferred): is the absence going to cause a future loader-drop to silently accept invalid strings during deserialization? (Counter: §3 contract requires boundary callers to invoke `IsValid` after parse; falsification can press whether that contract is checkable / enforceable across the codebase.)
- **No `EmbeddingMode`** (§2.1 deferred): is bundling them in the current tree (`ingest_modes.go`) a hint that they belong together in the rebuild too? (Counter: they are conceptually distinct — input vs output axis. The current-tree bundling is incidental, not principled.)
- **Constant-name asymmetry** (§9.3): `EnrichmentModeFull` vs wire `"full_enrichment"` — is the inconsistency a smell that should be fixed to `EnrichmentModeFullEnrichment`? (Counter: the current-tree shorthand `Full` is widely-used internally; changing it would create a friction point with any human reader who has already learned the current-tree API. The wire string is what is locked; the Go identifier is the conventional shorthand.)
- **`IsValid` vs `Validate`** (§2.4): is `IsValid() bool` enough, or should there be a `Validate() error` that returns a sentinel like `ErrInvalidEnrichmentMode`? (Counter: a caller wraps `IsValid` in two lines if they want an error; pre-declaring the sentinel without a caller is YAGNI. Falsification can press whether multiple callers will end up duplicating the wrap.)
- **DROP_4 scope creep**: is anything in §3-§5 actually a hidden dependency of something excluded in §2? (Should not — the enum has no transitive deps beyond `string` itself.)
- **1-droplet drop pattern**: does cramming everything into one droplet sacrifice the cascade's per-droplet acceptance-bullet ID convention? (Counter: a 1-droplet drop just uses `4.1.A1` / `4.1.A2` / `4.1.A3` for its multiple acceptance bullets. The convention scales down to 1-droplet cleanly.)

## §11. Acceptance for sketch-QA close

Sketch is `done` when:

1. Dev signs off on §9 locked decisions (R1 done 2026-05-12; R2 mitigations signed off 2026-05-12; R3 prose absorption signed off 2026-05-12).
2. Sketch-QA proof + falsification rounds close with no unmitigated counterexamples. **Round 1** closed `pass-with-notes` (proof, 3 non-blocking notes) + `pass-with-mitigations` (falsification, 7 confirmed, 4 refuted). **Round 2** closed `pass` (proof, 8 supported findings, no regression) + `pass-with-mitigations` (falsification, 3 fresh CXs + 1 R1 re-opened, all prose-tightening). **No Round 3 sketch-QA**: R3 is prose-only absorption (M13 / M14 / M15(b) / M16) — re-attacking ~10 lines of prose with another ~290-line falsification round is the disproportionate-cost trap surfaced by R2 falsification's process observation (~1100 lines QA artifact for ~70 LOC intended Go). Discipline codified for future drops: prose-only mid-cascade findings absorb-and-exit; re-running QA on prose-tightening doubles cost for marginal value.
3. Locked decisions in §9 absorb every blocking finding; deferred items get §2 entries naming the future drop they land in. R2 absorption verified: C1 → §9.10; C7 → §9.11; C2 → §8.2 rewrite; C3 → §8.14 added (then superseded R3 by delta form per M15(b)); C5 → §5 new test bullet (then reframed R3 per M16). R3 absorption verified: C13 → §9.10 enforcement-reach honesty; C14 → §9.10 invariant-based rephrasing; C15 → §8.14 delta-sentinel; C5/M16 → §5 IsValid-as-boundary-guard reframing.
4. The planner agent can read `SKETCH.md` and produce a `PLAN.md` Planner section that fills in droplet 4.1 with no ambiguity.
