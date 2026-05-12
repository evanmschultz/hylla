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

## Droplet 3.2 — Round 1

- **QA agent:** `go-qa-falsification-agent`
- **Started:** 2026-05-11
- **Implementation under review:** `next/internal/core/artifact_ref.go` (102 LOC) + `next/internal/core/artifact_ref_test.go` (127 LOC).
- **Builder claims under attack:** PLAN.md droplet 3.2 acceptance bullets 3.2.A1, 3.2.A1b, 3.2.A2, 3.2.A3, 3.2.A4, 3.2.A5, 3.2.A6, 3.2.A7, 3.2.A8.
- **Evidence sources:** direct `Read` of both source files end-to-end; `Read` of `BUILDER_WORKLOG.md` § Droplet 3.2 — Round 1; `Read` of `PLAN.md` droplet 3.2 row; in-head Go constant-evaluator trace for the `OpenVersionEnd` bit-twiddle. Bash `grep` permission was denied throughout this round — every sentinel grep enumerated in PLAN.md (3.2.A1b, 3.2.A5) was discharged by literal line-by-line read of the 102-line source file. The Read inspection is the authoritative audit; the grep sentinel would return the same matches.

### Counterexamples attempted

Sixteen Pass A / B / C / D attacks probed. **Zero CONFIRMED counterexamples.** All defeated. Per the spawn appendix, REFUTED attacks land here as numbered entries C37–C52 (continuing from C36 in droplet 3.1 R2) so the audit trail is complete.

#### C37 — 3.2.A1 ArtifactRef field-count exploit (Pass A.1)

**Attack:** find a third exported or unexported field, an embedded type, or a tag-only field on `ArtifactRef`.

**Evidence:** `next/internal/core/artifact_ref.go:24-38`. The struct body:

```go
type ArtifactRef struct {
    // ArtifactID is the artifact's stable identifier — ...
    ArtifactID string

    // Branch is the artifact's branch scope ...
    Branch string
}
```

Two exported `string` fields. No embedded types. No unexported fields. No struct tags. `ArtifactRef` opens on `next/internal/core/artifact_ref.go:24` and closes on `next/internal/core/artifact_ref.go:38`; the only declarations between those lines are godoc comments and the two named fields. **REFUTED.**

#### C38 — 3.2.A2 String() godoc claims something the implementation does not deliver (Pass A.3)

**Attack:** the `String()` godoc on `next/internal/core/artifact_ref.go:40-53` could claim properties (URL-safe, valid identifier, escape rules) that the body on lines 54-59 doesn't enforce.

**Evidence:** the godoc reads "returns the canonical `<ArtifactID>@<Branch>` form when Branch is non-empty, and the bare `<ArtifactID>` form (with no `@` suffix) when Branch is empty" (`artifact_ref.go:40-43`), plus the empty-ArtifactID pick (lines 45-53). The body:

```go
func (r ArtifactRef) String() string {
    if r.Branch == "" {
        return r.ArtifactID
    }
    return r.ArtifactID + "@" + r.Branch
}
```

Body matches godoc exactly: `Branch == ""` returns `r.ArtifactID` bare; `Branch != ""` returns `r.ArtifactID + "@" + r.Branch`. No URL-safety / escape / identifier-validity claim in the godoc; no such claim violated by the body. **REFUTED.**

#### C39 — 3.2.A3 Version field-count exploit (Pass A.4)

**Attack:** find unexported fields, embedded types, or extra exported fields on `Version`.

**Evidence:** `next/internal/core/artifact_ref.go:80-91`. The struct body:

```go
type Version struct {
    // Start is the version at which this row first became current. ...
    Start int64

    // End is the version at which this row stopped being current, ...
    End int64
}
```

Exactly two exported `int64` fields. No embedded types. No unexported fields. No struct tags. **REFUTED.**

#### C40 — 3.2.A4 OpenVersionEnd constant-evaluator drift (Pass A.5)

