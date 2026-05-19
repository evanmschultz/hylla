# DROP_5c — Hexagonal violation fix in `next/internal/` (Go-code retroactive)

**State:** done
**Blocked by:** DROP_5b (closed 2026-05-16)
**Paths (expected):**
- `next/internal/ports/types.go` (new — language-neutral DTO types)
- `next/internal/ports/parser.go` (new — ParserPort interface)
- `next/internal/ports/lsp.go` (new — LSPPort interface)
- `next/internal/ports/parser_fake.go` (new — fake ParserPort for tests)
- `next/internal/ports/lsp_fake.go` (new — fake LSPPort for tests)
- `next/internal/ports/ports_test.go` (new — compile-time assertions + behavioral coverage)
**Packages (expected):** `next/internal/ports`
**PLAN.md ref:** `PLAN.md` → DROP_5 → sub-drop 5c row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-16
**Closed:** 2026-05-16

## Scope

Create the `next/internal/ports/` package with language-agnostic `ParserPort` and `LSPPort` interface definitions and their corresponding language-neutral DTO types. This is the rebuild's correct answer to the hexagonal port-boundary violations documented in `OWNERSHIP_CONTRACT.md` §1 row 70 and `REFINEMENTS.md` Stream C §3: the old tree couples its port interfaces directly to Go-specific adapter types (`internal/lang/go.File`, `golang.Position`, etc.), making the "polyglot foundation" claim structurally false at the port boundary. DROP_5c creates these ports clean from the start in `next/` — before any downstream drop (DROP_6+ Logger, StoragePort, structural ingest) introduces dependencies — so the violation never enters the rebuild tree. This is the SPEC §11.10 "DROP_4: ports interfaces (carry-forward shape; language-neutral DTOs for `LSPPort` + `ParserPort` per §6)" work, executed as a retroactive precondition fix in the DROP_5 sub-drop family.

The `go/ast`/`go/token`/`go/types` coupling in the old tree's structural service is pre-fixed by design: the rebuild's structural service (future DROP_9+) uses tree-sitter per §6.1, so those imports never appear in `next/`. The tree-sitter adapter's hardcoded Go grammar (old `internal/adapters/parser/treesitter/parser.go:36`) is future adapter work (DROP_16 Go language adapter) that creates the adapter correctly from scratch. This drop's scope is the port interfaces + DTOs only.

## Planner

**R2 absorption (2026-05-16):** CE-1 routed to closeout — PLAN.md §Notes commits to OWNERSHIP_CONTRACT row 70 framing update at drop-close; CE-2 pinned flat-structure convention for future port drops in §Notes; A13 dropped redundant repo-wide `mage check` from 5c.3 A9 (touched-package gate only; repo-wide is Phase 6 drop-close); A15/Proof-1.1 wording precision applied to 5c.1 A1 (module-vs-import-path); A20 fileURI URI semantics committed in §Notes with Godoc mandate on LSPPort method signatures.

### §1 Audit findings

**Violation site 1 — `internal/ports/parser.go` (old tree, reference):**
Port interface `ParserPort` has 1 method: `ParseFiles(ctx context.Context, paths []string) ([]golang.File, error)`. The return type `golang.File` is from `github.com/evanmschultz/hylla/internal/lang/go` (a Go-specific adapter package). The port depends on the adapter — hexagonal violation. Source: `internal/ports/parser.go:7-14` (Read-confirmed).

**Violation site 2 — `internal/ports/lsp.go` (old tree, reference):**
Port interface `LSPPort` has 4 methods: `Definition`, `PackageInfo`, `References`, `Doc`. All take `golang.Position` and return `golang.Definition`, `golang.PackageInfo`, `[]golang.Reference` — all Go-specific types. Source: `internal/ports/lsp.go:7-20` (Read-confirmed).

