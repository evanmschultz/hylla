# DROP_3 — Rebuild scaffolding (SKETCH)

**Status:** draft 3 (R3 polish 2026-05-12), authored 2026-05-12 by orch
**R3 source:** sketch-QA Round 2 proof `pass-with-notes` (F16-F19) + falsification `pass-with-mitigations` (C11-C20). R3 lands the 4 load-bearing fixes (M11 sentinel baseline → content-based grep; M12 placeholder-test ban; M14+M15 allow-list at worktree root; M17 CLAUDE.md substrate for future-drop CLI test gate) + the prose polish bundle. No R3 sketch-QA round.
**R2 source:** sketch-QA proof Round 1 verdict `fail` (F4 axis-name mis-cite + F6 PLAN.md scope drift) + falsification Round 1 verdict `pass-with-mitigations` (10 counterexamples, biggest = C1+C2 same axis + C3 EnrichmentMode YAGNI + C4 goreleaser silent coupling). R2 locks: Option B shape (2 droplets, defer EnrichmentMode), `version_*` axis per SPEC §3.1.2 schema invariant, `"hylla CLI"` help stub per C6 attack on positioning preview.
**Audience:** dev (R3 polish landed) + the planner subagent that fills `PLAN.md` Phase 1
**Source contracts:** `SPEC.md` (DROP_2 closed 2026-05-11), specifically §1.1, §2.5, §3.1
**Branch context:** `polyglot-foundation/` worktree; rebuild root at `next/`; old tree at branch root is reference-only

---

## §1. Goal

Establish the rebuild's irreducible foundation inside `next/`. After DROP_3:

- `next/` is a working Go module that builds.
- `mage check` from `next/` passes green.
- `hylla` binary (the rebuild's CLI) compiles and returns a stub `--help`.
- SPEC §3.1.1 `ArtifactRef` exists as a concrete Go type with its `version_start` / `version_end` schema invariant per SPEC §3.1.2.

That is all. DROP_3 is the workflow shakedown — it must exercise Phase 1-7 of `WORKFLOW.md` end-to-end without producing so much output that the cascade machinery itself can't be verified working on this branch.

**R2 deferral.** `EnrichmentMode` (SPEC §3.1.5) was in draft 1 §5.2 / droplet 3.3. R2 defers it — it is unreachable in DROP_3's scope (no ingest pipeline, no enrichment, no storage). It lands in whichever later drop first needs it. See §9.2 / §9.6 lock notes.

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
- **§2.10 No release-tooling cutover.** The worktree-root `.goreleaser.yml:5` points `main: ./cmd/hylla` at the OLD tree on this branch. DROP_3 does NOT touch `.goreleaser.yml`. A future drop (release-flow cutover, scoped separately) repoints the goreleaser config to `next/cmd/hylla` once the rebuild has enough surface to release. Until then, any release commands run on `polyglot-foundation` build the old binary, which is acceptable because we are not releasing from this branch. §8.9 sentinel enforces the deferral.
- **§2.11 No `EnrichmentMode`.** Deferred per R2 reconciliation (was draft 1 §5.2 / droplet 3.3). Unreachable in DROP_3's scope; lands in whichever later drop first needs it.

Cumulative: DROP_3 contains module bootstrap + 1 small concrete type (`ArtifactRef` + its version-window). Net ~80-120 LOC including tests.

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
│       └── main.go         # stub: prints "hylla CLI" help text, exits 0
└── internal/
    └── core/
        ├── artifact_ref.go        # ArtifactRef + version-window types
        └── artifact_ref_test.go
```

Files: 3 production `.go` + 1 test `.go` + `go.mod` + `magefile.go`. (The earlier draft prose said "4 production + 1 test" — `go.mod` is not a Go source file; per §8.2 sentinel the count is "exactly 4 `.go` files.") No subdirectories beyond what is shown. No `Doc()` mage target. No README inside `internal/core/` (godoc on the package declaration suffices).

## §5. Core types in scope

### §5.1 `ArtifactRef` + version window (SPEC §3.1.1 + §3.1.2 + §3.1.13)

```go
package core

// ArtifactRef identifies an artifact (codebase, paper, mixed-content corpus)
// scoped to one branch. (ArtifactID, Branch) is the foundation key per SPEC
// §3.1.1; every other Hylla type that names an artifact composes through
// ArtifactRef.
type ArtifactRef struct {
    ArtifactID string
    Branch     string
}

// String returns the canonical "artifact_id@branch" form, omitting the @branch
// suffix when Branch is empty (matches current-tree core.ArtifactRef.String()
// behavior). The empty-branch form is used by callers that reference an
// artifact at the default-branch level.
func (r ArtifactRef) String() string { ... }

// Version bounds an artifact row's validity window using the version_start /
// version_end axis per SPEC §3.1.2 schema invariant. Forward-only ingest per
// SPEC §3.1.13 means the rebuild only writes monotonically-increasing Start
// values per (ArtifactID, Branch); time-travel reads (as_of_version) are
// retained per §3.1.2 + §3.7. End == OpenVersionEnd indicates the row is
// still open (not yet superseded by a later version).
type Version struct {
    Start int64
    End   int64
}

// OpenVersionEnd is the sentinel End value indicating a row is still open.
// Equals math.MaxInt64. Matches the const of the same name in current-tree
// internal/service/scope/filter.go on `main`.
const OpenVersionEnd = int64(^uint64(0) >> 1)
```

**Pre-emptive shape lock (R3 per sketch-QA proof F16 / falsification C16):** the planner picks `Version` as a separate struct (above), NOT bare `VersionStart` / `VersionEnd` fields on `ArtifactRef`. Rationale: SPEC §3.1.1 frames `ArtifactRef = (artifact_id, branch)` as the **two-field foundation key**; adding two more fields directly to `ArtifactRef` reshapes that key from (id, branch) to (id, branch, start, end), violating the SPEC's primary-key framing. A separate `Version` struct keeps `ArtifactRef` true to SPEC §3.1.1 and lets `Version` carry its own methods (`Open()`, `Contains(int64)`) cleanly.

The contract: `[Start, End]` interval over `int64`, `End == OpenVersionEnd` means "current row," forward-only writes per SPEC §3.1.13.

Test coverage (TDD-first):

- `ArtifactRef.String()` empty branch returns `"artifact_id"`.
- `ArtifactRef.String()` populated branch returns `"artifact_id@branch"`.
- `ArtifactRef.String()` empty ArtifactID — planner declares whether this is a valid input (returns `""`) or an invariant violation (panics / returns sentinel). Document the choice.
- Round-trip parse if planner decides to include a `Parse` function (worth considering — SPEC's ergonomic surface uses `artifact_id@branch` literal strings).
- `Version` open / closed / equality / `Contains(int64)` tests if the planner declares it as a struct.
- `OpenVersionEnd` equals `math.MaxInt64` (single sanity-check test).

### §5.2 _(removed in R2 — `EnrichmentMode` deferred per §2.11)_

## §6. Magefile target list (DROP_3 scope only)

Four targets, no more:

- **`build`** — `go build ./...` from `next/`. Produces a binary under `next/bin/hylla` (or similar — convention can match the old magefile if the planner wants).
- **`check`** — the default verification target. Runs `go test -race -coverprofile=cover.out -covermode=atomic ./...` + `go vet ./...`. Coverage threshold (70% floor per SPEC §1.2.1) is applied **per-package, only to packages that have test files** — packages with zero `*_test.go` files are excluded from the gate (per §9.5 lock). This is Go's standard granularity; per-file thresholds are not enforced. DROP_3 has tests in `internal/core` only; the gate applies there.
- **`checkPkg <pkg>`** — single-package version of `check`. Same coverage gate, scoped. Per project CLAUDE.md, build-QA on a droplet uses `mage checkPkg <pkg>` for fast iteration.
- **`fix`** — `gofumpt -w .` for the rebuild tree. The current tree's mage target uses gofumpt per project CLAUDE.md.

Explicitly excluded from DROP_3's magefile: `dev`, `inspect`, `install`, `integration`, `bootstrap`, `ui:*`, `dgraph:*`. Each arrives when its dependency does.

The magefile uses `github.com/magefile/mage` per the current-tree convention. Per CLAUDE.md no raw `go test`/`go build` outside mage; the `go test` invocation **inside** `mage check` is the canonical path.

## §7. Droplet decomposition

Two droplets, strict chain `3.1 → 3.2`. **Topological ordering**, not package-share serialization: droplet 3.1 creates the module (`go.mod`, `magefile.go`) that 3.2's `internal/core` package must compile inside. 3.2 cannot run `mage checkPkg internal/core` until 3.1 has landed the magefile + go.mod. CLAUDE.md's "Package-share serialization" rule (different rule) fires when two droplets write to the same Go package — that does NOT apply here (different packages) but the topological dep does. Either framing produces the same `blocked_by` edge.

### §7.1 Droplet 3.1 — module bootstrap

- **Paths:** `next/go.mod`, `next/magefile.go`, `next/cmd/hylla/main.go`
- **Packages:** `github.com/evanmschultz/hylla-next` (module root, no Go files), `.../cmd/hylla` (the stub)
- **Acceptance:**
  - `next/go.mod` declares module `github.com/evanmschultz/hylla-next` at the current Go toolchain version named by project CLAUDE.md (1.26+).
  - `next/magefile.go` declares `build`, `check`, `checkPkg`, `fix` targets per §6. `mage -l` from `next/` lists exactly these four.
  - `next/cmd/hylla/main.go` compiles. `hylla --help` (after `mage build`) prints `"hylla CLI"` (the locked stub per §9.4 R2) and exits 0. No flag parsing logic beyond `--help` / `-h`.
  - `mage check` from `next/` passes. With zero test files, the coverage gate is a no-op (gate applies per-package only to packages that have tests, per §9.5).
- **Blocked by:** —

### §7.2 Droplet 3.2 — `ArtifactRef` + version window

- **Paths:** `next/internal/core/artifact_ref.go`, `next/internal/core/artifact_ref_test.go`
- **Packages:** `github.com/evanmschultz/hylla-next/internal/core`
- **Acceptance:**
  - `ArtifactRef` struct exported per §5.1. Godoc on every exported declaration.
  - `String()` method renders canonical form. Empty `Branch` omits the `@branch` suffix.
  - Version-window type (struct `Version` OR bare `VersionStart` / `VersionEnd` fields per planner) exists with godoc citing SPEC §3.1.2 schema invariant + §3.1.13 forward-only invariant.
  - `OpenVersionEnd` sentinel exported.
  - Table-driven tests cover the trace cases named in §5.1.
  - `mage checkPkg internal/core` passes with package coverage ≥ 70% (90% target per SPEC §1.2.1).
- **Blocked by:** 3.1

## §8. Acceptance criteria + sentinel checks

Sketch-QA + build-QA can verify these mechanically:

- **§8.1 Module isolation.** `grep -r "github.com/evanmschultz/hylla[^-]" next/` returns zero matches (rebuild code never imports the old-tree module). The `[^-]` correctly rejects `hylla-next` itself.
- **§8.2 Tree shape.** `find next/ -type f -name '*.go'` returns exactly 4 files (3 production + 1 test) at end of DROP_3.
- **§8.3 Magefile target enumeration.** `mage -l` from `next/` returns exactly four targets (`build`, `check`, `checkPkg`, `fix`).
- **§8.4 No `v2` / successor framing in rebuild prose.** `grep -ri 'v2\|version 2\|next-gen\|successor' next/` returns zero matches against rebuild-authored content (rebuild Go files, godoc, READMEs). **Allow-list mechanism:** third-party version refs (e.g. `GoReleaser v2`, `golangci-lint v2`, `Dgraph v25`, `Bubble Tea v2.x`) are pre-known and listed in `.audit-allow.txt` **at the worktree root** (one literal substring per line, `#`-prefixed lines are comments, empty lines ignored). The sentinel filters out any matched line before counting remainder. Worktree-root location (not per-drop) so every drop's audit reads the same allow-list; future drops only edit the file when a NEW third-party version ref crops up. Mirrors the closeout audit pattern surfaced in `REFINEMENTS.md` DROP_2 entry 5.
- **§8.5 Help stub literal.** `next/bin/hylla --help` prints `"hylla CLI"` on stdout (locked per §9.4 R2) and exits 0. The bare identifier is checked literally; a positioning string like `"hylla — graph-driven development primitives"` (the rejected draft 1 stub) would fail this sentinel.
- **§8.6 Coverage floor (per-package, tests-having-only).** `mage check` from `next/` reports ≥ 70% coverage on every package that has at least one `*_test.go` file. Packages with zero test files are excluded from the gate (per §9.5). DROP_3 enforces this against `internal/core` only.
- **§8.7 No raw `go` commands outside mage.** All verification routes through mage targets. The `go test` invocation **inside** `mage check`'s implementation does not count — that is the canonical path.
- **§8.8 Forward-only invariant referenced.** The version-window type's godoc cites SPEC §3.1.13 — the rebuild does not need to ENFORCE forward-only in DROP_3 (no storage yet), but the contract should reference the invariant so later drops can build against it. Sentinel: `grep -E "SPEC §3\.1\.13" next/internal/core/artifact_ref.go` returns ≥ 1 match.
- **§8.9 Release-tooling deferral.** Worktree-root `.goreleaser.yml` is unchanged from `main` at end of DROP_3. The `main:` field still points at the old tree's `./cmd/hylla` (which is correct for `main`-branch releases). DROP_3 explicitly does not repoint goreleaser to `next/cmd/hylla` (per §2.10 boundary invariant). **Content-based sentinel** (R3 per F18 / C11): `grep -E '^\s*main:\s*\./cmd/hylla' .goreleaser.yml` returns exactly 1 match. Durable across multi-commit drops; doesn't rely on a fragile `polyglot-foundation^` baseline ref that breaks when DROP_3 lands ≥2 commits.

## §9. Locked decisions — Round 2 (2026-05-12)

Round 1 locks landed on a wrong SPEC reading (§9.2 cited a non-existent §2.4 modern axis). Round 2 reconciles against SPEC §3.1.2's actual schema invariant.

- **§9.1 Module path** — LOCKED R1, unchanged: `github.com/evanmschultz/hylla-next`. Distinct identity matches the distinct Hylla artifact; subdir form has tooling friction with `go install` and module-path-equals-repo-path assumptions.
- **§9.2 Version-window axis** — REVERTED R2 + SHAPE-LOCKED R3: `version_start / version_end` axis per SPEC §3.1.2 **schema invariant**. The Round 1 lock on `snapshot_*` cited a "SPEC §2.4 modern axis" that does not exist (§2.4 is about `internal/ports/*` interfaces). **R3 shape lock per §5.1 pre-emption (F16 / C16):** `Version` is a SEPARATE struct, NOT bare `VersionStart` / `VersionEnd` fields on `ArtifactRef` — adding fields to `ArtifactRef` would reshape SPEC §3.1.1's `(artifact_id, branch)` two-field foundation key. `OpenVersionEnd = int64(^uint64(0) >> 1)` is the open-row sentinel. Matches the const of the same name in `internal/service/scope/filter.go` on `main`.
- **§9.3 `ArtifactRef.String()` empty branch** — LOCKED R1, unchanged: omit `@branch` entirely. Matches current tree behavior.
- **§9.4 Help stub content** — RE-LOCKED R2: `"hylla CLI"` bare identifier. Round 1's `"hylla — graph-driven development primitives"` previewed SPEC §1's mission line as positioning (falsification C6 attack). The bare identifier ships nothing beyond the binary name + the "this is a CLI" disambiguation.
- **§9.5 Coverage check scope** — LOCKED R1, clarified R2: ≥70% per-package on every package that has at least one `*_test.go` file; testless packages skipped from the gate (Go's standard granularity, not per-file). DROP_3 enforces against `internal/core` only.
- **§9.6 `EnrichmentMode` deferral** — NEW R2: `EnrichmentMode` (was draft 1 §5.2 / droplet 3.3) is unreachable in DROP_3's scope (falsification C3 attack — no ingest pipeline, no enrichment, no storage). Deferred to whichever later drop first needs it. Per §2.11. Likely landing drop per SPEC §10.10 phasing: alongside the structural-ingest / enrichment pipeline drops (post-storage).
- **§9.7 Goreleaser deferral** — NEW R2: `.goreleaser.yml` is NOT modified in DROP_3 (falsification C4 attack on silent release-tooling coupling). Per §2.10. A future release-flow cutover drop repoints `main:` to `next/cmd/hylla`. **Phase-order assumption (R3 per C18):** the rebuild does not release from `polyglot-foundation` until that cutover drop lands. This is intentional — releases continue from `main` until the rebuild is feature-complete enough to take over.
- **§9.8 Future-drop CLI-test gate** — NEW R2, substrate added R3: §9.5's testless carve-out applies ONLY in DROP_3 for `cmd/hylla` (stub). Future drops that add real CLI subcommands to `next/cmd/` MUST add per-subcommand tests; the carve-out is not a permanent escape hatch (falsification C10 mitigation). **Substrate (R3 per M17):** the rule is now codified in worktree `CLAUDE.md` § "Go Development Rules — Tests" → "CLI-subcommand test gate (polyglot-foundation branch)". Future drops' build-QA falsification verifies `next/cmd/hylla/<subcommand>_test.go` exists with ≥1 `TestX` function before clearing.
- **§9.9 No placeholder test files** — NEW R3 (per M12 / C12 attack on placeholder-test-pattern circumventing the coverage gate): a `*_test.go` file must contain at least one `TestX` function. Empty / skeleton test files are banned. Substrate: worktree `CLAUDE.md` § "Go Development Rules — Tests" → "No placeholder test files."
- **§9.10 Audit allow-list location** — NEW R3 (per M14 + M15 / C14 + C15 attacks): `.audit-allow.txt` lives at **worktree root**, not drop-dir root. Worktree-root location prevents drift across drops — every drop's sentinel reads the same file. The file was created in R3 with initial entries (GoReleaser v2, golangci-lint v2, Dgraph v25, Bubble Tea v2.x, dgraph/standalone:v25, tree-sitter v0.20/v0.21).

## §10. What sketch-QA should attack

When the sketch-QA pair fires (proof + falsification), useful attack vectors:

- **Module shape**: does separate `next/go.mod` create cross-module test problems if a later drop wants integration tests that touch both old + new? (Answer: no, because the rebuild never depends on old code per SPEC §1.1.10. If anything wants to read old code for evidence, that's a Hylla query, not a Go import.)
- **Versioned-window shape**: am I baking in a wrong axis name (`snapshot_*` vs `version_*`) too early? (See §9.2 — explicit dev decision needed.)
- **Help stub**: does this drop preview MCP / CLI surface it shouldn't? (Should not — help stub is content-neutral.)
- **Coverage floor on `cmd/hylla`**: is the testless-cmd carve-out a hidden license to skip tests later? (Mitigation: §9.5 carves it out only for `cmd/hylla` in DROP_3; future drops that add real CLI subcommands need real tests.)
- **DROP_3 scope creep**: is anything in §5 / §6 actually a hidden dependency of something I excluded in §2? (Should not — §5 types are pure value types; §6 magefile uses only stdlib + mage.)

## §11. Acceptance for sketch-QA close

Sketch is `done` when:

1. Dev signs off on §9 locked decisions (R2 done 2026-05-12).
2. Sketch-QA proof + falsification rounds close with no unmitigated counterexamples. Round 1 closed `fail` + `pass-with-mitigations`; R2 of SKETCH.md (this draft) addresses every blocking finding; Round 2 of sketch-QA will produce `SKETCH_QA_PROOF_R2.md` + `SKETCH_QA_FALSIFICATION_R2.md` per WORKFLOW.md round-suffix discipline.
3. `SKETCH.md` final answers to §9 are folded into §3-§7 (R2 done).
4. The planner agent can read `SKETCH.md` and produce a `PLAN.md` Planner section that fills in droplet rows for 3.1 / 3.2 with no ambiguity.