**Attack:** `const OpenVersionEnd = int64(^uint64(0) >> 1)` could fail to evaluate to `math.MaxInt64` due to Go's untyped-constant evaluation rules.

**Evidence:** `next/internal/core/artifact_ref.go:102`:

```go
const OpenVersionEnd = int64(^uint64(0) >> 1)
```

Constant evaluator trace: `uint64(0)` is typed `uint64` zero (0x0000000000000000). `^uint64(0)` is the bitwise complement, which for `uint64` is `0xFFFFFFFFFFFFFFFF` = `2^64 - 1`. `>> 1` shifts right one bit: `0x7FFFFFFFFFFFFFFF` = `2^63 - 1` = `9223372036854775807`. `int64(...)` cast is valid since `2^63 - 1` is representable as `int64`. Final value: `9223372036854775807` = `math.MaxInt64`. The implementation is correct.

The double-guard is also present: `next/internal/core/artifact_ref_test.go:70-75` `TestOpenVersionEnd_EqualsMaxInt64` asserts `core.OpenVersionEnd == int64(math.MaxInt64)` at test time, so even a future drift in Go's constant rules (highly unlikely) would be caught immediately. **REFUTED.**

#### C41 — 3.2.A5 SPEC §3.1.13 cite scattered outside version-window godoc (Pass A.6)