**Violation site 3 — `internal/ingest/structural/service.go` (old tree, reference):**
Old structural service imports `go/ast`, `go/token`, `go/types` at lines 7-9 because it uses Go stdlib AST parsing. Rebuild uses tree-sitter (§6.1), so these imports are pre-fixed by design: the rebuild structural service (DROP_9+) never imports `go/ast`. No droplet needed here.

**Violation site 4 — `internal/adapters/parser/treesitter/parser.go:36` (old tree, reference):**
Hardcodes `tree_sitter_go.Language()`. Adapter drops (DROP_16+) create per-language adapters from scratch using the abstract grammar dispatch pattern (§8.3). Out of scope for this drop.

**`next/` current state:** Only `next/internal/core/` exists (4 files: `artifact_ref.go`, `artifact_ref_test.go`, `enrichment_mode.go`, `enrichment_mode_test.go`). `next/internal/ports/` does not exist. All files in this drop are NEW.

**SPEC constraints:**
- §3.2.2 — Rebuild's `ParserPort` and `LSPPort` return language-neutral DTOs, not Go-specific types.
- §6.1 — `RefResolver` per-language component calls `LSPPort`; `LSPPort` is consumed by language adapter layer, NOT by the port itself.
- §8.1 — "Every port has a fake under `internal/ports/<port>/fake.go` (or equivalent)."
- §11.10 — Ports interfaces are the SPEC §11.10 "DROP_4" rebuild step; language-neutral DTOs per §6.
- `next/magefile.go` provides `mage checkPkg internal/ports` and `mage check` for verification.

**Language-neutral DTO design scope:** The SPEC specifies the REQUIREMENT (no Go-specific types in port signatures) but does not prescribe exact struct field names. The builder designs the DTO shapes based on: (a) what `StructuralMapper` (§6.1) and `RefResolver` need to consume, (b) the old-tree DTO shapes in `internal/lang/go/dto.go` as reference for what information the port must convey, (c) polyglot correctness (no `go_version`, `build_tags`, Go-specific fields at the port level). Key shapes needed: source position (`Position`), source span (`Range`), parsed-file summary (`ParsedFile`), declaration descriptor (`Decl`), import descriptor (`Import`), resolved definition (`Definition`), package metadata (`PackageInfo`), symbol reference (`Reference`). Builder names these types; ACs verify zero Go-specific type names appear at the port signature level.

**Coverage gate consideration (from REFINEMENTS.md DROP_3 C36):** Interface-only + struct-only packages can produce zero coverage statement rows, making the gate misleading. The fake + test droplet (5c.3) provides concrete method implementations that are statement-coverable. ACs require at least one `TestX` function exercising the fakes so coverage rows exist.

---

### §2 Droplets

#### Droplet 5c.1 — Language-neutral DTO types

- **State:** done
- **Paths:** `next/internal/ports/types.go`
- **Packages:** `next/internal/ports`
- **Blocked by:** —
- **Scope:** Create `next/internal/ports/types.go` (new file, new package `ports` under module `github.com/evanmschultz/hylla-next`). Define language-neutral value types used by both `ParserPort` and `LSPPort`: source position, source range, parsed-file summary (file path + package name + imports + declarations), declaration descriptor (name, kind-string, doc), import descriptor (path, alias), resolved definition (package path, name, doc, URI, position), package metadata (import path, name, module path, version), symbol reference (URI, range, package path, name, kind-string). Types are language-agnostic — no Go-specific fields (`build_goos`, `build_tags`, `go_version`, `receiver_type_id`, `build_goarch`). Godoc on every type and field. All types are NEW — not yet in the rebuild tree.

- **Acceptance:**
  - A1: `next/internal/ports/types.go` exists and declares package `ports` (import path `github.com/evanmschultz/hylla-next/internal/ports` within module `github.com/evanmschultz/hylla-next`).
  - A2: No import of `github.com/evanmschultz/hylla-next/internal/lang/go` (or any language-specific subpackage) in `types.go`.
  - A3: No Go-specific field names appear in any declared struct (`build_goos`, `build_goarch`, `build_tags`, `go_version`, `receiver_type_id` are absent).
  - A4: Every exported type has a Godoc comment.
  - A5: `mage checkPkg internal/ports` passes from `next/` — the package compiles cleanly with no errors (no test file yet at this droplet; gate is a no-op per `next/magefile.go:108-123` package-has-tests check, confirmed by DROP_3 precedent for testless packages).

