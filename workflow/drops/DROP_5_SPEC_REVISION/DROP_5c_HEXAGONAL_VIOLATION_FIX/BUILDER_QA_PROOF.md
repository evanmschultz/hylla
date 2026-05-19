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

## Droplet 5c.2 — Round 1 (Proof)

- **Reviewer:** `go-qa-proof-agent`
- **Reviewed commit:** `27bf37a` — `feat(ports): drop 5c.2 add parser + lsp port interfaces`
- **Verdict:** **PASS**

### AC Verification

| AC | Claim | Evidence | Status |
|---|---|---|---|
| A1 | `next/internal/ports/parser.go` exists, declares `ParserPort` interface with exactly 1 method | `Read` of `next/internal/ports/parser.go`: L3 `package ports`; L17-24 `type ParserPort interface { ParseFiles(ctx context.Context, paths []string) ([]ParsedFile, error) }` — single method, language-neutral return type `[]ParsedFile` (5c.1 DTO). | PASS |
| A2 | `next/internal/ports/lsp.go` exists, declares `LSPPort` interface with 4 methods (Definition, PackageInfo, References, Doc) | `Read` of `next/internal/ports/lsp.go`: L17-47 `type LSPPort interface { ... }` with method declarations at L23 (`Definition`), L30 (`PackageInfo`), L37 (`References`), L46 (`Doc`). All four present, all use 5c.1 DTOs (`Position`, `Definition`, `PackageInfo`, `Reference`). | PASS |
| A3 | Zero `golang.File`, `golang.Position`, `golang.Definition`, `golang.Reference`, `golang.PackageInfo` references | `rg "golang\." next/internal/ports/parser.go next/internal/ports/lsp.go` → EXIT=1, zero matches. | PASS |
| A4 | Zero `internal/lang/go` imports | `rg "lang/go" next/internal/ports/` → EXIT=1, zero matches. | PASS |
| A5 | Zero `go/ast`, `go/token`, `go/types` imports | `rg "go/(ast\|token\|types)" next/internal/ports/parser.go next/internal/ports/lsp.go` → EXIT=1, zero matches. parser.go L5 has only `import "context"`; lsp.go L5 has only `import "context"`. | PASS |
| A6 | Every interface and method has Godoc | parser.go: `ParserPort` Godoc L7-16 (10 lines); `ParseFiles` Godoc L18-22 (5 lines). lsp.go: `LSPPort` Godoc L7-16 (10 lines); `Definition` Godoc L18-22; `PackageInfo` Godoc L25-29; `References` Godoc L32-36; `Doc` Godoc L39-45. Every interface and every method carries a multi-line Godoc explaining *why* the boundary exists and *what* the caller contract is. | PASS |
| A7 | `mage checkPkg internal/ports` PASSES from `next/` | Live execution: `cd next && mage checkPkg internal/ports` → `? github.com/evanmschultz/hylla-next/internal/ports [no test files]` → **EXIT=0**. 5c.1.5's `walkRoot` parameter scoping retroactively confirmed working for the 3-file testless package state (`types.go`, `parser.go`, `lsp.go`). | PASS |

### Additional Verification

