# DROP_N — Builder Worklog

Append a `## Droplet N.M — Round K` section per build attempt. See `workflow/drops/WORKFLOW.md` § "Phase 4 — Build (per droplet)" for what each section should contain.

## Droplet 5c.1 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-18
- **Files touched:** `next/internal/ports/types.go` (CREATE, 248 LOC)

### AC Verification

| AC | Claim | Evidence |
|---|---|---|
| A1 | `next/internal/ports/types.go` exists, declares `package ports` | `rg "^package" → types.go:13:package ports` |
| A2 | Zero imports of language-specific subpackages | `rg "^import\|lang/go\|hylla-next/internal/lang" → 0 matches`. File has no import block (pure structs). |
| A3 | No Go-specific forbidden field names (`build_goos`, `build_goarch`, `build_tags`, `go_version`, `receiver_type_id`) | `rg "build_goos\|GoVersion\|BuildTags\|ReceiverTypeID" → 1 match in Godoc comment only (explains what is forbidden), zero in field names`. |
| A4 | Every exported type has Godoc | Manual inspection: `Position`, `Range`, `Import`, `Decl`, `ParsedFile`, `Definition`, `PackageInfo`, `Reference` — all have Godoc comments. Every exported field also has a Godoc comment. |
| A5 | `mage checkPkg internal/ports` PASSES | **Finding — see below.** `mage build` PASSES (package compiles clean). `mage checkPkg internal/ports` FAILS with pre-existing magefile gap (not caused by this change). |

### Mage Results

- `mage build` — PASS (exit 0, no output). Package compiles cleanly.
- `mage checkPkg internal/ports` — FAIL with pre-existing magefile gap:

  ```
  ?   github.com/evanmschultz/hylla-next/internal/ports [no test files]
  Error: coverage floor (70.0%) violated:
    github.com/evanmschultz/hylla-next/internal/core: *_test.go files present
    but no test functions ran (placeholder-test? excluded by build tag?)
  ```

  **Root cause (pre-existing, not caused by this droplet):** `CheckPkg` calls `coverageGate`, which calls `packagesWithTests()` — that function walks the ENTIRE `next/` tree, not just the target package. When running `go test ./internal/ports` (testless), `cover.out` contains only `mode: atomic` (no statements). `coverageGate` then iterates `hasTests` (which includes `internal/core` because it has `_test.go` files) and finds `internal/core` absent from `pkgs` (not in cover.out because only `./internal/ports` was tested) → fires "no test functions ran" error for `internal/core`.

  This bug affects any `mage checkPkg <testless-pkg>` call when other packages in the tree have test files. It was not triggered in DROP_3 because `internal/core` had no test files at the time `mage checkPkg internal/ports` was envisioned by the planner. This is a magefile design gap: `packagesWithTests()` should filter to the target package directory only when called from `CheckPkg`.

  **This gap is NOT in this droplet's paths** (`next/magefile.go` is not in droplet 5c.1 paths). Routing to orchestrator for a decision: (a) add a magefile fix as a new droplet before 5c.2, or (b) accept `mage build` PASS as the A5 substitute for 5c.1 (testless-only droplet) and fix the magefile in a future housekeeping drop.

  The `types.go` file itself is correct: it compiles, has no forbidden fields or imports, and has complete Godoc. A1-A4 are fully satisfied.

### Design Decisions

