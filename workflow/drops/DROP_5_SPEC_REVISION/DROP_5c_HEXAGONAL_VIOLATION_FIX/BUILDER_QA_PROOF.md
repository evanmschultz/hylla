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

## Droplet 5c.1 — Round 1 (Proof)

- **Reviewer:** `go-qa-proof-agent`
- **Reviewed commit:** `0b38174` — `feat(ports): drop 5c.1 add language-neutral dto types + 5c.1.5 qa proof`
- **Verdict:** **PASS**

Note: 5c.1's `types.go` was created in Phase 4 but its commit was deferred while 5c.1.5 magefile fix landed first. Commit `0b38174` is the retroactive landing of `next/internal/ports/types.go` together with the 5c.1.5 QA proof appendage. A5 is verified retroactively against the now-fixed magefile (commit `9e3087b`).

### AC Verification

| AC | Claim | Evidence | Status |
|---|---|---|---|
| A1 | `next/internal/ports/types.go` exists and declares `package ports` (import path `github.com/evanmschultz/hylla-next/internal/ports`) | `Read` of `next/internal/ports/types.go` line 13: `package ports`. Module path is `github.com/evanmschultz/hylla-next` per `next/go.mod` (precedent from prior drops); the file lives at `next/internal/ports/`, yielding canonical import path `github.com/evanmschultz/hylla-next/internal/ports`. `git log --oneline -5` shows commit `0b38174 feat(ports): drop 5c.1 add language-neutral dto types + 5c.1.5 qa proof` landed on `polyglot-foundation`. | PASS |
| A2 | No import of `internal/lang/go` or any language-specific subpackage | `rg "lang/go\|golang\.\|go/ast\|go/token\|go/types" next/internal/ports/types.go` → 0 matches (EXIT=1). File has no `import` block — pure struct declarations only. | PASS |
| A3 | No Go-specific field names (`build_goos`, `build_goarch`, `build_tags`, `go_version`, `receiver_type_id`) | `rg "build_goos\|build_goarch\|build_tags\|go_version\|receiver_type_id\|BuildGOOS\|BuildGOARCH\|BuildTags\|GoVersion\|ReceiverTypeID" next/internal/ports/types.go` → 1 match at line 9 inside the **package Godoc** documenting what is forbidden (`// names (build_tags, go_version, receiver_type_id, build_goos, build_goarch)`). Zero matches in field names. Both snake_case JSON tags and CamelCase Go field names verified absent. The package doc citation is documentation-of-prohibition, not a field, and is an acceptable form of constraint articulation. | PASS |
| A4 | Every exported type has Godoc | `rg "^type [A-Z]" next/internal/ports/types.go` lists 8 exported types: `Position` (L19), `Range` (L33), `Import` (L46), `Decl` (L63), `ParsedFile` (L106), `Definition` (L151), `PackageInfo` (L185), `Reference` (L221). Manual inspection of preceding lines: every type carries a multi-line Godoc starting with the type name (e.g., L15 `// Position represents...`, L29 `// Range represents...`, L41 `// Import describes...`, L59 `// Decl describes...`, L96 `// ParsedFile captures...`, L144 `// Definition captures...`, L182 `// PackageInfo exposes...`, L215 `// Reference captures...`). Godoc convention satisfied. Field-level Godoc is also present on every exported field (inspection of L20-26, L34-38, L47-56, L63-93, L107-141, L152-179, L185-212, L221-245). | PASS |
| A5 | `mage checkPkg internal/ports` PASSES from `next/` | Live execution: `cd next && mage checkPkg internal/ports` → `? github.com/evanmschultz/hylla-next/internal/ports [no test files]` → **EXIT=0**. The 5c.1.5 magefile fix (commit `9e3087b`, walk-scope parameter threading) retroactively unblocks this gate for the testless `internal/ports` package as designed. No coverage-floor violation fires because `packagesWithTests("./internal/ports")` returns an empty set (zero `*_test.go` in scoped walk). | PASS |

### Additional Verification

- **§Notes fileURI semantics applied** (acceptable variant): The `fileURI string` parameter convention is specified in PLAN.md §Notes (A20) as a contract for `LSPPort` method signatures landing in 5c.2. 5c.1 is types-only and has no `LSPPort` methods, so a strict `fileURI` parameter does not appear. However, the equivalent semantic is correctly applied: `ParsedFile.URI`, `Definition.URI`, and `Reference.URI` all carry Godoc explicitly documenting LSP-style URI form (e.g., types.go L101-105 `URI is in LSP-style file URI form (e.g. "file:///absolute/path/to/file.go"), not a bare filesystem path. Callers constructing a URI from a filesystem path must apply percent-encoding per RFC 3986...`). This is a stronger placement than required (type-level Godoc rather than parameter-level), and the convention will carry into 5c.2 `LSPPort` method signatures via the same idiom. **Verified compliance with §Notes A20 mandate at the type-DTO level.**
- **PLAN.md droplet 5c.1 state:** PLAN.md line 62 reads `- **State:** done` under `#### Droplet 5c.1 — Language-neutral DTO types`. Confirmed.
- **BUILDER_WORKLOG.md section present:** `## Droplet 5c.1 — Round 1` heading at line 5 with builder, files-touched, AC verification table, mage results (with documented pre-existing magefile gap routed to 5c.1.5), design decisions, Hylla feedback. Documentation depth matches cascade audit-trail standard.
- **Working-tree hygiene:** `git status -s` shows only `?? workflow/drops/DROP_6_LOGGER_PORT/PLAN_QA_PROOF_R4.md` untracked — orthogonal to 5c.1 scope (DROP_6 in-flight planning). `types.go` is committed.
- **Commit ordering coherence:** Three relevant commits on `polyglot-foundation` HEAD: `9e3087b fix(magefile): scope coverage gate walk to checkpkg target dir` (5c.1.5 fix landing first), `0b38174 feat(ports): drop 5c.1 add language-neutral dto types + 5c.1.5 qa proof` (5c.1 types.go landing after fix is in place), `d1c5e0a docs(drop-5c): droplet 5c.1.5 build-qa both pass` (5c.1.5 QA closeout). Ordering is correct: fix lands, then types.go retroactively passes A5 against fixed gate.
- **Builder design-decision review:** Worklog lines 41-49 articulate 6 design choices (ContainerType vs Receiver, Kind as string vs enum, LanguageVersion vs GoVersion, Version vs ModuleVersion, no raw bytes, no BuildLabels, URI Godoc per §Notes). Each decision preserves language-neutrality. ContainerType naming (worklog L41) is particularly well-justified: `Receiver` is Go-specific; `ContainerType` captures the neutral concept across Go methods, TS class methods, Rust impl blocks, Python class methods. Validated against types.go L78-79, L162-163, L240-241 — all three sites use ContainerType consistently.

### Findings

None.

### Hylla Feedback

N/A — review touched only Go source (`next/internal/ports/types.go`) and markdown (PLAN.md, BUILDER_WORKLOG.md, BUILDER_QA_PROOF.md). Hylla MCP disconnected per spawn overrides; verification via `Read`, `rg`, `mage checkPkg`, `git log`, `git status`. No Hylla query was attempted; MCP-unavailable was acknowledged in the spawn prompt, not a query miss.