---

#### Droplet 5c.1.5 — Magefile testless-package handling fix (dev-approved Path A 2026-05-16)

- **State:** done
- **Paths:** `next/magefile.go`
- **Packages:** — (magefile is build tooling, not a Go package consumer)
- **Blocked by:** 5c.1
- **Scope:** Fix `CheckPkg`'s testless-package gate logic so that `mage checkPkg <pkg>` PASSES cleanly when `<pkg>` has zero test files (legitimate testless package, NOT a placeholder-test stub). The current `CheckPkg` walks the entire `next/` tree via `packagesWithTests()` and the single-package `cover.out` assembly mismatches when a testless package exists alongside packages with tests. Root cause documented in 5c.1 builder worklog (mage build PASS but mage checkPkg FAIL on `next/internal/ports/` with only `types.go`). Per CLAUDE.md "If a mage target has a bug, fix the target — don't bypass". Per [[always-lean-clean-consistent]] Rule 6: align magefile behavior with cascade's legitimate testless-package pattern (5c.1 = types-only; coverage assertion deferred to 5c.3 fakes+tests). After fix, re-run `mage checkPkg internal/ports` to retroactively verify 5c.1 A5 (5c.1 droplet stays `done` — this droplet retroactively unblocks its gate, not re-runs its build).

- **Acceptance:**
  - A1: `cd next && mage checkPkg internal/ports` PASSES (exit 0) — testless package gate is now correct.
  - A2: `cd next && mage checkPkg internal/core` STILL PASSES (no regression on test-bearing package gate).
  - A3: `cd next && mage check` PASSES (no regression on full-tree gate).
  - A4: Fix is scoped to `next/magefile.go` only — no other source file touched.
  - A5: 5c.1 droplet state stays `done` (this droplet retroactively unblocks A5 verification; the orchestrator re-runs the gate post-builder).
  - A6: Magefile change preserves the existing placeholder-test detection (per `next/magefile.go:268-289` zero-rows-check from DROP_3 R2) — a true placeholder test (test file with zero TestX functions) STILL fails the gate. Distinguish: "zero test files" (legitimate) vs "zero TestX functions in present test files" (placeholder).

---

#### Droplet 5c.2 — ParserPort and LSPPort interfaces

- **State:** done
- **Paths:** `next/internal/ports/parser.go`, `next/internal/ports/lsp.go`
- **Packages:** `next/internal/ports`
- **Blocked by:** 5c.1.5
- **Scope:** Create `next/internal/ports/parser.go` and `next/internal/ports/lsp.go`. `ParserPort` declares exactly 1 method `ParseFiles(ctx context.Context, paths []string) ([]<DTO>, error)` where `<DTO>` is the parsed-file type from 5c.1 — NOT `golang.File`. `LSPPort` declares the 4 methods from the old-tree shape (Definition, PackageInfo, References, Doc) using language-neutral DTO parameter and return types from 5c.1 — NOT `golang.Position`, `golang.Definition`, etc. Context import (`"context"`) is the ONLY external import; no `internal/lang/go` or Go-stdlib AST/token/types imports. Godoc on every interface and method, explaining why (not how). Both files are NEW — not yet in the rebuild tree.