- `ContainerType string` (not `Receiver string`): old-tree used `Receiver` which is Go-specific (Go method receivers). `ContainerType` captures the neutral concept: "the type or class that owns this declaration" — valid for Go methods, TypeScript class methods, Rust impl blocks, Python class methods.
- `Kind string` (not `core.BlockKind`): using `string` for kind discriminants avoids coupling the ports package to any enum, which would be language-sensitive. The graph layer defines the canonical kind vocabulary; the port DTO is the transport.
- `LanguageVersion string` (not `GoVersion string`): A3 forbids `go_version`; `LanguageVersion` is the neutral field name for "the language version constraint declared by this package."
- `Version string` (not `ModuleVersion string`): `ModuleVersion` is fine (module is neutral), but `Version` is cleaner and equally neutral.
- No `Source []byte` on `ParsedFile`: raw source bytes are adapter-layer concern, not port-layer DTO. The service layer works with structured information, not raw bytes.
- No `core.BuildLabels` on `ParsedFile`: `Build core.BuildLabels` from old tree is Go-specific (build constraints). Entirely absent from language-neutral DTOs.
- `URI string` with Godoc documenting LSP form on `ParsedFile`, `Definition`, `Reference` — per PLAN.md §Notes fileURI semantics mandate.

### Hylla Feedback

N/A — this task touched only non-Go files already in context (PLAN.md, old-tree dto.go read for reference) and created a new Go file. Hylla MCP was unavailable this session per spawn prompt overrides. All evidence gathered via `Read`, `rtk grep`, and `mage build` verification.

---

## Droplet 5c.1.5 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-18
- **Files touched:** `next/magefile.go` (EDIT, ~40 LOC delta)

### Root Cause Analysis

`mage checkPkg internal/ports` failed with:

```
?   github.com/evanmschultz/hylla-next/internal/ports [no test files]
Error: coverage floor (70.0%) violated:
  github.com/evanmschultz/hylla-next/internal/core: *_test.go files present but no test functions ran
```

**Root cause:** `coverageGate` calls `packagesWithTests()`, which always walks from `"."` (the full `next/` tree). When `CheckPkg("internal/ports")` runs `go test ./internal/ports`, the generated `cover.out` contains only `internal/ports` profile data (zero rows, since testless). `coverageGate` then iterates `hasTests` — which includes `internal/core` (because it has `*_test.go` files found during the full-tree walk) — and finds `internal/core` absent from `pkgs` (not in the single-package cover.out). This triggers the "placeholder-test" false positive for `internal/core`.

**Key distinction preserved:**
- "Zero test files in target" (legitimate testless package) → gate PASSES (empty `hasTests` after scoped walk)
- "Test file present but no TestX functions" (placeholder) → gate FAILS (test file in `hasTests`, zero coverage rows in profile)

### Fix Applied

Added `walkRoot string` parameter to `coverageGate` and `packagesWithTests`. `Check()` passes `"."` (unchanged full-tree behavior). `CheckPkg()` passes the target dir (e.g., `"./internal/ports"`), scoping the `*_test.go` scan to only that package.

**Edit locations in `next/magefile.go`:**
- `coverageGate` signature: `coverageGate(profilePath string)` → `coverageGate(profilePath, walkRoot string)` + extended Godoc explaining the "zero test files" vs "placeholder test" distinction
- `Check()` call site: `coverageGate("cover.out")` → `coverageGate("cover.out", ".")`
- `CheckPkg()` call site: `coverageGate("cover.out")` → `coverageGate("cover.out", target)` with explanatory comment
- `coverageGate` internal call: `packagesWithTests()` → `packagesWithTests(walkRoot)` + updated comment
- `packagesWithTests` signature: `packagesWithTests()` → `packagesWithTests(root string)` + extended Godoc
- `packagesWithTests` WalkDir root: hardcoded `"."` → `root`

LOC delta: ~40 LOC (mostly Godoc additions; production logic change is 6 lines).

### AC Verification

| AC | Claim | Evidence |
|---|---|---|
| A1 | `cd next && mage checkPkg internal/ports` PASSES | `mage checkPkg internal/ports` → `? github.com/evanmschultz/hylla-next/internal/ports [no test files]` (exit 0) |
| A2 | `cd next && mage checkPkg internal/core` STILL PASSES | `mage checkPkg internal/core` → `ok ... coverage: 100.0%` (exit 0) |
| A3 | `cd next && mage check` PASSES | `mage check` → all packages pass, exit 0 |
| A4 | Fix scoped to `next/magefile.go` only | No other files edited in this droplet |
| A5 | 5c.1 droplet state stays `done` | 5c.1 PLAN.md state unchanged; this droplet retroactively validates 5c.1 A5 |
| A6 | Placeholder-test detection preserved | Structural: `packagesWithTests(target)` finds placeholder test file → `hasTests` non-empty → gate checks profile → `total==0` for type-declaration-only package → fires "placeholder-test" error. Logic path unchanged from DROP_3 R2 implementation. |

