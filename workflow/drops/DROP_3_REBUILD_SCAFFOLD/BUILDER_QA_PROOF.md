# DROP_3 — Builder QA Proof

Append a `## Droplet N.M — Round K` section per build-QA proof round.

## Droplet 3.1 — Round 1

- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-11
- **Scope:** acceptance bullets 3.1.A1-A6 against committed source under `next/` (`next/go.mod`, `next/magefile.go`, `next/cmd/hylla/main.go`).
- **Evidence basis:** direct `Read` of all three source files (Hylla is the wrong instrument here — `next/` is the rebuild tree, un-ingested in this branch); `mage -l` from `next/` for target enumeration; orch's pre-spawn `diff <(printf 'hylla CLI\n') <(./bin/hylla --help)` cited for 3.1.A3 runtime byte-exactness; builder's recorded picks in `BUILDER_WORKLOG.md` `## Droplet 3.1 — Round 1`.

### Acceptance bullet audit

#### 3.1.A1 — `next/go.mod` module path + Go version — **pass**

`next/go.mod` (3 lines total):

```
module github.com/evanmschultz/hylla-next

go 1.26.1
```

- Line 1: `module github.com/evanmschultz/hylla-next` — exact module-path lock from SKETCH §9.1.
- Line 3: `go 1.26.1` — satisfies "Go 1.26 or higher" (`1.26.1 >= 1.26`). Matches the worktree-root tree's toolchain pin per the builder worklog.
- No `require` block — the magefile uses only stdlib (`bufio`, `errors`, `fmt`, `io/fs`, `os`, `os/exec`, `path/filepath`, `strconv`, `strings`), so zero third-party deps at DROP_3 close. This is consistent with the magefile's no-`mg`-import design.

**Verdict:** pass.

#### 3.1.A2 — exactly four mage targets with locked signatures — **pass**

`next/magefile.go` declares exactly four exported package-level funcs that mage can register as targets, with the exact signatures the PLAN.md row pins:

- Line 53: `func Build() error` — pinned signature match. Compiles `./cmd/hylla` to `next/bin/hylla` via `exec.Command("go", "build", "-o", out, "./cmd/hylla")` (line 58).
- Line 77: `func Check() error` — pinned signature match. Composes `goTest("./...")` → `goVet("./...")` → `coverageGate("cover.out")` (lines 78-84).
- Line 97: `func CheckPkg(pkg string) error` — pinned one-arg `string` form (correct mage CLI shape for `mage checkPkg internal/core`). Empty-string guard at line 98 produces a clear error.
- Line 117: `func Fix() error` — pinned signature match. Prefers gofumpt via `exec.LookPath("gofumpt")` (line 118) with gofmt fallback (line 127).

Default target declaration is package-level:

- Line 28: `var Default = Check` — satisfies 3.1.A5 (re-verified below) and contributes to 3.1.A2's "exactly four targets, `Check` is default" shape.

`mage -l` from `next/` (orch invocation in this QA session):

```
Targets:
  build       compiles the rebuild's hylla CLI binary into next/bin/hylla.
  check*      runs the rebuild's deterministic verification: race-detector tests with atomic coverage profile across every package, go vet across every package, and the per-package coverage floor (70%, applied only to packages with at least one *_test.go file).
  checkPkg    runs the same race-detector + go-vet + coverage-gate pipeline as Check, scoped to a single package import path (e.g.
  fix         runs the rebuild's formatter.

* default target
```

Exactly four targets enumerated: `build`, `check*` (default), `checkPkg`, `fix`. Mage's lowercased leading-letter form per PLAN.md row 60 ("both forms are acceptable"). The `*` marks `check` as default.

Forbidden-target audit (PLAN.md 3.1.A2 closing sentence — `dev`, `inspect`, `install`, `integration`, `bootstrap`, `ui:*`, `dgraph:*` MUST NOT be present): magefile.go scanned end-to-end (lines 1-338); the only exported package-level identifiers are `Default`, `Build`, `Check`, `CheckPkg`, `Fix`. All other top-level declarations are either unexported (`coverageThreshold`, `binDir`, `goTest`, `goVet`, `coverageGate`, `packagesWithTests`, `readModulePath`) or non-target types (`type cov struct{...}` inside `coverageGate` — line 181-184 — is function-local, not package-level). None of the forbidden target names appear as exported package-level funcs.

**Verdict:** pass.

#### 3.1.A3 — help-stub byte-exact `hylla CLI\n` — **pass**

`next/cmd/hylla/main.go` (33 lines total) writes the literal byte-string via a single stdout write:

- Line 25: `if _, err := fmt.Fprint(os.Stdout, "hylla CLI\n"); err != nil {` — `fmt.Fprint` (not `Fprintln`, not `Printf`) writes the operand verbatim with no format substitution and no implicit trailing newline (Go's `fmt.Fprint` only adds spaces between operands, never trailing newlines). The literal already carries the `\n` so output is exactly 10 bytes: `h`, `y`, `l`, `l`, `a`, ` `, `C`, `L`, `I`, `\n`.

Stdout-pollution audit (R2 mitigation M21 byte-exact strict-match): scanned `main.go` lines 1-33 end-to-end. The only `os.Stdout` reference is line 25; `os.Stderr` is referenced only on line 29 (error-path message — fires only on stdout-write failure, which would already have failed `os.Exit(1)` past the diff). Imports are `fmt` and `os` only (lines 11-12); neither has package-init stdout side effects in stdlib. No `init()` function in main.go; no other functions besides `main()`.

Runtime byte-exactness (orch verification cited in spawn appendix): orch ran `diff <(printf 'hylla CLI\n') <(./bin/hylla --help)` from `next/` and got `[ok] Files are identical`, exit 0. This empirically closes the byte-exact contract — substring-only matches (e.g. `hylla CLI extended help`) would have FAILED the diff. The orch's diff covers both the source-level proof above AND any runtime accident (e.g. the binary linker injecting extra output, the OS layer adding a trailing CR/LF) — neither fired.

Unknown-arg behavior (builder's recorded pick): the binary unconditionally writes the stub for any args. `main.go` has no `os.Args` reference, no flag parser, no positional handling. PLAN.md 3.1.A3 says "No flag parsing beyond `--help` / `-h`" — the implementation is even simpler (no flag parsing AT ALL, the stub fires unconditionally), which strictly satisfies the bullet (the `--help`/`-h` invocation produces `hylla CLI\n`, which is what 3.1.A3 sentinels).

**Verdict:** pass.

#### 3.1.A4 — `mage check` exit 0 with no-op coverage gate for testless packages — **pass**

`next/magefile.go` `Check` (lines 77-85) composes three steps:

1. `goTest("./...")` (line 78) — runs `go test -race -coverprofile=cover.out -covermode=atomic ./...` (line 140). With zero test files in `next/` the command succeeds trivially (Go's `go test ./...` exits 0 on packages with no tests, emitting an informational `coverage: 0.0% of statements` line that does not affect exit code).
2. `goVet("./...")` (line 81) — runs `go vet ./...` (line 151). `cmd/hylla/main.go` has no vet violations (no shadowed errors, no struct-tag issues, no printf misuse — `fmt.Fprint(os.Stdout, "hylla CLI\n")` is `Fprint`-without-format-string, not subject to printf-checker).
3. `coverageGate("cover.out")` (line 84) — implementation lines 168-273. The gate's testless-package carve-out is the load-bearing piece for 3.1.A4 and worth quoting in full:

   - Lines 168-176: opens `cover.out`; if the file is absent (`errors.Is(err, fs.ErrNotExist)` on line 171) returns nil trivially (gate-passes-trivially).
   - Lines 249-252: `hasTests, err := packagesWithTests()` builds the set of packages with at least one `*_test.go` file via `filepath.WalkDir(".", ...)` (lines 282-316). Implementation walks the rebuild tree from CWD, skips `bin/` / `vendor/` / hidden dirs (line 295), and adds `modPath+"/"+rel` to the set on each `_test.go` hit.
   - Lines 255-260: per-package iteration; `if !hasTests[pkg] { continue }` — this is the explicit carve-out. Packages absent from the `hasTests` set are SKIPPED, never gated. The comment at lines 257-258 cites the SKETCH §9.5 carve-out.
   - DROP_3's tree has ZERO `*_test.go` files (verified below for 3.1.A6 + cross-cut R3); `hasTests` set is empty; every package iteration falls into the `continue` branch; no failures accumulate; the gate returns nil on line 272.

Builder worklog (line 17): `mage check — pass (exit 0)`. The `coverage: 0.0% of statements` line is informational; the gate skips `cmd/hylla` because the `packagesWithTests()` walk found zero `_test.go` files anywhere in the tree.

Cross-validation with the design-bug fix recorded at worklog lines 28-29: builder's first iteration gated on `total > 0` (any statements present in the profile), which would have failed `cmd/hylla` because `go test ./...` writes profile entries for every statement even with no tests. The fix moved the carve-out to file-presence (`*_test.go` existence), which is the semantic SKETCH §9.5 specifies. The committed code reflects the fixed version.

**Verdict:** pass.

#### 3.1.A5 — `Check` is the mage default target — **pass**

`next/magefile.go` line 28: `var Default = Check`. This is a package-level `var` declaration (the form mage recognizes to designate the default target — confirmed by `mage -l`'s `check*` marker). The godoc on lines 26-27 explicitly cites the PLAN.md 3.1.A5 anchor.

`mage -l` output (cited above for 3.1.A2): `check*` carries the `*` marker; legend `* default target` confirms the default binding.

**Verdict:** pass.

#### 3.1.A6 — only the three listed `Paths` are created — **pass**

PLAN.md 3.1 row lists three Paths (lines 45-48):

- `next/go.mod`
- `next/magefile.go`
- `next/cmd/hylla/main.go`

`ls next/` (orch invocation in this QA session, output captured upstream): `bin/`, `cmd/`, `README.md` (1.9K), `cover.out` (150B), `go.mod` (53B), `magefile.go` (10.9K). `ls -la next/cmd/hylla/` returns `main.go` (1.4K); `ls -la next/cmd/` returns `hylla/`. Source-file inventory under `next/` is therefore exactly:

- `next/go.mod`
- `next/magefile.go`
- `next/cmd/hylla/main.go`

The non-source items are:

- `next/bin/hylla` — build artifact produced by `mage build`. Not a source file. PLAN.md 3.1.A6 spawn-appendix carve-out: "`next/bin/hylla` is a build artifact, gitignored — not a 3.1.A6 violation." (Worklog line 27 flags a separate orchestrator-routed concern: the file is currently *not* gitignored at worktree-root level — orch hygiene follow-up, not a 3.1.A6 fail.)
- `next/cover.out` — coverage profile produced by `mage check`. Not a source file. Caught by the worktree-root `.gitignore` `*.out` rule (per builder worklog line 27).
- `next/README.md` — markdown, not source. Pre-existing (not created by this droplet — would need to verify against the drop's pre-state, but it's not Go source and falls outside 3.1.A6's footprint).
- `next/cmd/hylla/` — directory, not a file. Implied container for `main.go`.

`internal/storage/` explicitly NOT created (PLAN.md 3.1.A6 closing clause): `ls next/` shows no `internal/` directory at all. Confirmed.

**Verdict:** pass.

### Cross-cut findings

#### R2 mitigation M21 — 3.1.A3 byte-exact contract — **mitigated**

Strict byte-exact requirement (not substring) closed by both axes:

- **Source-level proof:** `main.go` line 25 emits exactly `"hylla CLI\n"` via `fmt.Fprint` (no implicit trailing newline). Only one stdout write in the binary. No `init()`-side stdout side effects from `fmt` or `os` imports.
- **Runtime proof:** orch's `diff <(printf 'hylla CLI\n') <(./bin/hylla --help)` returned `[ok] Files are identical` exit 0 from `next/`. A substring-only match would have produced a non-zero `diff` exit.

#### R2 mitigation M24+M27+M29 — 3.1.A2 signature pin — **mitigated**

Magefile lines 53 / 77 / 97 / 117 declare the four targets with the locked signatures verbatim:

- `func Build() error` (line 53) — zero-arg, returns error.
- `func Check() error` (line 77) — zero-arg, returns error.
- `func CheckPkg(pkg string) error` (line 97) — one `string` arg, returns error.
- `func Fix() error` (line 117) — zero-arg, returns error.

No arity drift (e.g. `Build(args ...string)` would have broken the contract). No return-type drift (e.g. `Build() (string, error)` would have broken it). `var Default = Check` (line 28) is a package-level `var`, not a method or function, so mage recognizes it as the default-target declaration.

#### R3 substrate — "No placeholder test files" — **N/A (does not fire)**

PLAN.md cross-droplet decision (line 110) requires every `*_test.go` to contain at least one `TestX` function. Droplet 3.1 ships ZERO `*_test.go` files (worklog line 11 lists three created files: `go.mod`, `magefile.go`, `main.go`; the `find next/` scan in the orch's session — replicated implicitly via the `ls` recursion — shows no `_test.go` anywhere under `next/`). The rule has no trigger. First test file lands in droplet 3.2 (`next/internal/core/artifact_ref_test.go`).

#### R3 substrate — "CLI-subcommand test gate" — **N/A (3.1 is the carve-out)**

CLAUDE.md § "Go Development Rules — Tests" → "CLI help coverage" + the CLI-subcommand test gate require co-located `*_test.go` for every subcommand path. Droplet 3.1 ships only the help stub — no subcommands, no flag parser, no `cobra`-style command tree. `main.go` lines 24-32 contain only `main()` with a single `Fprint`. No subcommand exists to gate. Future drops adding real subcommands will trigger the gate; 3.1 is the explicit carve-out called out in PLAN.md 3.1.A3 ("No flag parsing beyond `--help` / `-h`").

### Verdict

**pass.**

All six acceptance bullets (3.1.A1-A6) are satisfied by committed source under `next/`, cross-validated against `mage -l` output, the orch's runtime byte-diff, and the builder worklog's recorded picks. Two R2 mitigations (M21, M24+M27+M29) and two R3 substrate rules (no-placeholder-tests, CLI-subcommand-test-gate) audited; mitigations hold and substrate rules either don't fire (no tests in this droplet) or are explicit carve-outs (no subcommands shipped).

One orch-routed non-blocker flagged by the builder worklog (line 27): `next/bin/hylla` is untracked but not gitignored. The worktree-root `.gitignore` has `/hylla` (root-anchored only) and `*.out` (covers `cover.out`) but no `next/bin/` rule. This is hygiene for Phase 6/7 (orch ensures the build artifact isn't committed); it is NOT a 3.1.A6 violation because the binary is a build product, not a source file. Recommended fix: append `next/bin/` to worktree-root `.gitignore` before drop-end commit, OR fold the rule into droplet 3.2's hygiene moment.

### Hylla Feedback

N/A — droplet 3.1 source lives in the rebuild tree under `next/`, which is uncommitted to Hylla (the rebuild is a parallel module, not the ingested old tree). All evidence-gathering used direct `Read` on the three source files plus `mage -l` from `next/`. No Hylla queries fired; no fallback misses to record.

## Droplet 3.1 — Round 2

- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-11
- **Scope:** verify R2 closes the two load-bearing counterexamples from build-QA falsification R1 (C30 path-escape in `CheckPkg`, C31 placeholder-test bypass of coverage gate) without regressing 3.1.A1-A6 or touching the deferred fragility flags C32-C35.
- **Evidence basis:** direct `Read` of the post-R2 `next/magefile.go` (358 lines), `next/cmd/hylla/main.go` (32 lines), `next/go.mod` (3 lines); `git show 0576e58` for the exact R2 diff (`next/magefile.go: +28 −7`, `BUILDER_WORKLOG.md: +54`); orchestrator-provided runtime evidence on `mage checkPkg ../internal/core` (exit 1 with stderr literal) and `mage check` clean-tree (exit 0); `test -d next/internal` returning `ABSENT` for scaffold cleanup.

### C30 closure verification

R2 added a path-locality guard to `CheckPkg` before any path normalization. Quoted post-R2 source at `next/magefile.go:108-115`:

```go
func CheckPkg(pkg string) error {
	if pkg == "" {
		return fmt.Errorf("checkPkg: pkg argument is required (e.g. `mage checkPkg internal/core`)")
	}
	if strings.ContainsRune(pkg, ':') || !filepath.IsLocal(pkg) || filepath.Clean(pkg) == "." {
		return fmt.Errorf("checkPkg: %q is not a local package path (must be inside next/)", pkg)
	}
	target := "./" + strings.TrimPrefix(pkg, "./")
```

- **Guard fires BEFORE any `go test` invocation.** Line 112 is the guard; line 115 is the FIRST line that touches the normalization `target := "./" + strings.TrimPrefix(...)`; lines 116, 119 invoke `goTest(target)` and `goVet(target)` respectively. The guard is therefore positioned BEFORE both normalization AND the `exec.Command("go", "test", ...)` call inside `goTest` (`next/magefile.go:154`). Any `pkg` that fails the guard returns from `CheckPkg` with an error before `target` is ever constructed, so the C30 R1 construction (`"./../internal/core"` reaching `go test`) is unreachable.
- **Uses `filepath.IsLocal` from `path/filepath`.** The import is at `next/magefile.go:21` (`"path/filepath"`); the guard predicate at line 112 calls `filepath.IsLocal(pkg)`. `filepath.IsLocal` is the documented stdlib primitive for "does this path stay within the current directory" — per `go doc path/filepath.IsLocal` it returns false for any path containing `..`, absolute paths (Unix `/foo`, Windows `C:\foo` or `\foo`), Windows-reserved names (`NUL`, `COM1`, etc.), and the empty string. The orchestrator's two test inputs both fail this check: `../internal/core` (contains `..` → not local) and `/tmp/foo` (absolute → not local).
- **Error message matches the runtime stderr literally.** Source format string at line 113: `"checkPkg: %q is not a local package path (must be inside next/)"`. With `pkg = "../internal/core"` the `%q` verb renders `"../internal/core"` (Go string quoting with double-quotes); the rendered error string is `checkPkg: "../internal/core" is not a local package path (must be inside next/)`. Orchestrator's captured stderr was exactly `Error: checkPkg: "../internal/core" is not a local package path (must be inside next/)` (the `Error: ` prefix is mage's outer wrapper, not part of the fmt.Errorf output). Literal match.
- **Defense-in-depth — `:` rejection.** `strings.ContainsRune(pkg, ':')` (line 112) is short-circuit-evaluated first. `filepath.IsLocal` does NOT flag `:` on Unix (a Windows drive-letter character is a valid path char on Unix), so the `:` rejection covers Windows drive letters (`C:foo`) and URI-shaped inputs (`https://...`) on Unix-host builds. Defensive; not strictly required to close the C30 R1 construction but worth recording as additional coverage.
- **Defense-in-depth — `Clean(pkg) == "."` rejection.** `filepath.IsLocal` accepts `.` and `./` as local; the guard explicitly rejects them because "run `go test` against `next/` itself" is what `mage check` does, not `mage checkPkg`. Tightens scope, matches the documented contract on line 100-102.

**Runtime verification (orchestrator-provided, cited per spawn appendix):** `mage checkPkg ../internal/core` from `next/` returned exit 1 with stderr `Error: checkPkg: "../internal/core" is not a local package path (must be inside next/)`. Builder worklog § Droplet 3.1 Round 2 (`BUILDER_WORKLOG.md:72-73`) independently records the same exit-status + stderr behavior for `../internal/core` AND `/tmp/foo`. Both axes confirm: the guard fires, the error message matches the source format string, and `go test` is never invoked for path-escape inputs.

**Verdict:** C30 closed.

### C31 closure verification

R2 pivoted the coverage-gate loop from `for pkg, c := range pkgs` (with `if !hasTests[pkg] { continue }` carve-out) to `for pkg := range hasTests` with a presence-and-coverage-rows check. Quoted post-R2 source at `next/magefile.go:268-289`:

```go
var failures []string
// Iterate hasTests (not pkgs) so packages declared "has tests" via file
// presence but absent / empty in the coverage profile are caught. A
// package can land in hasTests but produce zero coverage rows when every
// *_test.go in it is excluded by build tag (e.g. //go:build never) and
// the package has no production *.go files for the profile to instrument,
// OR when the test files compile but no func TestX runs. Either way a
// hasTests package with zero coverage rows is a placeholder-test bypass
// per SKETCH §9.9 / CLAUDE.md M12 — fail loudly.
//
// Closes build-QA falsification R1 C31.
for pkg := range hasTests {
	c, ok := pkgs[pkg]
	if !ok || c.total == 0 {
		failures = append(failures, fmt.Sprintf("  %s: *_test.go files present but no test functions ran (placeholder-test? excluded by build tag?)", pkg))
		continue
	}
	pct := float64(c.covered) / float64(c.total) * 100.0
	if pct < coverageThreshold {
		failures = append(failures, fmt.Sprintf("  %s: %.1f%% < %.1f%%", pkg, pct, coverageThreshold))
	}
}
```

- **Iteration over `hasTests`, not `pkgs`.** Line 279 declares `for pkg := range hasTests` — every package the file-walker flagged as having ≥1 `*_test.go` file is now evaluated, regardless of whether the coverage profile contains rows for it.
- **Two failure cases handled in one branch.** Line 280: `c, ok := pkgs[pkg]`. Line 281: `if !ok || c.total == 0`. This captures both (a) the package is in `hasTests` but absent from `pkgs` (no coverage rows emitted at all — happens when all `_test.go` files are excluded by `//go:build never` AND the package has no production statements to instrument, so `go test` writes nothing for it), and (b) the package is in both maps but `c.total == 0` (the profile parser created a `*cov` entry but `numStmts` summed to zero — happens when test files compile but no `func TestX` runs, leaving statements uncovered with zero `numStmts` accumulation).
- **Pre-R2 short-circuit removed.** R1 source had `if c.total == 0 { continue }` (per R1 falsification quote at `BUILDER_QA_FALSIFICATION.md:76-78`). That `continue` is gone from the R2 source — `git show 0576e58 -- next/magefile.go` shows the line removed (the `-` lines in the diff include `if c.total == 0 { continue }`). The placeholder-test bypass path no longer exists.
- **Developer-facing error message names the failure modes.** Format string at line 282: `"  %s: *_test.go files present but no test functions ran (placeholder-test? excluded by build tag?)"`. Both diagnostic hints (`placeholder-test?` and `excluded by build tag?`) appear, so a future developer triggering the gate sees exactly the two scenarios SKETCH §9.9 / CLAUDE.md M12 ban. The error message is then wrapped at line 291 into `"coverage floor (%.1f%%) violated:\n%s"` with `coverageThreshold = 70.0` per line 37.
- **Testless-package carve-out preserved (regression check).** SKETCH §9.5 says packages with zero `*_test.go` files are excluded from the gate. Under the new loop, `pkg` is iterated only if `pkg ∈ hasTests`. A package in `pkgs` but absent from `hasTests` (testless production package — `cmd/hylla` today) is never entered. The carve-out semantics survive the pivot. Empirical confirmation: orchestrator's `mage check` on clean tree exits 0 (cited in spawn), and builder worklog § R2 records `mage check` exit 0 with `cmd/hylla` correctly carved out (`BUILDER_WORKLOG.md:70`).

**Builder's transient-scaffold verification (cited per spawn appendix).** Builder worklog § Droplet 3.1 Round 2 (`BUILDER_WORKLOG.md:64-68`) records two empirical demonstrations of the fix using a transient `next/internal/dummy/` scaffold (production file + `//go:build never\npackage dummy` test file):

- Variant 1 (production file with one function): `mage check` exit non-zero, error `coverage floor (70.0%) violated:\n  github.com/evanmschultz/hylla-next/internal/dummy: 0.0% < 70.0%` — caught by the existing 70% gate.
- Variant 2 (production file empty / no statements): `mage check` exit non-zero, error `coverage floor (70.0%) violated:\n  github.com/evanmschultz/hylla-next/internal/dummy: *_test.go files present but no test functions ran (placeholder-test? excluded by build tag?)` — caught by the NEW zero-rows check (the C31-specific failure path quoted from line 282 verbatim).

Variant 2's error string is exactly the format-string template at line 282 with `%s` bound to `github.com/evanmschultz/hylla-next/internal/dummy`, demonstrating that the new failure path fires on the exact C31 R1 construction (`//go:build never` test file with no production statements).

**Verdict:** C31 closed.

### R1 acceptance regression check

R2 commit `0576e58` modified exactly two files: `next/magefile.go` (+28/-7) and `BUILDER_WORKLOG.md` (+54/-0). Per `git show 0576e58 -- next/go.mod next/cmd/hylla/main.go` (returned empty), neither R1 baseline file was touched. R1 acceptance bullets re-verified against the post-R2 source:

- **3.1.A1 (go.mod module path + Go 1.26+):** untouched. `next/go.mod` is still the 3-line `module github.com/evanmschultz/hylla-next` + `go 1.26.1` shape (verified by direct `Read` post-R2). pass.
- **3.1.A2 (exactly four targets, locked signatures):** target signatures unchanged. `func Build() error` (line 53), `func Check() error` (line 77), `func CheckPkg(pkg string) error` (line 108), `func Fix() error` (line 131). Note: R2 added 11 godoc lines inside `CheckPkg`'s comment block, so `CheckPkg`'s function header shifted from R1's line 97 to R2's line 108 — but the signature `func CheckPkg(pkg string) error` is byte-identical. No new exported package-level funcs added (R2 diff scanned end-to-end; only changes are in-body for `CheckPkg` lines 112-114, in-body for `coverageGate` lines 268-289, and a godoc block at lines 97-107). pass.
- **3.1.A3 (`hylla CLI\n` byte-exact):** `next/cmd/hylla/main.go` untouched (git show returned empty). The single `fmt.Fprint(os.Stdout, "hylla CLI\n")` at line 25 is unchanged. R1's orch-side runtime byte-diff (`diff <(printf 'hylla CLI\n') <(./bin/hylla --help)` exit 0) remains binding since the source byte that fed the build did not change. pass.
- **3.1.A4 (`mage check` exit 0, no-op coverage gate for testless tree):** orchestrator-provided `mage check` exit 0 on clean post-R2 tree (cited in spawn). Mechanism: `cmd/hylla` is testless, so `packagesWithTests()` returns an empty set, so the R2 loop body at lines 279-289 never enters, so `failures` is empty, so `coverageGate` returns nil on line 293. The pivot from `for pkg, c := range pkgs` to `for pkg := range hasTests` is semantically equivalent on the testless-carve-out axis — under both forms, a package absent from `hasTests` is never gated. pass.
- **3.1.A5 (`var Default = Check`):** line 28 unchanged. R2 diff does not touch the `Default` declaration. pass.
- **3.1.A6 (only the three Paths under `next/` were created by 3.1):** R2 did not create new files under `next/` — only edited `magefile.go`. The transient `next/internal/dummy/` scaffold was scrubbed before R2 close (verified below). pass.

No regression.

### Scope discipline

- **Scaffold cleanup.** `test -d /Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/next/internal` returned `ABSENT`. The transient `next/internal/dummy/` directory (used to empirically demonstrate the C31 fix per builder worklog lines 63-68) is gone, along with its parent `next/internal/` directory. Post-R2 working tree has no scaffold residue under `next/`.
- **C32-C35 untouched (deferred per dev).** R2 diff (`git show 0576e58 -- next/magefile.go`, 35 lines changed) was scanned for any drift into the four fragility-flag areas:
  - **C32 (stale `cover.out` reuse / shared profile filename):** the `coverageGate("cover.out")` literal is still at line 84 (in `Check`) and line 122 (in `CheckPkg`). R2 did not parameterize the profile filename, did not add a `Clean` target, did not change `cover.out` open path. Untouched.
  - **C33 (vet-after-test-failure order — fail-fast bypasses vet):** `Check` body at lines 77-85 is byte-identical to R1 (R2 diff does not include lines 77-85). Order is still `goTest → goVet → coverageGate`, still fail-fast at the first error. Untouched.
  - **C34 (profile parser silent `continue` on malformed lines):** the parser block at lines 200-231 (R1 lines 188-217 in falsification cite — shifted by R2's godoc additions but body-identical) still has five `continue` paths with no `fmt.Fprintf(os.Stderr, ...)` warnings. R2 diff does not touch these lines. Untouched.
  - **C35 (CWD coupling — `readModulePath("go.mod")` + `filepath.WalkDir(".", ...)` assume CWD = `next/`):** `readModulePath` at line 341 still opens `"go.mod"` literally; `packagesWithTests` at line 309 still calls `filepath.WalkDir(".", ...)`. R2 diff does not add CWD guards. Untouched.

No scope creep. The R2 commit message (`fix(next): magefile checkpkg path guard and coverage zero-rows gate`) accurately describes the change set.

### Verdict

**pass.**

Both load-bearing R1 counterexamples (C30 + C31) are mechanically closed in `next/magefile.go` with surgical, scope-respecting fixes:

- C30: pre-normalization guard at line 112 using `filepath.IsLocal` + defensive `:`/`.` rejection. Orchestrator-side runtime exit-1 + stderr-literal match confirms guard fires before `go test` invocation.
- C31: gate loop pivoted from `for pkg, c := range pkgs` to `for pkg := range hasTests` with `!ok || c.total == 0` failure path. Removes the pre-R2 `c.total == 0` short-circuit that constituted the C31 bypass. Builder's two-variant transient scaffold demonstrates both failure modes fire with the verbatim line-282 error message.

R1 acceptance bullets 3.1.A1-A6 are non-regressed (R2 commit touched only `magefile.go` body + godoc + `BUILDER_WORKLOG.md`; `go.mod` and `main.go` are byte-identical to R1 per `git show`). The transient C31 verification scaffold was scrubbed (`test -d next/internal` → ABSENT). C32-C35 fragility flags remain explicitly deferred — R2 diff confirms none of the four areas were touched.

One non-blocker carry-forward (from R1, not introduced by R2): `next/bin/hylla` may or may not now be gitignored at worktree-root level (R1 build-QA-falsification noted `/next/bin/` is in `.gitignore`; R1 builder worklog flagged it as missing — this discrepancy is out of scope for R2 review and was not retested here). Orchestrator hygiene item for Phase 6/7, not a 3.1 acceptance gap.

### Hylla Feedback

N/A — droplet 3.1 source lives in the rebuild tree under `next/`, which is uncommitted to Hylla. Evidence-gathering used direct `Read` on the three source files, `git show 0576e58` for the R2 diff, `test -d` for scaffold cleanup, and orchestrator-provided runtime evidence cited in the spawn appendix. No Hylla queries fired; no fallback misses to record.

## Droplet 3.2 — Round 1

- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-11
- **Scope:** acceptance bullets 3.2.A1, A1b, A2, A3, A4, A5, A6, A7, A8 against committed source under `next/internal/core/`. R3 substrate ("no placeholder test files") check. Droplet-3.1 non-regression check (HEAD touched none of `next/go.mod`, `next/magefile.go`, `next/cmd/hylla/main.go`).
- **Evidence basis:** full-file `Read` of `next/internal/core/artifact_ref.go` (102 lines per `wc -l`, 103 lines including trailing newline per Read) and `next/internal/core/artifact_ref_test.go` (127 lines per `wc -l`, 128 lines including trailing newline per Read); `git show HEAD --stat` for files touched by commit `a172a1e`; `git show HEAD -- next/go.mod next/magefile.go next/cmd/hylla/main.go` (empty output = untouched); orch-provided runtime evidence `mage check` exit 0 from `next/` with `internal/core` at 100.0% coverage (cached). Bash `grep` invocations were sandbox-denied in this QA session; declaration enumeration done by hand from the Read line-numbered output (the file is 102 LOC — small enough that the hand-enumeration is exhaustive).

### Acceptance bullet audit

#### 3.2.A1 — `ArtifactRef` two-field struct in `package core`, godoc cites SPEC §3.1.1 — **pass**

`next/internal/core/artifact_ref.go:11` declares `package core`:

```go
package core
```

`next/internal/core/artifact_ref.go:24-38` declares `ArtifactRef` with exactly two exported fields and no embedded types, no unexported state, no methods declared inside the struct:

```go
type ArtifactRef struct {
	// ArtifactID is the artifact's stable identifier — ...
	ArtifactID string

	// Branch is the artifact's branch scope ...
	Branch string
}
```

Field 1: `ArtifactID string` (line 31). Field 2: `Branch string` (line 37). No other fields. No embedded type lines (a field of the form `SomeType` without an identifier — absent). The struct body lines 25-38 contain only the two field declarations + their godocs.

Godoc on lines 13-23 cites SPEC §3.1.1 explicitly at line 15:

```go
// ArtifactRef identifies an artifact (codebase, paper, mixed-content corpus)
// scoped to one branch. The (ArtifactID, Branch) pair is the **two-field
// foundation key** per SPEC §3.1.1; every Hylla type that names an artifact
```

The `String()` method on `ArtifactRef` is the only method on the type (line 54) — surfaces no hidden state, only deterministically composes the two exported fields per 3.2.A2.

**Verdict:** pass.

#### 3.2.A1b — package surface limited to the locked set, forbidden symbols absent — **pass**

Top-level declarations in `next/internal/core/artifact_ref.go` (hand-enumerated from the Read line-numbered output, since `grep -E "^(func|type|var|const) "` was sandbox-denied):

1. **L11** `package core` (package clause, not a declaration).
2. **L24** `type ArtifactRef struct` — locked-set member.
3. **L54** `func (r ArtifactRef) String() string` — locked-set member.
4. **L80** `type Version struct` — locked-set member.
5. **L102** `const OpenVersionEnd = int64(^uint64(0) >> 1)` — locked-set member.

No other top-level `func` / `type` / `var` / `const` declarations exist in the file. No `init()` function. No package-level `var` declarations. No `import` block at all (the file is stdlib-free).

Forbidden-symbols audit (PLAN.md 3.2.A1b: `ArtifactKind`, `IngestMode`, `EnrichmentMode`, `Logger`, `ArtifactRefStore`, any storage/port/interface absent):

- The strings `EnrichmentMode`, `Logger`, `ArtifactKind`, `ArtifactRefStore` appear in `artifact_ref.go` ONLY inside the package-godoc prose at lines 7-8: `"...Logger, EnrichmentMode, ArtifactKind, ArtifactRefStore, Config, ArtifactUpdatePolicy, etc.) lands in later drops..."`. These are documentation references explaining what is NOT declared here; they are not Go declarations.
- `IngestMode` does not appear in the file at all.
- No `interface` keyword in the file.
- No type alias for any forbidden symbol.

The hand-enumeration covers every top-level declaration; the four-item locked set is exactly the surface.

**Verdict:** pass.

#### 3.2.A2 — `String()` method shape + empty-branch elision godoc — **pass**

`next/internal/core/artifact_ref.go:54-59`:

```go
func (r ArtifactRef) String() string {
	if r.Branch == "" {
		return r.ArtifactID
	}
	return r.ArtifactID + "@" + r.Branch
}
```

- Signature: `func (r ArtifactRef) String() string` — value receiver (not pointer; matches Go `fmt.Stringer` conventional shape). Locked-set match.
- `r.Branch == ""` arm (lines 55-57): returns `r.ArtifactID` with no `@` suffix.
- `r.Branch != ""` arm (line 58): returns `r.ArtifactID + "@" + r.Branch` — canonical `<ArtifactID>@<Branch>` form.

Godoc on lines 40-53 explains the empty-branch elision explicitly:

```go
// String returns the canonical "<ArtifactID>@<Branch>" form when Branch is
// non-empty, and the bare "<ArtifactID>" form (with no "@" suffix) when
// Branch is empty. The empty-Branch elision is locked by SKETCH §9.3 and
// matches the current-tree String() behavior on github.com/evanmschultz/hylla.
```

Empty-ArtifactID behavior also documented (lines 45-53) — raw concatenation pick recorded inline, no panics, no sentinels.

**Verdict:** pass.

#### 3.2.A3 — `Version` separate struct with `Start int64` + `End int64`, godoc cites SPEC §3.1.2 + §3.1.13 — **pass**

`next/internal/core/artifact_ref.go:80-91`:

```go
type Version struct {
	// Start is the version at which this row first became current. SPEC
	// §3.1.13 forward-only ingest writes monotonically-increasing Start
	// values per (ArtifactID, Branch).
	Start int64

	// End is the version at which this row stopped being current, or
	// OpenVersionEnd while the row is still current (SPEC §3.1.2 schema
	// invariant: open rows carry End == OpenVersionEnd until a later
	// write closes them).
	End int64
}
```

- `Version` is a SEPARATE struct (declared at line 80, distinct from `ArtifactRef` declared at line 24) — not bare fields on `ArtifactRef`. The PLAN.md 3.2.A3 requirement that version-window state lives in its own value type is honored.
- Exported `Start int64` (line 84) + exported `End int64` (line 90). No other fields.

Godoc cites both SPEC anchors:

- SPEC §3.1.2 appears at line 62 (`"via the version_start / version_end axis per SPEC §3.1.2 schema invariant"`) and line 87 (`"or OpenVersionEnd while the row is still current (SPEC §3.1.2 schema"`) and line 77 (`"Time-travel reads (as_of_version) project a single version through this interval per SPEC §3.1.2 + §3.7"`).
- SPEC §3.1.13 appears at line 72 (`"Forward-only ingest per SPEC §3.1.13"`) and line 82 (`"§3.1.13 forward-only ingest writes monotonically-increasing Start"`).

**Verdict:** pass.

#### 3.2.A4 — `OpenVersionEnd = int64(^uint64(0) >> 1)`, godoc states equals `math.MaxInt64` — **pass**

`next/internal/core/artifact_ref.go:102`:

```go
const OpenVersionEnd = int64(^uint64(0) >> 1)
```

Exact bit-twiddle form required: `int64(^uint64(0) >> 1)` — line-by-line match.

Godoc on lines 93-101 states the equality:

```go
// OpenVersionEnd is the sentinel End value used by Version to signal a row
// is still open (not yet superseded). It evaluates to math.MaxInt64 —
// ^uint64(0) >> 1 yields the maximum positive int64 — and the rebuild's
// ingest pipeline (lands in a later drop) writes this value into
// version_end whenever a row has not yet been closed at a later version.
//
// The bit-twiddle form (rather than math.MaxInt64 directly) keeps this
// package importable without pulling math; the test suite asserts the two
// expressions agree so the constant cannot silently drift.
```

Line 94 literally says `"It evaluates to math.MaxInt64"`. Lines 99-101 record the rationale for the bit-twiddle form (avoids importing `math`) and explicitly notes the test suite enforces the equality so drift is mechanical-fail.

**Verdict:** pass.

#### 3.2.A5 — `SPEC §3.1.13` literally present ≥1 time in `artifact_ref.go` — **pass**

Sentinel `grep -E "SPEC §3\.1\.13" next/internal/core/artifact_ref.go` was sandbox-denied; line-by-line `Read` enumeration finds:

- **L21**: `// version-window-shaped lives in the separate Version type (see SPEC §3.1.2`
  Wait — that line cites §3.1.2 alone; §3.1.13 is on the next-half-of-the-godoc-block at L21 reading `"§3.1.2 and SPEC §3.1.13 forward-only ingest)"`. Let me re-quote both halves to be precise:

`next/internal/core/artifact_ref.go:20-22`:

```go
// types, no unexported state, and no methods beyond String() — anything
// version-window-shaped lives in the separate Version type (see SPEC §3.1.2
// and SPEC §3.1.13 forward-only ingest) so the foundation key keeps its
```

`next/internal/core/artifact_ref.go:72`:

```go
// Forward-only ingest per SPEC §3.1.13 means the rebuild only writes
```

`next/internal/core/artifact_ref.go:82`:

```go
// §3.1.13 forward-only ingest writes monotonically-increasing Start
```

Three occurrences of `SPEC §3.1.13` (line 21's continuation onto line 22 is the first; lines 72 and 82 each carry one). The 3.2.A5 floor (`≥1`) is exceeded by 3×.

**Verdict:** pass.

#### 3.2.A6 — test file with ≥1 `TestX`; each enumerated case has ≥1 explicit assertion — **pass**

`next/internal/core/artifact_ref_test.go` exists and contains three top-level test functions (hand-enumerated from Read):

1. **L23**: `func TestArtifactRef_String(t *testing.T)` — table-driven, 4 cases.
2. **L70**: `func TestOpenVersionEnd_EqualsMaxInt64(t *testing.T)` — single assertion.
3. **L87**: `func TestVersion_Fields(t *testing.T)` — table-driven, 3 cases.

Per R2 mitigation M22 (explicit assertions per enumerated case, not just total coverage %), each case in the spawn appendix's enumeration is checked:

**Case: `String()` empty Branch.** L36-40:

```go
{
	name: "populated_artifact_id_empty_branch",
	ref:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla-next", Branch: ""},
	want: "github.com/evanmschultz/hylla-next",
},
```

Explicit assertion at L57-59 inside the subtest loop:

```go
got := tc.ref.String()
if got != tc.want {
	t.Fatalf("ArtifactRef{%q, %q}.String() = %q, want %q", tc.ref.ArtifactID, tc.ref.Branch, got, tc.want)
}
```

The `want` is the bare `ArtifactID` (no `@` suffix) — exercises the `r.Branch == ""` arm at `artifact_ref.go:55-57`. Covered.

**Case: `String()` populated Branch.** L31-35:

```go
{
	name: "populated_artifact_id_and_branch",
	ref:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla-next", Branch: "polyglot-foundation"},
	want: "github.com/evanmschultz/hylla-next@polyglot-foundation",
},
```

`want` exercises the `r.ArtifactID + "@" + r.Branch` arm at `artifact_ref.go:58`. Covered.

**Case: `String()` empty ArtifactID (builder's option (a) raw-concat pick).** Two subtests cover this:

L41-45 — `empty_artifact_id_populated_branch`:

```go
{
	name: "empty_artifact_id_populated_branch",
	ref:  core.ArtifactRef{ArtifactID: "", Branch: "main"},
	want: "@main",
},
```

L46-50 — `zero_value`:

```go
{
	name: "zero_value",
	ref:  core.ArtifactRef{},
	want: "",
},
```

The `empty_artifact_id_populated_branch` case asserts `ArtifactRef{ArtifactID: "", Branch: "main"}.String() == "@main"` (raw concat: `"" + "@" + "main"`); the `zero_value` case asserts `ArtifactRef{}.String() == ""` (Branch == "" arm returns `""`). Both literally match the picks recorded in `BUILDER_WORKLOG.md:119` and the godoc at `artifact_ref.go:48-49`. Covered.

**Case: `OpenVersionEnd == math.MaxInt64`.** L70-75:

```go
func TestOpenVersionEnd_EqualsMaxInt64(t *testing.T) {
	t.Parallel()
	if core.OpenVersionEnd != int64(math.MaxInt64) {
		t.Fatalf("OpenVersionEnd = %d, want math.MaxInt64 = %d", core.OpenVersionEnd, int64(math.MaxInt64))
	}
}
```

Explicit equality assertion against `int64(math.MaxInt64)`. `math` import present at L8. Covered.

**Case: `Version` zero-value + populated case.** L87-127 — table-driven with three cases:

L96-101 — `zero_value`:

```go
{
	name:      "zero_value",
	v:         core.Version{},
	wantStart: 0,
	wantEnd:   0,
},
```

L102-107 — `open_row` (populated):

```go
{
	name:      "open_row",
	v:         core.Version{Start: 1, End: core.OpenVersionEnd},
	wantStart: 1,
	wantEnd:   int64(math.MaxInt64),
},
```

L108-113 — `closed_row` (extra populated case, beyond the spawn's "zero-value + populated" floor):

```go
{
	name:      "closed_row",
	v:         core.Version{Start: 5, End: 10},
	wantStart: 5,
	wantEnd:   10,
},
```

Per-case explicit assertions at L119-124:

```go
if tc.v.Start != tc.wantStart {
	t.Fatalf("Version{%d, %d}.Start = %d, want %d", tc.v.Start, tc.v.End, tc.v.Start, tc.wantStart)
}
if tc.v.End != tc.wantEnd {
	t.Fatalf("Version{%d, %d}.End = %d, want %d", tc.v.Start, tc.v.End, tc.v.End, tc.wantEnd)
}
```

Both `Start` and `End` are asserted explicitly for each of the three cases. Zero-value + populated floor exceeded (open_row + closed_row are both populated). Covered.

All five spawn-enumerated cases have ≥1 explicit assertion. No `t.Skip()` / empty / placeholder test bodies anywhere in the file.

**Verdict:** pass.

#### 3.2.A7 — `mage checkPkg internal/core` exit 0 + coverage ≥70% — **pass**

Builder worklog `BUILDER_WORKLOG.md:125` records `mage checkPkg internal/core` exit 0 with `coverage: 100.0% of statements`. Orch's spawn-appendix runtime verification independently confirms `mage check` (which subsumes `internal/core` via `./...`) cached at 100.0% on the same package. 100.0% ≥ 70.0% (PLAN.md 3.2.A7 floor) and ≥ 90% (SPEC §1.2.1 project-wide target).

Mechanism: every statement in `artifact_ref.go` is exercised — both arms of `String()` (Branch == "" and Branch != ""), plus the `OpenVersionEnd` constant evaluation, plus literal-value reads on `Version.Start` / `Version.End`. No dead code.

**Verdict:** pass.

#### 3.2.A8 — drop-end cumulative `mage check` from `next/` exit 0 — **pass**

Orch's spawn-appendix evidence: `mage check` exit 0 with `internal/core` at 100.0% (cached). Builder worklog `BUILDER_WORKLOG.md:126` independently records the same `mage check` exit 0 result post-3.2 with `cmd/hylla` testless-carved-out per SKETCH §9.5 (`packagesWithTests()` returns `{internal/core}` only, so `cmd/hylla` is excluded from the gate) and `internal/core` cached at 100.0%.

**Verdict:** pass.

### Builder pick verification

Each builder pick from `BUILDER_WORKLOG.md` § "Droplet 3.2 — Round 1" cross-checked against committed source:

- **TDD RED-GREEN observed.** Worklog L118 records `mage checkPkg internal/core` RED (`no non-test Go files in /Users/.../next/internal/core`) → implementation authored → GREEN at 100.0%. Verification mechanism is the worklog narrative — the committed source is the GREEN end-state. Plausible and consistent with the file shape. PASS.
- **Test package = `core_test` (external).** `artifact_ref_test.go:5` reads `package core_test`. Import at L11 is `"github.com/evanmschultz/hylla-next/internal/core"`. Symbol references all qualified as `core.ArtifactRef` / `core.Version` / `core.OpenVersionEnd`. External-test-package shape confirmed. PASS.
- **Empty-ArtifactID raw concatenation.** `String()` body at `artifact_ref.go:54-59` does `r.ArtifactID + "@" + r.Branch` (no validation, no sentinel). Test cases `empty_artifact_id_populated_branch` (`want: "@main"`) and `zero_value` (`want: ""`) exercise it literally. Godoc at L45-53 records the pick. PASS.
- **`Version.Open()` / `Version.Contains()` / `Parse()` skipped per YAGNI.** Hand-enumeration of top-level declarations in `artifact_ref.go` (above, 3.2.A1b) shows only `ArtifactRef`, `String()`, `Version`, `OpenVersionEnd`. No `Open`, no `Contains`, no `Parse`. PASS.

All four picks match the committed source byte-for-byte.

### Cross-cuts

#### R3 substrate — "No placeholder test files" — **honored**

`artifact_ref_test.go` contains three actual `TestX` functions, each with real assertion logic:

- `TestArtifactRef_String` (L23) — 4-case table-driven, explicit `t.Fatalf` on mismatch at L58.
- `TestOpenVersionEnd_EqualsMaxInt64` (L70) — explicit `if core.OpenVersionEnd != int64(math.MaxInt64)` at L72.
- `TestVersion_Fields` (L87) — 3-case table-driven, explicit `t.Fatalf` on both `Start` and `End` mismatches at L120 and L123.

None is empty, none is a `t.Skip()` placeholder, none is a no-op. The R3 substrate "every `*_test.go` must contain ≥1 real `TestX` function" gate fires correctly: the file has 3 such functions, each with explicit assertions. Build-tag exclusions (`//go:build never`) absent — file compiles in the default build. The R2 magefile zero-rows check (which catches placeholder bypass) would not fire here because real tests run and emit coverage.

#### Non-regression on droplet 3.1 — **clean**

`git show HEAD --stat` (commit `a172a1e95d68f5eb3e5e92811eedeac36083b34a` titled `feat(core): add ArtifactRef Version and OpenVersionEnd`) reports exactly four files touched:

```
 next/internal/core/artifact_ref.go                 | 102 +++++++++++++++++
 next/internal/core/artifact_ref_test.go            | 127 +++++++++++++++++++++
 workflow/drops/DROP_3_REBUILD_SCAFFOLD/BUILDER_WORKLOG.md     |  55 +++++++++
 workflow/drops/DROP_3_REBUILD_SCAFFOLD/PLAN.md     |   2 +-
```

`git show HEAD -- next/go.mod next/magefile.go next/cmd/hylla/main.go` returned empty (no output) — none of the three droplet-3.1 source files were modified by the 3.2 commit. 3.1 acceptance bullets 3.1.A1-A6 are non-regressed (the source bytes that produced their R1 + R2 verdicts are byte-identical post-3.2 commit).

### Verdict

**pass.**

All nine acceptance bullets (3.2.A1, A1b, A2, A3, A4, A5, A6, A7, A8) are satisfied by committed source under `next/internal/core/`. Four builder picks (TDD RED-GREEN, external test package, empty-ArtifactID raw-concat, YAGNI-skipped helpers) match the source byte-for-byte. R3 substrate ("no placeholder test files") fires correctly — three real `TestX` functions with explicit assertions per case. Droplet 3.1 non-regression confirmed via `git show HEAD --stat` + `git show HEAD -- <3.1 files>` (empty).

One small precision note (not a finding): the spawn appendix lists the test file as 113 LOC; `wc -l` reports 127 (Read shows 128 with the trailing line). The discrepancy is the LOC-vs-physical-lines convention — non-blank-non-comment lines vs raw `wc -l`. Either count satisfies the substantive 3.2.A6 requirement (file exists, has ≥1 `TestX`, every enumerated case has ≥1 explicit assertion).

The carry-forward 3.1 R1 `next/bin/hylla` `.gitignore` hygiene item (now joined by `next/cover.out` per builder worklog L142) remains open as an orchestrator Phase 6 / Phase 7 hygiene concern. Not a 3.2 acceptance gap.

### Hylla Feedback

N/A — droplet 3.2 source lives in the rebuild tree under `next/`, which is uncommitted to Hylla (the rebuild is a parallel module, not the ingested old tree). All evidence-gathering used direct `Read` on the two source files, `git show HEAD --stat` for the commit's file list, `git show HEAD -- <3.1 paths>` for non-regression, `wc -l` for line counts, and orchestrator-provided `mage check` runtime evidence cited in the spawn appendix. No Hylla queries fired during this proof review.

(Builder's own `BUILDER_WORKLOG.md` § Hylla Feedback for 3.2 R1 records one positive data point — `hylla_search_keyword(query="OpenVersionEnd", ...)` returned the old-tree `OpenVersionEnd` const cleanly — which the orchestrator should aggregate at drop end. That entry lives in the builder worklog and is not duplicated here.)
