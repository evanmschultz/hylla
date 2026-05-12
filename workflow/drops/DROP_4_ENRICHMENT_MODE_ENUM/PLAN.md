# DROP_4 — EnrichmentMode enum (SPEC §3.1.5)

**State:** planning
**Blocked by:** DROP_3 (closed 2026-05-12)
**Paths (expected):** `next/internal/core/enrichment_mode.go`, `next/internal/core/enrichment_mode_test.go`
**Packages (expected):** `github.com/evanmschultz/hylla-next/internal/core`
**PLAN.md ref:** `PLAN.md` → `DROP_4` row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-12
**Closed:** —

## Scope

Land the `EnrichmentMode` axis per SPEC §3.1.5 — the three-value enum that names which enrichments an ingest pipeline runs (`structural_only` / `embeddings_only` / `full_enrichment`). Deferred from DROP_3 per its §2.11 / §9.6 YAGNI lock (no ingest pipeline existed yet, so the enum was unreachable). DROP_4 brings it in as a typed string enum in `next/internal/core/` alongside the DROP_3-landed `ArtifactRef` + `Version` types. The rebuild's improvement over the current tree's untyped string constants is type safety at boundary points (config / CLI / MCP param parse). Single-droplet drop; validates the cascade's 1-droplet handling.

## Planner

One droplet. No `blocked_by` within DROP_4 (DROP_3 is closed; `internal/core` package, module, and magefile all exist). No `_BLOCKERS.toml` — DROP_4 has exactly one immediate child, per WORKFLOW.md § "`_BLOCKERS.toml`" rule.

### Droplet 4.1 — `EnrichmentMode` typed enum

- **State:** todo
- **Paths:**
  - `next/internal/core/enrichment_mode.go`
  - `next/internal/core/enrichment_mode_test.go`
- **Packages:**
  - `github.com/evanmschultz/hylla-next/internal/core`