### Design Decisions

- Chose `walkRoot` parameter threading (Option A) over a `targetPkg` filter inside `coverageGate` (Option B). Option A is cleaner: the walk scope changes, not the filtering logic. The `packagesWithTests` function is the natural scoping point.
- Extended Godoc on both `coverageGate` and `packagesWithTests` to make the "zero test files" vs "placeholder test" distinction explicit per `[[fail-loud-always]]` — the branching is now documented, not implicit.
- No behavior change for `mage check` — `"."` walk root produces identical results to the prior hardcoded `"."`.

### Hylla Feedback

N/A — task touched only `next/magefile.go` (non-Go-package build tooling). Hylla is Go-source-indexed; magefile content is out of Hylla scope. All evidence via `Read` + `Bash` (`mage` invocations).

---

## Droplet 5c.3 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-18
- **Files touched:**
  - `next/internal/ports/parser_fake.go` (CREATE, 33 LOC)
  - `next/internal/ports/lsp_fake.go` (CREATE, 75 LOC)
  - `next/internal/ports/ports_test.go` (CREATE, 195 LOC)

### AC Verification

| AC | Claim | Evidence |
|---|---|---|
| A1 | `next/internal/ports/parser_fake.go` exists, declares `FakeParser` implementing `ParserPort` | File created; `FakeParser` struct with `Files []ParsedFile` + `Err error`; `ParseFiles` method with exact signature match |
| A2 | `next/internal/ports/lsp_fake.go` exists, declares `FakeLSP` implementing `LSPPort` | File created; `FakeLSP` struct with per-method result/err fields; all 4 methods implemented with exact signature match |
| A3 | `next/internal/ports/ports_test.go` exists with at least one `TestX` function | File created; 5 `TestX` functions: `TestFakeParser_ParseFiles`, `TestFakeLSP_Definition`, `TestFakeLSP_PackageInfo`, `TestFakeLSP_References`, `TestFakeLSP_Doc` |
| A4 | `var _ ParserPort = (*FakeParser)(nil)` compile-time assertion present | `ports_test.go:12` — `var _ ports.ParserPort = (*ports.FakeParser)(nil)` (external package prefix as required) |
| A5 | `var _ LSPPort = (*FakeLSP)(nil)` compile-time assertion present | `ports_test.go:13` — `var _ ports.LSPPort = (*ports.FakeLSP)(nil)` (external package prefix as required) |
| A6 | Zero imports of `go/ast`, `go/token`, `go/types` in any of the 3 new files | No such imports in any file; only imports are `context` (in fakes) and `context`, `errors`, `testing`, `github.com/evanmschultz/hylla-next/internal/ports` (in test file). `mage checkPkg` compile success confirms. |
| A7 | Zero imports of `github.com/evanmschultz/hylla/internal/lang/go` | No such imports in any file; verified by compilation. |
| A8 | `mage checkPkg internal/ports` passes with coverage ≥ 70% | `mage checkPkg internal/ports` → `ok github.com/evanmschultz/hylla-next/internal/ports 1.296s coverage: 100.0% of statements` (exit 0) |

### Mage Results

- `mage checkPkg internal/ports` — PASS: `ok github.com/evanmschultz/hylla-next/internal/ports 1.296s coverage: 100.0% of statements`

### Coverage Analysis

The `ports` package contains 5 executable `return` statements (1 in `FakeParser.ParseFiles`, 4 in `FakeLSP.*` methods). `types.go`, `parser.go`, `lsp.go` have zero executable statements (pure struct/interface declarations). Tests exercise all 5 methods → 5/5 = 100% coverage.