- **Acceptance:**
  - A1: `next/internal/ports/parser.go` exists, declares `ParserPort` interface with 1 method.
  - A2: `next/internal/ports/lsp.go` exists, declares `LSPPort` interface with 4 methods.
  - A3: Zero occurrences of `golang.File`, `golang.Position`, `golang.Definition`, `golang.Reference`, `golang.PackageInfo` in either file — verified by `rg "golang\." next/internal/ports/parser.go next/internal/ports/lsp.go`.
  - A4: Zero imports of `github.com/evanmschultz/hylla/internal/lang/go` or `internal/lang/go` in either file — verified by `rg "lang/go" next/internal/ports/`.
  - A5: Zero imports of `go/ast`, `go/token`, `go/types` in either file.
  - A6: Every interface and method has a Godoc comment.
  - A7: `mage checkPkg internal/ports` passes from `next/` — package compiles cleanly (no test file yet; gate no-op for testless package).

---

#### Droplet 5c.3 — Fake implementations and test coverage

- **State:** done *(R2 absorption: 2026-05-18 — added zero-value subtests to `TestFakeLSP_Definition` + `TestFakeLSP_PackageInfo`; 100% coverage maintained)*
- **Paths:** `next/internal/ports/parser_fake.go`, `next/internal/ports/lsp_fake.go`, `next/internal/ports/ports_test.go`
- **Packages:** `next/internal/ports`
- **Blocked by:** 5c.2
- **Scope:** Create fake implementations satisfying `ParserPort` and `LSPPort` for use by service-package tests (per SPEC §8.1). `FakeParser` in `parser_fake.go`: configurable return value (caller sets `Files []<ParsedFile>` and `Err error`; `ParseFiles` returns them). `FakeLSP` in `lsp_fake.go`: configurable return values per method (caller sets fields; methods return them). Fakes are in package `ports` (not `ports_test`), so service-package tests can import them. Create `ports_test.go` in package `ports_test`: (a) compile-time interface-satisfaction assertions (`var _ ParserPort = (*FakeParser)(nil)`, `var _ LSPPort = (*FakeLSP)(nil)`), (b) at least one `TestX` function exercising `FakeParser.ParseFiles` and `FakeLSP.*` methods to produce coverage rows. Tests must not use `go/ast`, `go/token`, `go/types` imports. All 3 files are NEW.

- **Acceptance:**
  - A1: `next/internal/ports/parser_fake.go` exists, declares `FakeParser` implementing `ParserPort`.
  - A2: `next/internal/ports/lsp_fake.go` exists, declares `FakeLSP` implementing `LSPPort`.
  - A3: `next/internal/ports/ports_test.go` exists with at least one `TestX` function (satisfies the CLAUDE.md "no placeholder test files" rule).
  - A4: `var _ ParserPort = (*FakeParser)(nil)` compile-time assertion present (or equivalent form).
  - A5: `var _ LSPPort = (*FakeLSP)(nil)` compile-time assertion present (or equivalent form).
  - A6: Zero imports of `go/ast`, `go/token`, `go/types` in any of the 3 new files.
  - A7: Zero imports of `github.com/evanmschultz/hylla/internal/lang/go` in any of the 3 new files — verified by `rg "lang/go" next/internal/ports/`.
  - A8: `mage checkPkg internal/ports` passes from `next/` with coverage ≥ 70% on the `ports` package (fake methods + test assertions provide statement coverage).

---

## Notes

### Decision: DTO types in `next/internal/ports/types.go`, not a sub-package

SPEC §8.1 says "fake under `internal/ports/<port>/fake.go` (or equivalent)" — the "(or equivalent)" allows flat files in the `ports` package. Given DROP_5c's 6-file footprint is entirely within one package (and total LOC is well under 200), a sub-package split would be premature. Builder may use `ports/types.go` as the DTO home; if the builder judges a sub-package cleaner, that's within the AC envelope (the ACs verify behavior, not file structure beyond the listed paths). The planner's path list above is the EXPECTED shape; minor deviations (e.g., merging `types.go` content into `parser.go`) are acceptable if all ACs still pass.

### Decision: `go/ast`/`go/token`/`go/types` violations are pre-fixed by design

