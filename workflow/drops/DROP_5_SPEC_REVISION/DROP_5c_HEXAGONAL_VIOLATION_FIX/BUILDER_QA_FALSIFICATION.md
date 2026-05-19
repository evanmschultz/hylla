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

## Droplet 5c.1 — Round 1 (Falsification)

- **QA agent:** `go-qa-falsification-agent`
- **Model:** opus
- **Started:** 2026-05-18
- **Target file:** `next/internal/ports/types.go` (NEW, 248 LOC, 8 exported DTO types)
- **A5 re-verified:** `cd next && mage checkPkg internal/ports` → `? github.com/evanmschultz/hylla-next/internal/ports [no test files]`, exit 0
- **Repo-wide gate:** `cd next && mage check` → clean (no `FAIL` lines; `internal/core` 100%, `internal/ports` no test files)

### Attack Surface Coverage

| # | Attack | Verdict | Severity |
|---|---|---|---|
| 1 | Language-neutrality field leak | REFUTED | — |
| 2 | Hidden Go-specific imports | REFUTED | — |
| 3 | Godoc completeness | REFUTED | — |
| 4 | LOC creep beyond cascade ceiling | LATENT | LOW |
| 5 | Type-naming conflicts (Position / Range / Import / Decl) | REFUTED | — |
| 6 | §3.2.2 / §6.1 forward-compat coverage | REFUTED | — |
| 7 | A5 `mage checkPkg internal/ports` PASS | REFUTED | — |
| 8 | `mage check` repo-wide regression | REFUTED | — |
| 9 | `types.go` file location (flat vs sub-pkg) | REFUTED | — |
| 10 | `Kind string` vs typed enum (fail-loud) | LATENT | LOW |
| 11 | fileURI Godoc presence on URI-bearing types | REFUTED | — |
| 12 | Cross-droplet shape coherence with 5c.2 | REFUTED | — |

### Attack Details

#### Attack 1 — Language-neutrality field leak (REFUTED)

**Hypothesis:** Some exported field name in `types.go` carries Go-specific vocabulary (e.g. `Pos`, `Span`, `TypeSpec`, `ReceiverType`, `Vendoring`, `GoVersion`, `BuildTags`).