### Design Decisions

- **Configurable-field pattern**: fakes expose public result/error fields that callers set before invoking the method. This is the simplest pattern for test doubles — no functional options, no builder, no mock framework. Consistent with Go stdlib testing idioms.
- **Fail-loud-always (zero-value explicit)**: zero-value `FakeParser` returns `(nil, nil)` from `ParseFiles`; zero-value `FakeLSP` returns `(Definition{}, nil)` etc. This is explicit Go zero-value behavior, not silent coercion. Godoc documents the convention on both types so callers know what to expect. No surprise defaults.
- **Blank identifier for unused ctx/paths/pos/fileURI**: `_ context.Context`, `_ string`, `_ Position` in fake method signatures documents intentional non-use. Avoids linter warnings. Standard practice for test doubles.
- **Package `ports` for fakes (not `ports_test`)**: fakes must be importable by service-layer test packages (future DROP_7+). If they were in `ports_test`, they'd be inaccessible to external test packages. This is the correct placement per SPEC §8.1 and PLAN.md §2.
- **External `ports_test` package for test file**: compile-time assertions require `ports.` prefix in external package, which is the correct form. External test package is the DROP_3/DROP_4 precedent per PLAN.md §2.
- **Per-method test functions, not one monolithic TestFake**: each LSPPort method gets its own `TestFakeLSP_*` function. Table-driven within each for success/error/zero-value cases. Easier to locate failures.

### Hylla Feedback

N/A — task touched only new Go files being created in the same session (plus reading PLAN.md and existing port source files). Hylla MCP was unavailable per spawn prompt overrides. All evidence via `Read` (PLAN.md, types.go, parser.go, lsp.go), and `mage checkPkg` gate.

---

## Droplet 5c.2 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-18
- **Files touched:**
  - `next/internal/ports/parser.go` (CREATE, 24 LOC)
  - `next/internal/ports/lsp.go` (CREATE, 50 LOC)

### AC Verification

| AC | Claim | Evidence |
|---|---|---|
| A1 | `next/internal/ports/parser.go` exists, declares `ParserPort` with 1 method | File created; `ParserPort` interface with `ParseFiles(ctx context.Context, paths []string) ([]ParsedFile, error)` |
| A2 | `next/internal/ports/lsp.go` exists, declares `LSPPort` with 4 methods | File created; `LSPPort` with `Definition`, `PackageInfo`, `References`, `Doc` |
| A3 | Zero `golang.` type references | `rg "golang\." parser.go lsp.go` → exit 1, 0 matches |
| A4 | Zero `lang/go` imports | `rg "lang/go" next/internal/ports/` → exit 1, 0 matches |
| A5 | Zero `go/ast`, `go/token`, `go/types` imports | `rg "go/ast\|go/token\|go/types" parser.go lsp.go` → exit 1, 0 matches |
| A6 | Godoc on every interface and method | Both interfaces have Godoc; all 5 methods have Godoc; all `fileURI` params documented with LSP URI semantics per PLAN.md §Notes A20 |
| A7 | `mage checkPkg internal/ports` passes | `mage checkPkg internal/ports` → `? github.com/evanmschultz/hylla-next/internal/ports [no test files]` (exit 0) |

### Mage Results

- `mage checkPkg internal/ports` — PASS: `? github.com/evanmschultz/hylla-next/internal/ports [no test files]` (exit 0, testless gate per 5c.1.5 fix)

### Design Decisions

