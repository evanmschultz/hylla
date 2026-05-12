# DROP_3 — Builder QA Falsification

Append a `## Droplet N.M — Round K` section per build attempt. See `workflow/drops/WORKFLOW.md` § "Phase 5 — Build-QA (per droplet)" for what each section should contain.

## Droplet 3.1 — Round 1

- **QA Falsification agent:** `go-qa-falsification-agent`
- **Started:** 2026-05-11
- **Implementation under review:** `next/go.mod`, `next/magefile.go`, `next/cmd/hylla/main.go` (builder worklog § `## Droplet 3.1 — Round 1`).
- **Working dir:** `/Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/`
- **Counterexample numbering:** continues from C29 (last from plan-QA falsification).
- **Sandbox note:** Bash invocations of `git check-ignore`, direct `./bin/hylla` execution, and `find` were denied in this falsification session. Counterexamples below are constructed from quoted source + the one allowed `mage -l` invocation. Runtime byte-diff of `--help` and runtime probes of unknown-arg behavior remain owed to a permitted environment — flagged under Notes.

### Counterexample C30 — `CheckPkg` accepts path-escape input that runs `go test` outside `next/`

**Severity:** medium (correctness + scope-of-execution).

**Location:** `next/magefile.go:97-109`.

**Quoted code (line 97-109):**

```go
func CheckPkg(pkg string) error {
    if pkg == "" {
        return fmt.Errorf("checkPkg: pkg argument is required (e.g. `mage checkPkg internal/core`)")
    }
    target := "./" + strings.TrimPrefix(pkg, "./")
    if err := goTest(target); err != nil {
        return err
    }
    if err := goVet(target); err != nil {
        return err
    }
    return coverageGate("cover.out")
}
```

**Construction.** `mage checkPkg ../internal/core` from `next/` passes `pkg = "../internal/core"`. `strings.TrimPrefix(pkg, "./")` returns `"../internal/core"` unchanged (no `./` prefix to strip). The constructed `target` is `"./" + "../internal/core" = "./../internal/core"`. The magefile then runs `go test ./../internal/core` — a path that resolves OUTSIDE `next/` to the old-tree `internal/core` (which exists at the worktree root). On a Darwin/Linux sandbox the command resolves and runs the OLD tree's tests against the rebuild's `cover.out`, violating the SKETCH §3 module-isolation invariant ("rebuild code physically cannot import old-tree code") at the verification layer. Similar exploits: `mage checkPkg /etc` produces `./etc`, `mage checkPkg github.com/evanmschultz/hylla-next/internal/core` produces an unrecognized target.

**Why it lands.** Acceptance bullet 3.1.A2 documents the canonical argument form as "the bare import-relative path `internal/core` (no `./` prefix, no full module path)" but the magefile sanitizes ONLY the leading `./`. There is no `filepath.IsLocal` / `filepath.Clean` / prefix-relative-only check. The bullet describes a CONTRACT; the magefile does not enforce it.