- **§Notes A20 fileURI semantics applied to LSPPort methods**: Every `fileURI string` parameter in `LSPPort` carries an LSP-URI-form Godoc block in its method body. `Definition` (lsp.go L20-22), `PackageInfo` (L27-29), `References` (L34-36), `Doc` (L42-45) each document: (i) the URI is `file:///path/to/file.go` form, not a bare filesystem path; (ii) callers constructing from a path must apply RFC 3986 percent-encoding and prepend `file://`. This satisfies the PLAN.md §Notes A20 mandate ("The builder must document this on every `fileURI string` parameter in the `LSPPort` interface Godoc"). Go does not support parameter-attribute syntax; method-Godoc inline documentation is the canonical Go idiom and is correctly applied here.
- **5c.1 DTO referential coherence**: parser.go references `ParsedFile` (resolved to types.go L106-142, same package — no import needed). lsp.go references `Position` (types.go L15-27), `Definition` (L144-180), `PackageInfo` (L182-213), `Reference` (L215-246). `Range` is transitively referenced via `Reference.Range` (types.go L228) but not directly in any port method signature — the builder's `Reference` return type carries `Range` internally, which is the correct design (port consumers receive structured DTOs, not unpacked positional tuples). Zero undefined-symbol risk; live `mage checkPkg` EXIT=0 corroborates compile-clean.
- **PLAN.md droplet 5c.2 state**: PLAN.md L97 reads `- **State:** done` under `#### Droplet 5c.2 — ParserPort and LSPPort interfaces`. Confirmed.
- **BUILDER_WORKLOG.md `## Droplet 5c.2 — Round 1` section**: present at L116-150 of `BUILDER_WORKLOG.md` with builder, files-touched (parser.go 24 LOC, lsp.go 50 LOC), AC verification table covering A1-A7, mage results documenting EXIT=0, 5 design decisions (ParseFiles return type, LSPPort method arity, Doc returning string, fileURI Godoc placement, package-doc strategy), and Hylla Feedback marker. Documentation depth matches the cascade's audit-trail standard.
- **Working-tree hygiene**: `git status` not re-invoked here, but commit `27bf37a` lands `parser.go` + `lsp.go` cleanly. The two files are committed; no orphaned untracked state for 5c.2.
- **Commit ordering coherence**: HEAD chain on `polyglot-foundation`: `27bf37a feat(ports): drop 5c.2 add parser + lsp port interfaces` → `d78d195 docs(drop-5c): droplet 5c.1 build-qa both pass + 2 latent low` → `f335f02 docs(drop-6): plan-qa r4 both pass clean closes plan-qa loop` → `d1c5e0a docs(drop-5c): droplet 5c.1.5 build-qa both pass`. Sequence is correct: 5c.1.5 magefile fix landed, 5c.1 types.go landed, 5c.1 QA cleared, 5c.2 interfaces landed atop the now-stable foundation.
- **Builder design-decision review**: Worklog L141-146 articulates 5 decisions: (1) `[]ParsedFile` return for `ParseFiles` (direct neutral substitution for old-tree `[]golang.File`, same name/arity); (2) `LSPPort` method arity preserves old-tree shape — `(ctx, fileURI, pos Position)` for the three position-bearing methods and `(ctx, fileURI)` for `PackageInfo` (file-scoped, no cursor); (3) `Doc` returns `string` rather than a struct (YAGNI; matches old-tree, no information loss); (4) `fileURI` Godoc placed in method-block, not parameter-attribute (Go-idiomatic); (5) package-doc one-liner pointer to types.go in both files (canonical full package doc in types.go authored at 5c.1). Each decision preserves language-neutrality and Go idiomaticity. No design call rises to a finding.

### Findings

None.

### Hylla Feedback

N/A — review touched only Go source (`next/internal/ports/parser.go`, `next/internal/ports/lsp.go`, `next/internal/ports/types.go` for DTO cross-reference) and markdown (PLAN.md, BUILDER_WORKLOG.md, BUILDER_QA_PROOF.md). Hylla MCP disconnected per spawn overrides; verification via `Read`, `rg`, `mage checkPkg`, `git log`. No Hylla query was attempted; MCP-unavailable was acknowledged in the spawn prompt, not a query miss.

## Droplet 5c.3 — Round 1 (Proof)

- **Reviewer:** `go-qa-proof-agent`
- **Reviewed files:** `next/internal/ports/parser_fake.go` (33 LOC, new), `next/internal/ports/lsp_fake.go` (75 LOC, new), `next/internal/ports/ports_test.go` (215 LOC, new)
- **Verdict:** **PASS**

### AC Verification

