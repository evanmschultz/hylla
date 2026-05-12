# DROP_3 — Rebuild scaffolding (SKETCH)

**Status:** draft 1, authored 2026-05-12 by orch
**Audience:** dev (for sketch-QA approval) + the planner subagent that fills `PLAN.md` Phase 1
**Source contracts:** `SPEC.md` (DROP_2 closed 2026-05-11), specifically §1.1, §2.5, §3.1
**Branch context:** `polyglot-foundation/` worktree; rebuild root at `next/`; old tree at branch root is reference-only

---

## §1. Goal

Establish the rebuild's irreducible foundation inside `next/`. After DROP_3:

- `next/` is a working Go module that builds.
- `mage check` from `next/` passes green.
- `hylla` binary (the rebuild's CLI) compiles and returns a stub `--help`.
- SPEC §3.1.1 `ArtifactRef` exists as a concrete Go type with its version-window contract (`version_start` / `version_end` per §3.1.2).
- SPEC §3.1.5 `EnrichmentMode` enum exists with its three constants (`structural_only` / `embeddings_only` / `full_enrichment`).

That is all. DROP_3 is the workflow shakedown — it must exercise Phase 1-7 of `WORKFLOW.md` end-to-end without producing so much output that the cascade machinery itself can't be verified working on this branch.

## §2. Boundary invariants — what DROP_3 deliberately does NOT do

Each excluded item is its own scoped later drop. The point of naming them here is to make falsification-QA's "why not include X" attacks resolve cleanly.

- **§2.1 No `StoragePort`** (SPEC §2.5 names a 38-method port; scaffolding all 38 methods + their godoc is a drop unto itself).
- **§2.2 No `Logger`** (10 methods + Charm-log integration; its own drop).
- **§2.3 No DGraph adapter** (testcontainers-go integration, schema setup, error wrapping — multi-day work).
- **§2.4 No ingest pipeline, parser, LSP, enrichment, embeddings, git-diff** — every adapter is its own drop.
- **§2.5 No MCP server, no CLI subcommands beyond the help stub, no TUI.**
- **§2.6 No tree-sitter integration** (SPEC §1.1.2 names polyglot-from-day-one as an invariant of the *target architecture*; the rebuild reaches it drop-by-drop, and the parser drop is later than DROP_3).
- **§2.7 No magefile targets beyond `build` / `check` / `fix`.** No `dev`, no `integration`, no `dgraph:*`, no `ui:*`. Those are integration surfaces that arrive when their dependencies do.
- **§2.8 No `Config` / `GraphConfig`** (SPEC §3.1.6 — graph-registry pattern is its own drop alongside config loading).
- **§2.9 No `ArtifactUpdatePolicy` / `ArtifactUpdateMode*` / `ArtifactUpdateSelectorKind*`** (SPEC §3.1.12 — separate drop alongside the update policy CLI surface).

Cumulative: DROP_3 contains module bootstrap + 2 small concrete types. Net ~120-180 LOC including tests.

## §3. Module shape — separate `next/go.mod`

**Recommendation:** separate module rooted at `next/`. Module path `github.com/evanmschultz/hylla-next`.

**Rationale:**

- **Explicit isolation.** Falsifies SPEC §1.1.10 with a structural guard: rebuild code physically cannot import old-tree code because they live in different modules. No accidental coupling possible.
- **Distinct import paths.** Rebuild packages are `github.com/evanmschultz/hylla-next/internal/core` etc. Old-tree packages remain `github.com/evanmschultz/hylla/internal/core`. Subagent queries land cleanly on one or the other.
- **Independent verification.** `mage check` from `next/` only verifies the rebuild. Old-tree mage check is irrelevant on this branch and would create false failures if the two shared a module.
- **Matches the Hylla artifact split.** `hylla-next@polyglot-foundation` (rebuild) and `hylla@main` (reference) are already different Hylla artifacts. Different go modules makes the module/artifact split parallel.

**Counterposition considered + rejected:** single root `go.mod` covering both `cmd/`/`internal/` and `next/cmd/`/`next/internal/`. Rejected because (a) the old-tree `go.mod` references DGraph + testcontainers + 30+ deps the rebuild may not want carry-forward, (b) running `mage check` from root would compile old-tree code on every rebuild verification, (c) it tempts accidental imports across the boundary.

## §4. Tree shape

```
next/
├── go.mod
├── magefile.go
├── cmd/
│   └── hylla/
│       └── main.go         # stub: prints help text, exits 0
└── internal/
    └── core/
        ├── artifact_ref.go        # ArtifactRef + version-window types
        ├── artifact_ref_test.go
        ├── enrichment_mode.go     # EnrichmentMode enum + constants
        └── enrichment_mode_test.go
```

Files: 6 production + 2 test. No subdirectories beyond what is shown. No `Doc()` mage target. No README inside `internal/core/` (godoc on the package declaration suffices).

## §5. Core types in scope

### §5.1 `ArtifactRef` + `Snapshot` window (SPEC §3.1.1 + §3.1.2 + §3.1.13)

```go
package core

// ArtifactRef identifies an artifact (codebase, paper, mixed-content corpus)
// scoped to one branch. (ArtifactID, Branch) is the foundation key; every
// other Hylla type that names an artifact composes through ArtifactRef.
type ArtifactRef struct {
    ArtifactID string
    Branch     string
}

// String returns the canonical "artifact_id@branch" form, omitting the @branch
// suffix when Branch is empty (matches current-tree core.ArtifactRef.String()
// behavior). The empty-branch form is used by callers that reference an
// artifact at the default-branch level.
func (r ArtifactRef) String() string { ... }

// Snapshot bounds an artifact row's validity window using the snapshot_start
// / snapshot_end axis per SPEC §2.4 modern axis. The rebuild commits to this
// axis from day one; the legacy version_start / version_end fallback per
// SPEC §3.1.2 is NOT carried forward (forward-only ingest per §3.1.13 means
// the rebuild never reads pre-snapshot_* data).
type Snapshot struct {
    Start int64
    End   int64
}

// OpenSnapshotEnd is the sentinel End value indicating a row is still open
// (not yet superseded by a later snapshot). Equals math.MaxInt64.
const OpenSnapshotEnd = int64(^uint64(0) >> 1)
```

Exact final shape is the planner's call (`Snapshot` as a struct vs `SnapshotStart` / `SnapshotEnd` as bare `int64` fields on `ArtifactRef` are both viable). The contract is: a snapshot is a `[Start, End]` interval over `int64`, `End == OpenSnapshotEnd` means "current," and the rebuild never writes `version_*` legacy columns.

Test coverage (TDD-first):

- `ArtifactRef.String()` empty branch returns `"artifact_id"`.
- `ArtifactRef.String()` populated branch returns `"artifact_id@branch"`.
- Round-trip parse if planner decides to include a `Parse` function (worth considering — SPEC's ergonomic surface uses `artifact_id@branch` literal strings).
- `Snapshot` open / closed / equality / ordering tests if the planner declares it as a struct rather than bare fields.
- `OpenSnapshotEnd` equals `math.MaxInt64` (single sanity-check test).

### §5.2 `EnrichmentMode` (SPEC §3.1.5)

```go
package core

// EnrichmentMode selects how much enrichment runs after structural ingest.
// Per SPEC §3.1.5 the rebuild keeps the same three-axis model the current
// tree uses (per internal/core/ingest_modes.go on main).
type EnrichmentMode string

const (
    EnrichmentModeStructuralOnly EnrichmentMode = "structural_only"
    EnrichmentModeEmbeddingsOnly EnrichmentMode = "embeddings_only"
    EnrichmentModeFullEnrichment EnrichmentMode = "full_enrichment"
)

// Valid returns true when m is one of the three documented modes.
func (m EnrichmentMode) Valid() bool { ... }
```

Test coverage:

- `Valid()` returns true for each documented constant.
- `Valid()` returns false for the empty string + an arbitrary unknown value.

## §6. Magefile target list (DROP_3 scope only)

Three targets, no more:

- **`build`** — `go build ./...` from `next/`. Produces a binary under `next/bin/hylla` (or similar — convention can match the old magefile if the planner wants).
- **`check`** — the default verification target. Runs `go test -race ./...` + `go vet ./...` + a coverage threshold check (70% floor per SPEC §1.2.1). Coverage threshold is enforced even though `internal/core` is the only package with tests in DROP_3.
- **`fix`** — `gofumpt -w .` for the rebuild tree. The current tree's mage target uses gofumpt per project CLAUDE.md.

Explicitly excluded from DROP_3's magefile: `dev`, `inspect`, `install`, `integration`, `checkPkg`, `bootstrap`, `ui:*`, `dgraph:*`. Each arrives when its dependency does.

The magefile uses `github.com/magefile/mage` per the current-tree convention. Per CLAUDE.md no raw `go test`/`go build` outside mage.

## §7. Droplet decomposition

Three droplets, strict chain `3.1 → 3.2 → 3.3`. Same Go module, so serialized per project CLAUDE.md "Package-share serialization" rule.

### §7.1 Droplet 3.1 — module bootstrap

- **Paths:** `next/go.mod`, `next/magefile.go`, `next/cmd/hylla/main.go`
- **Packages:** `github.com/evanmschultz/hylla-next` (module root, no Go files), `.../cmd/hylla` (the stub)
- **Acceptance:**
  - `next/go.mod` declares module `github.com/evanmschultz/hylla-next` at the current Go toolchain version named by project CLAUDE.md (1.26+).
  - `next/magefile.go` declares `build`, `check`, `fix` targets per §6. `mage -l` from `next/` lists exactly these three.
  - `next/cmd/hylla/main.go` compiles. `hylla --help` (after `mage build`) returns a non-empty help string and exits 0. No flag parsing logic beyond `--help` / `-h`.
  - `mage check` from `next/` passes with no test files yet (vet + race-test target must accept the zero-test case cleanly, OR the magefile gates on coverage only when tests exist).
- **Blocked by:** —

### §7.2 Droplet 3.2 — `ArtifactRef` + `Snapshot` window

- **Paths:** `next/internal/core/artifact_ref.go`, `next/internal/core/artifact_ref_test.go`
- **Packages:** `github.com/evanmschultz/hylla-next/internal/core`
- **Acceptance:**
  - `ArtifactRef` struct exported per §5.1. Godoc on every exported declaration.
  - `String()` method renders canonical form. Empty `Branch` omits the `@branch` suffix.
  - `Snapshot` window type (struct or bare fields per planner) exists with godoc citing SPEC §2.4 modern axis + §3.1.13 forward-only invariant.
  - `OpenSnapshotEnd` sentinel exported.
  - Table-driven tests cover the trace cases named in §5.1.
  - `mage check` passes with coverage ≥ 90% on this file (90% target for service-grade types per SPEC §1.2.1).
- **Blocked by:** 3.1

### §7.3 Droplet 3.3 — `EnrichmentMode` enum

- **Paths:** `next/internal/core/enrichment_mode.go`, `next/internal/core/enrichment_mode_test.go`
- **Packages:** `github.com/evanmschultz/hylla-next/internal/core` (same package as 3.2)
- **Acceptance:**
  - `EnrichmentMode` typedef + three constants per §5.2. Godoc on each.
  - `Valid()` method per §5.2.
  - Table-driven tests cover the three valid modes + at least two invalid (empty + arbitrary).
  - `mage check` passes with coverage ≥ 90% on this file.
- **Blocked by:** 3.2

## §8. Acceptance criteria + sentinel checks

Sketch-QA + build-QA can verify these mechanically:

- **§8.1 Module isolation.** `grep -r "github.com/evanmschultz/hylla[^-]" next/` returns zero matches (rebuild code never imports the old-tree module).
- **§8.2 Tree shape.** `find next/ -type f -name '*.go'` returns exactly the 6 files named in §4 (4 production + 2 test) at end of DROP_3.
- **§8.3 Magefile target enumeration.** `mage -l` from `next/` returns exactly three targets.
- **§8.4 No `v2` / successor framing.** `grep -ri 'v2\|version 2\|next-gen\|successor' next/` returns zero matches (allow-list third-party version refs if they crop up).
- **§8.5 Help stub.** `next/bin/hylla --help` returns a non-empty string + exits 0.
- **§8.6 Coverage floor.** `mage check` from `next/` reports ≥ 70% coverage on every package with tests (per SPEC §1.2.1).
- **§8.7 No raw `go` commands.** All verification routes through `mage`. Per project CLAUDE.md.
- **§8.8 Forward-only invariant readiness.** The version-window type's godoc names SPEC §3.1.13 — the rebuild does not need to ENFORCE forward-only in DROP_3 (no storage yet), but the contract should reference the invariant so later drops can build against it.

## §9. Open questions — DECIDED 2026-05-12 by dev

All five locked. Recorded here for audit + because the planner reads SKETCH.md and needs the explicit ground.

- **§9.1 Module path** — DECIDED: `github.com/evanmschultz/hylla-next`. Distinct identity matches the distinct Hylla artifact; subdir form has tooling friction with `go install` and module-path-equals-repo-path assumptions.
- **§9.2 Snapshot window** — DECIDED: `snapshot_*` axis from day one (SPEC §2.4 modern). Rebuild does not carry the `version_*` legacy fallback. `Snapshot{Start, End int64}` struct OR bare `SnapshotStart` / `SnapshotEnd` fields on `ArtifactRef` both acceptable — planner picks the exact shape during Phase 1. `OpenSnapshotEnd = int64(^uint64(0) >> 1)` is the open-row sentinel.
- **§9.3 `ArtifactRef.String()` empty branch** — DECIDED: omit `@branch` entirely. Matches current tree behavior.
- **§9.4 Help stub content** — DECIDED: `"hylla — graph-driven development primitives"` one-liner. No SPEC mission paragraph, no placeholder.
- **§9.5 Coverage check scope** — DECIDED: ≥70% on every package that has tests; testless packages (e.g. `cmd/hylla` in DROP_3) skipped. Later drops that add real CLI subcommands bring real tests.

## §10. What sketch-QA should attack

When the sketch-QA pair fires (proof + falsification), useful attack vectors:

- **Module shape**: does separate `next/go.mod` create cross-module test problems if a later drop wants integration tests that touch both old + new? (Answer: no, because the rebuild never depends on old code per SPEC §1.1.10. If anything wants to read old code for evidence, that's a Hylla query, not a Go import.)
- **Versioned-window shape**: am I baking in a wrong axis name (`snapshot_*` vs `version_*`) too early? (See §9.2 — explicit dev decision needed.)
- **Help stub**: does this drop preview MCP / CLI surface it shouldn't? (Should not — help stub is content-neutral.)
- **Coverage floor on `cmd/hylla`**: is the testless-cmd carve-out a hidden license to skip tests later? (Mitigation: §9.5 carves it out only for `cmd/hylla` in DROP_3; future drops that add real CLI subcommands need real tests.)
- **DROP_3 scope creep**: is anything in §5 / §6 actually a hidden dependency of something I excluded in §2? (Should not — §5 types are pure value types; §6 magefile uses only stdlib + mage.)

## §11. Acceptance for sketch-QA close

Sketch is `done` when:

1. Dev signs off on §9 open questions.
2. Sketch-QA proof + falsification rounds close with no unmitigated counterexamples.
3. `SKETCH.md` final answers to §9 are folded into §3-§7 (or referenced from §9 with "decided: …").
4. The planner agent can read `SKETCH.md` and produce a `PLAN.md` Planner section that fills in droplet rows for 3.1 / 3.2 / 3.3 with no ambiguity.