**Impact.** Under normal happy-path usage (`mage checkPkg internal/core` from 3.2's build-QA) the gap is invisible. Under any path-typo or copy-paste from the old-tree's docs (`mage checkPkg ./internal/core` happens to work, but `mage checkPkg internal/core/` slips through), the verification scope drifts silently. Worst case: build-QA reports "pass" against an unrelated package.

### Counterexample C31 — Placeholder `*_test.go` file with `//go:build never` slips past the coverage gate

**Severity:** medium (the SKETCH §9.9 / CLAUDE.md M12 invariant is not mechanically enforced).

**Location:** `next/magefile.go:282-316` (`packagesWithTests`) + `next/magefile.go:254-272` (gate loop).

**Quoted code (line 300-310):**

```go
if !strings.HasSuffix(path, "_test.go") {
    return nil
}
dir := filepath.Dir(path)
rel := filepath.ToSlash(dir)
if rel == "." {
    out[modPath] = true
    return nil
}
out[modPath+"/"+rel] = true
return nil
```

**Quoted code (line 254-268):**

```go
var failures []string
for pkg, c := range pkgs {
    if !hasTests[pkg] {
        // Carve-out per SKETCH §9.5: packages with zero *_test.go files
        // are excluded from the gate.
        continue
    }
    if c.total == 0 {
        continue
    }
    pct := float64(c.covered) / float64(c.total) * 100.0
    if pct < coverageThreshold {
        failures = append(failures, fmt.Sprintf("  %s: %.1f%% < %.1f%%", pkg, pct, coverageThreshold))
    }
}
```

**Construction.** Drop a single placeholder file `next/internal/foo/foo_test.go` with the content:

```go
//go:build never
package foo
```

and a paired `next/internal/foo/foo.go`:

```go
package foo
func DoThing() int { return 42 }
```

`packagesWithTests()` walks the tree, sees `foo_test.go`, and adds `github.com/evanmschultz/hylla-next/internal/foo` to `hasTests`. The gate's `hasTests[pkg]` check at line 256 then says "yes, this package has tests, gate it." But because the file is excluded by build tag, `go test ./...` runs NO tests in `internal/foo` and writes zero coverage entries for it — so `pkgs[foo].total == 0`. Line 261's `if c.total == 0 { continue }` short-circuits the threshold check. The package gets a free pass: marked as "has tests" by the walker, but with zero actual test coverage. The 70% floor never fires.

**Why it lands.** SKETCH §9.9 says "a `*_test.go` file must contain at least one `TestX` function. Empty / skeleton test files are banned." The magefile relies on file presence + the `count > 0` short-circuit, neither of which detects build-tag exclusion or empty `TestX` sets. Acceptance bullet 3.2.A6 says future drop builders must include `≥ 1 TestX function` per file — but the GATE mechanism in `magefile.go` does not enforce it. This is exactly the C12 attack mitigated in the SKETCH by adding a CLAUDE.md rule (substrate) — the substrate is convention-only, the magefile is mechanical, and the gap between them is constructible.

**Impact.** Convention-only enforcement of a load-bearing test-presence rule. Any future drop that ships a placeholder test file gets a green build-QA. Strictly worse than the pre-mitigation state (no test file at all): a placeholder gives the FALSE signal "covered" to the gate's surface, whereas absence cleanly carves out via SKETCH §9.5.

### Counterexample C32 — `coverageGate` opens `cover.out` from CWD, not from the magefile's tree, so post-failure stale-profile reuse is constructible

**Severity:** low (fragility, not active bug under happy-path mage invocation).

**Location:** `next/magefile.go:84-108` (Check + CheckPkg both call `coverageGate("cover.out")` with a bare relative path).

**Quoted code (line 84 / 108):**

```go
return coverageGate("cover.out")
```

```go
func coverageGate(profilePath string) error {
    f, err := os.Open(profilePath)
    if err != nil {
        if errors.Is(err, fs.ErrNotExist) {
            return nil
        }
        ...
    }
```

**Construction.** Sequence: (1) `mage check` from `next/` succeeds, writing a fresh `cover.out`; (2) a builder edits a test to introduce a compile error; (3) `mage check` is re-run — `goTest("./...")` fails fast at line 79, `Check` returns. `cover.out` is the STALE profile from step (1), not a fresh write. Re-run of `mage check` after fixing the compile error works fine, but a separate stand-alone call to a function that depended on `cover.out` being current would read stale data. Not directly triggerable through the current 4-target surface, but the `cover.out` literal is hard-coded in two call sites and the magefile has no `Clean` target to evict it.

**Why it lands.** `Check` and `CheckPkg` share the same `cover.out` filename. Running `mage checkPkg internal/core` writes a SINGLE-PACKAGE profile to `cover.out`; an immediately following `mage check` overwrites it with the FULL-MODULE profile. There's no isolation. Acceptance bullets don't require this isolation, but the SKETCH §6 "default verification target" framing assumes `cover.out` semantically represents the latest mage target's run. The shared filename is a coupling.

**Impact.** Today: zero, because both Check and CheckPkg always run `go test` before reading the profile, so the profile is fresh-on-success. Tomorrow: any future helper that reads `cover.out` standalone (e.g. a `Coverage()` reporting target) would inherit the shared-file fragility.

### Counterexample C33 — `Check` returns early on test failure, bypassing `go vet` — diverges from SKETCH §6 prose ("test PLUS vet")

**Severity:** low (idiomatic Go fail-fast, but documented prose says both run).

**Location:** `next/magefile.go:77-85`.

**Quoted code:**

```go
func Check() error {
    if err := goTest("./..."); err != nil {
        return err
    }
    if err := goVet("./..."); err != nil {
        return err
    }
    return coverageGate("cover.out")
}
```

**Construction.** Introduce a vet-only failure (e.g. `fmt.Sprintf("%s", 42)` — type-mismatch vet warning) AND a test failure in the same package. `mage check` reports the test failure and returns; the vet failure is never surfaced. The user fixes the test, re-runs, and the vet warning appears as if it materialized after the fix.

**Why it lands.** SKETCH §6 says "runs `go test -race -coverprofile -covermode=atomic ./...` + `go vet ./...`" — the `+` reads as conjunction (both run). PLAN.md acceptance 3.1.A4 says "`go vet ./...` (invoked inside `mage check`) passes clean" — passive voice, not "always invoked." Builder discretion landed on fail-fast which is idiomatic Go. But the divergence from the prose interpretation is real and the worklog does not call out this design pick.

**Impact.** Cosmetic / UX. The user sees errors one cascade at a time instead of in a single pass. Common Go convention; would only matter if downstream tooling assumed `mage check` ran vet on every invocation.

### Counterexample C34 — `coverageGate` line parsing silently `continue`s on any malformed line, masking profile corruption

**Severity:** low (resilient parser silently swallows broken input).

**Location:** `next/magefile.go:188-217`.

**Quoted code:**

```go
spaceIdx := strings.IndexByte(line, ' ')
if spaceIdx < 0 {
    continue
}
fileLoc := line[:spaceIdx]
rest := strings.TrimSpace(line[spaceIdx+1:])
fields := strings.Fields(rest)
if len(fields) != 2 {
    continue
}
numStmts, err := strconv.ParseInt(fields[0], 10, 64)
if err != nil {
    continue
}
count, err := strconv.ParseInt(fields[1], 10, 64)
if err != nil {
    continue
}
```

**Construction.** Hand-craft a corrupt `cover.out` with one valid line and 100 malformed lines. The gate reads it, silently skips every malformed line, computes coverage based on the single valid line, and reports a verdict. There's no audit log entry, no warning, no `failures` accumulation for parse errors. A future tooling change that subtly breaks profile format (e.g. `go test` flag change) would degrade the gate's accuracy without any visible signal.

**Why it lands.** Five `continue` paths suppress every parse error. Idiomatic Go style says either propagate or log, not silently drop. The magefile chose silent-drop which the SKETCH does not mandate.

**Impact.** Diagnostic quality only. Not a correctness bug under normal `go test` output; a defensive logging tweak (e.g. `fmt.Fprintf(os.Stderr, "coverage: skipping malformed line %q\n", line)` once per skip) would not hurt readability and would catch future Go version coverage-format drift.

### Counterexample C35 — `CheckPkg` argument form `internal/core` parses module-rooted, but the `target` constructed is `./internal/core` — only valid when CWD = `next/`. No CWD check.

**Severity:** low (build-QA always runs `mage <target>` from `next/`, so CWD is implicit; but the magefile doesn't assert).

**Location:** `next/magefile.go:101-108` + `next/magefile.go:282-316`.

**Construction.** Imagine a future CI script that uses `mage -d next checkPkg internal/core` instead of `cd next && mage checkPkg internal/core`. Mage's `-d` flag invocation behavior is to chdir before running, so the relative target `./internal/core` resolves correctly — but `readModulePath("go.mod")` and `packagesWithTests()` both use bare relative paths inside the magefile. If a future drop introduces a mage target that runs from elsewhere or imports the magefile as a library (mage supports both), these relative paths break.

**Why it lands.** `coverageGate()` calls `readModulePath("go.mod")` (line 283) — bare relative. `packagesWithTests()` calls `filepath.WalkDir(".", ...)` (line 288) — bare relative. Both depend on CWD being `next/`. No explicit assertion.

**Impact.** Minor. Builder discretion is implicitly "always run from `next/`," and `mage` enforces that by default. Acceptance bullets pass under current usage.

### Mitigations

| C# | Fix | Owner | Scope |
|---|---|---|---|
| C30 | Reject inputs containing `..`, leading `/`, or matching the module path prefix in `CheckPkg`. Concrete: after `target := "./" + strings.TrimPrefix(pkg, "./")`, add `if !filepath.IsLocal(strings.TrimPrefix(target, "./")) || strings.Contains(pkg, "..") { return fmt.Errorf("checkPkg: pkg must be a relative path inside next/ (got %q)", pkg) }`. Update godoc on `CheckPkg` to name the constraint. | builder | local to `next/magefile.go:97-101`. |
| C31 | Either (a) extend `packagesWithTests()` to read each candidate `*_test.go` and reject `//go:build never` / files with zero `func Test*` matches, OR (b) drop the file-presence carve-out in favor of "package appears in `cover.out` with `total > 0`." Option (a) preserves the SKETCH §9.5 intent (testless packages skipped). Option (b) is simpler but lumps "no tests" with "tests that ran and produced zero stmts." Recommendation: (a). Concrete: in the file-walk add `b, _ := os.ReadFile(path); if !regexp.MustCompile("(?m)^func\\s+Test[A-Z]\\w*\\s*\\(").Match(b) { return nil }` before adding to the set. | builder | local to `next/magefile.go:282-316`. |
| C32 | Add a `Clean()` mage target that removes `cover.out` + `bin/`. Optional secondary: parameterize the profile filename per target (`cover-check.out`, `cover-pkg.out`) so the two targets don't share state. Lower priority — not a constructible failure today. | builder, lower-priority | local to `next/magefile.go`. |
| C33 | Either (a) accept the fail-fast behavior + document it in the `Check` godoc ("test failures short-circuit before vet") and align SKETCH §6 prose, OR (b) collect both errors and surface a multi-error. Recommendation: (a) with the godoc note — idiomatic, no behavior change. | builder | godoc-only at `next/magefile.go:77` + a 1-line update to `SKETCH.md` §6 if the orchestrator wants prose-alignment. |
| C34 | Add `fmt.Fprintf(os.Stderr, "coverage: skipping malformed line: %q\n", line)` at each `continue` path inside the parser block. One-line-per-continue. | builder, optional | local to `next/magefile.go:200-217`. |
| C35 | Add a one-line guard at the top of `coverageGate` and `packagesWithTests`: `if _, err := os.Stat("go.mod"); err != nil { return fmt.Errorf("magefile must be invoked from next/ (no go.mod in CWD)") }`. Optional. | builder, optional | local. |

### Notes / future-drop flags (not counterexamples against droplet 3.1)

- **Cross-platform binary path (Pass D #12).** `next/magefile.go:57` writes `filepath.Join(binDir, "hylla")`. On Windows this is `bin\hylla` with no `.exe` extension. Go's linker on Windows synthesizes `.exe` when `-o` does not end in `.exe`, so the actual binary is `bin\hylla.exe` — and `./bin/hylla` doesn't resolve at the shell. Acceptance bullet 3.1.A3's `--help` byte-diff sentinel needs a Windows-aware path resolution if release-flow drops eventually target Windows. Flag to orchestrator as a future-drop hygiene item, not a droplet 3.1 fix.
- **Runtime byte-diff of `--help` not executable in this falsification session.** Bash invocations of `./bin/hylla --help`, `-h`, no-args, `foo`, and `--invalid` were denied. Source-level analysis confirms `main.go:24-32` has exactly one stdout write (`fmt.Fprint(os.Stdout, "hylla CLI\n")`) with no other writes and no branching on args. The builder's worklog acknowledges this verification gap and asks build-QA to close it in a permitted environment. Recommendation: orchestrator runs the diff once before declaring droplet 3.1 `done`.
- **`mage -l` output cosmetic.** Confirmed by direct invocation in this session: exactly four targets (`build`, `check*`, `checkPkg`, `fix`) with `check*` marked default. The `checkPkg` summary line is truncated at `e.g.` in mage's narrow rendering — cosmetic only, the godoc is intact in the source file.
- **`next/README.md` (1.9K) and `next/cover.out` (150B) present in `next/`** but not listed in droplet 3.1's `Paths`. `README.md` pre-dates droplet 3.1 (DROP_1 scaffolding). `cover.out` is the build artifact emitted by `mage check`, gitignored at worktree-root `.gitignore` line 12 (`*.out`). `next/bin/` is gitignored at `.gitignore` line 54 (`/next/bin/`, anchored). Acceptance bullet 3.1.A6 is satisfied.

### Verdict

**`pass-with-mitigations`.**

Rationale. The implementation satisfies every droplet 3.1 acceptance bullet on the happy path (verified by source quoting + the one allowed `mage -l` run + the builder worklog's reported mage targets). Two counterexamples are CONSTRUCTIBLE and worth addressing (C30 path-escape + C31 placeholder-test bypass) — both have local, scoped fixes inside `next/magefile.go`. The remaining four (C32-C35) are fragility flags / docs-alignment items, not active bugs. None require a redesign of the magefile or `main.go`. None require touching `go.mod` or any file outside the three already in droplet 3.1's Paths.

**Routing.** Orchestrator should either (a) spawn a follow-up builder droplet (3.1.b) inside DROP_3 to land C30 + C31 fixes before drop close, OR (b) defer to a separate hardening drop. Recommendation: (a) — the magefile is load-bearing across every future drop on this branch, and C31 silently neutralizes the SKETCH §9.9 / CLAUDE.md M12 placeholder-test ban.

---

## 1. Findings

- 1.1 The three deliverable files (`next/go.mod`, `next/magefile.go`, `next/cmd/hylla/main.go`) exist and match the builder worklog's reported shape. `go.mod` declares `go 1.26.1` (≥ acceptance floor). `main.go` is 32 lines, stdlib-only, exactly one `os.Stdout` write of `"hylla CLI\n"`. `magefile.go` is 338 lines, stdlib-only, exactly four exported target functions (`Build`, `Check`, `CheckPkg`, `Fix`) with `Default = Check` declared at line 28.
- 1.2 `mage -l` from `next/` returned exactly four targets (`build`, `check*`, `checkPkg`, `fix`) — verified by direct invocation, not just by builder claim. Acceptance bullet 3.1.A2 confirmed.
- 1.3 Two CONSTRUCTIBLE counterexamples land against magefile behavior: C30 (`CheckPkg ../internal/core` escapes the rebuild tree) and C31 (a `//go:build never` test file with `package` declaration silently bypasses the coverage gate's 70% floor — neutralizing SKETCH §9.9 / CLAUDE.md M12).
- 1.4 Four lower-severity fragility flags landed (C32-C35) covering stale-profile reuse, fail-fast-vs-prose divergence, silent parse-error swallowing, and CWD-implicit relative paths. None require source changes for droplet 3.1 acceptance; all are scoped to single-line fixes in `magefile.go`.
- 1.5 Runtime byte-diff of `--help` / `-h` / no-args / unknown-arg behavior NOT verified in this falsification session — Bash invocations of `./bin/hylla` were denied. Source-level analysis is dispositive (one unconditional stdout write, no branching) but a permitted environment should run the diff before drop close to fully close 3.1.A3.

## 2. Counterexamples

- 2.1 C30 — `CheckPkg` argument sanitization gap accepts path-escape input (`../internal/core`, `/etc`, etc.) and runs `go test` outside `next/`. Construction quoted at `next/magefile.go:101`. Mitigation: add `filepath.IsLocal` / `..`-rejection guard.
- 2.2 C31 — Placeholder `*_test.go` with `//go:build never` slips past the coverage gate because `packagesWithTests()` only checks file presence, and the gate's `total == 0` short-circuit skips the package. Construction quoted at `next/magefile.go:300-310` + `next/magefile.go:254-272`. Mitigation: extend `packagesWithTests()` to require a `func TestX(` match per file.
- 2.3 C32-C35 — Fragility flags (stale-profile coupling, fail-fast vs prose, silent parse-skip, CWD-implicit paths). Each scoped, none load-bearing for droplet 3.1.

## 3. Summary

**Verdict: `pass-with-mitigations`.**

Droplet 3.1's acceptance bullets are met on the happy path. C30 + C31 are constructible counterexamples worth landing before drop close — both are local, scoped magefile changes (~5 LOC each) that do not touch the droplet's other deliverables. Recommend orchestrator spawn a follow-up 3.1.b builder droplet to land both mitigations before transitioning to droplet 3.2.

## TL;DR

- T1 Three deliverables present + match worklog; `mage -l` direct invocation confirms exactly four targets; magefile + main.go are stdlib-only; runtime `--help` byte-diff deferred (sandbox denial).
- T2 Two CONSTRUCTIBLE counterexamples (C30 path-escape in `CheckPkg`, C31 placeholder-test `//go:build never` bypass of the coverage gate) plus four lower-severity fragility flags.
- T3 Verdict `pass-with-mitigations`; orchestrator should land C30 + C31 fixes (each ~5 LOC in `next/magefile.go`) as a 3.1.b builder droplet before drop close.

## Droplet 3.1 — Round 2

- **QA Falsification agent:** `go-qa-falsification-agent`
- **Started:** 2026-05-11
- **Implementation under review:** R2 patch to `next/magefile.go` (commit `0576e58` — `fix(next): magefile checkpkg path guard and coverage zero-rows gate`), per BUILDER_WORKLOG.md § `## Droplet 3.1 — Round 2`.
- **Working dir:** `/Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/`
- **Counterexample numbering:** continues from C35 (last from R1).
- **Scope guard observed:** C32–C35 not re-fired per orchestrator directive.
- **Evidence basis:** direct Read of `next/magefile.go` (358 lines), `go doc path/filepath.IsLocal` (stdlib-confirmed contract), `git log --oneline next/magefile.go` (confirms R2 commit), `git status` (working tree clean → scaffold scrub verified).

### Pass A — C30 / C31 Mitigation Falsification

#### C30 attack candidates

**A1 — `filepath.IsLocal` rejects `..`-bearing inputs lexically.**
- Input: `mage checkPkg internal/../../escape`.
- `go doc path/filepath.IsLocal` (verbatim): "is within the subtree rooted at the directory in which path is evaluated … If IsLocal(path) returns true, then Join(base, path) will always produce a path contained within base and Clean(path) will always produce an unrooted path with no `..` path elements."
- `Clean("internal/../../escape")` → `"../escape"` — contains `..` → IsLocal returns false → guard at `next/magefile.go:112` rejects with `"checkPkg: %q is not a local package path (must be inside next/)"`.
- **Verdict: defeated.**

**A2 — Absolute path.**
- Input: `mage checkPkg /tmp/foo`.
- IsLocal: false (absolute). Guard rejects.
- Builder's R2 worklog (`BUILDER_WORKLOG.md:73`) shows this case running and producing `checkPkg: "/tmp/foo" is not a local package path`.
- **Verdict: defeated.**

**A3 — Empty input.**
- Input: `mage checkPkg ""`.
- Magefile line 109–110 special-cases empty with a distinct message: `"checkPkg: pkg argument is required (e.g. \`mage checkPkg internal/core\`)"`.
- IsLocal would also reject empty (per doc: "is not empty"), so the order is `pkg == ""` first (better UX), then the combined guard. Two distinct error messages for the two distinct misuse modes.
- **Verdict: defeated.**

**A4 — Whitespace-only input.**
- Input: `mage checkPkg "   "`.
- `pkg == ""` → false (3 chars). `ContainsRune(":")` → false. `IsLocal("   ")` → **true** (3 spaces is a valid-shape local filename — not absolute, not empty, not Windows-reserved, no `..`). `Clean("   ")` → `"   "` (Clean does NOT trim whitespace) — not equal to `"."`.
- Guard accepts. Target: `"./" + "   "` = `"./   "`. `go test ./   ` is invoked; `go test` will fail with a directory-not-found error.
- This is a UX failure (confusing error from `go test` rather than a clean error from the guard), not a security failure — `go test` does not escape `next/`. The package-not-found error is the actual outcome, not silent acceptance.
- **Verdict: theoretical-only** (UX wart, not a bypass). Optional follow-up: `strings.TrimSpace(pkg)` before the empty check would give a clean error path. Not blocking.

**A5 — Symlink inside `next/`.**
- Setup: `ln -s /tmp/bar next/foo`, then `mage checkPkg foo`.
- IsLocal documentation (verbatim): "IsLocal is a purely lexical operation. In particular, it does not account for the effect of any symbolic links that may exist in the filesystem."
- Guard accepts (IsLocal is lexically-clean). `go test ./foo` follows the symlink → tests run against `/tmp/bar`.
- **Constructible** but the threat model for a dev-tool magefile in a private dev-only repo is low. Hylla rebuild has no policy of dev-machine symlinks under `next/`. Even if exploited, it requires either (a) a malicious symlink already on disk, or (b) the dev to type a weird path themselves.
- **Verdict: theoretical-only (deferred-area note).** Hardening would require a filesystem `EvalSymlinks` + prefix check inside `CheckPkg` — overkill for the threat model. Same family as the C35-deferred CWD/relative-path fragility.

**A6 — Trailing slash `internal/core/`.**
- Input: `mage checkPkg internal/core/`.
- IsLocal: true. Clean: `"internal/core"`. Not `.`. Guard accepts.
- `strings.TrimPrefix("internal/core/", "./")` → unchanged (no `./` prefix). Target: `"./internal/core/"`. `go test` accepts trailing-slash relative paths.
- **Verdict: defeated** (passes correctly).

**A7 — `.//foo` (double slash after `./`).**
- Input: `mage checkPkg .//foo`.
- IsLocal: true. Clean: `"foo"`. Not `.`. Guard accepts.
- TrimPrefix strips `./` once → `"/foo"`. Target: `"./" + "/foo"` = `".//foo"`. Passed to `go test`, which will Clean it again internally to `./foo`.
- **Verdict: defeated** (cosmetic oddity, not a bypass).

**A8 — Unicode fullwidth slash `／`.**
- Input: `mage checkPkg ／foo`.
- `／` (U+FF0F) is not a path separator on Unix; Go's `path/filepath` does not normalize it. IsLocal: true. Clean: `"／foo"`. Not `.`. Guard accepts.
- Target: `"./" + "／foo"` = `"./／foo"`. `go test` looks for a directory literally named `／foo` — fails with not-found.
- **Verdict: theoretical-only** (not a bypass).

#### C31 attack candidates

**A9 — Variant A: `t.Skip()` everywhere.**
- File: `internal/foo/foo_test.go` with `func TestX(t *testing.T) { t.Skip("skip all") }` plus production `internal/foo/foo.go` with `func DoThing() int { return 42 }`.
- `go test` compiles and runs `TestX`, which immediately skips. Coverage profile entries exist for `DoThing` with count=0 (statement present but not exercised).
- `pkgs[foo].total = 1, covered = 0`. New zero-rows check: `c.total == 0` → false (total IS > 0). Falls through to 70% gate → `0.0% < 70.0%` → fails.
- **Verdict: defeated** (existing 70% gate catches; new check not even needed).

**A10 — Variant B: external test package `package foo_test`.**
- File: `internal/foo/foo_test.go` declares `package foo_test` (external test package).
- `packagesWithTests()` keys on `filepath.Dir(path)` (line 324), not on parsed package declaration. So the file at `internal/foo/foo_test.go` maps to import path `.../internal/foo` regardless of `package foo` vs `package foo_test`.
- `go test ./...` includes external test packages in the same target. Coverage rows go to the production package's import path. Semantically equivalent to in-package tests for the gate.
- **Verdict: defeated.**

**A11 — Variant C: only `BenchmarkX`, no `TestX`.**
- File: `internal/foo/foo_test.go` with only `func BenchmarkX(b *testing.B) { ... }` (no `TestX`).
- By default `go test` does NOT run benchmarks (requires `-bench=...`). The benchmark file compiles, test binary runs zero functions. Production statements still have profile entries with count=0.
- If production has statements: 70% gate fires with `"X: 0.0% < 70.0%"`.
- If production has zero statements: new zero-rows check fires with `"no test functions ran (placeholder-test? excluded by build tag?)"`.
- Either path: fails the gate. **Verdict: defeated** for the bypass attack, but see C36 below — the second error message is misleading when in fact a `BenchmarkX` exists (it ran zero functions because benchmarks-by-default-disabled, not because of a build tag or placeholder).

**A12 — Variant D: test file with `package different`.**
- Same conclusion as A10 — the walker keys on directory, not on parsed package. **Defeated.**

#### Pass A summary

R2's mitigations close every constructible bypass against C30 and C31 within the dev-tool threat model. Two areas remain noted but not landed: A4 (whitespace UX) and A5 (symlink lexical-only IsLocal — deferred-area, related to C35). One landed finding emerges from A11: the new check's error message is misleading in a benign edge case (see C36 below).

### Pass B — New R2 Surface

#### C36 — Zero-statement production package with a real `TestX` trips the new check with a misleading error

**Severity:** low (diagnostic-quality / error-message accuracy, not correctness bypass).

**Location:** `next/magefile.go:279-289` (the new R2 loop).

**Quoted code (lines 279-289):**

```go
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

**Construction.** Create a package whose production code has zero coverage-instrumented statements but whose test file declares real `TestX` functions:

```go
// next/internal/codes/codes.go
package codes

const (
    OK   = 1
    Fail = 2
)
```

```go
// next/internal/codes/codes_test.go
package codes

import "testing"

func TestConstantsAreStable(t *testing.T) {
    if OK != 1 { t.Fatalf("OK changed") }
    if Fail != 2 { t.Fatalf("Fail changed") }
}
```

`go test ./...` compiles and runs `TestConstantsAreStable` (real test, real assertions, passes). Coverage profile: Go's `-coverprofile` only emits entries for **statements**; constant declarations don't generate statements. So `pkgs["internal/codes"]` is either absent or `total == 0`.

`packagesWithTests()` adds `.../internal/codes` to `hasTests` (file at line 324 detected). The new loop hits the `!ok || c.total == 0` branch and appends the failure message `"internal/codes: *_test.go files present but no test functions ran (placeholder-test? excluded by build tag?)"`.

**Two problems:**
1. **False rejection** of a legitimate testing pattern (asserting constants / types / wire-format invariants in a package with no executable statements). The R2 fix is *stricter* than SKETCH §9.9's intent ("a `*_test.go` file must contain at least one `TestX` function"). This package satisfies that — it has a real `TestX`.
2. **Misleading error message** — "no test functions ran" is literally false. `TestConstantsAreStable` ran and passed.

**Why it lands.** R2's check conflates "package has zero coverage rows in profile" with "no test functions ran." These are not equivalent. Coverage row absence can be caused by (a) build-tag-excluded test files [the original C31 case], (b) `TestX` functions that exist but skip immediately [defeated by 70% gate], (c) production code with zero coverage-instrumented statements [this case — a real testing scenario].

**Impact.** Low today: hylla's rebuild has no zero-statement packages yet. Medium tomorrow: when a future drop adds a sentinel-error package, a constants package, or an interface-only package with conformance tests asserting type-implementation, it will fail `mage check` for the wrong reason. Build-QA agents reading the error will hunt for a non-existent "placeholder test" or "build tag exclusion" while the real cause is "no statements to instrument."

**Verdict: `landed`** (low severity — error-message accuracy + over-strict rejection of a legitimate testing pattern).

#### B-attack #2 — Loop direction change does not affect cross-package coverage attribution

**Construction.** Package `internal/foo` has zero `_test.go` files but is exercised by `internal/bar/bar_test.go` calling `foo.DoThing()`. Coverage profile includes `internal/foo` with `count > 0` for the exercised statements.

Pre-R2: outer loop iterated `pkgs` (which includes `internal/foo`), checked `!hasTests["internal/foo"]` → true → continue. Skipped.

Post-R2: outer loop iterates `hasTests` (which does NOT include `internal/foo`). Never checked. Skipped.

Net behavior: identical. Cross-package coverage attribution is still ignored — by design per SKETCH §9.5 (carve-out by file presence, not coverage presence). **Defeated.**

#### B-attack #3 — `filepath.IsLocal` accepts `.` and `./`; R2 specifically rejects `Clean(pkg) == "."`

**Verification.** Per `go doc path/filepath.IsLocal` semantics + the magefile line 112: `filepath.Clean(pkg) == "."` is the explicit reject. So `mage checkPkg .` and `mage checkPkg ./` both fail the guard cleanly:
- `Clean(".")` → `"."` → matches reject.
- `Clean("./")` → `"."` → matches reject.
- `Clean("./.")` → `"."` → matches reject.

This closes the "run go test against next/ itself" surface that `mage check` already covers. **Correctly enforced.**

#### B-attack #4 — `CheckPkg` error message implies CWD = `next/`

**Construction.** Error message text: `"checkPkg: %q is not a local package path (must be inside next/)"`. This implies the magefile assumes CWD is `next/`. If `mage -d next checkPkg internal/core` is run from elsewhere, mage's `-d` flag chdirs first, so CWD is effectively `next/` by the time the magefile executes. So the implication is accurate in practice.

This is a re-emergence of C35's deferred-area concern. Per orchestrator directive, NOT re-fired. **Deferred-area note, not landed as new counterexample.**

#### B-attack #5 — `IsLocal` does not normalize `.//foo`, `foo//bar`, double-slash patterns

See A7 / A8 above. All produce malformed but non-escaping inputs to `go test`. **Theoretical-only.**

#### B-attack #6 — Race / parallelism in zero-rows check

The new check runs sequentially after `goTest` completes. `coverageGate` reads `cover.out` (single file, single reader). `packagesWithTests()` walks the tree (single walker). No concurrency surface. **Not applicable.**

#### B-attack #7 — Walker traversal: hidden directories + `bin` skipped

Confirmed at magefile lines 313-318 — `bin`, `vendor`, and any directory starting with `.` (other than `.` itself) are skipped via `fs.SkipDir`. So `next/bin/`'s build artifacts and `.git/` / `.idea/` etc. are excluded from the test-file walk. **Correct.**

#### B-attack #8 — Builder claim "scaffold scrubbed" — verified

`git status` from the polyglot-foundation root reports working tree clean. `git ls-files next/` returns four entries: `next/README.md`, `next/cmd/hylla/main.go`, `next/go.mod`, `next/magefile.go`. No `next/internal/` content tracked OR untracked. The R2 worklog claim at `BUILDER_WORKLOG.md:67-68` ("Scrub: removed both files via `rm`, removed empty `next/internal/dummy/` + `next/internal/` directories via `rmdir`") is verified. **No counterexample.**

### Mitigations

| C# | Fix | Owner | Scope |
|---|---|---|---|
| C36 | Tighten the zero-rows error message + branch. Two paths: (a) **Refine the message** — change to `"%s: *_test.go files present but no statements instrumented (zero-statement package? all tests skipped?)"` so the diagnostic doesn't lie about test-function execution. (b) **AST-validate** — extend `packagesWithTests()` to require `(?m)^func\s+Test[A-Z]\w*\s*\(` to match in at least one `_test.go` file per package (the R1 C31 mitigation option (a) the builder explicitly deferred). Option (b) closes both C31 and C36 at the AST layer instead of the coverage-rows layer: a real `TestX` plus a zero-statement production package would pass cleanly, while a `//go:build never` placeholder would still be rejected at file-walk time. Recommend (b) for full closure; (a) is the minimum surface fix if the builder wants to keep the coverage-rows approach. | builder, optional | local to `next/magefile.go:279-289` + `next/magefile.go:303-337`. |

### Verdict

**`pass-with-mitigations`.**

R2's C30 + C31 mitigations close every constructible bypass within the dev-tool threat model. Eight Pass A attack candidates exhaustively probed; all defeated, with two `theoretical-only` notes (A4 whitespace UX, A5 symlink lexical-only — the latter is a C35-family deferred area).

One new finding (C36) lands against the R2 zero-rows check: a legitimate testing pattern (real `TestX` against a zero-statement production package like a constants-only or types-only package) is rejected with a misleading error. Severity is low — no constructible failure in DROP_3's current tree (no zero-statement packages exist yet), but a foreseeable failure mode for any future drop adding a sentinel-error / constants / interface-only package. Not blocking R2 close; mitigation is a 1-line message tweak OR a more thorough AST-based fix (R1 C31 option (a) the builder explicitly deferred to a future drop).

**Routing.** R2 fixes are commit-clean (`0576e58`), working tree clean, scaffold scrubbed. C36 can be landed in a follow-up R3 if the orchestrator wants both error-message accuracy and the AST-based tightening; otherwise defer to a future hardening drop. The droplet 3.1 implementation is ready to transition to drop close (Phase 6) on the C30 + C31 axis.

### Hylla Feedback

None — R2 falsification is a narrow Go magefile review in a fresh module. Evidence sourced from: direct `Read` of `next/magefile.go`, `go doc path/filepath.IsLocal` (stdlib, not Hylla scope), `git log --oneline` / `git status` / `git ls-files` (git, not Hylla scope), R1 prior counterexamples in `BUILDER_QA_FALSIFICATION.md` (same file, append-only audit trail). No Hylla queries fired during R2.