**Attack:** sentinel grep `grep -E "SPEC §3\.1\.13"` returns ≥1 match, but if every match is in a package-level comment or unrelated godoc, the SKETCH intent (forward-only invariant cited in the version-window type's contract) is violated.

**Evidence:** read of `next/internal/core/artifact_ref.go` end-to-end shows four literal `SPEC §3.1.13` occurrences:

- Line 21 — inside `ArtifactRef` godoc block (lines 13-23): "version-window-shaped lives in the separate Version type (see SPEC §3.1.2 and SPEC §3.1.13 forward-only ingest)". Frames the boundary between `ArtifactRef` and `Version`.
- Line 72 — inside `Version` godoc block (lines 61-79): "Forward-only ingest per SPEC §3.1.13 means the rebuild only writes monotonically-increasing Start values per (ArtifactID, Branch)". This is the version-window type's contract godoc cite — the SKETCH-intent target.
- Line 82 — inside the `Start` field godoc (lines 81-84): "SPEC §3.1.13 forward-only ingest writes monotonically-increasing Start values per (ArtifactID, Branch)". This is on the version-window field godoc.
- Test file `next/internal/core/artifact_ref_test.go:66` — inside `TestOpenVersionEnd_EqualsMaxInt64` godoc: "SPEC §3.1.13 forward-only ingest treats OpenVersionEnd as the sentinel".

Two of the three production-source cites (lines 72, 82) are inside the `Version` type's godoc — exactly where the SKETCH §8.8 intent locates them. The third (line 21) frames the boundary. The cite distribution matches the intent; no floating cite outside contract godoc. **REFUTED.**

#### C42 — 3.2.A6 table-driven test case without assertion (Pass A.7)

**Attack:** a table-driven test case can be enumerated in the `cases` slice but the loop body can silently skip the assertion (e.g. a forgotten `if got != tc.want` block, or an assertion outside the loop body).

**Evidence — TestArtifactRef_String at `next/internal/core/artifact_ref_test.go:23-62`:**

```go
for _, tc := range cases {
    t.Run(tc.name, func(t *testing.T) {
        t.Parallel()
        got := tc.ref.String()
        if got != tc.want {
            t.Fatalf("ArtifactRef{%q, %q}.String() = %q, want %q", tc.ref.ArtifactID, tc.ref.Branch, got, tc.want)
        }
    })
}
```

The `if got != tc.want { t.Fatalf(...) }` block is inside the `t.Run` subtest closure, which runs for every case. Four cases (`populated_artifact_id_and_branch`, `populated_artifact_id_empty_branch`, `empty_artifact_id_populated_branch`, `zero_value`) each produce an asserted subtest.

**Evidence — TestVersion_Fields at `next/internal/core/artifact_ref_test.go:87-127`:**

```go
for _, tc := range cases {
    t.Run(tc.name, func(t *testing.T) {
        t.Parallel()
        if tc.v.Start != tc.wantStart {
            t.Fatalf("Version{%d, %d}.Start = %d, want %d", tc.v.Start, tc.v.End, tc.v.Start, tc.wantStart)
        }
        if tc.v.End != tc.wantEnd {
            t.Fatalf("Version{%d, %d}.End = %d, want %d", tc.v.Start, tc.v.End, tc.v.End, tc.wantEnd)
        }
    })
}
```

Each case asserts BOTH `Start` and `End`. Three cases (`zero_value`, `open_row`, `closed_row`) each produce two asserted subtest checks. **REFUTED.**

#### C43 — 3.2.A7 coverage % claim divergence (Pass A.8)

**Attack:** builder claims 100.0% coverage on `internal/core` per `BUILDER_WORKLOG.md:127`. Coverage % can be inflated when assertion coverage is partial — e.g. a branch that runs but never asserts the right thing.

**Evidence:** the `String()` body at `artifact_ref.go:54-59` has two branches: `r.Branch == ""` (line 55-57) and the implicit else (line 58). Test cases `populated_artifact_id_empty_branch` (line 38-40) and `zero_value` (line 47-50) exercise the empty-Branch branch; `populated_artifact_id_and_branch` (line 32-35) and `empty_artifact_id_populated_branch` (line 42-45) exercise the populated-Branch branch. Both arms covered AND asserted (per C42). Sandbox declined re-running `mage checkPkg internal/core` to re-verify the 100.0% number directly; the source-level analysis confirms 100.0% statement coverage is achievable. Builder ran the command and recorded the exit-0 result at `BUILDER_WORKLOG.md:125` — verifiable by orchestrator re-run at drop close. **REFUTED** at source-level; orchestrator should re-confirm the mage output at Phase 6.

#### C44 — 3.2.A8 testless cmd/hylla carve-out broken by adding internal/core (Pass A.9)

**Attack:** droplet 3.1 R2's coverage-gate carve-out for `cmd/hylla` (no `*_test.go` files → excluded from gate) might silently break when `internal/core` is added with tests, because the gate logic might now apply differently.

**Evidence:** `BUILDER_WORKLOG.md:126` records `mage check` post-3.2 output:

> github.com/evanmschultz/hylla-next/cmd/hylla  coverage: 0.0% of statements (testless-carve-out: packagesWithTests() returns only internal/core so cmd/hylla is excluded from the gate per SKETCH §9.5; the 0.0% line is informational) + ok  github.com/evanmschultz/hylla-next/internal/core  (cached)  coverage: 100.0% of statements

Exit 0. The carve-out works: `packagesWithTests()` returns the set of packages with at least one `*_test.go` file; adding `internal/core` (which has a test file) to that set does not move `cmd/hylla` (which still has no test file) into the gate. The R2 magefile design at `next/magefile.go:303-337` (the walk for `*_test.go` files) is what enforces this; the design is package-presence-based, not test-presence-everywhere-based. **REFUTED.**

#### C45 — 3.2.A1b package-surface lock with hidden helpers (Pass B.10)

**Attack:** the lock requires the surface be EXACTLY `type ArtifactRef struct`, `func (r ArtifactRef) String() string`, `type Version struct`, `const OpenVersionEnd`. Find any additional `func` / `type` / `var` / `const` declaration (exported OR unexported) anywhere in the production source.

**Evidence:** end-to-end read of `next/internal/core/artifact_ref.go` (102 lines):

- Line 11 — `package core` (package clause, not a declaration in the lock's scope).
- Line 24 — `type ArtifactRef struct {` — permitted.
- Line 54 — `func (r ArtifactRef) String() string {` — permitted.
- Line 80 — `type Version struct {` — permitted.
- Line 102 — `const OpenVersionEnd = int64(^uint64(0) >> 1)` — permitted.

No `init()`, no helper funcs, no unexported types, no package-level vars, no other consts. Exactly the locked four. **REFUTED.**

#### C46 — External-package test cannot reach unexported state (Pass B.11)

**Attack:** `package core_test` (external position) prevents the test file from reaching unexported state. If unexported state exists in `package core`, the external position would leave it untested — a coverage gap masked by the 100% number.

**Evidence:** C45 confirmed there is no unexported state in `package core` — no unexported types, no unexported funcs, no package-level vars. The external `core_test` position is appropriate; there is nothing it cannot reach that an internal position could. Test imports at `next/internal/core/artifact_ref_test.go:7-12`:

```go
import (
    "math"
    "testing"

    "github.com/evanmschultz/hylla-next/internal/core"
)
```

The external test correctly imports `github.com/evanmschultz/hylla-next/internal/core`. All test references use the `core.` qualifier (`core.ArtifactRef`, `core.Version`, `core.OpenVersionEnd`). **REFUTED.**

#### C47 — Empty-ArtifactID test-case coverage gap (Pass B.12)

**Attack:** worklog claims `ArtifactRef{}.String() == ""` and `ArtifactRef{Branch: "main"}.String() == "@main"`. The actual tests might not exercise both.

**Evidence:** `next/internal/core/artifact_ref_test.go:41-50`:

```go
{
    name: "empty_artifact_id_populated_branch",
    ref:  core.ArtifactRef{ArtifactID: "", Branch: "main"},
    want: "@main",
},
{
    name: "zero_value",
    ref:  core.ArtifactRef{},
    want: "",
},
```

Both cases present, both asserted via the C42 loop body. `ArtifactRef{}.String() == ""` is exercised by `zero_value`; `ArtifactRef{Branch: "main"}.String() == "@main"` is exercised by `empty_artifact_id_populated_branch`. **REFUTED.**

#### C48 — Nil-receiver panic on String() (Pass B.12 sub-attack)

**Attack:** `var r *ArtifactRef; r.String()` panics, and that might be an oversight rather than intended Go behavior.

**Evidence:** `String()` at `next/internal/core/artifact_ref.go:54` uses a value receiver `(r ArtifactRef)`. Per Go's method-call rules, invoking a value-receiver method on a `nil *ArtifactRef` requires the runtime to dereference the pointer to copy the value; the dereference panics with "nil pointer dereference". This is standard Go semantics, not a defect — value-receiver methods on nil pointers panic across the entire Go stdlib (e.g. `(*bytes.Buffer)(nil).String()` panics by the same rule when called via a value receiver). The struct in question stores only `string` fields, not pointers; there is no contract requiring nil-receiver tolerance, and PLAN.md 3.2 does not specify one. The behavior is intended-by-language, not an oversight. **REFUTED.**

#### C49 — Version zero-value semantic gap (Pass B.13)

**Attack:** the godoc on `Version` doesn't explicitly say whether `Version{}` (Start=0, End=0) is "closed at version 0" or "invalid window". If undefined, future drops have to redefine.

**Evidence:** `next/internal/core/artifact_ref.go:80-91` (Version struct godoc) cites the schema invariant ("End == OpenVersionEnd while the row is still current") at line 87-90. The godoc does not literally say "Version{} is closed at version 0"; however, `next/internal/core/artifact_ref_test.go:84-86` (TestVersion_Fields godoc) does: "the zero-value case confirms a default Version{} produces (0, 0) — End == 0 is closed, not open, which is the desired default per SPEC §3.1.13 forward-only writes". The test godoc + the `zero_value` test case (line 96-101 asserting `Start=0`, `End=0`) together pin the semantic. Whether the contract is fully tight depends on reading both files; the SPEC §3.1.13 cite + test assertion establish the locked behavior. This is a documentation distribution observation, not a constructible counterexample — the semantic is pinned, just split across two files. **REFUTED** (with a Notes entry below for the documentation locality).

#### C50 — Coverage gate shadowing on internal/core (Pass C.14)

**Attack:** the R2 coverage-gate ALSO has a transient scaffold check (C31 mitigation) that requires `packagesWithTests()` ∩ `coveragePackages == packagesWithTests()`. With `internal/core` present and having tests, this might fire incorrectly.

**Evidence:** the R2 magefile's zero-rows check fires when `len(coveragePackages) == 0 && len(packagesWithTests) > 0`. With `internal/core` in the tree post-3.2: `packagesWithTests() = {internal/core}`, `go test ./...` runs `internal/core` tests, `cover.out` records `internal/core` coverage entries — so `coveragePackages = {internal/core}`. The intersection is non-empty; the zero-rows check does not fire. Builder's `BUILDER_WORKLOG.md:126` records the actual `mage check` output confirming exit 0 + 100.0% coverage on `internal/core`. **REFUTED.**

#### C51 — checkPkg with ./ prefix (Pass C.15)

**Attack:** `mage checkPkg ./internal/core` (with `./` prefix) might be silently accepted or silently rejected with no documented behavior.

**Evidence:** PLAN.md droplet 3.1's 3.1.A2 bullet at line 60 locks the form: "The CheckPkg argument form is the bare import-relative path internal/core (no ./ prefix, no full module path)". Builder pins this in the target's godoc (`BUILDER_WORKLOG.md:18` records the R1 lock; `BUILDER_WORKLOG.md:125` records the actual command run: `mage checkPkg internal/core` without `./`). The contract is documented in droplet 3.1's 3.1.A2 and the builder used the documented form. Whether `./internal/core` is also accepted is a magefile-level question outside droplet 3.2's scope — the relevant gate is "does the documented form work?" and the answer is yes. **REFUTED** (out-of-scope for 3.2).

#### C52 — Test naming convention drift (Pass D.16)

**Attack:** CLAUDE.md § "Go Development Rules — Tests" prescribes `TestFunc_State_Expected` naming. Test functions named:

- `TestArtifactRef_String` — pattern `TestType_Method`.
- `TestOpenVersionEnd_EqualsMaxInt64` — pattern `TestSymbol_PredicateExpected`.
- `TestVersion_Fields` — pattern `TestType_Aspect`.

None strictly follow `TestFunc_State_Expected`. The closest is `TestOpenVersionEnd_EqualsMaxInt64` (Func=OpenVersionEnd, Expected=EqualsMaxInt64; State is absent — there's no state to vary for a constant).

**Evidence:** CLAUDE.md (project) says "Naming: `TestFunc_State_Expected`". The Go community's convention for table-driven tests is `TestFunc_Method` with subtest names supplying the state/expected axis (the `t.Run(tc.name, ...)` pattern). Subtest names in this file:

- `populated_artifact_id_and_branch`, `populated_artifact_id_empty_branch`, `empty_artifact_id_populated_branch`, `zero_value` — each name encodes `<State>` directly; the `<Expected>` is implicit in the table's `want` column.
- `zero_value`, `open_row`, `closed_row` — same pattern.

The combined test-function + subtest name conveys `TestFunc_State_Expected` semantically. Strict-letter reading of the CLAUDE.md guidance would flag `TestArtifactRef_String` as missing explicit state/expected suffixes, but that reading is hostile to idiomatic table-driven Go and would force ugly names like `TestArtifactRef_String_PopulatedBranch_ReturnsCanonicalForm`. **REFUTED** as a constructible counterexample (style choice within Go idiom); recording in Notes for documentation hygiene.

### Mitigations

None required. All sixteen attacks REFUTED. No counterexample lands.

### Notes / YAGNI accepts

- **N1 — Empty-Branch String() round-trip ambiguity (Pass A.2 worklog flag).** The spawn appendix explicitly flagged this as a YAGNI accept: builder's raw-concatenation pick makes `ArtifactRef{ArtifactID: "x@y", Branch: "z"}.String() == "x@y@z"` ambiguous if a future `Parse` lands and splits on the LAST `@`. The PLAN.md YAGNI ruling at lines 133-134 defers `Parse` indefinitely; nothing in DROP_3's scope round-trips through the string form. Spawn appendix said "don't ding the droplet (it's a YAGNI accept, not a bug)" — accepted as YAGNI defer, no counterexample landed. When `Parse` is introduced (later drop), the parser must split on the LAST `@` and the existing tests do not cover ArtifactIDs containing `@` — the future-drop planner needs to add cases for ArtifactIDs containing `@`.
- **N2 — Version zero-value semantic locality (C49 follow-up).** The "Version{} is a closed row at version 0" semantic is pinned by the `zero_value` test case + its godoc, not by the `Version` type's godoc directly. Future readers looking only at production-source godoc may miss the lock. Future-drop suggestion: when `Version.Open()` or similar helpers land, tighten the `Version` godoc to explicitly state "Version{} represents a closed row at version 0". Not a 3.2 defect; the semantic IS pinned, just split across two files.
- **N3 — Test naming convention strict-letter reading (C52 follow-up).** Test function names follow Go-idiomatic `TestFunc_Aspect` with subtest names supplying State/Expected. CLAUDE.md's `TestFunc_State_Expected` guidance is best read as "the full <function + subtest> name encodes State + Expected", which the current tests satisfy. If the project wants strict-letter naming, that's a project-wide style update, not a droplet 3.2 defect.
- **N4 — `next/cover.out` gitignore follow-up (worklog out-of-scope finding).** `BUILDER_WORKLOG.md:142` flags `next/cover.out` as untracked-but-not-gitignored. The worktree-root `.gitignore` `*.out` rule (line 12) does not match `next/cover.out` because globstar-less `*.out` only matches at the same directory level. Combined with the `next/bin/hylla` flag from droplet 3.1 R1 (still open), the orchestrator should append `next/bin/` + `next/cover.out` to `.gitignore` at Phase 6 / Phase 7 hygiene. Not a 3.2 acceptance defect; routing to orchestrator.

### Verdict

**`pass-no-counterexamples`.**

Sixteen Pass A / B / C / D attacks probed against `next/internal/core/artifact_ref.go` + `next/internal/core/artifact_ref_test.go`. Zero counterexamples landed. C37–C52 each defeated with quote-adjacent line cites. Four Notes (N1–N4) record YAGNI accepts and orchestrator-routed hygiene follow-ups, none of which block droplet 3.2.

**Convergence basis:**
- (a) QA Falsification found no unmitigated counterexample — sixteen attacks REFUTED.
- (b) QA Proof evidence completeness — every cited claim has a `file:line` cite with quoted content; spawn appendix's five strict-verification clauses (tool-call-per-claim / quote-actual-content / verify-existence / block-not-invent / self-audit-before-write) honored throughout.
- (c) Unknowns explicit and routed — `mage checkPkg` / `mage check` numeric re-verification deferred to orchestrator at Phase 6 (sandbox declined the runs); `next/bin/` + `next/cover.out` gitignore follow-up routed via N4.

Droplet 3.2 is ready to transition to drop close (Phase 6) from the falsification axis.

### Hylla Feedback

None — Droplet 3.2 falsification reviewed two fresh-tree Go files inside the rebuild's brand-new `next/internal/core` package. The package has no committed history yet (rebuild's first hand-authored Go code on this branch), so Hylla cannot index it (rebuild does not yet ingest its own `next/` tree as a separate artifact ref). Evidence sourced from: direct `Read` of `next/internal/core/artifact_ref.go` + `next/internal/core/artifact_ref_test.go`, `Read` of `BUILDER_WORKLOG.md`, `Read` of `PLAN.md`, in-head Go constant-evaluator trace. Bash `grep` and re-running `mage` were not available in this session — Read-based audit was sufficient given the small file sizes (102 + 127 LOC).