The old tree's structural service imports `go/ast` etc. because it uses the Go stdlib AST. The rebuild's structural service (future DROP_9+) uses tree-sitter (§6.1 adapter contract). The violation never enters `next/` because the structural service is written from scratch using the correct architecture. No separate droplet is needed for this; ACs across 5c.1-5c.3 include `go/ast` import absence as a sentinel.

### Decision: Tree-sitter adapter hardcoding is DROP_16 scope

The old tree's `internal/adapters/parser/treesitter/parser.go` hardcodes `tree_sitter_go.Language()`. The rebuild's Go adapter (DROP_16) creates this adapter correctly using per-language grammar registration. Out of scope for DROP_5c.

### Decision: No cross-package consumers to update

Since `next/internal/ports/` does not yet exist and no rebuild code imports it, there are no consumer call sites to update. Future drops (Logger, StoragePort, structural ingest) will import this package directly.

### Mage context

Builder runs from the `next/` directory (NOT the worktree root) or passes the correct path context. `mage checkPkg internal/ports` works from `next/` per `next/magefile.go:108-123`. `mage check` runs full suite from `next/`.

### Closeout commitment: OWNERSHIP_CONTRACT row 70 framing update (CE-1)

OWNERSHIP_CONTRACT row 70 cites violation paths with `next/internal/ports/parser.go:5-13`, `next/internal/ports/lsp.go:5-19`, `next/internal/ingest/structural/service.go:7-9`, and `next/internal/adapters/parser/treesitter/parser.go:33-38`. None of these files exist in `next/` — the citations were authored pre-emptively when row 70 was written. After DROP_5c closes, the row text must not read "FIX VIOLATIONS" because no violations existed in `next/` to fix. At drop-close (CLOSEOUT.md / L1 closeout sweep), OWNERSHIP_CONTRACT row 70 must be updated to reflect: "DROP_5c LANDED — CREATED clean language-neutral ports in `next/internal/ports/` (paths were absent in `next/` pre-drop; violations remain only in old-tree reference tree and are pre-fixed by design via correct rebuild architecture). DROP_6+ precondition met."

### Future port-drop structure convention (CE-2)

DROP_5c picks flat structure for fakes: `ports/parser_fake.go` and `ports/lsp_fake.go` (one file per port, all in package `ports`). This is the convention for `next/internal/ports/`. Future port drops (DROP_6 Logger, DROP_7 StoragePort, and any later service-layer ports) inherit flat structure (`internal/ports/<port>.go` for interface, `internal/ports/<port>_fake.go` for fake) unless port-specific complexity — for example, multiple variant implementations needing isolation, or a port's fake requiring so many internal helpers that a sub-package is cleaner — explicitly justifies a sub-package split. When a future drop introduces a sub-package split, that drop refactors the whole `internal/ports/` tree to match the new shape in the same droplet, avoiding mixed flat-and-nested asymmetry per `[[always-lean-clean-consistent]]` Rule 6.

### `fileURI` semantics — LSP URI form (A20)

The `LSPPort` methods that accept a `fileURI string` parameter (for example `References`, `Definition`, and `Doc` in the old-tree shape) use the LSP wire-protocol file URI form: `file:///absolute/path/to/file.go`, per the Language Server Protocol specification §3.14 `TextDocumentIdentifier`. This is distinct from a bare filesystem path (`/absolute/path/to/file.go`). The builder must document this on every `fileURI string` parameter in the `LSPPort` interface Godoc — e.g.: `// fileURI is an LSP-style file URI (e.g. "file:///path/to/file.go"), not a bare filesystem path.` Callers constructing a `fileURI` from a filesystem path must apply URI encoding; callers consuming a `fileURI` must strip the `file://` scheme before passing to filesystem APIs.

### Hylla Feedback

N/A — this planning pass used only `Read`, `Bash` (ls, rg), and direct SPEC/contract document reads. Hylla MCP was unavailable this session per spawn prompt overrides. All planning is grounded in directly read source files and SPEC text.