- **Acceptance:**
  - **4.1.A1** — `enrichment_mode.go` declares `type EnrichmentMode string` at the top level of `package core`. `grep -E '^type EnrichmentMode string$' next/internal/core/enrichment_mode.go` returns exactly 1 match. (per SKETCH §8.1; type shape per SKETCH §3; typed-enum rationale per SKETCH §9.1)
  - **4.1.A2** — Three exported typed constants in a single `const (...)` block: `EnrichmentModeStructuralOnly EnrichmentMode = "structural_only"`, `EnrichmentModeEmbeddingsOnly EnrichmentMode = "embeddings_only"`, `EnrichmentModeFull EnrichmentMode = "full_enrichment"`. String values match SPEC §3.1.5 and current-tree `main/internal/core/ingest_modes.go:7,9,11` verbatim (wire-compatibility lock per SKETCH §9.2). Const-line-anchored sentinel: `grep -E '^\s*EnrichmentMode\w+\s+EnrichmentMode\s*=\s*"(structural_only|embeddings_only|full_enrichment)"\s*$' next/internal/core/enrichment_mode.go` returns exactly 3 matches. Named-constant sentinel: `grep -E '^\s*EnrichmentMode(StructuralOnly|EmbeddingsOnly|Full)\s+EnrichmentMode\s*=' next/internal/core/enrichment_mode.go` returns exactly 3 matches. (per SKETCH §8.2 R2 anchored regex; §8.3; §9.2; §9.3)
  - **4.1.A3** — Godoc on every exported declaration in `enrichment_mode.go` (type + each constant + `String` method + `IsValid` method). Type-level godoc **must** include the string `SPEC §3.1.5` (`grep -E 'SPEC §3\.1\.5' next/internal/core/enrichment_mode.go` returns ≥1 match) and must state that: (a) the zero value `EnrichmentMode("")` is NOT valid; (b) callers receiving a raw string from an untyped boundary MUST guarantee the input matches one of the three SPEC §3.1.5 values exactly, then `IsValid()`-gate the cast before promoting to downstream code (wire-format-specific mechanism: TOML parsers already strip surrounding whitespace; JSON / CLI / MCP params typically require explicit trim); and (c) downstream consumers MUST NOT re-cast the typed value to `string` for re-trim or re-validation — the value is trusted once it crosses the parse boundary. `fmt.Stringer` satisfied by the `String()` method noted in godoc. (per SKETCH §8.4; §9.5; §9.10 R3 invariant-based rephrasing — C14/M14; §3 godoc block)
  - **4.1.A4** — `String() string` method on `EnrichmentMode` returning `string(m)`. `EnrichmentModeFull.String() == "full_enrichment"` (and similarly for the other two constants). Implements `fmt.Stringer`. No other methods on `EnrichmentMode` (per SKETCH §9.4 — methods locked to `String()` + `IsValid()` only; `Parse`, `Validate`, marshaler hooks are out of scope per SKETCH §2.2–§2.5). (per SKETCH §3; §9.4)
  - **4.1.A5** — `IsValid() bool` method on `EnrichmentMode` returning true exactly for the three declared constants and false for any other value, including the zero value `EnrichmentMode("")`. A `switch` on the three constants is the canonical implementation. `EnrichmentMode("").IsValid() == false` is a load-bearing contract: boundary loaders MUST check `IsValid` before promoting a raw string. (per SKETCH §3; §9.5; zero-value-is-invalid lock)
  - **4.1.A6** — `enrichment_mode_test.go` declares `package core_test` on its first line (external test package, matching DROP_3 convention per `next/internal/core/artifact_ref_test.go`; sentinel: `head -1 next/internal/core/enrichment_mode_test.go | grep -qE '^package core_test$'`). File contains at least one `func Test[A-Z]`-shaped function (`grep -E '^func Test[A-Z]' next/internal/core/enrichment_mode_test.go` returns ≥1 match). No placeholder test file — per CLAUDE.md "no placeholder test files" rule and DROP_3 §9.9 lock. (per SKETCH §8.6; §8.7; §9.7)
  - **4.1.A7** — Table-driven tests in `enrichment_mode_test.go` cover all of the following cases (per SKETCH §5). Each case group has at least one explicit assertion; coverage-% alone does not discharge this bullet:
    - **Valid-set membership:** each of `EnrichmentModeStructuralOnly`, `EnrichmentModeEmbeddingsOnly`, `EnrichmentModeFull` returns `true` from `IsValid()`.
    - **Invalid values reject:** at least `EnrichmentMode("foo")`, `EnrichmentMode("Structural_Only")`, `EnrichmentMode(" structural_only")`, `EnrichmentMode("full")`, `EnrichmentMode("all")` each return `false` from `IsValid()`.
    - **Zero value rejects:** `EnrichmentMode("").IsValid() == false`.
    - **String round-trip:** `EnrichmentModeFull.String() == "full_enrichment"` (and similarly for each of the three constants).
    - **String-cast round-trip:** `EnrichmentMode("full_enrichment") == EnrichmentModeFull` (string-cast equality through the typed alias).
    - **JSON silent-acceptance (IsValid-as-boundary-guard half):** `json.Unmarshal([]byte(`+"`"+`{"mode":"foo"}`+"`"+`, &dst)` against a struct with `Mode EnrichmentMode` field succeeds with `nil` error (Go stdlib contract — typed `string` alias unmarshals silently without validation), AND `dst.Mode.IsValid() == false`. This test documents the parse-time failure surface so future loader-drop builders see the assertion before writing loader code; it is NOT enforcement of the downstream "no re-trim" contract half, which is godoc-cultural until the first loader drop lands. (per SKETCH §5 R3 reframing — C5/M16; §9.10 enforcement-reach acknowledgment — C13/M13)
  - **4.1.A8** — `mage checkPkg internal/core` from `next/` exits 0. Per-package coverage for `github.com/evanmschultz/hylla-next/internal/core` remains ≥70% (hard floor per SPEC §1.2.1 and CLAUDE.md). Target: ≥90% (trivially 100% on the new exported surface given the §5 test cases). `go vet` (inside the target) passes clean. (per SKETCH §8.11; §8.11 coverage gate)
  - **4.1.A9** — Drop-end cumulative `mage check` from `next/` exits 0 with the full rebuild tree state (post-4.1 + DROP_3-inherited). Covers `internal/core` per-package coverage gate (≥70%) and `cmd/hylla` testless-carve-out (unchanged; DROP_4 adds no CLI subcommand). Per WORKFLOW.md Phase 6 drop-end verification. (per SKETCH §8.13; §8 "drop-end" gate; DROP_3 §3.2.A8 precedent)
  - **4.1.A10** — DROP_4 adds **exactly 2 `.go` files** to `next/` relative to DROP_3's drop-end count (4 files). Post-DROP_4: `find next/ -type f -name '*.go'` returns exactly 6 files (`next/magefile.go`, `next/cmd/hylla/main.go`, `next/internal/core/artifact_ref.go`, `next/internal/core/artifact_ref_test.go`, `next/internal/core/enrichment_mode.go`, `next/internal/core/enrichment_mode_test.go`). Delta form: `(find next/ -type f -name '*.go' | wc -l)` at end of DROP_4 minus the same at the parent commit of DROP_4's first builder commit = exactly 2. Future drops use the same delta-sentinel pattern. (per SKETCH §8.14 R3 delta-sentinel — C15/M15(b); supersedes DROP_3's absolute-count §8.2 sentinel)
  - **4.1.A11** — Const-line-anchored regex (§8.2 R2 tightened form) returns exactly 3 matches: `grep -E '^\s*EnrichmentMode\w+\s+EnrichmentMode\s*=\s*"(structural_only|embeddings_only|full_enrichment)"\s*$' next/internal/core/enrichment_mode.go`. Anchoring prevents docstring evolution from inflating the count above 3. (per SKETCH §8.2 R2 — C2/M2; regex verified character-by-character in SKETCH_QA_PROOF_R2.md F3)
  - **4.1.A12** — Regression sentinel: `grep -E '^\s*EnrichmentMode\w+\s*=\s*"' next/internal/core/enrichment_mode.go` returns **zero** matches. This confirms no constant was accidentally declared as an untyped string (matching `EnrichmentModeX = "..."` without the `EnrichmentMode` type annotation between name and `=`). Catches regression to the current-tree untyped-constant pattern. (per SKETCH §8.5)
  - **4.1.A13** — Module isolation and scope fence: (a) `grep -r "github.com/evanmschultz/hylla[^-]" next/` returns zero matches (old-tree module not imported per SKETCH §8.8 + DROP_3 §8.1); (b) `grep -ri 'v2\|version 2\|next-gen\|successor' next/` after filtering through `.audit-allow.txt` returns zero matches (per SKETCH §8.9); (c) `find next/ -type f -name '*.go'` contains no files outside `next/internal/core/` that are new relative to DROP_3 — DROP_4 touches nothing in `cmd/hylla`, `magefile.go`, `go.mod`, or `next/bin/` (per SKETCH §2.7 scope fence). No `EmbeddingMode` constants are added in this drop (per SKETCH §2.1 + §9.6 — EmbeddingMode is a separate output-telemetry axis deferred to whichever later drop first materializes ingest outputs).
- **Verification:**
  - `mage checkPkg internal/core` from `next/` (per-droplet: 4.1.A8)
  - `mage check` from `next/` (drop-end: 4.1.A9)
- **Blocked by:** —

## Notes

### §9.11 DROP_3 lock-release

DROP_3 droplet 3.2.A1b explicitly forbade `EnrichmentMode` from `next/internal/core/` for the scope of DROP_3 (axis-based scope lock, not name-based — per DROP_3 R2 plan-QA falsification C25 / mitigation M25). DROP_4 is the legitimate release of that lock: SPEC §3.1.5 names `EnrichmentMode`'s home as `internal/core/ingest_modes.go`, and DROP_3's own SKETCH R2 anticipated exactly this deferred landing. The remaining DROP_3 §3.2.A1b forbiddances (`ArtifactKind`, `IngestMode`, `Logger`, `ArtifactRefStore`, storage/port/interface declarations) remain in effect — each lands in its own later SPEC-anchored drop. (per SKETCH §9.11 — C7/M7)

### Boundary-discipline contract (§9.10 R3)

Callers that receive a raw `string` from an untyped boundary MUST guarantee the value matches one of the three SPEC §3.1.5 strings exactly, then `IsValid()`-gate the cast, then promote the validated `EnrichmentMode` to downstream code. The exact-match mechanism is wire-format-specific: TOML parsers already strip surrounding whitespace; JSON / CLI flag / MCP param boundaries typically need `strings.TrimSpace` first. Once typed and validated, the value MUST NOT be re-cast to `string` for re-trim downstream. The §5 JSON silent-acceptance test (4.1.A7 last bullet) documents the parse-time failure surface in the test file; the "no re-trim downstream" half is godoc-cultural until the first loader drop lands. No centralized `Parse(s string) (EnrichmentMode, error)` is included in DROP_4 (per SKETCH §2.2 YAGNI deferral); each loader writes the two-line inline check until a later drop centralizes it. (per SKETCH §9.10 R3 — C1/M1a, C13/M13, C14/M14)

### YAGNI deferrals (per SKETCH §2)

- **`ParseEnrichmentMode(s string) (EnrichmentMode, error)`** (§2.2) — deferred to whichever drop first ingests user-provided strings. Nothing in `next/` consumes user strings yet.
- **`AllEnrichmentModes() []EnrichmentMode`** (§2.3) — deferred to whichever drop first needs enumeration for help text or TUI dropdowns.
- **`Validate() error`** (§2.4) — not needed; callers wrap `IsValid()` in two lines if they want an error. Named sentinel variable `ErrInvalidEnrichmentMode` similarly deferred (R1 proof N1 — sub-case of §2.4, non-blocking).
- **JSON/TOML marshaler hooks** (`MarshalText` / `UnmarshalText`, §2.5) — deferred to whichever config-loader drop first needs strict parse-time rejection. The adapter concern belongs with the loader, not in `internal/core`.
- **`EnrichmentModeZero = ""`** sentinel constant (§2.6) — not added; zero-value-is-invalid documented in godoc per §9.5.
- **`EmbeddingMode` constants** (§2.1, §9.6) — not in this drop; separate output-telemetry axis.
- **No changes to `cmd/hylla`, `magefile.go`, `go.mod`, `next/bin/`, or `internal/core/artifact_ref.go`** (§2.7).

### Granularity rationale

One droplet, well within the till-go atomic-droplet sizing (1–4 code blocks, ≤120 LOC production). Production estimate: ~35 LOC including godoc. Test estimate: ~50 LOC (table-driven, six case groups). Total: ~85 LOC across 2 files. DROP_4 is the cascade's first 1-droplet drop, validating the workflow's handling of minimal-scope drops. (per SKETCH §9.9; §2 LOC estimate)