**Evidence:** Full field census from `Read` of `types.go`:
- `Position{Line, Column}` — both neutral coordinate names. `Line` 0-based, `Column` 0-based byte (explicitly chosen over the LSP wire-format `character` field name per Godoc lines 23-26).
- `Range{Start, End}` — neutral interval endpoints.
- `Import{Path, Alias}` — both neutral; Godoc names Go/Node/Python examples symmetrically (lines 47-49, 53-55).
- `Decl{Name, Kind, ContainerType, NameRange, BodyRange, Doc}` — `ContainerType` deliberately replaces old-tree `Receiver` (which IS Go-specific); Godoc lines 76-79 explicitly cite Go method receivers, TS class methods, Rust impl blocks as instances of the neutral concept.
- `ParsedFile{URI, Path, PackageName, PackageImportPath, Decls, Imports, Doc}` — `PackageName` / `PackageImportPath` carry the abstract package-or-module concept (Godoc cites Go `package foo`, TS module names, npm `name`).
- `Definition{PackageImportPath, Name, ContainerType, Kind, Doc, URI, Position}` — no leak.
- `PackageInfo{ImportPath, Name, ModulePath, Version, LanguageVersion}` — `LanguageVersion` deliberately replaces `GoVersion` (planner's A3 forbidden list); Godoc cites Go `go 1.22`, Node `engines.node`, Python `python_requires`.
- `Reference{URI, Range, PackageImportPath, Name, ContainerType, Kind}` — no leak.

**Conclusion:** No exported field name leaks Go-specific vocabulary. Builder design-decision notes in `BUILDER_WORKLOG.md` lines 43-49 document the explicit neutralization choices (`ContainerType` not `Receiver`, `LanguageVersion` not `GoVersion`, no `Source []byte`, no `core.BuildLabels`). REFUTED.

#### Attack 2 — Hidden Go-specific imports (REFUTED)

**Hypothesis:** Some import smuggles Go-stdlib AST machinery (`go/ast`, `go/token`, `go/types`) or an `internal/lang/go` reference into the port-layer DTO file.

**Evidence:** Full `Read` of `types.go` shows NO `import` block whatsoever — the file is pure struct declarations with primitive Go types (`int`, `string`) plus self-references between the package's own DTO types. Line 13 is `package ports` followed directly by the first type. Zero imports = zero forbidden imports. REFUTED.

#### Attack 3 — Godoc completeness (REFUTED)

**Hypothesis:** At least one exported type or exported field lacks a Godoc comment.

**Evidence:** `Read`-confirmed spot-check across the 8 types:
- File-level package doc: lines 1-12 (purpose, hexagonal invariant cite, language-neutrality contract).
- `Position`: lines 15-18 type Godoc; `Line` lines 20-21; `Column` lines 23-26. ✓
- `Range`: lines 29-32; `Start` line 34; `End` line 37. ✓
- `Import`: lines 41-45; `Path` lines 48-50; `Alias` lines 53-56. ✓
- `Decl`: lines 59-62; every field (`Name`, `Kind`, `ContainerType`, `NameRange`, `BodyRange`, `Doc`) has 2-6 line Godoc. ✓
- `ParsedFile`: lines 96-105 (with explicit URI encoding contract); every field documented including the `Path` vs `URI` distinction (lines 113-116). ✓
- `Definition`: lines 144-150 type Godoc with URI reference; every field documented. ✓
- `PackageInfo`: lines 182-184 type Godoc; every field (including `LanguageVersion` lines 207-212) documented. ✓
- `Reference`: lines 215-220 type Godoc with URI reference; every field documented. ✓

Every exported type AND every exported field carries a Godoc comment. REFUTED.

#### Attack 4 — LOC creep beyond cascade ceiling (LATENT — LOW)

**Hypothesis:** 248 LOC exceeds the cascade's ~80 LOC typical / 200 LOC soft ceiling for a single droplet (per `CLAUDE.md` § "Drops and Droplets"). Planner missed a split opportunity (5c.1a basic types `Position`/`Range`/`Import`/`Decl` + 5c.1b composite types `ParsedFile`/`Definition`/`PackageInfo`/`Reference`).

**Walk-through:** The 248 LOC breaks down roughly as:
- ~13 LOC file-level package doc comment.
- ~150 LOC Godoc comments on types and fields (the planner mandated Godoc on every exported type AND every exported field — A4).
- ~85 LOC actual struct declarations.

The cascade's LOC bound is a working-memory and review-surface bound — it's meant to keep a builder subagent's edit scope tight enough to land cleanly in one shot. Godoc lines are contract documentation, not edit complexity. The 8 types compile to ~85 LOC of struct code, which sits well under the ceiling. A split into 5c.1a + 5c.1b would only fragment a single logical contract (`ports` DTO surface) across two droplets sharing the same package and same file naming, with no parallelism gain (still serial via `blocked_by`).

**Severity LOW:** PLAN.md §Notes "Decision: DTO types in `next/internal/ports/types.go`, not a sub-package" explicitly cites "total LOC is well under 200" as motivation — that prediction was off (actual 248). Not a build defect; routing note for future similar droplets: when Godoc-heavy DTO bundles are planned, the planner should account for the full LOC budget including Godoc, not just struct LOC, and either (a) split the droplet, or (b) explicitly note the LOC overrun is Godoc-dominated and approve it.

**Routing:** No action required for 5c.1. Future planner-level QA on Godoc-heavy DTO droplets should flag this LOC-prediction asymmetry.

#### Attack 5 — Type-naming conflicts with `go/token` / `go/ast` (REFUTED)

**Hypothesis:** `ports.Position`, `ports.Range`, `ports.Import`, `ports.Decl` collide with `go/token.Position`, `go/token.Pos`, `go/ast.ImportSpec`, `go/ast.Decl` in a way that confuses adopters.

**Evidence:** Both packages are in distinct import paths. Adopters disambiguate via qualified-ident — `ports.Position` vs `token.Position` — which is standard Go practice. The rebuild's tree-sitter-based parser (per SPEC §6.1) is the only consumer that would import both `go/token` and `next/internal/ports`, and per CLAUDE.md the rebuild's structural service is forbidden from importing `go/ast` / `go/token` / `go/types` anyway (PLAN.md §1 violation site 3). Adopter confusion is structurally prevented.

**Conclusion:** No collision in practice. REFUTED.

#### Attack 6 — §3.2.2 / §6.1 forward-compat coverage (REFUTED)

**Hypothesis:** The 8 DTOs miss something `StructuralMapper` (§6.1) or `RefResolver` will need when DROP_9+ lands.

**Evidence:** PLAN.md §Language-neutral DTO design scope enumerates the needed shapes: "source position (`Position`), source span (`Range`), parsed-file summary (`ParsedFile`), declaration descriptor (`Decl`), import descriptor (`Import`), resolved definition (`Definition`), package metadata (`PackageInfo`), symbol reference (`Reference`)." All 8 are present and named exactly as enumerated. `ParsedFile.Decls` + `ParsedFile.Imports` give structural mappers per-file decomposition; `Definition`/`Reference` give the LSP-side authoritative-location + usage-site pair `RefResolver` needs to build dependency edges; `PackageInfo` covers package-level graph nodes. REFUTED.

#### Attack 7 — A5 `mage checkPkg internal/ports` PASS (REFUTED)

**Verified live:**
```
$ cd /Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/next && mage checkPkg internal/ports
?   	github.com/evanmschultz/hylla-next/internal/ports	[no test files]
```
Exit 0. This is the A5 acceptance criterion satisfied retroactively post-5c.1.5 magefile fix. REFUTED.

#### Attack 8 — `mage check` repo-wide regression (REFUTED)

**Verified live:**
```
$ cd /Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/next && mage check
	github.com/evanmschultz/hylla-next/cmd/hylla		coverage: 0.0% of statements
ok  	github.com/evanmschultz/hylla-next/internal/core	(cached)	coverage: 100.0% of statements
?   	github.com/evanmschultz/hylla-next/internal/ports	[no test files]
```
No `FAIL` banner, no `coverage floor violated` line, no error block. `internal/core` retains 100% coverage; `internal/ports` is `[no test files]` (legitimate testless package, per 5c.1.5 fix). REFUTED.

#### Attack 9 — `types.go` location (flat, not sub-pkg) (REFUTED)

**Evidence:** `Read` confirmed file at `next/internal/ports/types.go` (line 1 absolute path). Package declaration `package ports` at line 13 — flat structure per PLAN.md §Notes CE-2 flat-structure convention (`internal/ports/<port>.go` + `internal/ports/<port>_fake.go`). No sub-package introduced. REFUTED.

#### Attack 10 — `Kind string` vs typed enum (LATENT — LOW)

**Hypothesis:** `Kind string` on `Decl`, `Definition`, `Reference` allows silent typo acceptance (e.g. adapter passes `Kind: "func"` instead of canonical `"function"` → graph layer produces wrong-typed nodes silently). A typed-enum approach (`type DeclKind string; const (DeclKindFunction DeclKind = "function" ...)` ) gives compile-time spelling protection while retaining string wire-format flexibility. Per `[[fail-loud-always]]`: enums fail loud on typos; bare strings silently accept.

**Concrete counterexample:** A future Go adapter that authors `decl.Kind = "func"` (instead of `"function"`) compiles cleanly and produces a `Decl` with a malformed `Kind` string. The graph layer's downstream consumer either (a) validates and fails late, or (b) silently builds a node with wrong kind — silent-failure mode per `[[fail-loud-always]]`.

**Severity LOW:**
1. Builder's design-decision rationale in `BUILDER_WORKLOG.md` line 44 cites "the graph layer defines the canonical kind vocabulary; the port DTO is the transport." A future graph layer (DROP_9+) can author the canonical `DeclKind` enum and validate at the structural-mapper ingest entry point — that's the natural fail-loud locus, not the port-layer DTO.
2. SPEC §6.2 (cited in `types.go` line 71 Godoc) is named as the canonical-kind-vocabulary owner. The vocabulary itself doesn't yet exist (rebuild's graph layer hasn't shipped). Locking it as an enum now would freeze a vocabulary that hasn't been designed.
3. The `Kind string` choice is defensible as a port-layer-transport decision, but the fail-loud surface needs to land *somewhere* downstream.

**Routing:** DROP_9+ (graph layer) MUST introduce a `DeclKind` enum or equivalent validation at the structural-mapper ingest boundary that rejects unknown kind strings loudly. Planner-level QA on DROP_9 should verify this. Surface as REFINEMENTS.md candidate at drop close.

#### Attack 11 — fileURI Godoc presence (REFUTED)

**Hypothesis:** PLAN.md §Notes A20 mandates fileURI/LSP-URI form documentation on every URI-bearing port type. Did 5c.1's types comply?

**Evidence:** PLAN.md §Notes A20 explicitly says "The builder must document this on every `fileURI string` parameter in the `LSPPort` interface Godoc" — this is scoped to 5c.2 (`LSPPort` method signatures). For 5c.1's types, the URI-bearing fields are `ParsedFile.URI` (lines 107-110), `Definition.URI` (lines 173-175), `Reference.URI` (lines 222-223). All three have Godoc citing "LSP-style file URI form" with cross-reference to `ParsedFile` for encoding requirements. `ParsedFile` lines 102-105 carry the canonical contract: scheme prefix `file://`, RFC 3986 percent-encoding, scheme-strip when passing to filesystem APIs. The contract is single-sourced on `ParsedFile`; `Definition` and `Reference` cite it. REFUTED.

#### Attack 12 — Cross-droplet shape coherence with 5c.2 (REFUTED)

**Hypothesis:** 5c.1's types miss something 5c.2's interfaces will need.

**Evidence:** PLAN.md droplet 5c.2 ACs (lines 100-111) name:
- `ParserPort.ParseFiles(ctx, paths) ([]<DTO>, error)` — 5c.1 ships `ParsedFile`. ✓
- `LSPPort` methods `Definition`, `PackageInfo`, `References`, `Doc` — 5c.1 ships `Definition`, `PackageInfo`, `Reference`. ✓ (`Doc` is a method returning a doc string, can use `string` directly or extract from `Definition.Doc`; either way, no new DTO required.)
- LSP positions: 5c.1 ships `Position` which `Definition.Position` already embeds. ✓
- 5c.2 A6: "Every interface and method has a Godoc comment" — that's authoring discipline for 5c.2, not a 5c.1 type-shape gap.

5c.2 has the DTOs it needs. REFUTED.

### Counterexamples

**None CONFIRMED.** Two LATENT-LOW findings:
- Attack 4 (LOC creep): 248 LOC > 200 LOC soft ceiling because Godoc dominates (≈60% of file). Planner-level prediction off; build itself correct.
- Attack 10 (`Kind string` not typed enum): silent-typo risk pushed downstream to graph layer per builder/planner design rationale. Fail-loud surface must land at DROP_9+ structural-mapper ingest.

### Unknowns

- Attack 10's fail-loud landing site: DROP_9+ graph layer must own `DeclKind` validation. Surface in REFINEMENTS.md at drop close so DROP_9 planner-level QA picks it up.
- Attack 4's LOC-budget pattern: Godoc-heavy DTO droplets predictably blow the 200 LOC soft ceiling. Future planner heuristic: account for Godoc lines in the LOC estimate, or accept the overrun explicitly. Routing item, not a build defect.

### Verdict

**PASS** — no unmitigated HIGH or MED counterexamples. Two LOW-severity routing items (LOC-budget pattern, `Kind string` fail-loud landing site) for future drops; neither blocks 5c.1 close. A5 verified live PASS; full-tree `mage check` clean; all 5 acceptance criteria satisfied with evidence.

### Hylla Feedback

N/A — Hylla MCP unavailable this session per spawn prompt overrides. All evidence gathered via `Read` (types.go, PLAN.md, BUILDER_WORKLOG.md, BUILDER_QA_FALSIFICATION.md prior round), `Bash` (`mage checkPkg internal/ports`, `mage check`). The `next/internal/ports/types.go` file is fresh-Go content the current Hylla index would not yet cover anyway (pre-ingest); fallback to `Read` is the correct evidence channel for fresh code.

## Droplet 5c.2 — Round 1 (Falsification)

### Claim under attack

Builder 5c.2 created `next/internal/ports/parser.go` (24 LOC, `ParserPort` 1-method) and `next/internal/ports/lsp.go` (47 LOC, `LSPPort` 4-method). All 7 ACs (A1-A7) reported PASS.

### Evidence sources used

- `Read` on `next/internal/ports/parser.go`, `next/internal/ports/lsp.go`, `next/internal/ports/types.go` (5c.1 DTO source).
- `Read` on old-tree `internal/ports/parser.go`, `internal/ports/lsp.go`, `internal/lang/go/dto.go`, `internal/lang/go/files.go` to anchor the shape baseline.
- `Read` on `DROP_5c/PLAN.md` lines 95-170 (5c.2 spec + Notes A20 fileURI semantics + Decision: language-neutral DTOs).
- `Bash` (`mage checkPkg internal/ports`, `mage build`) — both exit 0.
- Hylla MCP unavailable per spawn overrides; all evidence via direct `Read`/`Bash`.

### Attacks

#### Attack 1 — LSPPort method-name drift from old-tree shape (REFUTED)

**Hypothesis:** New `LSPPort` renames, omits, or adds a method versus old-tree's 4 methods (`Definition`, `PackageInfo`, `References`, `Doc`).

**Evidence:** Old-tree `internal/ports/lsp.go:13-19` declares exactly:
- `Definition(ctx, fileURI string, pos golang.Position) (golang.Definition, error)`
- `PackageInfo(ctx, fileURI string) (golang.PackageInfo, error)`
- `References(ctx, fileURI string, pos golang.Position) ([]golang.Reference, error)`
- `Doc(ctx, fileURI string, pos golang.Position) (string, error)`

New `next/internal/ports/lsp.go:18-46` declares exactly the same 4 names in the same conceptual order:
- `Definition(ctx, fileURI string, pos Position) (Definition, error)` (line 23)
- `PackageInfo(ctx, fileURI string) (PackageInfo, error)` (line 30)
- `References(ctx, fileURI string, pos Position) ([]Reference, error)` (line 37)
- `Doc(ctx, fileURI string, pos Position) (string, error)` (line 46)

Set comparison: `{Definition, PackageInfo, References, Doc}` matches exactly. Method count 4=4. No drift. **REFUTED.**

#### Attack 2 — ParserPort signature byte-by-byte drift (REFUTED with by-design DTO swap)

**Hypothesis:** `ParserPort.ParseFiles` differs in arity, return type shape, or context positioning from old-tree.

**Evidence:** Old-tree `internal/ports/parser.go:13`:
```go
ParseFiles(ctx context.Context, paths []string) ([]golang.File, error)
```
New `next/internal/ports/parser.go:23`:
```go
ParseFiles(ctx context.Context, paths []string) ([]ParsedFile, error)
```

- Arity: 2 params, 2 returns. Match.
- Param 1: `ctx context.Context` byte-identical.
- Param 2: `paths []string` byte-identical.
- Return 1: `[]golang.File` → `[]ParsedFile`. **This IS a rename**, but it is the spec's intent — `PLAN.md` line 101 says explicitly "`ParseFiles(ctx context.Context, paths []string) ([]<DTO>, error)` where `<DTO>` is the parsed-file type from 5c.1 — NOT `golang.File`". A3 demands zero `golang.File` references. This is intentional language-neutralization, not drift.
- Return 2: `error` byte-identical.

**REFUTED.** The swap is by-design per spec; arity, ordering, and signature shape are preserved.

#### Attack 3 — LSPPort DTO type substitutions match 5c.1 shape (REFUTED)

**Hypothesis:** A 5c.2 method references a DTO that does not exist in 5c.1's `types.go`, or references a type with mismatched fields.

**Evidence:** For each LSPPort method, check the referenced types exist in 5c.1:
- `Position` — declared `types.go:19-27` (Line, Column). ✓
- `Definition` — declared `types.go:151-180` (PackageImportPath, Name, ContainerType, Kind, Doc, URI, Position). ✓
- `PackageInfo` — declared `types.go:185-213` (ImportPath, Name, ModulePath, Version, LanguageVersion). ✓
- `Reference` — declared `types.go:221-246` (URI, Range, PackageImportPath, Name, ContainerType, Kind). ✓

All 4 DTO types exist. All field references (`Definition.Position`, `Reference.Range`) resolve. **REFUTED.**

#### Attack 4 — Missing old-tree LSPPort methods (REFUTED)

**Hypothesis:** Old-tree LSPPort has methods 5c.2 silently dropped.

**Evidence:** Enumerated old-tree `internal/ports/lsp.go:11-20` — exactly 4 methods declared inside the `LSPPort interface { ... }` block (Definition, PackageInfo, References, Doc). Counted by reading the file lines 11-19 inclusive. No additional methods. **REFUTED.**

#### Attack 5 — fileURI Godoc asymmetry across methods (REFUTED)

**Hypothesis:** Some `fileURI` params have URI-form Godoc; some are bare. §Notes A20 (PLAN.md line 164) requires every `fileURI string` parameter to document LSP URI form.

**Evidence:** `next/internal/ports/lsp.go` has 4 `fileURI string` parameters (lines 23, 30, 37, 46). Inspecting each method's preceding Godoc block:
- `Definition` (lines 18-23): fileURI documented LSP-style file URI + percent-encoding note (lines 20-22). ✓
- `PackageInfo` (lines 25-30): same documentation (lines 27-29). ✓
- `References` (lines 32-37): same documentation (lines 34-36). ✓
- `Doc` (lines 39-46): same documentation (lines 43-45). ✓

All 4 methods carry the canonical fileURI URI-form Godoc verbatim. Consistent. **REFUTED.**

#### Attack 6 — Hidden imports beyond `context` (REFUTED)

**Hypothesis:** Either file imports something besides `context` — e.g., accidental `fmt`, or a sub-package, or an old-tree import.

**Evidence:** `Read` on both files end-to-end:
- `parser.go:5` — `import "context"` (single-line form). No `import (...)` block. No other imports.
- `lsp.go:5` — `import "context"`. Same form. No other imports.

A4 (zero `internal/lang/go` imports) and A5 (zero `go/ast`/`go/token`/`go/types`) hold. **REFUTED.**

#### Attack 7 — Language-agnostic regression (LATENT-LOW, by-design)

**Hypothesis:** Old-tree's Go-specific DTOs (`golang.File`, `golang.Definition`, `golang.PackageInfo`, `golang.Reference`) carry fields the new language-neutral DTOs cannot express. This would mean some LSP response data is silently lost across the rebuild.

**Evidence:** Field-by-field comparison via `Read` on `internal/lang/go/dto.go`:

`golang.File` → `ports.ParsedFile`:
- Dropped: `Build core.BuildLabels` (Go-specific build_tags / build_goos / build_goarch — PLAN.md line 9 explicitly names these as dropped Go-specific fields).
- Dropped: `Source []byte` (raw file content; PLAN.md ParsedFile Godoc lines 96-99 says "without retaining the raw source bytes"; deliberate).
- Renamed: `DocComment` → `Doc`. Field retained, name normalized.
- All other fields (URI, Path, PackageName, PackageImportPath, Decls, Imports) preserved.

`golang.Definition` → `ports.Definition`:
- Renamed: `Receiver` → `ContainerType` (language-neutralization).
- Renamed: `Kind core.BlockKind` → `Kind string` (deliberate; covered in Attack 10 of 5c.1 R1 falsification, deferred fail-loud landing site).
- All other fields preserved.

`golang.PackageInfo` → `ports.PackageInfo`:
- Renamed: `ModuleVersion` → `Version`.
- Renamed: `GoVersion` → `LanguageVersion`.
- ImportPath, Name, ModulePath preserved.

`golang.Reference` → `ports.Reference`:
- Renamed: `Receiver` → `ContainerType`.
- Renamed: `Kind core.BlockKind` → `Kind string`.
- All other fields preserved.

**By-design drops** — the rebuild is polyglot. PLAN.md line 9 explicitly says language-neutral DTOs carry no Go-specific field names. `Source []byte` drop is documented in ParsedFile Godoc. `Build core.BuildLabels` drop is the explicit Go-specific elimination per PLAN.md line 9.

**LATENT-LOW for `Source []byte`:** if any future structural-mapper drop needs raw source bytes (e.g., to extract a snippet for graph metadata), the new ParsedFile cannot provide them. This is not a regression vs. 5c.2's claim — 5c.2 implements what the spec demands — but it IS a potential downstream consumer constraint that future drops must navigate (e.g., re-read source from `Path` rather than expect it inline). **Routing item, not a build defect.**

**REFUTED for 5c.2 build correctness.** Deliberate by-design semantic refactor, all language-neutralization scoped per PLAN.md decision.

#### Attack 8 — mage checkPkg compile correctness (REFUTED — live evidence)

**Hypothesis:** Package fails to compile.

**Evidence:** `cd next && mage checkPkg internal/ports` → output: `? github.com/evanmschultz/hylla-next/internal/ports [no test files]` — `?` line means compile succeeded; "[no test files]" expected for testless package (A7 explicitly acknowledges this). Exit code 0. **REFUTED.**

#### Attack 9 — mage build full-tree compile (REFUTED — live evidence)

**Hypothesis:** New port files compile in isolation but break some other package via type-leak or transitive import.

**Evidence:** `cd next && mage build` exit 0. Full-tree compile clean. **REFUTED.**

#### Attack 10 — Duplicate type declarations across ports files (REFUTED)

**Hypothesis:** `parser.go` and `lsp.go` both redeclare `Position` or `ParsedFile` etc., colliding with `types.go`.

**Evidence:** `parser.go` declares only `ParserPort` (1 interface, no type literals besides the interface). `lsp.go` declares only `LSPPort` (1 interface). `types.go` (5c.1) declares the structs `Position`, `Range`, `Import`, `Decl`, `ParsedFile`, `Definition`, `PackageInfo`, `Reference`. No symbol shadowing. **REFUTED** (cross-confirmed by Attack 9 — `mage build` would error on duplicate decls).

#### Attack 11 — fileURI Godoc URI-form completeness (REFUTED)

**Hypothesis:** Godoc says "LSP-style file URI" but omits the percent-encoding caveat from A20.

**Evidence:** `lsp.go:20-22` (and identically at 27-29, 34-36, 43-45):
```
// fileURI is an LSP-style file URI (e.g. "file:///path/to/file.go"), not a
// bare filesystem path. Callers constructing fileURI from a path must apply
// percent-encoding per RFC 3986 and prepend the "file://" scheme.
```

Matches A20 requirement (PLAN.md line 166): "Callers constructing a `fileURI` from a filesystem path must apply URI encoding". RFC 3986 reference is more specific than A20's bare "URI encoding" — Godoc is stronger than spec. **REFUTED.**

#### Attack 12 — Fakeability for 5c.3 (REFUTED)

**Hypothesis:** Interface method-sets are too ambiguous for 5c.3's planned `var _ ParserPort = (*FakeParser)(nil)` compile-time assertion to succeed cleanly.

**Evidence:** Both interfaces have:
- Concrete named types in every param and return (no anonymous types).
- All referenced DTOs (`Position`, `ParsedFile`, `Definition`, `PackageInfo`, `Reference`) are exported in the same `ports` package.
- No unexported method names (would break implementer satisfaction).
- No method-name overloading (Go doesn't support it; spec doesn't require it).

5c.3's compile-time assertion `var _ ParserPort = (*FakeParser)(nil)` will succeed as long as `FakeParser` declares `ParseFiles(context.Context, []string) ([]ParsedFile, error)` — a trivially fakeable signature. **REFUTED.**

### Counterexamples

**None CONFIRMED.** One LATENT-LOW finding:
- Attack 7 (`Source []byte` drop): future structural-mapper drops needing raw source bytes must re-read from `Path` rather than expect `Source` inline. By-design language-neutralization per PLAN.md line 9. Not a 5c.2 defect; downstream consumer constraint to surface at the relevant future drop's planning pass.

### Unknowns

- Attack 7's downstream pattern: which future drop first needs raw source bytes? DROP_9+ structural-mapper is the candidate. If that drop's planner decides to re-introduce `Source []byte` on `ParsedFile`, the polyglot/language-neutral framing in PLAN.md line 9 stays intact (raw bytes are language-neutral). Routing item — not blocking 5c.2 close.

### Verdict

**PASS** — no unmitigated HIGH or MED counterexamples. All 7 ACs (A1-A7) survive falsification with byte-by-byte signature comparison against old-tree shape, live `mage checkPkg internal/ports` + `mage build` exit-0 verification, and exhaustive fileURI / DTO / import-set / fakeability attacks. One LATENT-LOW routing item (`Source []byte` drop) for future structural-mapper consumer; not a defect.

### Hylla Feedback

N/A — Hylla MCP unavailable this session per spawn prompt overrides. All evidence gathered via `Read` (old-tree + new-tree port files, 5c.1 types.go, PLAN.md 5c.2 spec and Notes) and `Bash` (`mage checkPkg internal/ports`, `mage build`). Both new port files are fresh-Go content the current Hylla index would not yet cover (pre-ingest); `Read` is the correct evidence channel for fresh code.

## Droplet 5c.3 — Round 1 (Falsification)

### Claim under attack

Builder 5c.3 created three files in `next/internal/ports/`:
- `parser_fake.go` (33 LOC, `package ports`): `FakeParser` test double implementing `ParserPort` with `Files []ParsedFile` + `Err error` fields.
- `lsp_fake.go` (75 LOC, `package ports`): `FakeLSP` test double implementing `LSPPort` with per-method `<Method>Result` + `<Method>Err` field pairs.
- `ports_test.go` (215 LOC, `package ports_test`): 5 `TestX` functions + 2 compile-time interface-satisfaction assertions.

Builder reported: `mage checkPkg internal/ports` PASS at 100.0% coverage.

### Evidence sources used

- `Read` on `next/internal/ports/parser_fake.go`, `next/internal/ports/lsp_fake.go`, `next/internal/ports/ports_test.go`, `next/internal/ports/parser.go`, `next/internal/ports/lsp.go`.
- `Bash` (`mage checkPkg internal/ports`, `mage check`) — both exit 0.
- Direct-inspection import audit (Bash `grep -E` denied; falling back to in-Read inspection — both fakes import only `"context"`; ports_test.go imports only `context`, `errors`, `testing`, `github.com/evanmschultz/hylla-next/internal/ports`).
- Hylla MCP unavailable per spawn overrides.

### Attack Surface Coverage

| # | Attack | Verdict | Severity |
|---|---|---|---|
| 1 | 100% coverage cache-stale | REFUTED | — |
| 2 | Test exercise completeness (every method hit) | REFUTED | — |
| 3 | Compile-time assertion presence | REFUTED | — |
| 4 | Package convention (`ports` vs `ports_test`) | REFUTED | — |
| 5 | Placeholder-test guard (≥1 TestX) | REFUTED | — |
| 6 | Fail-loud-always on zero-value FakeLSP | REFUTED | — |
| 7 | Forbidden imports (`go/ast`, `golang.*`, `internal/lang/go`) | REFUTED | — |
| 8 | Test naming convention (`Test<Type>_<Method>`) | REFUTED | — |
| 9 | Table-driven form for input variants | REFUTED | — |
| 10 | Hex-violation absorbed (zero Go-specific types in fakes) | REFUTED | — |
| 11 | `mage check` repo-wide PASS | REFUTED | — |
| 12 | fileURI Godoc on fake methods | REFUTED | — |
| 13 | FakeLSP per-method result+err symmetry | REFUTED | — |
| 14 | Subtest-coverage symmetry across 5 TestX functions | LATENT | LOW |

### Attack Details

#### Attack 1 — 100% coverage cache-stale (REFUTED)

**Hypothesis:** The reported `coverage: 100.0% of statements` comes from a cached test run that predates a regression.

**Walk-through:** `mage checkPkg internal/ports` shows `(cached)` marker. `mage check` repo-wide *also* shows `internal/ports (cached) coverage: 100.0% of statements` and exits 0 with no FAIL banner. Go's test cache is invalidated by source-file mtime changes, so if any of `parser_fake.go`, `lsp_fake.go`, or `ports_test.go` had been edited post-cache, the cache marker would be absent. Both invocations report cached + 100%, which means the cached result is the current source-truth snapshot. REFUTED.

#### Attack 2 — Test exercise completeness (REFUTED)

**Hypothesis:** Some method on `FakeParser` or `FakeLSP` is exported but never called by any test, so the 100% coverage masks an unexercised branch.

**Walk-through:** Per-method exercise audit:
- `FakeParser.ParseFiles` — called in `TestFakeParser_ParseFiles` lines 28, 45, 53 (success, error, zero-value subtests). ✓
- `FakeLSP.Definition` — called in `TestFakeLSP_Definition` lines 77, 89. ✓
- `FakeLSP.PackageInfo` — called in `TestFakeLSP_PackageInfo` lines 109, 121. ✓
- `FakeLSP.References` — called in `TestFakeLSP_References` lines 144, 159, 167 (success, error, zero-value subtests). ✓
- `FakeLSP.Doc` — called in `TestFakeLSP_Doc` lines 186, 198, 206 (success, error, zero-value subtests). ✓

Every exported method on both fakes is exercised. 100% coverage is real coverage, not cached-from-stale-build. REFUTED.

#### Attack 3 — Compile-time assertion presence (REFUTED)

**Hypothesis:** One or both compile-time assertions missing — the interface-drift safety net depends on both.

**Evidence:** `ports_test.go` lines 14-15:
```go
var _ ports.ParserPort = (*ports.FakeParser)(nil)
var _ ports.LSPPort = (*ports.FakeLSP)(nil)
```
Both present, declared at package scope (file-level, not function-scoped — so the assertion fires at every compile, not just at test runtime). REFUTED.

#### Attack 4 — Package convention (REFUTED)

**Hypothesis:** Files placed in wrong packages (fakes in `ports_test`, or test in `ports`).

**Evidence:**
- `parser_fake.go:3` — `package ports` (production-package, so service-layer test packages can import without circular dep). ✓
- `lsp_fake.go:3` — `package ports`. ✓
- `ports_test.go:1` — `package ports_test` (external test package; imports `github.com/evanmschultz/hylla-next/internal/ports`). ✓

Convention is correct per A7 hint in PLAN.md (5c.3 spec): fakes in `package ports` to be importable as `ports.FakeParser` / `ports.FakeLSP` by service-layer tests; the test file in `package ports_test` to avoid bidirectional coupling. REFUTED.

#### Attack 5 — Placeholder-test guard (REFUTED)

**Hypothesis:** `ports_test.go` has zero `TestX` functions (placeholder file gaming the coverage gate).

**Evidence:** TestX function inventory in `ports_test.go`:
1. `TestFakeParser_ParseFiles` (line 19).
2. `TestFakeLSP_Definition` (line 65).
3. `TestFakeLSP_PackageInfo` (line 98).
4. `TestFakeLSP_References` (line 130).
5. `TestFakeLSP_Doc` (line 179).

5 TestX functions, matching builder's claim. The 5c.1.5 zero-rows placeholder-test guard (DROP_3 R2 detection branch) is satisfied. REFUTED.

#### Attack 6 — Fail-loud-always on zero-value FakeLSP (REFUTED)

**Hypothesis:** `FakeLSP.Definition()` when `DefinitionResult` is unset returns `Definition{}` silently — possible silent-zero-coercion violation of `[[fail-loud-always]]`.

**Evidence:** Godoc on `FakeLSP` (lsp_fake.go lines 12-15):
```
Zero-value behaviour: if a result field is not set and the corresponding error
field is nil, the method returns the Go zero value for its result type. This
is explicit and expected — callers that require a non-zero result must set the
appropriate field before the call. No silent coercion occurs.
```

Same explicit documentation pattern on `FakeParser` (parser_fake.go lines 12-14).

Per `[[fail-loud-always]]`, the rule against silent default-coercion applies to *production* code paths. A test double's contract is "return what you were configured to return" — zero-value-in / zero-value-out is the deterministic transparent passthrough, not a silent default. The Godoc makes this the explicit and documented contract. Tests in `ports_test.go` lines 51-60, 165-174, 204-213 *explicitly assert* the zero-value behavior, codifying the contract.

If the fakes silently coerced unset zero-values into "sensible defaults" (e.g., `DefinitionResult` returning a synthetic Definition with `Name="unknown"`), THAT would be the silent default-coercion violation. The actual implementation does the opposite — verbatim passthrough — which is the principled fail-loud-by-design choice for a test double. REFUTED.

#### Attack 7 — Forbidden imports (REFUTED)

**Hypothesis:** Some import smuggles Go-AST (`go/ast`, `go/token`, `go/types`), the old-tree `golang` package, or the old-tree `internal/lang/go` subpackage into the language-neutral port-layer fakes.

**Evidence:** Direct file inspection (Bash `grep -E` was denied; falling back to in-Read inspection of import blocks):
- `parser_fake.go:5` — `import "context"` (single-line form, no `import (...)` block, no other imports).
- `lsp_fake.go:5` — `import "context"`. Same form.
- `ports_test.go:3-9` — `import (...)` block contains exactly `"context"`, `"errors"`, `"testing"`, `"github.com/evanmschultz/hylla-next/internal/ports"`. No Go-AST imports. No `golang` references. No `internal/lang/go` references.

A4 (zero `internal/lang/go` imports) and A5-equivalent (zero `go/ast`/`go/token`/`go/types`) hold for 5c.3. REFUTED.

#### Attack 8 — Test naming convention (REFUTED)

**Hypothesis:** TestX function names violate CLAUDE.md's `TestFunc_State_Expected` or `Test<Type>_<Behavior>` convention.

**Evidence:** All 5 TestX functions use `Test<Type>_<Method>` form:
- `TestFakeParser_ParseFiles` (type=FakeParser, method=ParseFiles).
- `TestFakeLSP_Definition` / `_PackageInfo` / `_References` / `_Doc`.

Subtests inside each via `t.Run("<scenario>", ...)` use descriptive scenario names ("returns configured files on success", "returns configured error", "zero-value returns empty success"). Both layers idiomatic. REFUTED.

#### Attack 9 — Table-driven form for input variants (REFUTED)

**Hypothesis:** CLAUDE.md says "Table-driven for anything with input variants" — the tests use `t.Run` subtests instead of explicit `[]struct{...}` tables.

**Walk-through:** Table-driven form is the idiomatic Go pattern when a single test logic shape repeats across input variants with identical assertion structure. The 5c.3 tests are structurally *different* per subtest: success path asserts on returned slice contents; error path asserts `errors.Is`; zero-value path asserts `got == nil` / `got == ""`. The assertion shapes differ enough that a table would either (a) need a discriminated union of assertion types (over-engineering for 5 tests), or (b) collapse into a generic `if err != expected` form that loses precision.

The `t.Run` subtest form is the correct Go idiom for "this method has 2-3 structurally-distinct scenarios." The CLAUDE.md rule applies to *homogeneous* input-variant tables; this is heterogeneous-scenario coverage. REFUTED.

#### Attack 10 — Hex-violation absorbed (REFUTED)

**Hypothesis:** The fakes leak Go-specific types — defeating the entire DROP_5c purpose.

**Evidence:** Field-by-field inspection of both fakes:

`FakeParser` (parser_fake.go):
- `Files []ParsedFile` — uses `ports.ParsedFile` (language-neutral DTO from 5c.1).
- `Err error` — stdlib `error`.

`FakeLSP` (lsp_fake.go):
- `DefinitionResult Definition` — `ports.Definition` (language-neutral).
- `PackageInfoResult PackageInfo` — `ports.PackageInfo` (language-neutral).
- `ReferencesResult []Reference` — `[]ports.Reference` (language-neutral).
- `DocResult string` — stdlib `string`.
- All `*Err` fields — stdlib `error`.

Method signatures use `context.Context`, `string`, `ports.Position` (language-neutral from 5c.1), and the language-neutral DTOs above. No `golang.File`, no `golang.Definition`, no `core.BlockKind`, no `core.BuildLabels`. Hex violation absorbed. REFUTED.

#### Attack 11 — `mage check` repo-wide PASS (REFUTED — live evidence)

**Verified live:**
```
$ cd /Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/next && mage check
	github.com/evanmschultz/hylla-next/cmd/hylla		coverage: 0.0% of statements
ok  	github.com/evanmschultz/hylla-next/internal/core	(cached)	coverage: 100.0% of statements
ok  	github.com/evanmschultz/hylla-next/internal/ports	(cached)	coverage: 100.0% of statements
```
Exit 0. No FAIL banner. No coverage-floor violation. `internal/core` retains 100% (no regression). `internal/ports` now at 100% (up from `[no test files]` at 5c.2 close). cmd/hylla testless carve-out per CLAUDE.md unchanged. REFUTED.

#### Attack 12 — fileURI Godoc on fake methods (REFUTED)

**Hypothesis:** §Notes A20 requires every `fileURI string` parameter to document URI form; the fakes' method Godocs omit this.

**Walk-through:** PLAN.md §Notes A20 scopes the URI-form documentation requirement to the *interface contract* (`LSPPort` in `lsp.go`), which carries the canonical Godoc on all 4 methods. The fakes are *implementations* of that contract; their parameter Godocs document parameter-as-`_` ("Parameters are named _ to document that they are intentionally unused in this test double" — lsp_fake.go lines 45-46, 52-53, 59-60, 66-67) because the fake transparently ignores all inputs. Re-documenting URI form on each fake method would duplicate the interface contract and violate DRY. The interface contract owns the URI semantics; the fake honors the contract by signature compatibility (verified via Attack 3's compile-time assertion). REFUTED.

#### Attack 13 — FakeLSP per-method result+err symmetry (REFUTED)

**Hypothesis:** Field-naming asymmetry across the 4 LSP methods.

**Evidence:** `FakeLSP` field census (lsp_fake.go lines 16-42):
- `DefinitionResult Definition` + `DefinitionErr error`. ✓
- `PackageInfoResult PackageInfo` + `PackageInfoErr error`. ✓
- `ReferencesResult []Reference` + `ReferencesErr error`. ✓
- `DocResult string` + `DocErr error`. ✓

Naming pattern: `<MethodName>Result` (typed by method's success return) + `<MethodName>Err` (always `error`). Applied consistently across all 4 methods. Per `[[always-lean-clean-consistent]]`, this is the cleanest minimal-asymmetry shape. REFUTED.

#### Attack 14 — Subtest-coverage symmetry (LATENT — LOW)

**Hypothesis:** Subtest count differs across the 5 TestX functions in a way that suggests incomplete coverage:
- `TestFakeParser_ParseFiles`: 3 subtests (success / error / zero-value).
- `TestFakeLSP_Definition`: 2 subtests (success / error) — **NO zero-value subtest**.
- `TestFakeLSP_PackageInfo`: 2 subtests (success / error) — **NO zero-value subtest**.
- `TestFakeLSP_References`: 3 subtests (success / error / zero-value).
- `TestFakeLSP_Doc`: 3 subtests (success / error / zero-value).

`Definition` and `PackageInfo` lack the explicit "zero-value returns Definition{} success" / "zero-value returns PackageInfo{} success" subtests that the other three TestX functions carry. Per `[[always-lean-clean-consistent]]` Rule 6, an asymmetry should be surfaced.

**Severity LOW:**
1. Coverage is 100% regardless — the zero-value path is structurally identical to the success path with empty input (Go's zero value is the default-success return). The 100% line-coverage metric is unaffected.
2. The zero-value semantics for `Definition{}` and `PackageInfo{}` are documented in the FakeLSP Godoc (lines 12-15) — the contract is explicit even without a dedicated subtest.
3. The other three TestX functions test zero-value via `got != nil` (slice) / `got != ""` (string) assertions, which exercise different zero-value-identity checks than struct-typed `Definition{}` / `PackageInfo{}` would need. A struct-typed zero-value test would assert `got == ports.Definition{}`, which is a less-meaningful equality check (any all-zero-field Definition equals the zero-value Definition by definition).
4. The asymmetry is a stylistic gap, not a functional one. The contract is preserved by Godoc; the coverage gate is satisfied; no test logic is missing.

**Routing:** REFINEMENTS.md candidate — *if* the dev wants symmetric subtest structure across all 5 TestX functions, add two 3-line subtests (`TestFakeLSP_Definition/zero-value returns Definition{} success` and `TestFakeLSP_PackageInfo/zero-value returns PackageInfo{} success`). Not blocking 5c.3 close. The cleaner long-term play might be a tiny table-driven harness for the 4 LSP methods if symmetric subtest structure is wanted — but that's a refactor decision, not a defect fix.

### Counterexamples

**None CONFIRMED.** One LATENT-LOW finding:
- Attack 14 (subtest-coverage asymmetry): 2 of 5 TestX functions lack explicit zero-value subtests. Coverage still 100%; contract documented in Godoc. Stylistic gap per `[[always-lean-clean-consistent]]` Rule 6; not a defect. Surface in REFINEMENTS.md at drop close.

### Unknowns

- Attack 14's resolution route: orchestrator decides whether to absorb a 2-subtest patch in a 5c.3 R2 (3-line touch) or defer to REFINEMENTS.md. Default per `[[nits-first-class]]` is fix-in-drop via R2 absorption; defer only if scope-bounded reasons apply. Surface to dev for the call.

### Verdict

**PASS** — no unmitigated HIGH or MED counterexamples. All claims survive falsification: 100% coverage is real (Attack 1-2), compile-time assertions present (Attack 3), package conventions correct (Attack 4), 5 TestX functions confirmed (Attack 5), zero-value behavior is principled and documented (Attack 6), imports clean (Attack 7), naming convention idiomatic (Attack 8), test-form choice defensible (Attack 9), hex violation absorbed (Attack 10), `mage check` repo-wide green (Attack 11), Godoc duplication appropriately avoided (Attack 12), field-naming pattern symmetric (Attack 13). One LATENT-LOW stylistic asymmetry (Attack 14) routed to dev for fix-in-drop-vs-REFINEMENTS decision.

### Hylla Feedback

N/A — Hylla MCP unavailable this session per spawn prompt overrides. All evidence gathered via `Read` (parser_fake.go, lsp_fake.go, ports_test.go, parser.go, lsp.go) and `Bash` (`mage checkPkg internal/ports`, `mage check`). Bash `grep -E` permission was denied; fell back to in-`Read` import inspection. The 5c.3 fakes + test file are fresh-Go content the current Hylla index would not cover (pre-ingest); `Read` is the correct evidence channel for fresh code.

## Droplet 5c.3 — Round 2 (Falsification)

### Claim under attack

R1 surfaced LATENT-LOW Attack-14: 2 of 5 TestX functions (`TestFakeLSP_Definition`, `TestFakeLSP_PackageInfo`) lacked explicit zero-value subtests while the other 3 carried them. R2 absorbed the finding by adding two zero-value subtests (+22 LOC on `ports_test.go`), restoring symmetry across all 5 TestX functions. Builder reports: source files unchanged; coverage stays 100%; `mage check` clean.

### Evidence sources used

- `git log --oneline -20` → R1 close `dbb49b6`, R2 commit `3bf5f6e`.
- `git diff dbb49b6..3bf5f6e --stat` and `--name-only` → only `next/internal/ports/ports_test.go` (+22), `BUILDER_WORKLOG.md` (+40), `PLAN.md` (1-line state-note tweak) touched.
- `git diff dbb49b6..3bf5f6e -- next/internal/ports/ports_test.go` → exactly two new `t.Run` blocks appended into `TestFakeLSP_Definition` and `TestFakeLSP_PackageInfo`.
- `git diff dbb49b6..3bf5f6e -- next/internal/ports/parser_fake.go next/internal/ports/lsp_fake.go next/internal/ports/types.go next/internal/ports/parser.go next/internal/ports/lsp.go` → empty (no source-file changes).
- `Read` on `next/internal/ports/ports_test.go` lines 1-237 (full post-R2 file).
- `Read` on `PLAN.md` for the R2 absorption note format.
- `Bash`: `cd next && mage checkPkg internal/ports` → `ok ... (cached) coverage: 100.0% of statements`. `cd next && mage check` → exit 0, no FAIL banner.
- Hylla MCP unavailable per spawn overrides.

### Attack Surface Coverage

| # | Attack | Verdict | Severity |
|---|---|---|---|
| 1 | New subtest naming asymmetry vs pre-existing 3 | REFUTED | — |
| 2 | New subtest structure asymmetry (struct vs scalar zero-value) | REFUTED | — |
| 3 | Coverage gate still 100% on `internal/ports` | REFUTED | — |
| 4 | Repo-wide `mage check` regression | REFUTED | — |
| 5 | Source-file scope bleed (non-test files mutated) | REFUTED | — |
| 6 | PLAN.md R2 note format (forward-looking vs historical rollup) | REFUTED | — |
| 7 | Compile-time interface assertions still present | REFUTED | — |
| 8 | Forbidden imports introduced via R2 | REFUTED | — |
| 9 | Subtest count consistency across all 5 TestX | REFUTED | — |
| 10 | Symmetric zero-value-check semantics (`==` form vs `nil`/`""`) | REFUTED | — |

### Attack Details

#### Attack 1 — Subtest naming asymmetry (REFUTED)

**Hypothesis:** R2's new subtest names diverge from the pre-existing 3 zero-value subtests' naming pattern.

**Evidence:** Census of all 5 zero-value subtest names in `ports_test.go`:
- `TestFakeParser_ParseFiles` line 51: `"zero-value returns empty success"` (pre-existing).
- `TestFakeLSP_Definition` line 95: `"zero-value returns zero Definition success"` (**new R2**).
- `TestFakeLSP_PackageInfo` line 138: `"zero-value returns zero PackageInfo success"` (**new R2**).
- `TestFakeLSP_References` line 187: `"zero-value returns nil slice success"` (pre-existing).
- `TestFakeLSP_Doc` line 226: `"zero-value returns empty string success"` (pre-existing).

Pattern: `"zero-value returns <description> success"` consistently across all 5. The `<description>` slot varies by zero-value semantics (`empty` for slices that conceptually empty, `nil slice` for explicit-nil slices, `empty string` for strings, `zero <Type>` for struct types). Naming is symmetric in shape and idiom. **REFUTED.**

#### Attack 2 — Subtest structure asymmetry (REFUTED)

**Hypothesis:** R2's new subtests use a different assertion structure than the pre-existing 3, breaking the symmetry the R2 patch claims to restore.

**Evidence:** Per-subtest structure census:

Pre-existing `TestFakeParser_ParseFiles/zero-value` (lines 51-60):
```go
f := &ports.FakeParser{}
got, err := f.ParseFiles(ctx, nil)
if err != nil { t.Fatalf("unexpected error: %v", err) }
if got != nil { t.Fatalf("got non-nil result from zero-value FakeParser, want nil") }
```

R2 new `TestFakeLSP_Definition/zero-value` (lines 95-104):
```go
f := &ports.FakeLSP{}
got, err := f.Definition(ctx, "", ports.Position{})
if err != nil { t.Fatalf("unexpected error: %v", err) }
if got != (ports.Definition{}) { t.Fatalf("got non-zero Definition from zero-value FakeLSP, want zero value") }
```

R2 new `TestFakeLSP_PackageInfo/zero-value` (lines 138-147): identical pattern with `PackageInfo` types.

Pre-existing `TestFakeLSP_References/zero-value` (lines 187-196): same shape with `got != nil` slice check.
Pre-existing `TestFakeLSP_Doc/zero-value` (lines 226-235): same shape with `got != ""` string check.

All 5 share the 4-step skeleton: (1) construct zero-value fake, (2) call method with zero/empty args, (3) `t.Fatalf` on unexpected err, (4) `t.Fatalf` on non-zero return per type's zero-value semantics. The struct-typed zero-value check uses `got != (ports.Definition{})` — the idiomatic Go comparable-struct zero-value comparison — which is the analog of the slice's `!= nil` and string's `!= ""` checks. Structure is symmetric in form; the zero-value test merely changes per the type's identity. **REFUTED.**

#### Attack 3 — Coverage gate still 100% (REFUTED, live)

**Verified live:** `cd next && mage checkPkg internal/ports` →
```
ok  	github.com/evanmschultz/hylla-next/internal/ports	(cached)	coverage: 100.0% of statements
```
Exit 0. The 22 added LOC are pure test code (additional subtests calling already-exercised methods). Coverage path: the new subtests call `FakeLSP.Definition` and `FakeLSP.PackageInfo` with zero-value inputs — both methods were already 100% covered by the prior success+error subtests, so the new subtests are coverage-additive (more invocations of the same statements) and cannot regress coverage. **REFUTED.**

#### Attack 4 — Repo-wide `mage check` regression (REFUTED, live)

**Verified live:** `cd next && mage check; echo "EXIT=$?"` →
```
github.com/evanmschultz/hylla-next/cmd/hylla	coverage: 0.0% of statements
ok  	github.com/evanmschultz/hylla-next/internal/core	(cached)	coverage: 100.0% of statements
ok  	github.com/evanmschultz/hylla-next/internal/ports	(cached)	coverage: 100.0% of statements
EXIT=0
```
No FAIL banner. No coverage-floor violation. `internal/core` unchanged at 100%. `internal/ports` unchanged at 100%. `cmd/hylla` testless carve-out unchanged. **REFUTED.**

#### Attack 5 — Source-file scope bleed (REFUTED)

**Hypothesis:** R2 quietly touches non-test source files (`parser_fake.go`, `lsp_fake.go`, `types.go`, `parser.go`, `lsp.go`) under cover of the "test-only" claim.

**Evidence:** `git diff dbb49b6..3bf5f6e --name-only` returned exactly 3 files:
- `next/internal/ports/ports_test.go` (the target test file)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5c_HEXAGONAL_VIOLATION_FIX/BUILDER_WORKLOG.md` (R2 worklog entry)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5c_HEXAGONAL_VIOLATION_FIX/PLAN.md` (R2 state-note)

The targeted source diff `git diff dbb49b6..3bf5f6e -- next/internal/ports/parser_fake.go next/internal/ports/lsp_fake.go next/internal/ports/types.go next/internal/ports/parser.go next/internal/ports/lsp.go` returned **empty output** = byte-identical R1→R2. All 5 source files unchanged. **REFUTED.**

#### Attack 6 — PLAN.md R2 note format (REFUTED)

**Hypothesis:** R2's PLAN.md note introduces a historical/rollup-style section violating the project's forward-looking-only constraint on plan docs.

**Evidence:** `PLAN.md` line 116 (5c.3 droplet header):
```
- **State:** done *(R2 absorption: 2026-05-18 — added zero-value subtests to `TestFakeLSP_Definition` + `TestFakeLSP_PackageInfo`; 100% coverage maintained)*
```

This is an inline italic-annotation on the droplet's state line, not a new section, not a rollup list, not a "Resolved by R1" history block. It documents the current durable state of the droplet (still `done`, with the surgical absorption noted for audit traceability). The convention matches 5c.2's `R2 absorption (2026-05-16)` paragraph at line 27 — same in-place annotation pattern used across the cascade. Per `[[plan-docs-living-only]]`, the doc carries forward-looking content; this annotation is current-state metadata (which round absorbed which finding), not a historical-resolution rollup. **REFUTED.**

#### Attack 7 — Compile-time interface assertions still present (REFUTED)

**Hypothesis:** R2's edit to `ports_test.go` accidentally removed or shadowed the `var _ ports.ParserPort = ...` / `var _ ports.LSPPort = ...` compile-time assertions.

**Evidence:** Post-R2 `ports_test.go` lines 14-15:
```go
var _ ports.ParserPort = (*ports.FakeParser)(nil)
var _ ports.LSPPort = (*ports.FakeLSP)(nil)
```
Both present, declared at package scope. R2's diff added lines only inside `t.Run` blocks at offsets +91 and +123; the package-scope decls at lines 14-15 are untouched. **REFUTED.**

#### Attack 8 — Forbidden imports introduced via R2 (REFUTED)

**Hypothesis:** Adding subtests that call new APIs forces a new `import` — possibly `go/ast`, `golang`-prefixed, or `internal/lang/go` reference.

**Evidence:** Post-R2 `ports_test.go` lines 3-9 import block (unchanged from R1):
```go
import (
    "context"
    "errors"
    "testing"

    "github.com/evanmschultz/hylla-next/internal/ports"
)
```

The new subtests use only existing imports — `context.Background()` (already imported), `ports.FakeLSP{}` / `ports.Position{}` / `ports.Definition{}` / `ports.PackageInfo{}` (already imported). `errors` is preserved for the error-path subtests in the same TestX functions. No new imports. Zero `internal/lang/go` references. Zero `go/ast` / `go/token` / `go/types` references. **REFUTED.**

#### Attack 9 — Subtest count consistency (REFUTED)

**Hypothesis:** R2 partially absorbs but leaves some other TestX with asymmetric subtest count.

**Evidence:** Post-R2 subtest count per TestX function:
- `TestFakeParser_ParseFiles`: 3 (success / error / zero-value).
- `TestFakeLSP_Definition`: **3** (success / error / zero-value) — R2 added the third.
- `TestFakeLSP_PackageInfo`: **3** (success / error / zero-value) — R2 added the third.
- `TestFakeLSP_References`: 3 (success / error / zero-value).
- `TestFakeLSP_Doc`: 3 (success / error / zero-value).

All 5 TestX functions now carry 3 subtests in the same order (success → error → zero-value). The R1 LATENT-LOW symmetry gap is closed completely. **REFUTED.**

#### Attack 10 — Zero-value-check semantics symmetry (REFUTED)

**Hypothesis:** The struct-typed zero-value check (`got != (ports.Definition{})`) is semantically weaker than the nil/empty-string checks used elsewhere — i.e., the R2 subtests pass trivially even if the fake misbehaved.

**Walk-through:** For `FakeLSP.Definition`, the only ways the test can fail are: (a) method returns non-nil err (caught by the `err != nil` branch), (b) method returns a `Definition` with any non-zero field (caught by `got != (ports.Definition{})`). Go struct equality is field-by-field; `(ports.Definition{})` is the all-fields-zero struct. So `got != (ports.Definition{})` fails iff *any* field of `got` is non-zero. This is the same semantic strength as `got != nil` for slice types and `got != ""` for string types — each asserts "the result identifies as the type's zero value." Counterexample search: if `FakeLSP.Definition` were buggy and returned `Definition{Name: "leaked"}` from a zero-value fake, the new subtest's `got != (ports.Definition{})` would catch it (zero != non-zero in any field → comparison is true → `t.Fatalf` fires). **REFUTED.**

### Counterexamples

**None CONFIRMED.** None LATENT. R2's absorption of R1 Attack-14 is complete and surgical: 22 added LOC, all in `ports_test.go`, all inside the targeted two TestX functions, zero source-file changes, zero coverage regression, zero `mage check` regression, full naming/structure/semantics symmetry restored across all 5 TestX functions.

### Unknowns

None. R1 Attack-14's surfaced asymmetry is closed; R2's patch is byte-scoped to the test file and the 2 PLAN.md/worklog notes; live verification confirms no regression on any gate.

### Verdict

**PASS** (clean) — no LATENT and no CONFIRMED counterexamples on this round. R2 successfully absorbed R1's single LATENT-LOW finding via the smallest viable patch (22 LOC, test-file-only, two surgical `t.Run` additions). The diminishing-returns boundary from the spawn prompt is satisfied: surfacing stylistic micro-NITs beyond R1's already-absorbed finding would be over-attack; R2 falsification declares PASS clean and clears 5c.3 for closeout.

### Hylla Feedback

N/A — Hylla MCP unavailable this session per spawn prompt overrides. All evidence gathered via `git diff` / `git log` / `git show` (R1→R2 commit-range delta), `Read` (post-R2 `ports_test.go` + `PLAN.md`), and `Bash` (`mage checkPkg internal/ports`, `mage check`). The diff between commits is the authoritative evidence channel for round-over-round QA; Hylla would not be the right tool here even if available (Hylla indexes committed snapshots, not per-commit deltas). One Bash `grep -n` invocation was denied by sandbox; `Read` fallback was sufficient.
