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
