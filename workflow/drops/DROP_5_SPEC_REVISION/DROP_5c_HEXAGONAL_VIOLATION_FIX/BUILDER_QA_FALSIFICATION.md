# DROP_5c — Builder QA Falsification

Append a `## Droplet N.M — Round K (Falsification)` section per build-QA falsification round. See `workflow/drops/WORKFLOW.md` § "Phase 5 — Build-QA (per droplet)".

## Droplet 5c.1.5 — Round 1 (Falsification)

- **QA agent:** `go-qa-falsification-agent`
- **Model:** opus
- **Started:** 2026-05-18
- **Target commit:** `9e3087b` — `fix(magefile): scope coverage gate walk to checkpkg target dir`
- **Files reviewed:** `next/magefile.go` (50 lines changed: 40 insertions, 10 deletions)

### Attack Surface Coverage

| # | Attack | Verdict | Severity |
|---|---|---|---|
| 1 | Placeholder-test detection broken | REFUTED | — |
| 2 | Empty package (doc.go only) handling | REFUTED | — |
| 3 | Subpackage walk depth bleed | LATENT | LOW |
| 4 | CheckPkg path normalization (`./`, trailing `/`) | REFUTED | — |
| 5 | Multi-package CheckPkg invocation | OUT-OF-SCOPE | — |
| 6 | cover.out scope mismatch persistence | REFUTED | — |
| 7 | `mage check` (full-tree) regression | REFUTED | — |
| 8 | Fail-loud on testless PASS message | REFUTED | — |
| 9 | Coverage floor enforcement on test-bearing packages | REFUTED | — |
| 10 | Cross-droplet interaction (5c.2, 5c.3) | REFUTED | — |
| 11 | Principled fix vs silent bypass | REFUTED | — |
| 12 | LOC delta matches builder's claim | REFUTED | — |

### Attack Details

#### Attack 1 — Placeholder-test detection (REFUTED)

**Hypothesis:** Adding `walkRoot` parameter breaks the existing placeholder-test detection (DROP_3 R2 zero-rows-check at lines 303-308 of current magefile).

**Walk-through:** For a hypothetical `internal/foo/foo.go` + `internal/foo/foo_test.go` with zero `TestX` functions, `CheckPkg("internal/foo")` runs:
- `goTest("./internal/foo")` produces `cover.out` with rows for `internal/foo` (production code instrumented). Each statement count=0 since no TestX ran.
- `packagesWithTests("./internal/foo")` walks the subtree, finds `foo_test.go`, returns `{internal/foo}` (after `filepath.Dir`+Clean strips the `./` prefix — confirmed via `go doc path/filepath.Dir`: "Dir calls Clean on the path").
- Loop iterates `hasTests = {internal/foo}`: `pkgs[internal/foo]` exists with `total > 0`, `covered = 0`, `pct = 0.0% < 70.0%` → fires `coverage floor (70.0%) violated` failure.

For the edge case where production code has zero statements (e.g. only struct declarations like `internal/ports/types.go`) AND a placeholder `_test.go` exists: `pkgs[internal/foo]` either absent or `total = 0`. The zero-rows branch `!ok || c.total == 0` fires the `"*_test.go files present but no test functions ran"` message. Detection preserved. ✓

**Conclusion:** Logic path unchanged from DROP_3 R2 implementation. The `walkRoot` parameter only narrows the *scope of hasTests*, not the failure logic.

#### Attack 2 — Empty package handling (REFUTED)

**Hypothesis:** A package with only `doc.go` (no production code, no test files) breaks the gate.

**Walk-through:** `CheckPkg("internal/foo")` → `goTest("./internal/foo")` reports "no test files" cleanly, cover.out has only `mode: atomic` header (no rows). `packagesWithTests("./internal/foo")` finds no `*_test.go` → returns `{}`. Loop over `hasTests` runs 0 iterations. Returns nil. PASS. ✓

#### Attack 3 — Subpackage walk depth bleed (LATENT — LOW severity)

**Hypothesis:** `filepath.WalkDir` recurses into subdirectories. If a future state introduces `internal/ports/subpkg/foo_test.go`, the walk picks it up but `go test ./internal/ports` (non-recursive) does not test it, producing a false-positive placeholder-test failure for the subpackage.

