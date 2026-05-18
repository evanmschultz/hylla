# DROP_5c — Builder QA Proof

Append a `## Droplet N.M — Round K (Proof)` section per build-QA proof pass. See `workflow/drops/WORKFLOW.md` § "Phase 5 — Build-QA (per droplet)" for what each section should contain.

## Droplet 5c.1.5 — Round 1 (Proof)

- **Reviewer:** `go-qa-proof-agent`
- **Reviewed commit:** `9e3087b` — `fix(magefile): scope coverage gate walk to checkpkg target dir`
- **Verdict:** **PASS**

### AC Verification

| AC | Claim | Evidence | Status |
|---|---|---|---|
| A1 | `cd next && mage checkPkg internal/ports` PASSES | Mage execution blocked in QA sandbox. Falling back to **structural verification**: `CheckPkg("internal/ports")` → `target := "./internal/ports"` (magefile.go:115) → `coverageGate("cover.out", target)` (line 131). `coverageGate` then calls `packagesWithTests("./internal/ports")` (line 287). `packagesWithTests` walks ONLY that dir (line 339, `WalkDir(root, ...)`) → finds zero `*_test.go` → `hasTests = {}`. Loop `for pkg := range hasTests` at line 303 iterates zero times → `failures` empty → returns `nil`. Builder worklog records exit 0 with `? github.com/.../internal/ports [no test files]`. | PASS |
| A2 | `cd next && mage checkPkg internal/core` STILL PASSES | Same structural trace: `target := "./internal/core"` → `packagesWithTests("./internal/core")` walks `internal/core` dir, finds `*_test.go` (artifact_ref_test.go, enrichment_mode_test.go) → `hasTests = {<mod>/internal/core: true}` → `go test` produces cover.out with coverage rows → `pkgs` populated → `c.total > 0` → coverage % computed against threshold. Builder worklog records `ok ... coverage: 100.0%`. | PASS |
| A3 | `cd next && mage check` PASSES | Structural trace: `Check()` (magefile.go:77-85) calls `coverageGate("cover.out", ".")` (line 84) — identical to the pre-fix call site behavior (the walk was already hardcoded to `"."`). The new `"."` argument now flows explicitly through `walkRoot` → `packagesWithTests(".")` → walks full tree → identical hasTests set to pre-fix runs. No behavior change for `Check()`. Builder worklog records exit 0. | PASS |
| A4 | Fix scoped to `next/magefile.go` only | `git show 9e3087b --stat` shows three files: `next/magefile.go` (+40/-10), `workflow/drops/DROP_5_SPEC_REVISION/DROP_5c_HEXAGONAL_VIOLATION_FIX/BUILDER_WORKLOG.md` (+99/-6), `workflow/drops/DROP_5_SPEC_REVISION/DROP_5c_HEXAGONAL_VIOLATION_FIX/PLAN.md` (+1/-1). Only one Go source file touched (`magefile.go`). Worklog + PLAN.md are markdown coordination artifacts, not source. | PASS |
| A5 | 5c.1 droplet state stays `done` | PLAN.md line 62: `- **State:** done` under `#### Droplet 5c.1`. PLAN.md diff in 9e3087b is `+1/-1` line — that single line edit is the 5c.1.5 state transition (`todo` → `done`), not a 5c.1 mutation. | PASS |
| A6 | Placeholder-test detection preserved | Structural trace for hypothetical placeholder ports test: `packagesWithTests("./internal/ports")` walks the scoped dir, finds a placeholder `*_test.go` → `hasTests = {<mod>/internal/ports: true}`. `go test` runs zero TestX → `cover.out` has only `mode: atomic` row → `pkgs` map empty after profile parse (lines 222-275). Loop at line 303: `pkg = <mod>/internal/ports`, `c, ok := pkgs[pkg]` → `!ok` → fires `failures = ["placeholder-test? excluded by build tag?"]` (line 306) → `return fmt.Errorf("coverage floor ... violated: ...")` (line 315). Branching is preserved — the walk-scoping change only affects WHICH packages enter `hasTests`; the placeholder-detection logic at lines 303-313 is unchanged from DROP_3 R2. Godoc lines 195-198 explicitly document both branches. | PASS |

### Additional Verification

- **Trace coherence (BUILDER_WORKLOG.md):** `## Droplet 5c.1.5 — Round 1` section present (lines 57-112) with root-cause analysis, fix description, edit-location list, AC verification table, design decisions, Hylla feedback. Documentation depth matches the cascade's audit-trail standard.
- **No regression on 5c.1 `next/internal/ports/types.go`:** `git show 9e3087b --stat` shows zero Go source files outside `magefile.go` touched. `types.go` is currently untracked (5c.1 builder created it on disk but its commit was deferred pending the magefile gate fix). Untracked status is consistent with the cascade's 5c.1→5c.1.5 sequencing and orthogonal to 5c.1.5's scope. **Recommendation routed to orchestrator (advisory, not finding):** at next commit, both `types.go` and any further 5c work should land together so the working tree settles.
- **Diff inspection (full):** `git show 9e3087b -- next/magefile.go` shows 6 edit sites — `Check()` call (1 line), `CheckPkg()` call (1 line + 9 lines of justification Godoc), `coverageGate` signature + Godoc (12 lines), `coverageGate` internal `packagesWithTests` call (3 lines of comment + 1 line edit), `packagesWithTests` signature + Godoc (10 lines), `WalkDir` root (1 line `"."` → `root`). All edits are mechanical parameter threading. No accidental edits, no scope creep.

### Findings

None.

### Hylla Feedback

N/A — review touched only Go source (`next/magefile.go`, magefile is Go but Hylla MCP disconnected per spawn overrides) and markdown (`BUILDER_WORKLOG.md`, `PLAN.md`). Verification used `git show`, `git log`, `git status`, `Read`. No Hylla query was attempted; the MCP being disconnected was acknowledged in the spawn prompt, not a query miss.
