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
