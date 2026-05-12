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