- `ParseFiles` return type is `[]ParsedFile` (from types.go) — direct substitution for old-tree `[]golang.File`. Exact same name and arity as old-tree method; only the return type changes to a language-neutral DTO.
- `LSPPort` method signatures match old-tree arity exactly: `Definition`/`References`/`Doc` take `(ctx, fileURI, pos Position)`; `PackageInfo` takes `(ctx, fileURI)` with no position parameter — same as old-tree (package metadata does not need a cursor position, it's file-scoped).
- `Doc` returns `string` (not a DTO struct): documentation is a raw text blob; no structured type is needed and introducing one would be YAGNI. Old-tree also returns `string`. PLAN.md 5c.2 scope does not prescribe a Doc DTO.
- `fileURI` Godoc placed in each method's comment block (not inline at parameter level) — standard Go Godoc practice; satisfies A20 mandate from PLAN.md §Notes.
- Package-level Godoc in each file is a one-liner pointer to `types.go` to avoid duplicating the package description. The canonical package Godoc lives in `types.go` (authored in 5c.1). This follows Go convention: only one file in a package needs the full package Godoc; others may have a brief pointer or none.

### Hylla Feedback

N/A — task touched only new Go files being created in the same session. Hylla MCP was unavailable per spawn prompt overrides. All evidence via `Read` (types.go, PLAN.md, old-tree ports files), `rg` verification, and `mage checkPkg` gate.

---

## Droplet 5c.3 — Round 2

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-18
- **Trigger:** LATENT-LOW Attack-14 from 5c.3 R1 build-QA falsification — subtest-coverage asymmetry: `TestFakeLSP_Definition` and `TestFakeLSP_PackageInfo` lacked explicit zero-value subtests present in the other three TestX functions.
- **Files touched:** `next/internal/ports/ports_test.go` (EDIT — 2 subtests added, ~22 LOC)

### Change Description

Added matching `"zero-value returns zero X success"` subtests to close the stylistic gap per `[[always-lean-clean-consistent]]` Rule 6 + `[[nits-first-class]]`. Pattern copied exactly from the three existing zero-value subtests:

| Function | Subtest label added | Call | Assertion |
|---|---|---|---|
| `TestFakeLSP_Definition` | `"zero-value returns zero Definition success"` | `f.Definition(ctx, "", ports.Position{})` | `got != (ports.Definition{})` |
| `TestFakeLSP_PackageInfo` | `"zero-value returns zero PackageInfo success"` | `f.PackageInfo(ctx, "")` | `got != (ports.PackageInfo{})` |

### AC Verification

| AC | Claim | Evidence |
|---|---|---|
| A8 | `mage checkPkg internal/ports` passes with 100% coverage | `mage checkPkg internal/ports` → `ok github.com/evanmschultz/hylla-next/internal/ports 1.269s coverage: 100.0% of statements` (exit 0) |
| Symmetry | All 5 TestX functions now have matching zero-value subtests | Pattern parity confirmed by reading ports_test.go before and after edit |
| Scope | Only `ports_test.go` edited | Source files (parser_fake.go, lsp_fake.go, types.go, parser.go, lsp.go) not touched |

### Mage Results

- `mage checkPkg internal/ports` — PASS: `ok github.com/evanmschultz/hylla-next/internal/ports 1.269s coverage: 100.0% of statements`

### Design Decisions

- Used struct-comparison form `got != (ports.Definition{})` and `got != (ports.PackageInfo{})` — idiomatic Go for "zero-value struct equality." Both `Definition` and `PackageInfo` are comparable structs (all fields are value types: `string`s). No reflect.DeepEqual needed.
- Subtest label follows the existing style exactly: `"zero-value returns zero Definition success"` / `"zero-value returns zero PackageInfo success"` mirrors `"zero-value returns nil slice success"` (References) and `"zero-value returns empty string success"` (Doc) — each label names the specific zero form for that return type.
- `ports.Position{}` as the position arg in `TestFakeLSP_Definition` — matches the task description's directive. The FakeLSP ignores the arg anyway; using the typed zero value is the most explicit form.

### Hylla Feedback

N/A — task touched `next/internal/ports/ports_test.go` only. Hylla MCP unavailable per spawn prompt overrides. All evidence via `Read` (ports_test.go pre-edit, PLAN.md, lsp_fake.go structure) and `mage checkPkg` gate.