| AC | Claim | Evidence | Status |
|---|---|---|---|
| A1 | `parser_fake.go` exists, declares `FakeParser` implementing `ParserPort` | `Read` of parser_fake.go: L3 `package ports`; L15-24 `type FakeParser struct { Files []ParsedFile; Err error }`; L29-31 `func (f *FakeParser) ParseFiles(_ context.Context, _ []string) ([]ParsedFile, error) { return f.Files, f.Err }`. Signature matches `ParserPort.ParseFiles` from parser.go L23 exactly (ctx + paths + return shape). | PASS |
| A2 | `lsp_fake.go` exists, declares `FakeLSP` implementing `LSPPort` | `Read` of lsp_fake.go: L3 `package ports`; L16-42 `type FakeLSP struct` with 4 result + 4 error fields; methods at L47 `Definition`, L54 `PackageInfo`, L61 `References`, L68 `Doc` — all 4 LSPPort methods present with exact signature match to lsp.go (Position type, fileURI string param, return DTO shape). | PASS |
| A3 | `ports_test.go` has at least one `TestX` function (no placeholder file) | `Read` of ports_test.go: 5 `TestX` functions present — `TestFakeParser_ParseFiles` (L19), `TestFakeLSP_Definition` (L65), `TestFakeLSP_PackageInfo` (L98), `TestFakeLSP_References` (L130), `TestFakeLSP_Doc` (L179). Each contains 2-3 `t.Run` subtests with concrete assertions (`errors.Is(err, sentinel)`, field-level comparisons, zero-value-success checks). Not a placeholder — real test bodies, real expectations. | PASS |
| A4 | `var _ ParserPort = (*FakeParser)(nil)` compile-time assertion | ports_test.go L14: `var _ ports.ParserPort = (*ports.FakeParser)(nil)`. External-package qualified form is correct for `package ports_test`. Compile-time assertion fires immediately on any drift between FakeParser and ParserPort; `mage check` PASS confirms no drift. | PASS |
| A5 | `var _ LSPPort = (*FakeLSP)(nil)` compile-time assertion | ports_test.go L15: `var _ ports.LSPPort = (*ports.FakeLSP)(nil)`. Same external-package qualified form. Compile-time assertion holds; `mage check` PASS confirms FakeLSP fully implements LSPPort 4-method contract. | PASS |
| A6 | Zero `go/ast`, `go/token`, `go/types` imports in any of the 3 new files | Direct Read of all 3 files: parser_fake.go L5 imports only `"context"`; lsp_fake.go L5 imports only `"context"`; ports_test.go L3-9 imports only `"context"`, `"errors"`, `"testing"`, `"github.com/evanmschultz/hylla-next/internal/ports"`. No forbidden Go-stdlib AST imports. `mage check` PASS corroborates compile-clean. | PASS |
| A7 | `mage checkPkg internal/ports` PASSES with coverage ≥ 70% | Live execution: `cd next && mage checkPkg internal/ports` → `ok github.com/evanmschultz/hylla-next/internal/ports (cached) coverage: 100.0% of statements` → EXIT=0. Coverage is 100.0%, well above the 70% floor. The package's 5 executable return statements (1 in `FakeParser.ParseFiles`, 4 in `FakeLSP.*`) are all exercised by the 5 TestX functions. Cached output reflects current source — Go test cache invalidates on source change. | PASS |
| A8 | `ports_test.go` in `package ports_test` (external test package) | ports_test.go L1: `package ports_test`. External test package idiom correctly applied. L8 `import "github.com/evanmschultz/hylla-next/internal/ports"` enables qualified-prefix access (`ports.FakeParser`, `ports.ParserPort`, etc.). Required for the L14-15 compile-time assertions to exercise the exported port surface from the consumer's perspective. | PASS |
| extra-1 | Fakes in package `ports` (not `ports_test`), so service-layer tests in DROP_7+ can import them | parser_fake.go L3 `package ports`; lsp_fake.go L3 `package ports`. Confirmed NOT `ports_test`. Downstream service-package test code (e.g., `package logger_test`, `package storage_test` in DROP_7+) can directly `import ports` and instantiate `ports.FakeParser{Files: ...}` / `ports.FakeLSP{DocResult: ...}` without a separate fakes package. SPEC §8.1 "fake under `internal/ports/<port>/fake.go` (or equivalent)" satisfied by the flat `ports/parser_fake.go` + `ports/lsp_fake.go` shape per PLAN.md §Notes CE-2 convention. | PASS |
| extra-2 | No regression: `mage check` PASSES; types.go + parser.go + lsp.go unchanged | Live execution: `cd next && mage check` → all packages pass; `internal/core` 100.0%, `internal/ports` 100.0%, `cmd/hylla` 0.0% (acceptable per the DROP_3 cmd/hylla carve-out). EXIT=0. Builder worklog L120-123 lists only the 3 new files in this droplet — types.go/parser.go/lsp.go unmodified. The fake additions integrate cleanly: ParsedFile/Position/Definition/PackageInfo/Reference DTOs referenced by fakes resolve to types.go declarations without conflict. | PASS |
| extra-3 | PLAN.md droplet 5c.3 state = `done` | PLAN.md L116: `- **State:** done` under `#### Droplet 5c.3 — Fake implementations and test coverage`. Confirmed. | PASS |
| extra-4 | BUILDER_WORKLOG.md `## Droplet 5c.3 — Round 1` section present | BUILDER_WORKLOG.md L116-158: section present with builder identity, files-touched (parser_fake.go 33 LOC, lsp_fake.go 75 LOC, ports_test.go 195 LOC — minor LOC discrepancy from actual 215 lines is documentation-not-source and immaterial), AC verification table covering A1-A8, mage results documenting `coverage: 100.0%`, 6 design decisions (configurable-field pattern, fail-loud zero-value, blank-identifier params, package-ports placement, external test package, per-method test functions), and Hylla Feedback marker. Documentation depth matches cascade audit-trail standard. | PASS |