**Walk-through:** Currently no `internal/ports/*/` subdirectories exist. `mage checkPkg internal/ports` works cleanly (verified: `EXIT=0`, output `?   github.com/evanmschultz/hylla-next/internal/ports [no test files]`).

If a future drop creates `next/internal/ports/parser/parser_test.go` (sub-package layout):
- `packagesWithTests("./internal/ports")` recurses, finds `parser_test.go`, returns `{internal/ports/parser}`.
- `goTest("./internal/ports")` runs only the top-level package; cover.out has no rows for `internal/ports/parser`.
- Loop: `pkgs[internal/ports/parser]` absent → fires placeholder-test false-positive failure.

**Severity LOW because:** PLAN.md §Future port-drop structure convention pins flat structure (`internal/ports/<port>.go` + `internal/ports/<port>_fake.go`) for all current and future port drops. The bug is dormant unless a future drop explicitly changes convention to nested — and per `[[always-lean-clean-consistent]]` Rule 6, that drop would refactor the magefile in the same droplet.

**Mitigation already in place:** Flat-structure convention is documented; convention-change requires explicit refactor.

**Routing:** No action required for 5c.1.5. If future planner introduces a nested port sub-package, planner-level QA must flag the magefile sub-walk constraint.

#### Attack 4 — Path normalization forms (REFUTED)

**Hypothesis:** Different invocation forms (`internal/ports`, `./internal/ports`, `internal/ports/`) produce divergent behavior.

**Walk-through:**
- `mage checkPkg internal/ports` → PASS, `EXIT=0` (verified)
- `mage checkPkg ./internal/ports` → PASS, `EXIT=0` (verified) — `TrimPrefix` + re-prepend at line 115 normalizes
- `mage checkPkg internal/ports/` → PASS, `EXIT=0` (verified) — `filepath.IsLocal` accepts; `filepath.Dir`+Clean inside `packagesWithTests` handles the trailing slash

All three forms produce identical output. ✓

#### Attack 5 — Multi-package CheckPkg (OUT-OF-SCOPE)

**Hypothesis:** `mage checkPkg pkg1 pkg2` might be accepted but mishandled.

**Walk-through:** `CheckPkg(pkg string)` has a single string parameter; mage CLI binds positional args 1:1. Multi-arg `mage checkPkg pkg1 pkg2` either errors at mage's arg parser or only consumes `pkg1`. Not a code-correctness attack. Out of scope for this droplet — the function signature was unchanged by 5c.1.5.

#### Attack 6 — cover.out scope mismatch (REFUTED)

**Hypothesis:** The original bug was that single-package `cover.out` didn't match full-tree `packagesWithTests`. Does the new fix also scope `cover.out` correctly?

**Walk-through:** `goTest` runs `go test -race -coverprofile=cover.out -covermode=atomic <target>`. Without `-coverpkg`, Go's default is to instrument only the target package. So for `CheckPkg("./internal/ports")`, `cover.out` contains rows only for `internal/ports` (when there are statements) or only the `mode: atomic` header (when there aren't). The `walkRoot=./internal/ports` argument matches: `hasTests` only contains `internal/ports`-rooted entries. **The scopes now agree.** ✓

#### Attack 7 — `mage check` regression (REFUTED)

**Verified:** `mage check` from `next/` produces:
```
github.com/evanmschultz/hylla-next/cmd/hylla	coverage: 0.0% of statements
ok  	github.com/evanmschultz/hylla-next/internal/core	(cached)	coverage: 100.0% of statements
?   	github.com/evanmschultz/hylla-next/internal/ports	[no test files]
EXIT=0
```

`Check()` passes `"."` to `coverageGate`, identical to the prior hardcoded `"."` in `packagesWithTests`. No behavior change. ✓

#### Attack 8 — Fail-loud on testless PASS (REFUTED)

**Hypothesis:** Testless package now PASSES silently — violates `[[fail-loud-always]]`.

**Walk-through:** The user sees Go's native `?   <pkg> [no test files]` line from `go test` stdout, then mage exits 0. The `?` marker is Go's standard convention for "package has no test files." It is NOT a silent skip — Go signals it explicitly. The coverage gate's success path is silent by convention (failures are loud; success is quiet), matching the original DROP_3 design.

