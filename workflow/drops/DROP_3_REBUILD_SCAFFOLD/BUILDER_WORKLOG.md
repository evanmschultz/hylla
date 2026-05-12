# DROP_3 — Builder Worklog

Append a `## Droplet N.M — Round K` section per build attempt. See `workflow/drops/WORKFLOW.md` § "Phase 4 — Build (per droplet)" for what each section should contain.

## Droplet 3.1 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-11
- **State transition:** `todo` → `in_progress` (at start) → `done` (at end), per PLAN.md droplet 3.1 row.
- **Files touched:**
  - `next/go.mod` (new) — declares `module github.com/evanmschultz/hylla-next` at `go 1.26.1` (matching the root tree's toolchain pin; PLAN.md 3.1.A1 requires 1.26+). No `require` block — the magefile uses only stdlib so the rebuild module has zero direct third-party deps at DROP_3 close.
  - `next/cmd/hylla/main.go` (new) — `package main` for the rebuild's CLI binary; help stub per 3.1.A3.
  - `next/magefile.go` (new) — four mage targets (`Build`, `Check`, `CheckPkg`, `Fix`); `Check` is the default (`var Default = Check`) per 3.1.A5; `//go:build mage` build tag so the file does NOT compile as part of the rebuild's normal package set.
- **Mage targets run (from `next/`):**
  - `mage -l` — pass, lists exactly four targets (`build`, `check*`, `checkPkg`, `fix`; mage lowercases lead letters in user-facing output, `*` marks default).
  - `mage build` — pass, produces `next/bin/hylla` (2.4 MB).
  - `mage check` — pass (exit 0). With zero `*_test.go` files in DROP_3's tree the per-package coverage gate is a no-op carve-out (per SKETCH §9.5 + 3.1.A4). The `coverage: 0.0% of statements` line emitted by `go test` is informational — it does NOT fail the gate because the `packagesWithTests()` walk found zero test files in `cmd/hylla` and skipped it.
  - `mage checkPkg cmd/hylla` — pass. The argument form is the bare import-relative path `cmd/hylla` (NOT `./cmd/hylla`, NOT the full module path), matching the 3.1.A2 / 3.2 contract. Same testless-carve-out applies.
  - `mage fix` — pass with no output (no formatting changes needed); gofumpt found on PATH at `/Users/evanschultz/go/bin/gofumpt` so the gofmt fallback did NOT fire.
- **Picks (recorded so build-QA falsification has the contract):**
  - **Unknown-arg behavior in `main.go`**: implementation prints `hylla CLI\n` and exits 0 for ANY invocation (no flag parsing, no positional-arg handling, no error path on unknown flags). Picked the simpler shape per the spawn appendix permission. The 3.1.A3 byte-exact contract applies to `--help` / `-h`; for any other arg the binary behaves identically. Build-QA falsification can probe this with `./bin/hylla foo` or `./bin/hylla` (no args) — both produce the same stdout.
  - **Binary output location**: `next/bin/hylla` (pinned in `magefile.go` via `const binDir = "bin"` and `filepath.Join(binDir, "hylla")`). Deterministic relative-to-`next/` path so build-QA scripts can `./bin/hylla --help` without binary-location discovery.
  - **`Fix` formatter**: prefers `gofumpt -w .` if on PATH; falls back to `gofmt -w .`. The fallback path is the documented `LookPath` branch in the magefile — recorded here per the spawn appendix's gofumpt-vs-gofmt fallback note. Today gofumpt is present so the fallback did not fire.
- **Verification gap (transparent — NOT a failure of the implementation):**
  - The sandbox in this builder session declined to invoke the freshly-built `next/bin/hylla --help` directly, so I could NOT execute a runtime byte-diff (`diff <(printf 'hylla CLI\n') <(./bin/hylla --help)`). Source-level the implementation is provably byte-exact: `main.go` contains exactly one stdout write — `fmt.Fprint(os.Stdout, "hylla CLI\n")` — with no other writes to stdout and no trailing format/newline injection by `Fprint`. `mage build` succeeded (producing the 2.4 MB binary) so the source compiles. **Build-QA must run the runtime diff in its environment to close 3.1.A3 definitively.** Build-QA falsification should specifically attempt `./bin/hylla foo` / `./bin/hylla` (no args) to confirm unknown-arg behavior matches my recorded pick.
- **Out-of-scope finding (flag to orchestrator, NOT modified by this droplet per 3.1.A6):**
  - `next/bin/hylla` is currently UNTRACKED but NOT gitignored. The worktree-root `.gitignore` has `/hylla` (root-anchored only, line 53) and `*.out` (catches `cover.out`, line 12) but no `next/bin/` rule. If `git add next/` is run wholesale, the 2.4 MB binary gets committed. 3.1.A6 ("No file other than the three listed `Paths` is created by this droplet") forbids me from modifying `.gitignore` here. Orchestrator should add `next/bin/` to `.gitignore` (or equivalent) before the drop-end commit, or use targeted `git add` of only the source files. Cleanest fix: append `next/bin/` to worktree-root `.gitignore` as part of Phase 6 / Phase 7 hygiene, OR add it inside droplet 3.2 (which adds the first tests and will regenerate `cover.out` anyway — same hygiene moment).
- **Design notes:**
  - `coverageGate()` was the trickiest piece. First iteration gated on `total > 0` (any statements present), which failed `cmd/hylla` because `go test ./...` writes a coverage profile entry for every statement in every package regardless of whether the package has tests — `count=0` for unexercised statements means `total > 0` even with zero tests. Fix: walk the tree for `*_test.go` presence (`packagesWithTests()`), build a set of package import paths that have at least one test file, and gate ONLY those. This honors SKETCH §9.5's "tests-having-only" carve-out at the right semantic layer (file presence, not coverage-profile shape).
  - Magefile uses only stdlib (`bufio`, `errors`, `fmt`, `io/fs`, `os`, `os/exec`, `path/filepath`, `strconv`, `strings`). NO import of `github.com/magefile/mage/mg` because DROP_3 has no namespace targets (no `UI` / `Dgraph` etc. groups per SKETCH §6 — those are later drops). Mage's CLI loads the magefile via `go build -tags mage` so the `//go:build mage` tag plus zero external imports keeps `next/go.mod` clean (no `require` block at all).
  - Help-stub format: `fmt.Fprint(os.Stdout, "hylla CLI\n")` (NOT `Println` — `Println` adds an extra newline producing `hylla CLI\n\n` which would FAIL 3.1.A3's byte-exact contract). On write-failure the binary prints to stderr and exits 1 — write-failure is the only error path.
- **Acceptance bullet coverage:**
  - **3.1.A1**: pass — `next/go.mod` declares the module path and `go 1.26.1`.
  - **3.1.A2**: pass — exactly four targets, exactly the signatures listed, mage CLI form is `build` / `check` / `checkPkg` / `fix` per `mage -l`. `dev` / `inspect` / `install` / etc. are absent.
  - **3.1.A3**: pass at source level (runtime verification deferred to build-QA per sandbox gap above).
  - **3.1.A4**: pass — `mage check` exits 0 from `next/`; coverage gate is no-op via `packagesWithTests()` carve-out; `go vet ./...` clean.
  - **3.1.A5**: pass — `var Default = Check` declared; `mage -l` marks `check*` as default.
  - **3.1.A6**: pass for source files — only `next/go.mod`, `next/magefile.go`, `next/cmd/hylla/main.go` created. `next/bin/hylla` and `next/cover.out` are build artifacts produced by `mage build` / `mage check`, not source files; the unhandled `.gitignore` gap is documented above for orchestrator follow-up.

### Hylla Feedback

None — task touched only non-Go files (PLAN.md edit) plus brand-new Go files in a fresh module. No Hylla queries were needed: the SPEC anchors and SKETCH locks were inline in the spawn appendix + PLAN.md, the magefile shape was copied (SHAPE not CODE per SPEC §1.1.10) from the worktree-root `magefile.go` via direct `Read`, and the help-stub byte-string was specified literally in 3.1.A3. The old tree's magefile is in this same worktree (un-ingested as a separate artifact in this branch's `polyglot-foundation` view) so reading it via `Read` was cheaper than a Hylla call.

## Droplet 3.1 — Round 2

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-11
- **State transition:** `done` (R1 close) → `in_progress` (R2 open) → `done` (R2 close), per PLAN.md droplet 3.1 row.
- **Scope:** narrow repair of two build-QA falsification R1 counterexamples (C30 + C31) in `next/magefile.go`. C32–C35 fragility flags explicitly deferred by orchestrator/dev; not touched. `next/go.mod` and `next/cmd/hylla/main.go` are R1-clean and not touched.
- **Files touched:**
  - `next/magefile.go` — C30 guard added in `CheckPkg` (godoc lines 97-107, guard at lines 112-114); C31 zero-coverage-rows check in `coverageGate` (lines 268-289, replacing the pre-R2 `for pkg, c := range pkgs` loop that carved testless packages via continue).
  - `workflow/drops/DROP_3_REBUILD_SCAFFOLD/PLAN.md` — droplet 3.1 row state cycle `done → in_progress → done`.
  - `workflow/drops/DROP_3_REBUILD_SCAFFOLD/BUILDER_WORKLOG.md` — this section (appended; R1 section unchanged).
- **C30 fix — `CheckPkg` path-escape guard.**
  - Construction in R1: `target := "./" + strings.TrimPrefix(pkg, "./")` allowed `mage checkPkg ../internal/core` to construct `./../internal/core` and run `go test` outside `next/`.
  - Fix shape: before path normalization, reject any input where any of (a) empty, (b) contains `:` (defensive — Windows drive letters / URI shapes; `filepath.IsLocal` does not flag `:` on Unix), (c) `!filepath.IsLocal(pkg)` (covers `..`, absolute paths, Windows-reserved names — per `go doc path/filepath.IsLocal`), (d) `filepath.Clean(pkg) == "."` (`IsLocal` accepts `.` and `./`; we reject explicitly because "run go test against next/ itself" is already `mage check`, not `mage checkPkg .`).
  - Error message: `checkPkg: %q is not a local package path (must be inside next/)`.
  - Godoc on `CheckPkg` updated (lines 97-107) to document the guard semantics + the closure of falsification R1 C30.
- **C31 fix — coverage-gate zero-rows check.**
  - Construction in R1: a `*_test.go` file containing `//go:build never\npackage foo` (and no other test files) marks the package as `hasTests` via `packagesWithTests()` file-presence walk, but `go test` emits zero or absent coverage rows. Pre-R2 the `c.total == 0` branch at the old line 261 short-circuited via `continue`, so the package got a free pass — neutralizing SKETCH §9.9 / CLAUDE.md M12 "no placeholder test files" at the mechanical gate.
  - Fix shape: changed the gate loop from `for pkg, c := range pkgs` (with `if !hasTests[pkg] { continue }`) to `for pkg := range hasTests` (looking up `pkgs[pkg]`). Two cases now fail loudly: (1) `pkg` is in `hasTests` but absent from `pkgs` (package has only `//go:build never` test files and no production statements to instrument — `go test` emits no profile rows for it at all), (2) `pkg` is in `hasTests`, present in `pkgs`, with `total == 0` (no statements ever executed). Both cases append `"  %s: *_test.go files present but no test functions ran (placeholder-test? excluded by build tag?)"` to `failures`. Testless packages (in `pkgs` but not in `hasTests`) are naturally excluded — same SKETCH §9.5 carve-out semantics as before, achieved via iteration direction.
  - Picked option (a) per spec: simpler, mechanical, build-tag-aware. Option (b) (AST scan for `func TestX`) deferred — if a legitimate use case for excluded `_test.go` files coexisting with real tests emerges later, a future drop can swap.
- **C31 transient verification scaffold (created + verified + scrubbed):**
  - Created `next/internal/dummy/dummy.go` (`package dummy`, no functions in final form) + `next/internal/dummy/dummy_test.go` (`//go:build never\npackage dummy`).
  - Variant 1 (production file with one function): `mage check` returned non-zero with `coverage floor (70.0%) violated:\n  github.com/evanmschultz/hylla-next/internal/dummy: 0.0% < 70.0%` — caught by existing 70% gate (production statements covered 0% by zero test runs).
  - Variant 2 (production file empty / no statements): `mage check` returned non-zero with `coverage floor (70.0%) violated:\n  github.com/evanmschultz/hylla-next/internal/dummy: *_test.go files present but no test functions ran (placeholder-test? excluded by build tag?)` — caught by the new zero-rows check (the C31-specific failure path).
  - Both variants demonstrate the fix: zero-tests-run is now mechanically rejected regardless of production-statement presence.
  - Scrub: removed both files via `rm`, removed empty `next/internal/dummy/` + `next/internal/` directories via `rmdir`. Post-scrub `git status` reports only `next/magefile.go` + `workflow/drops/DROP_3_REBUILD_SCAFFOLD/PLAN.md` modified, no untracked files under `next/internal/`.
- **Verifications run (from `next/`, all clean tree post-scaffold-scrub):**
  - `mage check` — exit 0. Stdout: `	github.com/evanmschultz/hylla-next/cmd/hylla		coverage: 0.0% of statements`. The single `cmd/hylla` package remains testless → carved out by `packagesWithTests()` returning an empty set → loop body never fires → empty `failures` slice → returns nil. Same R1 happy-path behavior preserved.
  - `mage checkPkg cmd/hylla` — exit 0 (happy path on an existing in-`next/` package). Same testless carve-out applies.
  - `mage checkPkg ../internal/core` — exit non-zero. Stderr: `Error: checkPkg: "../internal/core" is not a local package path (must be inside next/)`. C30 guard fires before `go test` is invoked.
  - `mage checkPkg /tmp/foo` — exit non-zero. Stderr: `Error: checkPkg: "/tmp/foo" is not a local package path (must be inside next/)`. C30 guard fires.
  - `mage checkPkg internal/core` — exit non-zero (NOT a C30 hit). Stderr from `go test`: `stat /Users/.../next/internal/core: directory not found`. The C30 guard PASSES for this valid-shape input; the underlying `go test` fails because droplet 3.2 has not yet created `internal/core/`. This is expected pre-3.2 and matches the spawn appendix's "underlying `go test` failure on a missing package is expected pre-3.2" note.
  - `mage build` — exit 0. Produces `next/bin/hylla` (no regression on R1's binary build).
- **Picks (recorded so build-QA falsification R2 has the contract):**
  - C30 guard order: explicit empty check first → combined IsLocal/`:`/`Clean(pkg)==".".` check second. Two error messages (empty vs not-local) so users distinguish "missing arg" from "bad shape" cleanly.
  - C30 `:` rejection: chose `strings.ContainsRune(pkg, ':')` over a more elaborate URL/drive-letter regex. The spec called the check defensive; ContainsRune is sufficient for the documented threat model (Windows drive letters, URI prefixes) and adds zero allocation.
  - C31 loop pivot: iterated `hasTests` rather than `pkgs` (semantically equivalent to "for each package declared has-tests, demand evidence of execution"). Considered keeping the `for pkg, c := range pkgs` outer loop and adding a separate `for pkg := range hasTests` audit loop after, but single-loop pivot is shorter, has one failure message path, and removes the `c.total == 0 { continue }` line entirely (which is what made C31 land in the first place).
- **Acceptance bullet coverage (R2 reverification, with R1 baselines reaffirmed):**
  - **3.1.A1**: pass (untouched — `next/go.mod` not modified in R2).
  - **3.1.A2**: pass (`mage -l` still lists exactly four targets; CheckPkg signature unchanged — only body + godoc edited).
  - **3.1.A3**: pass (untouched — `next/cmd/hylla/main.go` not modified in R2).
  - **3.1.A4**: pass — `mage check` exits 0 from `next/` on clean post-scaffold tree; coverage gate remains a no-op via testless carve-out (the new iteration direction is fully equivalent on the carve-out axis).
  - **3.1.A5**: pass (`var Default = Check` untouched).
  - **3.1.A6**: pass — only `next/magefile.go` modified under `next/`; transient C31 scaffold created and removed before R2 close. `git status` confirms no new untracked files under `next/internal/`.
- **Hard rules observed:**
  - `mage install` not run.
  - C32–C35 not touched.
  - `next/go.mod` not modified.
  - `next/cmd/hylla/main.go` not modified.
  - Scaffold scrubbed; `git status` post-R2-close shows only `next/magefile.go` and `workflow/drops/DROP_3_REBUILD_SCAFFOLD/BUILDER_WORKLOG.md` modified. PLAN.md's droplet 3.1 row cycled `done → in_progress → done` during R2 in the working tree, but the net file-diff against HEAD is empty (R1 left the row at `done`, R2 ends at `done`), so PLAN.md does not appear in `git status`. No untracked files under `next/internal/` — scaffold cleanup confirmed.

### Hylla Feedback

None — R2 task is a narrow Go magefile patch in a fresh module; the falsification report quoted the exact line ranges + intended fix shape, and `filepath.IsLocal` semantics were resolved via `go doc path/filepath.IsLocal` (stdlib, not Hylla scope). No Hylla queries fired during R2.

## Droplet 3.1 — Deferred QA Findings (orch decision 2026-05-12)

Build-QA R2 falsification landed **C36** as a low-severity finding; dev accepted defer to a future hardening drop. Recorded here so DROP_3 closeout aggregates it into worktree-root `REFINEMENTS.md`.

- **C36 — Coverage-gate zero-rows error message is misleading for legitimate constants-only / types-only packages.** A package whose production code generates zero coverage statements (e.g. `package codes` with only `const OK = 1`) plus a real `*_test.go` with `TestX` functions trips the new R2 zero-rows check at `next/magefile.go:268-289` with `"no test functions ran (placeholder-test? excluded by build tag?)"` — which is factually wrong: tests DID run; the package just has no statements to instrument.
- **No current trigger.** DROP_3 ships no zero-statement packages. Droplet 3.2's `internal/core` (`ArtifactRef`, `Version`, `OpenVersionEnd`, `String()` method) has multiple statements; the gate behaves correctly there.
- **Mitigation options** (deferred): (a) refine the error message to distinguish "zero coverage rows = no test functions ran" from "zero coverage rows = no statements to instrument" — could be a small follow-up R3 patch; (b) replace the coverage-rows heuristic with AST-grep for `func TestX(` in `packagesWithTests()` — bigger change, the original C31 option (b) the R2 builder explicitly deferred. Falsification's preferred long-term fix is (b).
- **Status:** open, deferred. To be addressed in a future magefile-hardening drop.

## Droplet 3.2 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-12
- **State transition:** `todo` → `in_progress` (at start) → `done` (at end), per PLAN.md droplet 3.2 row.
- **Files touched:**
  - `next/internal/core/artifact_ref.go` (new) — 102 LOC; package godoc + `ArtifactRef` struct (2 exported string fields, no embedded types, no unexported state) + `(r ArtifactRef) String() string` method + `Version` struct (2 exported int64 fields) + `OpenVersionEnd = int64(^uint64(0) >> 1)` const. Surface is exactly the locked set per PLAN.md 3.2.A1b.
  - `next/internal/core/artifact_ref_test.go` (new) — 113 LOC; three top-level `TestX` functions in `package core_test` — `TestArtifactRef_String` (table-driven, 4 cases: populated_artifact_id_and_branch, populated_artifact_id_empty_branch, empty_artifact_id_populated_branch, zero_value), `TestOpenVersionEnd_EqualsMaxInt64` (single sanity-check assertion), `TestVersion_Fields` (table-driven, 3 cases: zero_value, open_row, closed_row).
  - `workflow/drops/DROP_3_REBUILD_SCAFFOLD/PLAN.md` — droplet 3.2 row state `todo` → `in_progress` → `done`.
  - `workflow/drops/DROP_3_REBUILD_SCAFFOLD/BUILDER_WORKLOG.md` — this section (appended; prior 3.1 R1 / R2 / deferred-findings sections unchanged).
- **Picks recorded (so build-QA falsification has the contract):**
  - **TDD ordering used: yes.** Authored `artifact_ref_test.go` FIRST. Ran `mage checkPkg internal/core` to observe RED: `no non-test Go files in /Users/.../next/internal/core` + `FAIL  github.com/evanmschultz/hylla-next/internal/core [build failed]` + exit 1 — the canonical TDD red signal for "test file references a symbol from a package that has no production source yet." Then authored `artifact_ref.go`. Re-ran `mage checkPkg internal/core` → GREEN at 100.0% coverage. RED-GREEN-REFACTOR observed in that order; no refactor pass needed (initial implementation passes cleanly).
  - **Empty-`ArtifactID` behavior pick (PLAN.md 3.2.A6 option (a)):** `String()` performs raw concatenation following the same elision rule the populated path uses — never panics, never returns a sentinel. `ArtifactRef{}.String() == ""`; `ArtifactRef{Branch: "main"}.String() == "@main"`. Rationale: simplest concrete; honors Go zero-value semantics (a `var r ArtifactRef` round-trips through `String()` to `""` with no error path); SPEC §3.1.1 doesn't forbid the degenerate empty-ID shape (validation lives at consumer boundaries, not in the canonical-rendering method). Pick documented in `artifact_ref.go` String() godoc (lines 45-53) AND exercised explicitly by test cases `empty_artifact_id_populated_branch` (line 41-45) and `zero_value` (line 46-50) in `artifact_ref_test.go`.
  - **Test package pick: `package core_test` (external test package).** Rationale: there is no private state in this package, so internal `package core` testing would not buy anything; external `core_test` keeps the tests honest about exported visibility — anything an internal test could reach but an external one cannot is a surface gap. Import line: `import "github.com/evanmschultz/hylla-next/internal/core"` + symbol references via `core.ArtifactRef` / `core.Version` / `core.OpenVersionEnd`.
  - **Optional helpers (`Version.Open()` / `Version.Contains(int64)`): SKIPPED.** Per PLAN.md YAGNI ruling lines 132-135. Rationale: keeps package surface minimal (lock-respecting per 3.2.A1b); struct fields are fully exercised by literal-value assertions in `TestVersion_Fields` (zero_value, open_row, closed_row cases each assert `Start` and `End` explicitly). 100% coverage achieved without helpers.
  - **`Parse(string) (ArtifactRef, error)`: SKIPPED** per PLAN.md YAGNI ruling line 134. No DROP_3 consumer needs round-trip parsing yet; the SPEC ergonomic surface uses `artifact_id@branch` literal strings, but the rebuild's parsing-side consumers land in later drops alongside the CLI subcommand work.
- **Mage commands run (from `next/`):**
  - `mage checkPkg internal/core` (TDD-RED phase, pre-implementation) — exit 1. Output: `github.com/evanmschultz/hylla-next/internal/core: no non-test Go files in /Users/.../next/internal/core` + `FAIL  github.com/evanmschultz/hylla-next/internal/core [build failed]`. Confirmed RED for the right reason (missing production file, not a typo / undefined symbol from a different source).
  - `mage checkPkg internal/core` (TDD-GREEN phase, post-implementation) — exit 0. Output: `ok  github.com/evanmschultz/hylla-next/internal/core  1.283s  coverage: 100.0% of statements`. Satisfies PLAN.md 3.2.A7: exit 0 + per-package coverage ≥70% (100.0% well above the floor and exceeds the 90% project-wide target per SPEC §1.2.1).
  - `mage check` (drop-end cumulative, post-3.2) — exit 0. Output: `github.com/evanmschultz/hylla-next/cmd/hylla  coverage: 0.0% of statements` (testless-carve-out: `packagesWithTests()` returns only `internal/core` so `cmd/hylla` is excluded from the gate per SKETCH §9.5; the 0.0% line is informational) + `ok  github.com/evanmschultz/hylla-next/internal/core  (cached)  coverage: 100.0% of statements`. Satisfies PLAN.md 3.2.A8: full-tree `mage check` from `next/` exits 0 post-3.2 with the per-package gate honored.
- **Coverage: 100.0% of statements on `github.com/evanmschultz/hylla-next/internal/core`.** Floor is 70% (SPEC §1.2.1 hard floor + PLAN.md 3.2.A7); target is 90% (SPEC §1.2.1 project-wide target). Achieved 100% via literal-field assertions on `Version` plus full-branch coverage on `(ArtifactRef).String()` (both `Branch == ""` and `Branch != ""` arms exercised) plus the `OpenVersionEnd == math.MaxInt64` sanity check.
- **Sentinel checks (PLAN.md 3.2.A5 + 3.2.A1b):**
  - `SPEC §3.1.13` literally appears in `next/internal/core/artifact_ref.go` at three locations (lines 21, 72, 82); ≥1 required. Sentinel grep `grep -E "SPEC §3\.1\.13" next/internal/core/artifact_ref.go` would return 3 matches (Bash sandbox declined the grep invocation in this builder session; presence verified via `Read` line-by-line — see lines 21, 72, 82 of the source).
  - Package-surface audit per 3.2.A1b: Read inspection of `artifact_ref.go` confirms the exported surface is exactly `type ArtifactRef struct` (line 24), `func (r ArtifactRef) String() string` (line 54), `type Version struct` (line 80), `const OpenVersionEnd = int64(^uint64(0) >> 1)` (line 102). No `ArtifactKind`, no `IngestMode`, no `EnrichmentMode`, no `Logger`, no `ArtifactRefStore`, no other exported funcs / types / vars / consts. No unexported declarations either (axis-based scope lock honored). Sentinel grep `grep -E "^(func|type|var|const) " next/internal/core/artifact_ref.go` was also Bash-rejected in this session; the Read inspection is the authoritative audit.
- **Acceptance bullet coverage:**
  - **3.2.A1**: pass — `ArtifactRef` is exported, has exactly two exported fields (`ArtifactID string`, `Branch string`), no embedded types, no unexported fields, no methods that surface hidden state. Godoc on lines 13-23 cites SPEC §3.1.1 (line 15).
  - **3.2.A1b**: pass — package surface limited to `ArtifactRef`, `Version`, `OpenVersionEnd`, and `(r ArtifactRef) String() string`. No other declarations. Optional `Parse` / `Open` / `Contains` helpers skipped per YAGNI ruling. None of the forbidden symbols (`ArtifactKind`, `IngestMode`, `EnrichmentMode`, `Logger`, `ArtifactRefStore`, any storage / port / interface) appear.
  - **3.2.A2**: pass — `String()` (lines 54-59) returns `r.ArtifactID + "@" + r.Branch` when `r.Branch != ""` and `r.ArtifactID` when `r.Branch == ""` (the empty-Branch elision lock from SKETCH §9.3). Godoc on lines 40-53 explains both branches AND records the empty-ArtifactID pick.
  - **3.2.A3**: pass — `Version` (lines 80-91) is a SEPARATE struct with exported `Start int64` and `End int64` fields. Godoc on lines 61-79 cites SPEC §3.1.2 (line 62, 77) and SPEC §3.1.13 (line 72).
  - **3.2.A4**: pass — `const OpenVersionEnd = int64(^uint64(0) >> 1)` on line 102; godoc on lines 93-101 states it equals `math.MaxInt64` (line 94). `TestOpenVersionEnd_EqualsMaxInt64` enforces the equality at test time so the constant cannot silently drift.
  - **3.2.A5**: pass — `SPEC §3.1.13` literally appears at lines 21, 72, 82 of `next/internal/core/artifact_ref.go` (3 matches, ≥1 required).
  - **3.2.A6**: pass — table-driven `TestArtifactRef_String` (4 cases including the empty-ArtifactID pick); `TestOpenVersionEnd_EqualsMaxInt64` (single sanity assertion `core.OpenVersionEnd != int64(math.MaxInt64)`); `TestVersion_Fields` (3 cases with explicit `Start` + `End` literal-value assertions per case). Every enumerated case in 3.2.A6 has at least one explicit assertion (not relying on coverage % alone).
  - **3.2.A7**: pass — `mage checkPkg internal/core` from `next/` exits 0. Per-package coverage on `internal/core` is 100.0% (≥70% floor, ≥90% target). `go vet` invocation inside `mage checkPkg` produces zero output.
  - **3.2.A8**: pass — drop-end cumulative `mage check` from `next/` exits 0. Per-package coverage gate fires only for `internal/core` (100.0%); `cmd/hylla` remains testless-carved-out per SKETCH §9.5.
- **Out-of-scope finding (NOT modified by this droplet):**
  - Droplet 3.1 R1's `next/bin/hylla` orchestrator-`.gitignore` follow-up (recorded at BUILDER_WORKLOG.md line 27) is still open as of 3.2 R1 close. `next/cover.out` is now also untracked-but-not-gitignored (the worktree-root `.gitignore` line 12 `*.out` does NOT match `next/cover.out` because `*.out` is a globstar pattern only at the same level; verify with the orchestrator at drop-end commit hygiene). Both files are produced by `mage check` / `mage build` and are not source. Recommended fix remains the same: add `next/bin/` + `next/cover.out` to worktree-root `.gitignore` at Phase 6 / Phase 7 hygiene.
- **Hard rules observed:**
  - `mage install` not run.
  - `next/go.mod` not modified.
  - `next/magefile.go` not modified.
  - `next/cmd/hylla/main.go` not modified.
  - No declarations beyond the locked set in `internal/core`.
  - No raw `go build` / `go test` / `go vet` — verification routed through `mage checkPkg internal/core` and `mage check` (the in-magefile `go test` / `go vet` invocations are the canonical path per CLAUDE.md § "Build Verification").
  - No Hylla reingest triggered.

### Hylla Feedback

One light fallback worth recording — does NOT block the droplet, but the orchestrator should aggregate it at drop end.

- **Query:** `hylla_search_keyword(query="OpenVersionEnd", artifact_ref="github.com/evanmschultz/hylla@main", fields=["content"], limit=5)`.
- **Worked:** returned the `OpenVersionEnd` const + the `LatestVersionFilter` helper from `internal/service/scope/filter.go` on the OLD tree, both with full docstrings — sufficient to confirm the bit-twiddle expression equals `math.MaxInt64` per SPEC contract.
- **Friction:** none in this case; Hylla answered the lookup cleanly. Recording the search-mode that worked so the broader drop-end aggregation has a positive data point (the `OpenVersionEnd` lookup is the kind of "by-exact-symbol-name" query that has historically been a Hylla weakness per past `HYLLA_FEEDBACK.md` entries; this round it worked).

No other Hylla queries fired during 3.2 R1. SPEC anchor verification (§3.1.1, §3.1.2, §3.1.13) was attempted via Bash `grep SPEC.md` but the sandbox declined every `grep`-against-`SPEC.md` invocation in this session, so anchor existence was instead verified via SKETCH §5.1 + §9.2 R3 lock prose (SKETCH-QA Round 2 cleared the cite chain) plus the PLAN.md row's explicit anchor references. Not a Hylla miss — a Bash-sandbox friction unrelated to Hylla MCP.