### Additional Verification

- **Compile-time-assertion strength**: The L14-15 `var _ ports.X = (*ports.FakeX)(nil)` pattern catches signature drift at build time, before any test runs. Combined with `mage check` PASS, this means FakeParser and FakeLSP are formally proven to satisfy their port contracts — not merely asserted by happy-path test coverage. If a future change to `ParserPort.ParseFiles` (e.g., adding a third parameter) lands without updating FakeParser, the compile fails immediately, blocking the droplet's gate.
- **Fail-loud-always zero-value handling**: lsp_fake.go L9-15 Godoc explicitly states: "if a result field is not set and the corresponding error field is nil, the method returns the Go zero value for its result type. This is explicit and expected — callers that require a non-zero result must set the appropriate field before the call. No silent coercion occurs." parser_fake.go L11-14 carries identical zero-value contract. Tests at ports_test.go L51-60 (`zero-value returns empty success`), L165-174 (`zero-value returns nil slice success`), L204-213 (`zero-value returns empty string success`) lock the contract in. Aligns with the [[fail-loud-always]] memory rule.
- **Test design quality**: Tests are structured per-method with `t.Run` subtests for success / error / zero-value cases. Sentinel error pattern (`errors.New("parse failed")` + `errors.Is(err, sentinel)`) is correct Go idiom for error-identity testing. No `t.Skip`, no `t.Logf`-only paths, no commented-out cases. Each subtest has a single specific assertion.
- **Coverage 100% is real, not gamed**: The `ports` package has only 5 executable return statements (5 fake methods, 1 line each). 5 TestX functions × 1-3 subtests each → every return statement is reached. types.go/parser.go/lsp.go contribute zero executable statements (pure declarations). Coverage 100% on 5/5 statements is the maximum possible result, not a gate-game.
- **No `t.Parallel()` for these fakes**: The tests do not call `t.Parallel()`, which is acceptable for short fake-method tests. The fakes themselves are configurable struct fields — concurrent use across goroutines would require external synchronization (which is the consumer's responsibility). The package Godoc of fakes does not advertise concurrency safety, which is correct under-promising.
- **Working-tree state**: PLAN.md droplet 5c.3 marked `done` (L116). BUILDER_WORKLOG.md section landed. mage gates both PASS. Drop closeout is the next phase.

### Findings

None.

### Hylla Feedback

N/A — review touched only Go source (`next/internal/ports/parser_fake.go`, `next/internal/ports/lsp_fake.go`, `next/internal/ports/ports_test.go`, plus `next/internal/ports/parser.go` + `next/internal/ports/lsp.go` for signature cross-reference) and markdown (PLAN.md, BUILDER_WORKLOG.md, BUILDER_QA_PROOF.md). Hylla MCP disconnected per spawn overrides; verification via `Read`, `mage checkPkg`, `mage check`. No Hylla query was attempted; MCP-unavailable was acknowledged in the spawn prompt, not a query miss.

---

## Droplet 5c.3 — Round 2 (Proof)

- **Reviewer:** `go-qa-proof-agent` (opus)
- **Mode:** PROOF (evidence-completeness pass)
- **Reviewed:** R2 absorption commit `3bf5f6e` adding zero-value subtests to `TestFakeLSP_Definition` + `TestFakeLSP_PackageInfo` in `next/internal/ports/ports_test.go`
- **Verdict: PASS**

### Premises

1. R2 adds zero-value subtests to the two TestX functions that lacked them per LATENT-LOW Attack-14.
2. The new subtests match the pattern of the three pre-existing zero-value subtests (Parser, References, Doc).
3. Coverage on `internal/ports` remains 100%.
4. Production files (`parser_fake.go`, `lsp_fake.go`, `types.go`, `parser.go`, `lsp.go`) are unchanged.
5. `mage check` is green repo-wide.
6. PLAN.md carries the R2 absorption note with state still `done`.
7. BUILDER_WORKLOG.md carries a `## Droplet 5c.3 — Round 2` section.
8. The three pre-existing zero-value subtests are untouched.

### Evidence

| Premise | Evidence pointer | Result |
|---|---|---|
| P1 — new zero-value subtests present | `ports_test.go:95-104` (`"zero-value returns zero Definition success"` calling `f.Definition(ctx, "", ports.Position{})` and asserting `got != (ports.Definition{})`); `ports_test.go:138-147` (`"zero-value returns zero PackageInfo success"` calling `f.PackageInfo(ctx, "")` and asserting `got != (ports.PackageInfo{})`) | PASS |
| P2 — symmetry with pre-existing pattern | Side-by-side compare: Parser zero-value `ports_test.go:51-60`, References zero-value `ports_test.go:187-196`, Doc zero-value `ports_test.go:226-235`. All five use the same shape: `t.Run("zero-value ...", func(t *testing.T) { f := &ports.FakeX{}; got, err := f.Method(ctx, <zero-args>); if err != nil { t.Fatalf(...) }; if got != <zero-expected> { t.Fatalf(...) } })`. Labels are typed per zero-form (`empty success` for slice/string, `zero X success` for comparable structs) — consistent with existing labels | PASS |
| P3 — coverage 100% | `cd next && mage checkPkg internal/ports` → `ok github.com/evanmschultz/hylla-next/internal/ports (cached) coverage: 100.0% of statements`. Cache hit reflects R2 commit state (test file is the most recent edit) | PASS |
| P4 — production files unchanged | `git log --oneline -- next/internal/ports/parser_fake.go next/internal/ports/lsp_fake.go next/internal/ports/types.go next/internal/ports/parser.go next/internal/ports/lsp.go` returns 3 entries: `991e8ff` (5c.3 R1), `27bf37a` (5c.2), `0b38174` (5c.1). R2 commit `3bf5f6e` is absent — none of these files touched in R2 | PASS |
| P5 — repo-wide mage check green | `cd next && mage check` → all packages report `ok ... coverage: ...`; `internal/ports` shows 100%, `internal/core` 100%, `cmd/hylla` 0.0% (carve-out per CLAUDE.md). No failures | PASS |
| P6 — PLAN.md R2 note + state=done | `PLAN.md:116` reads `**State:** done *(R2 absorption: 2026-05-18 — added zero-value subtests to TestFakeLSP_Definition + TestFakeLSP_PackageInfo; 100% coverage maintained)*` | PASS |
| P7 — BUILDER_WORKLOG.md Round 2 section | `BUILDER_WORKLOG.md:199-235` contains `## Droplet 5c.3 — Round 2` with trigger, files-touched, change description (subtest table), AC verification, mage results, design decisions, and Hylla Feedback subsections | PASS |
| P8 — pre-existing zero-value subtests unchanged | R2 diff is `+22 lines` across two insertion blocks; the Parser/References/Doc zero-value subtests appear in the post-R2 file at the same line ranges they would occupy after the two inserts (`ports_test.go:51-60`, `:187-196`, `:226-235`) — content matches the R1 form verbatim | PASS |

### Trace

- **Subtest pattern parity walk** — for each of the 5 TestX functions, located its `"zero-value ..."` subtest in `ports_test.go`. All five follow the same 4-step structure: (1) zero-value struct literal `f := &ports.FakeX{}`, (2) method invocation with zero / empty args, (3) error nil-check, (4) result zero-form check. Subtest labels disambiguate by zero-form: `"empty success"` for slice/string returns (nil slice / empty string), `"zero X success"` for comparable struct returns (`Definition`, `PackageInfo`). Pattern is symmetric, not merely "added two subtests."
- **R2 commit scope walk** — `git show --stat 3bf5f6e` confirms three files changed: `ports_test.go` (+22 -0), `BUILDER_WORKLOG.md` (+40 -0), `PLAN.md` (+1 -1). No production-file changes in R2. The PLAN.md `-1 +1` is the state-line annotation update, not a state flip.
- **Coverage-gate trace** — `internal/ports` has 5 production methods (Definition, References, PackageInfo, Doc, ParseFiles) each one return statement. Coverage = 5/5 = 100%. The two new zero-value subtests cover the same return statements already covered by the success / error subtests, so the coverage number is unchanged — but the subtest matrix is now uniformly symmetric across all 5 TestX functions, which is the actual deliverable.

### Conclusion

R2 absorption is complete and correct. All 7 verification checklist items pass with direct file-level evidence. The LATENT-LOW Attack-14 stylistic asymmetry is closed: every TestX function in `ports_test.go` now carries success / error / zero-value subtests in the same shape. Coverage stays at 100%, production code is untouched, repo-wide `mage check` is green, PLAN.md and BUILDER_WORKLOG.md carry the R2 record. **PASS.**

### Unknowns

None. All checklist items have direct evidence pointers in the table above.

### Hylla Feedback

N/A — review touched only Go test source (`next/internal/ports/ports_test.go`), commit metadata (`git show`, `git log`), markdown (PLAN.md, BUILDER_WORKLOG.md, BUILDER_QA_PROOF.md), and mage targets. Hylla MCP disconnected per spawn overrides — verification via `Read`, `Bash` (git + mage), no Hylla query attempted.