The Godoc on `coverageGate` now explicitly documents the two branches:
- "zero test files in walkRoot" (legitimate testless package) → gate is a no-op; returns nil.
- "*_test.go present in walkRoot but no TestX functions ran" (placeholder test) → fails loudly per `[[fail-loud-always]]`.

This is principled behavior with an explicit branch comment, not a silent default-coercion. ✓

#### Attack 9 — Coverage floor enforcement on test-bearing packages (REFUTED)

**Verified:** `mage checkPkg internal/core` produces `ok ... coverage: 100.0% of statements`, `EXIT=0`. The floor logic at lines 309-312 (`pct := ...; if pct < coverageThreshold { failures = append(...) }`) runs unchanged; only the *scope* of which packages are considered changed.

For a hypothetical `internal/core` with coverage dropped to 65%, the gate would still produce `internal/core: 65.0% < 70.0%` failure. Logic path identical. ✓

#### Attack 10 — Cross-droplet interaction (REFUTED)

**Walk-through:** When 5c.2 lands (adds `parser.go` + `lsp.go` to ports, still no `_test.go`):
- `mage checkPkg internal/ports` → `packagesWithTests("./internal/ports")` finds no `_test.go`. Returns `{}`. Loop runs 0 iterations. PASS. ✓

When 5c.3 lands (adds `parser_fake.go`, `lsp_fake.go`, `ports_test.go`):
- `mage checkPkg internal/ports` → `packagesWithTests("./internal/ports")` finds `ports_test.go`. Returns `{internal/ports}`. `pkgs[internal/ports]` has rows from the TestX functions. If coverage ≥ 70%, gate PASSES. If < 70%, gate FAILS loudly.

Behavior correctly switches from testless-no-op to floor-enforcement on test-file addition. ✓

#### Attack 11 — Principled vs silent bypass (REFUTED)

**CLAUDE.md mandate:** "If a mage target has a bug, fix the target — don't bypass."

**Walk-through:** The fix narrows the walk scope to match the test scope. It does NOT add carve-outs, special-case branches, or testless-blanket-skips. The placeholder-test detection branch (`!ok || c.total == 0`) is preserved verbatim. The only structural change is parameterization of the walk root.

Builder added the `walkRoot` parameter rather than introducing a `targetPkg` filter at the consumer level — the cleaner choice (Option A per builder's design-decision note). Walk scope is the natural locus of "what subtree are we considering," and the parameter threading makes the contract explicit (`Check` passes `.`, `CheckPkg` passes target).

The Godoc on both `coverageGate` and `packagesWithTests` was extended to document the two paths explicitly. This is fail-loud-by-design: the legitimate testless path is documented, the placeholder-test path remains loud. ✓

#### Attack 12 — LOC delta vs builder claim (REFUTED)

**Verified via `git diff-tree`:** Single file changed (`next/magefile.go`), 40 insertions, 10 deletions = 50 line diff. Builder reported "~40 LOC delta (mostly Godoc; production logic change is 6 lines)." The 50-line diff stat matches 40 insertions ± 10 deletions; the 6 lines of production logic = function signature update (2 fns) + 2 call-site updates at `Check`/`CheckPkg` + 1 walk root assignment + 1 propagation to `WalkDir` call = approximately 6 production-line touches. Worklog claim consistent with actual diff. ✓

### Counterexamples

**None CONFIRMED.** Attack 3 (subpackage walk depth) is LATENT but dormant under the project's documented flat-structure convention. All other attacks REFUTED with explicit evidence (mage invocations + diff inspection + stdlib-doc confirmation).

### Unknowns

- Attack 3's latent risk: if a future port drop violates the flat-structure convention without refactoring the magefile, the placeholder-test false-positive will fire on the sub-package. Routed: PLAN.md §Future port-drop structure convention documents the convention; any drop violating it must refactor magefile in the same droplet. No action for 5c.1.5.

### Verdict

**PASS** — no unmitigated HIGH or MED counterexamples. One LOW-severity latent risk (Attack 3) mitigated by project convention and routed for future drops.

### Hylla Feedback

N/A — magefile is `//go:build mage` build tooling, which Hylla does not index. All evidence gathered via `Read`, `Bash` (mage invocations, `git show`, `git diff-tree`), and `go doc path/filepath.Dir` / `go doc path/filepath.WalkDir` / `go doc path/filepath.IsLocal` (stdlib verification). Hylla MCP unavailable this session per spawn prompt overrides.
