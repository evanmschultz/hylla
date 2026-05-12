# DROP_3 — Plan QA Falsification (Round 1)

**Reviewer:** plan-QA falsification subagent (cold read against PLAN.md after planner Phase 1)
**Plan under attack:** `workflow/drops/DROP_3_REBUILD_SCAFFOLD/PLAN.md` (137 lines, droplet rows 3.1 / 3.2 filled per SKETCH draft 3)
**Authored:** 2026-05-11 (plan-QA round 1)
**Sources cross-checked:** drop dir `PLAN.md` (137 lines), `_BLOCKERS.toml` (14 lines), `SKETCH.md` (215 lines), `SKETCH_QA_FALSIFICATION.md` (329 lines, R1), `SKETCH_QA_FALSIFICATION_R2.md` (408 lines, R2), `workflow/drops/WORKFLOW.md` (283 lines), worktree-root `SPEC.md` §3.1.1 / §3.1.2 / §3.1.13 / §3.7, worktree-root `CLAUDE.md` (296 lines), `workflow/drops/_TEMPLATE/PLAN.md` (52 lines), `.audit-allow.txt` (25 lines).

Falsification asks *"can I construct a case where this plan is wrong?"* Counterexamples below name the specific PLAN.md / `_BLOCKERS.toml` line under attack, the construction, the implication if accepted unchanged, and either a recommended mitigation or an explicit-accept rationale. Attacks that did not land are folded into Pass-section prose without a numbered counterexample. Numbering continues from `C20` (sketch-QA R1/R2 used `C1`-`C20`); plan-QA R1 starts at `C21`.

---

## Pass A — Acceptance Weakness

PLAN.md acceptance bullets 3.1.A1-A6 and 3.2.A1-A7 are the QA gate. Each must be mechanically check-able. Two CONFIRMED counterexamples land.

### Counterexample C21 — 3.1.A3 "prints the literal string `hylla CLI`" matches substring, not exact

**PLAN.md line under attack:** 3.1.A3 (`PLAN.md:55`):

> "After `mage build`, invoking the built binary with `--help` prints the literal string `hylla CLI` on stdout and exits 0 (per SKETCH §9.4 R2 help-stub lock + §8.5 sentinel). No flag parsing beyond `--help` / `-h`. No positioning prose (e.g. `\"hylla — graph-driven development primitives\"` was rejected per SKETCH §9.4 R2)."

**Concrete construction.** "Prints the literal string `hylla CLI`" is ambiguous between two readings:

1. **Exact-equality reading**: `stdout == "hylla CLI\n"`. The only thing printed on `--help` is the two-word identifier plus a newline.
2. **Substring reading**: `stdout contains "hylla CLI"` as a substring. Any output that includes the two-word identifier somewhere passes.

A builder reading the bullet under the substring reading could ship:

```go
fmt.Println("hylla CLI — graph-driven development primitives, rebuild scaffolding")
```

That output contains the literal substring `hylla CLI` AND restores the SKETCH §9.4 R2-rejected positioning string (the rejected "graph-driven development primitives" preview). The bullet's anti-clause says "No positioning prose (e.g. `\"hylla — graph-driven development primitives\"`)" — but the anti-clause names a specific *rejected* example, not a structural rule. A different positioning prose ("rebuild scaffolding for graph-driven development across multi-domain artifacts" — substring match still passes; not literally the rejected string) bypasses the anti-clause.

SKETCH §8.5 (the bullet's authority cite) likewise says `next/bin/hylla --help` "prints `\"hylla CLI\"` on stdout (locked per §9.4 R2) and exits 0. The bare identifier is checked literally" — the word "literally" still doesn't disambiguate. "Checked literally" can mean either "string-equality" or "literal substring match."

**Implication if accepted unchanged.** Builder picks substring reading (or doesn't notice the ambiguity), ships positioning prose, build-QA proof verifies "`hylla CLI` appears on stdout" (true), build-QA falsification doesn't have a sharper bullet to attack against. The drop ships exactly the leak SKETCH-QA R1 C6 fired against — but routed in through the *plan* gap rather than the *sketch* gap. The R2 mitigation (M6 from sketch-QA R1) only sharpened the SKETCH; the PLAN.md bullet inherited the residual ambiguity.

**Mitigation.** Replace 3.1.A3's "prints the literal string `hylla CLI` on stdout" with one of:

1. **`stdout output is exactly the line `hylla CLI` followed by a single newline; no other output on stdout or stderr`** — string-equality semantics, mechanically checkable via `[ "$(./next/bin/hylla --help)" = "hylla CLI" ]`.
2. **`Verification: `diff <(./next/bin/hylla --help) <(printf 'hylla CLI\n')` returns empty`** — name the exact verification command.

Either choice forecloses the substring loophole. The "exact equals" reading was clearly the SKETCH §9.4 R2 intent (every rejection mode there was about leaking more content than the bare identifier); the bullet should say so explicitly.

### Counterexample C22 — 3.2.A7 70% coverage gate trivially satisfied by one `String()` test exercising all production LOC

**PLAN.md lines under attack:** 3.2.A7 (`PLAN.md:86`):

> "`mage checkPkg internal/core` from `next/` exits 0. Per-package coverage on `github.com/evanmschultz/hylla-next/internal/core` is ≥70% (per SPEC §1.2.1 hard floor; SKETCH §9.5 + §8.6 sentinel). `go vet` (inside `mage check` / `mage checkPkg`) passes clean."

Plus the production scope per SKETCH §5.1 (the only file 3.2 writes is `artifact_ref.go`):

```go
// ~30-40 LOC production:
type ArtifactRef struct { ArtifactID, Branch string }
func (r ArtifactRef) String() string { ... }     // ~5 LOC
type Version struct { Start, End int64 }
const OpenVersionEnd = int64(^uint64(0) >> 1)
```

**Concrete construction.** Count executable LOC in `artifact_ref.go`:

- `type ArtifactRef struct {...}` — declaration, not executable
- `type Version struct {...}` — declaration, not executable
- `const OpenVersionEnd = ...` — declaration, not executable
- `func (r ArtifactRef) String() string { ... }` — this is the ONLY function body with executable statements. Maybe 3-5 statements (one `if`, two return paths).

Go's per-package coverage measures `executed_statements / total_statements`. With `String()` as the only function, 100% of executable LOC sits inside that one function. A single test case `TestArtifactRef_String_PopulatedBranch` that calls `r.String()` with `Branch != ""` exercises:

- The function entry.
- The `if Branch != ""` branch.
- The one `return` for the populated case.

That's ~75-100% of `String()`'s statements depending on how the function is written. With NO test for the empty-branch path, NO test for `OpenVersionEnd == math.MaxInt64`, and NO test for the `Version` struct, coverage is still ≥70% (it might be 100% if the empty-branch path is conditionally `else` rather than an early return).

Per 3.2.A6 the bullet REQUIRES the empty-branch test, the populated test, the empty-`ArtifactID` test, the `OpenVersionEnd` test, and the Version test — but bullet 3.2.A7's coverage gate is satisfied independently of whether 3.2.A6 is honored. A builder who writes only `TestArtifactRef_String_PopulatedBranch` and skips the other test cases will:

- Fail 3.2.A6 (named tests missing).
- Pass 3.2.A7 (coverage ≥70%).

Build-QA proof would catch this if it verifies bullets independently. But the SKETCH §1.2.1 cite for 3.2.A7 is "hard floor 70%" — that's the *floor*, not the spec for which lines must be covered. The 30% un-hit budget can absorb every named-but-untested branch from 3.2.A6 without the gate firing red.

**Worse construction**: a builder who writes ONLY the `OpenVersionEnd == math.MaxInt64` assertion (one line of test code, zero `String()` coverage) passes 3.2.A6 bullet (literal "single sanity-check assertion") and trivially passes 3.2.A7 IF the package has no executable statements outside `String()`. Go reports coverage as `0/1 statements covered` for `String()` and the package coverage drops. So this particular case fails 3.2.A7. But the first construction (populated-branch test only) still cleanly passes both bullets while skipping all the other 3.2.A6 named tests.

**Implication if accepted unchanged.** The coverage gate is decorative for DROP_3. It cannot distinguish "tests cover the named cases" from "tests cover any case sufficient to clear 70%." The 70% floor is too coarse for a 30-40 LOC production scope: a single test passes the floor while skipping critical paths.

**Mitigation.** Two possible plan-level edits:

1. **Make 3.2.A6 the gate**, not 3.2.A7. Rewrite 3.2.A6 as a positive-presence requirement: "Test file contains test functions named (or testing-via-table-row): `<name1>` covering empty branch, `<name2>` covering populated branch, ..., `<nameK>` covering OpenVersionEnd sentinel." Build-QA falsification verifies presence of named functions or table rows. Coverage gate (3.2.A7) becomes a secondary check, not the primary one.
2. **Tighten 3.2.A7 to per-function or per-branch granularity.** Go's coverprofile output reports per-statement; a small tool can verify every named test case from 3.2.A6 actually executes a distinct branch of `String()`. But this is the per-file 90% gate that sketch-QA R1 C5 (and R1 M5) explicitly killed — defer it.

Path 1 is cleaner. The plan should not lean on a coarse coverage gate to enforce named test coverage; it should require named tests directly.

### Acceptance bullets that did NOT land a counterexample

- **3.1.A1 (module path + Go toolchain ≥1.26)**: mechanically checkable via `head -3 next/go.mod`. No loophole.
- **3.1.A2 (exactly four mage targets `Build`/`Check`/`CheckPkg`/`Fix`)**: see C24 below for the casing issue; the target-count itself is checkable.
- **3.1.A4 (`mage check` exit 0; no-op coverage gate on testless packages)**: SKETCH §9.5 lock + bullet text agree. No loophole.
- **3.1.A5 (`Check` as default mage target)**: `mage` with no arg, capture stdout, diff against running `mage check`. Checkable.
- **3.1.A6 (no other files created)**: `git status` after 3.1 closes; if anything outside the three paths exists, bullet fires red.
- **3.2.A1 ("ArtifactID + Branch + NOTHING ELSE")**: see C26 below for the unexported-field loophole. The exported-field constraint by itself is checkable via `go doc github.com/evanmschultz/hylla-next/internal/core.ArtifactRef`.
- **3.2.A2 (`String()` empty/populated branch behavior)**: locked to literal output in the bullet itself. Checkable.
- **3.2.A3 (separate `Version` struct, not embedded fields)**: see C25 below.
- **3.2.A4 (`OpenVersionEnd = int64(^uint64(0) >> 1)`)**: literal expression named; checkable via `go doc`.
- **3.2.A5 (godoc contains "SPEC §3.1.13" literal substring)**: literal `grep` pattern named. Checkable.
- **3.2.A6 (table-driven tests; named cases)**: see C22 above re: gate interaction; bullets themselves are individually named.

---

## Pass B — Boundary Leaks

3.1 → 3.2 chain crosses a module-bootstrap → package-population boundary. Two CONFIRMED counterexamples on droplet boundary semantics.

### Counterexample C23 — 3.1's `mage check` invariant is overwritten by 3.2's edits; the PLAN.md spec is silent on which build is the closing-state truth

**PLAN.md lines under attack:** 3.1.A4 (`PLAN.md:56`):

> "`mage check` from `next/` exits 0."

Plus 3.2.A7 (`PLAN.md:86`):

> "`mage checkPkg internal/core` from `next/` exits 0."

Plus the drop-end verification line per WORKFLOW.md Phase 6 (PLAN.md line 89):

> "`mage check` from `next/` (drop-end full verification per WORKFLOW.md Phase 6 — applied at drop close, not per droplet)."

**Concrete construction.** Time-travel through the build:

- **After 3.1 closes**: tree is `next/{go.mod,magefile.go,cmd/hylla/main.go}`. `mage check` exits 0 (per 3.1.A4). No `internal/core` package exists.
- **3.2 starts**: builder writes `next/internal/core/{artifact_ref.go,artifact_ref_test.go}`. The `internal/core` package now exists.
- **After 3.2 closes**: tree has both `cmd/hylla` and `internal/core`. `mage checkPkg internal/core` exits 0 (per 3.2.A7). But does `mage check` STILL exit 0 from `next/`?

`mage check` runs `go test -race -coverprofile=cover.out -covermode=atomic ./...` per SKETCH §6 line 134. The `./...` over `next/` after 3.2 lands matches both `internal/core` (has tests) and `cmd/hylla` (no tests). Per the SKETCH §9.5 lock the coverage gate skips testless packages, so `cmd/hylla` is excluded; `internal/core` is in scope and must clear 70%. If 3.2's coverage is exactly 70%, `mage check` passes. If it's 69.x%, `mage check` fails — even though `mage checkPkg internal/core` passed (the per-package gate uses the same 70% rule).

But here's the boundary leak: 3.1.A4's "`mage check` exits 0" is an acceptance for *droplet 3.1 only*, evaluated *at 3.1 close*. After 3.2 lands, 3.1's tree state no longer exists — the worktree contains 3.1's files PLUS 3.2's files. Re-running `mage check` at 3.2-close is a different evaluation: it covers `internal/core` (the package 3.2 created) where 3.1.A4 covered an empty `next/` tree.

The PLAN.md text is silent about which `mage check` is the closing-state truth: 3.1.A4's "exits 0 at 3.1 close" (no longer reproducible after 3.2 lands), or the drop-end verification line at PLAN.md:89 ("`mage check` from `next/` applied at drop close"). They are two different invariants:

- **3.1.A4's invariant**: `mage check` works with a testless module (the harder shakedown case — gate must skip cleanly).
- **Drop-end invariant**: `mage check` works after both droplets land (different code paths, different gate behavior — now there's a package WITH tests).

Build-QA on droplet 3.1 verifies the first. Phase 6 verifies the second. The PLAN.md acceptance bullets do not say *both* must pass — they list each in isolation.

**Implication if accepted unchanged.** Possible scenarios:

1. **3.1 build-QA verifies 3.1.A4 at 3.1 close** (correct). Builder for 3.2 lands code; `mage check` at 3.2 close now covers `internal/core`. If coverage drops to 69%, drop-end `mage check` fails — but no acceptance bullet on 3.2 names this verification path; only 3.2.A7's `mage checkPkg internal/core` is named. The orchestrator running Phase 6 hits the failure, has to route back to 3.2 to add coverage. But 3.2's QA was already green.
2. **3.1 build-QA SKIPS 3.1.A4 re-verification at 3.2-close** (also valid — droplet acceptance is per-droplet). The cumulative `mage check` at drop-end is then the only place the full-tree gate fires. If something is broken, it shows up at Phase 6 not Phase 5.

Either way, the plan is silent about which check governs final acceptance. The bullets read as if 3.1.A4 governs 3.1 and 3.2.A7 governs 3.2 — but Phase 6 runs `mage check` over the cumulative tree, which is a third invariant the bullets don't claim ownership of.

**Mitigation.** Make the cumulative `mage check` an explicit 3.2 acceptance bullet:

> **3.2.A8** — After 3.2 closes, `mage check` from `next/` (cumulative tree: `cmd/hylla` + `internal/core` + magefile + go.mod) exits 0. The per-package coverage gate applies only to `internal/core` (the only package with `*_test.go` files after both droplets land); `cmd/hylla` is testless and skipped per SKETCH §9.5. This bullet folds the drop-end `mage check` per WORKFLOW.md Phase 6 into 3.2's acceptance, so build-QA on 3.2 covers the full-tree case before Phase 6 fires.

Alternatively: PLAN.md "Verification" line for 3.2 (line 89) already names "`mage check` from `next/` (drop-end full verification ...)" — promote that line from a verification hint to an acceptance bullet. Same effect, sharper plan.

### Counterexample C24 — 3.1.A2 mage target casing: `Build`/`Check`/`CheckPkg`/`Fix` exported names vs `mage -l` lowercase output

**PLAN.md line under attack:** 3.1.A2 (`PLAN.md:54`):

> "`next/magefile.go` declares exactly four exported mage targets: `Build`, `Check`, `CheckPkg`, `Fix`. `mage -l` from `next/` lists exactly these four (per SKETCH §6 R2 four-target list + §8.3 sentinel). `dev`, `inspect`, `install`, `integration`, `bootstrap`, `ui:*`, `dgraph:*` are NOT present (per SKETCH §6 final paragraph + §2.7)."

Compare to SKETCH §6 (`SKETCH.md:131-136`) which writes the four target names in lowercase prose: "**`build`**", "**`check`**", "**`checkPkg <pkg>`**", "**`fix`**". SKETCH §8.3 (`SKETCH.md:174`) says: "`mage -l` from `next/` returns exactly four targets (`build`, `check`, `checkPkg`, `fix`)."

**Concrete construction.** Mage's convention is that exported Go functions in the magefile (`func Build()`, `func Check()`) become mage targets visible via `mage -l`. By Go's export rule, only capitalized identifiers are visible — `func build()` would not be a mage target at all. But `mage -l`'s OUTPUT lowercases the first letter of each target: `func Build()` shows as `build` in `mage -l`. So both representations are correct depending on context — Go source uses `Build`, CLI output shows `build`.

PLAN.md 3.1.A2 mixes both representations in one bullet:

- "declares exactly four **exported** mage targets: `Build`, `Check`, `CheckPkg`, `Fix`" — capitalized Go identifier reading.
- "`mage -l` from `next/` lists exactly these four" — what does "these four" mean for output that lowercases the first letter? The output would actually be `build`, `check`, `checkPkg`, `fix`.

Build-QA verifier reads 3.1.A2 strictly. Two interpretations:

1. **Strict reading**: `mage -l` output literally contains the strings `Build`, `Check`, `CheckPkg`, `Fix`. This fails because mage lowercases. Build-QA fires red.
2. **Loose reading**: `mage -l` output contains four targets corresponding to the named Go functions, case-flexible. Passes.

The verification line at PLAN.md:60 says simply: "`mage -l` from `next/` (exactly four targets)." That's count-only, not name-checked. So actually the verification line is forgiving and the acceptance bullet text is the source of friction.

**Implication if accepted unchanged.** Low-severity: a build-QA agent reading 3.1.A2 strictly fires false-red on the mage output; the round-2 builder explains the casing convention; everyone moves on. But this is one round of mage-convention argy-bargy that the plan could have prevented.

More subtle: SKETCH §8.3 uses lowercase (`build`, `check`, `checkPkg`, `fix`); PLAN.md 3.1.A2 uses capitalized (`Build`, `Check`, `CheckPkg`, `Fix`). The two documents disagree on the canonical naming. The planner promoted from SKETCH lowercase to PLAN.md capitalized — that change is intentional (planner is naming the Go function declarations, not the CLI output) but the bullet does not flag the convention split.

**Mitigation.** Rewrite 3.1.A2 to name both representations:

> "**3.1.A2** — `next/magefile.go` declares exactly four exported Go functions: `func Build()`, `func Check()`, `func CheckPkg(pkg string)`, `func Fix()`. `mage -l` from `next/` lists exactly four targets (mage's CLI lowercases the first letter — output is `build`, `check`, `checkPkg`, `fix`). `dev`, `inspect`, `install`, `integration`, `bootstrap`, `ui:*`, `dgraph:*` are NOT present."

Names both the Go source side (capitalized funcs, exported, checkable via `go doc next/magefile.go`) and the CLI side (lowercase, checkable via `mage -l`). Build-QA agents can verify both unambiguously.

Note that `CheckPkg(pkg string)` versus `CheckPkg()` is a separate question — see C29 below.

---

## Pass C — Scope Creep

SKETCH §2's boundary invariants explicitly exclude `EnrichmentMode`, `StoragePort`, `Logger`, `Config`, `GraphConfig`, `ArtifactUpdatePolicy`, DGraph adapter, ingest, TUI, MCP, tree-sitter, release tooling. PLAN.md `Notes` § "Deferrals" mirrors most of them. ONE CONFIRMED counterexample on a creep path the plan doesn't block.

### Counterexample C25 — Scope-creep-by-rename: nothing in 3.2's acceptance forbids a different-named axis-aligned typedef on `ArtifactRef`

**PLAN.md lines under attack:** 3.2.A1 (`PLAN.md:75`) + 3.2.A3 (`PLAN.md:77`) + `Notes` "Deferrals" `EnrichmentMode` line (`PLAN.md:106`).

3.2.A1 reads: "Exported `ArtifactRef` struct in `package core`, with exported fields `ArtifactID string` and `Branch string` and NOTHING ELSE …" — the "NOTHING ELSE" appears to block field-additions on `ArtifactRef`.

3.2.A3 reads: "Exported `Version` struct in `package core` declared as a SEPARATE struct (NOT bare fields on `ArtifactRef`) …" — the "NOT bare fields on `ArtifactRef`" blocks the specific Version-axis addition.

`Notes` says: "`EnrichmentMode` (SPEC §3.1.5) — deferred per SKETCH §2.11 / §9.6. Unreachable in DROP_3's scope; lands alongside the structural-ingest / enrichment pipeline drops." This sentence defers `EnrichmentMode`. But it doesn't block other axes from creeping in.

**Concrete construction.** Builder reads PLAN.md, sees:

- 3.2.A1 blocks adding fields to `ArtifactRef` (NOTHING ELSE).
- 3.2.A3 blocks adding `VersionStart`/`VersionEnd` bare fields specifically.
- `Notes` defers `EnrichmentMode` specifically.

Builder also reads `Notes` "YAGNI rulings" (`PLAN.md:126-127`) — `Parse(string) (ArtifactRef, error)` is explicitly allowed at builder discretion. So builder discretion is invited for some surface.

Constructions that pass every acceptance bullet but creep scope:

1. **`ArtifactKind` enum**: builder adds `type ArtifactKind string` with constants `KindCodebase` / `KindPaper` / `KindCorpus` "to clearly enumerate the three classes the SPEC names in §3.1.1 — codebase, paper, mixed-content corpus." Field is NOT on `ArtifactRef` (which honors 3.2.A1 "NOTHING ELSE"). Type exists in `internal/core` package alongside `ArtifactRef`. Builder argues: "SPEC §3.1.1 names three classes; I exported the enum so callers can dispatch on it." 3.2.A1 says nothing about other types in the package. 3.2.A3 names `Version` only. `Notes` defers `EnrichmentMode` only. No acceptance bullet rejects `ArtifactKind`.

2. **`IngestMode` typedef**: builder adds `type IngestMode int` for "current ingest state of an artifact ref." Same axis as `EnrichmentMode` (which is deferred) but with a different name. `Notes` defers `EnrichmentMode` literally; an `IngestMode` of the same shape under a different name passes every literal acceptance bullet.

3. **`type ArtifactRefStore interface { ... }`**: builder adds a port-shape interface in `artifact_ref.go` "to scaffold the storage contract that future drops will implement." 3.2.A1 / 3.2.A3 say nothing about interfaces. SKETCH §2.1 explicitly defers `StoragePort` (38-method) — but a smaller `ArtifactRefStore` interface with 2-3 methods passes the literal `StoragePort` deferral.

4. **`Logger` field-injection scaffolding**: builder adds a small `internal/core/logger.go` "because the rebuild's core types should know how to log against an injected logger." `Paths` for 3.2 (PLAN.md:69-71) names only `artifact_ref.go` and `artifact_ref_test.go` — so this construction WOULD violate 3.1.A6-style file-list bullet. But 3.2 has no such explicit file-list-only bullet. Wait — actually 3.2 doesn't have a 3.1.A6 equivalent. Check: PLAN.md:74-90 lists 3.2.A1-A7; none says "no file other than the listed Paths is created." 3.2 inherits the implicit no-extras rule via the `Paths` header at line 69-71, but no acceptance bullet pins it.

**Implication if accepted unchanged.** Constructions 1, 2, 3 each pass every literal acceptance bullet on 3.2. Construction 4 violates the `Paths` header but has no explicit acceptance bullet on 3.2 enforcing the file-list. The plan is silent about same-package scope creep:

- 3.2.A1 / 3.2.A3 lock the *shape of `ArtifactRef` and `Version`*, not the *package-wide type list*.
- `Notes` "Deferrals" lists deferred types by literal name, not by axis or shape — so a different-named typedef on the same axis isn't blocked.
- The `Paths` header lists files but no bullet enforces it.

Construction 1 (`ArtifactKind` enum) is the most realistic — a well-intentioned builder reading SPEC §3.1.1 sees "codebase, paper, mixed-content corpus" and emits a helper enum. Drop ships with a type that has zero consumers in DROP_3 (only `ArtifactRef.String()` is exercised) — the same YAGNI violation sketch-QA R1 C3 used to defeat `EnrichmentMode`, re-fired through the back door under a different name.

**Mitigation.** Add an explicit 3.2 acceptance bullet:

> **3.2.A8** (alternative numbering if C23's 3.2.A8 is also adopted: **3.2.A9**) — `next/internal/core/` contains exactly the four exported declarations: `ArtifactRef` (struct), `Version` (struct), `OpenVersionEnd` (const), and one method `(ArtifactRef).String()`. No other exported types, constants, methods, interfaces, or functions in the package. `go doc github.com/evanmschultz/hylla-next/internal/core` returns exactly these four. The builder MAY add a `Parse(string) (ArtifactRef, error)` function per the `Notes` YAGNI ruling (it becomes a fifth allowed export); the builder MAY add `(Version).Open()` and/or `(Version).Contains(int64)` per the YAGNI ruling (they become sixth/seventh allowed exports). Any other exported declaration FAILS the bullet.

This converts the "Deferrals" prose into a positive whitelist on what 3.2 produces. A builder adding `ArtifactKind` / `IngestMode` / `ArtifactRefStore` / `Logger` trips the bullet immediately. Build-QA falsification has a sharp gate to attack against.

Alternatively (lighter touch): replicate 3.1.A6's pattern on 3.2:

> **3.2.A8** — No file other than the two listed `Paths` is created by this droplet. `git diff --stat` after 3.2 closes shows exactly `next/internal/core/artifact_ref.go` and `next/internal/core/artifact_ref_test.go` added; no other paths created. Same-package siblings (`enrichment_mode.go`, `logger.go`, `storage_port.go`, etc.) are NOT created — per `Notes` "Deferrals."

Path 2 blocks file-level creep but allows same-file scope creep (multiple types in one file). Path 1 is the tighter mitigation.

### Counterexample C26 — 3.2.A1 "ArtifactID + Branch + NOTHING ELSE": allows unexported fields

**PLAN.md line under attack:** 3.2.A1 (`PLAN.md:75`):

> "Exported `ArtifactRef` struct in `package core`, with exported **fields** `ArtifactID string` and `Branch string` and NOTHING ELSE …"

**Concrete construction.** The bullet says "exported fields … and NOTHING ELSE." Reading 1: "nothing else" applies to ALL fields (exported AND unexported). Reading 2: "nothing else" applies only to "exported fields," allowing unexported fields. The plain-English reading favors 1, but the literal phrasing ("exported fields X and Y and NOTHING ELSE") permits either.

A builder adds an unexported `version int` field as "internal versioning state":

```go
type ArtifactRef struct {
    ArtifactID string
    Branch     string
    version    int // package-private; tracks ingest-version writes
}
```

Reading 2 passes the bullet. SPEC §3.1.1 names `ArtifactRef = (artifact_id, branch)` — two fields — which is reading 1. The bullet's wording is ambiguous between the two.

**Implication if accepted unchanged.** Builder adds the unexported field, build-QA passes (under reading 2), drop ships with `ArtifactRef` as a three-field type instead of SPEC §3.1.1's two-field type. The SPEC-alignment that the SKETCH-QA-R1-C9 / R2-C16 attacks were fighting over (struct vs bare fields) is preserved at the *exported* level but quietly violated at the *unexported* level. SPEC §3.1.1's "two-field foundation key" framing is loose enough that "two exported fields + private state" technically honors the public surface, so the violation is minor — but it's exactly the kind of creep the plan should foreclose explicitly given SKETCH-QA already locked the shape per R3 §5.1 pre-emption.

**Mitigation.** Rewrite 3.2.A1's last clause:

> "… exported fields `ArtifactID string` and `Branch string` and **no other fields, exported or unexported** (per SPEC §3.1.1 — the foundation key is exactly two columns; the Go type mirrors that exactly)."

Or add an explicit verification line: "Verification: `go doc -all github.com/evanmschultz/hylla-next/internal/core.ArtifactRef` shows exactly two fields." Closes the loophole.

### Scope-creep attempts that did NOT land

- **EnrichmentMode-by-other-name**: the construction (`IngestMode` typedef) covered in C25 above.
- **Storage-port-shaped interface**: covered in C25 above (construction 3).
- **MCP / TUI / DGraph / ingest scope creep**: these would require new files in NEW directories outside `next/internal/core/`. PLAN.md `Paths` for 3.2 is two files in `next/internal/core/`; any creep into other dirs fails the implicit no-extras rule (and the orchestrator commits-then-reviews would catch it). Low-realistic-risk path.

---

## Pass D — Blockers Schema

Per WORKFLOW.md `_BLOCKERS.toml` canonical schema (`WORKFLOW.md:67-78`):

```toml
[[blockers]]
node = "1.3"
blocked_by = ["1.1", "1.2"]
reason = "file foo.go written by 1.1, test harness set up by 1.2"
```

DROP_3's `_BLOCKERS.toml` (14 lines):

```toml
[[blockers]]
node = "3.1"
blocked_by = []
reason = "head of chain; ..."

[[blockers]]
node = "3.2"
blocked_by = ["3.1"]
reason = "topological dep — 3.2 writes ..."
```

The three required fields (`node`, `blocked_by`, `reason`) are all present in both rows. Per WORKFLOW.md line 80: "PLAN.md is truth and `_BLOCKERS.toml` is stale (regenerate from `PLAN.md`)." Cross-check:

- PLAN.md `Blocked by:` line for 3.1 (line 64) reads `—` (em-dash, empty). `_BLOCKERS.toml` `blocked_by = []` (empty array). Match.
- PLAN.md `Blocked by:` line for 3.2 (line 90) reads `3.1`. `_BLOCKERS.toml` `blocked_by = ["3.1"]`. Match.

The two files are in sync. The TOML is syntactically valid. **No CONFIRMED counterexample on schema correctness or `_BLOCKERS.toml` / PLAN.md drift.**

One sub-attack that did NOT land but is worth noting:

### Schema-completeness attack — did WORKFLOW.md require any field the planner omitted?

WORKFLOW.md `_BLOCKERS.toml` canonical schema lists exactly `node`, `blocked_by`, `reason`. No timestamp, no closure marker, no state field. The DROP_3 file matches the canonical schema exactly. Schema is complete. **No counterexample.**

### Counterexample-attempt rejected — empty `_BLOCKERS.toml` is valid

The planner could have argued that a two-droplet drop with one head and one dependent doesn't need a `_BLOCKERS.toml` at all (WORKFLOW.md line 63: "Created only when the dir has more than one immediate child" — 2 immediate children qualifies; file required). The planner correctly created the file. **No counterexample.**

---

## Pass E — Mage Argument Format

### Counterexample C27 — `mage checkPkg internal/core` argument form is unverifiable until 3.1's magefile lands; the bullet specifies behavior the plan can't pre-check

**PLAN.md lines under attack:** 3.2.A7 (`PLAN.md:86`) + 3.2 Verification line (`PLAN.md:88`):

> "`mage checkPkg internal/core` from `next/` exits 0."

Plus SKETCH §6 (`SKETCH.md:133`):

> "**`checkPkg <pkg>`** — single-package version of `check`. Same coverage gate, scoped."

Plus the existing-tree `magefile.go` (verified: file exists at worktree root, ~66KB) which presumably has a `CheckPkg` target — but the OLD-tree magefile signature is not the rebuild's. 3.1.A2 says rebuild's magefile declares `CheckPkg` but doesn't specify the argument form.

**Concrete construction.** Mage's `CheckPkg(pkg string)` target can accept the package argument in three plausible forms:

1. **Bare relative path**: `mage checkPkg internal/core` — `pkg = "internal/core"`. Magefile internally translates to `./internal/core` for `go test`.
2. **Dot-prefixed relative**: `mage checkPkg ./internal/core` — `pkg = "./internal/core"`.
3. **Fully-qualified import path**: `mage checkPkg github.com/evanmschultz/hylla-next/internal/core` — `pkg = "github.com/evanmschultz/hylla-next/internal/core"`.

The PLAN.md and SKETCH consistently use form 1 (bare). But 3.1.A2 (`PLAN.md:54`) does not specify which form the rebuild's magefile parses. Builder A (writing 3.1) could implement form 2 or 3; bullet 3.1.A2 still passes (the target exists). Builder B (writing 3.2) follows the bullet's stated form 1 and tries `mage checkPkg internal/core` — but if builder A wrote form 2 or 3 in the magefile, the invocation fails.

Worse: SKETCH §6 line 133 ("`checkPkg <pkg>` — single-package version of `check`") does not name the argument form either. The plan inherits the SKETCH's ambiguity.

A second sub-construction: even with form 1 agreed-upon, what does the magefile's `CheckPkg` do internally?

- Prepend `./` (so `go test ./internal/core`)?
- Resolve to the full module path (so `go test github.com/evanmschultz/hylla-next/internal/core`)?
- Both?

Either implementation passes 3.1.A2 (the target exists, has the right name) and passes 3.2.A7 (the invocation `mage checkPkg internal/core` works if 3.1's builder wired it correctly). But two different builders may pick different internal resolutions, and a downstream drop's mage invocation might depend on one specific form.

**Implication if accepted unchanged.** Low-severity but real: 3.1.A2 underspecifies the `CheckPkg` signature; 3.2.A7 assumes form 1 without pinning it. Build-QA on 3.1 has no specific bullet to attack on the argument form; build-QA on 3.2 might find the invocation fails because 3.1's wiring used a different form, then route back to 3.1.

This is exactly the build-QA-routing-loop the WORKFLOW.md Phase 5 line 197 "ancestor re-QA" rule exists to handle. So the failure mode has a recovery path — but the plan can prevent the loop with one extra sentence.

**Mitigation.** Tighten 3.1.A2 to pin the argument form:

> "**3.1.A2** — `next/magefile.go` declares exactly four exported Go functions: `func Build()`, `func Check()`, `func CheckPkg(pkg string)` where `pkg` is a module-relative path (`internal/core`, NOT `./internal/core`, NOT `github.com/evanmschultz/hylla-next/internal/core`), `func Fix()`. The `CheckPkg` implementation resolves `pkg` to `./<pkg>` internally for `go test` invocation. `mage -l` from `next/` lists exactly four targets (mage's CLI lowercases the first letter — output is `build`, `check`, `checkPkg`, `fix`)."

Pins the form on 3.1's side; 3.2.A7's "`mage checkPkg internal/core` from `next/`" then refers unambiguously to form 1.

Alternatively (lighter): add a 3.2.A8-equivalent bullet calling out the invocation form: "`mage checkPkg internal/core` (where `internal/core` is the module-relative path, not the fully-qualified import) exits 0." Same effect.

---

## Pass F — Other

### Counterexample C28 — `Notes` "Granularity rationale" claims test LOC doesn't count against the ceiling; this convention is folklore, not codified

**PLAN.md lines under attack:** `Notes` "Granularity rationale" final sentence (`PLAN.md:136`):

> "Net drop total: ~150-220 LOC across 4 `.go` files + `go.mod`, comfortably under the SKETCH §2 \"~80-120 LOC net\" target band when test LOC is excluded per WORKFLOW droplet-sizing convention (test LOC does not count against the ceiling because tests are the gate, not the change)."

**Concrete construction.** Verified by direct read of WORKFLOW.md (283 lines): the phrase "test LOC does not count" appears nowhere. WORKFLOW.md line 47 names a different rule ("Audit trail integrity is load-bearing. Never `git rm` a QA worklog or builder worklog ...") — not the LOC-counting rule.

Verified by direct read of CLAUDE.md (296 lines): the relevant line is CLAUDE.md:27:

> "A **droplet** is the cascade's atomic build unit — the smallest work a builder can finish in one shot. Target: one source file + its co-located test, a few blocks of change (~80 LOC net typical, ~200 LOC soft ceiling, ≤3 files)."

CLAUDE.md says "~80 LOC net typical, ~200 LOC soft ceiling, ≤3 files" — and explicitly names "one source file + its co-located test" as the target pair. The "~80 LOC net" framing reads as "net new content," not "production-only-excluding-tests." There is no carve-out in CLAUDE.md for tests.

Verified by direct read of `AGENT_CASCADE_DESIGN.md` (not read yet — checking SPEC.md and CLAUDE.md only): would need to confirm, but neither WORKFLOW.md nor CLAUDE.md (the two canonical droplet-sizing docs per CLAUDE.md:5) name the test-LOC-excluded convention.

So the planner's `Notes` claim — "test LOC does not count against the ceiling because tests are the gate, not the change" — is asserted as a "WORKFLOW droplet-sizing convention" that WORKFLOW.md does not in fact codify.

**Implication if accepted unchanged.** If accepted, the plan establishes a precedent (in `Notes`) that future drops can claim 200 LOC of tests is "not counted" and ship 200-LOC-production + 200-LOC-test droplets while claiming they're "under the 200 LOC soft ceiling." That's a 2x effective size inflation. The cascade's "atomic" droplet definition gets fuzzier each drop the precedent is invoked.

Even for DROP_3 specifically: the planner's own numbers (`PLAN.md:133-134`): "Production ~30-40 LOC ... Test ~50-80 LOC." Total ~80-120 LOC including tests. That's *already* within CLAUDE.md's "~80 LOC net typical" band without the test-exclusion carve-out. The carve-out is unnecessary for DROP_3 — its presence is pre-emptive defense of a convention the plan didn't need to invoke.

**Mitigation.** Strike the carve-out clause from `Notes` (line 136), or rephrase to reflect the actual situation:

> "Net drop total per CLAUDE.md droplet sizing: 3.1 is ~70-100 LOC across `magefile.go` + `main.go` (`go.mod` is generator output, ~0 hand-LOC); 3.2 is ~80-120 LOC across `artifact_ref.go` + `artifact_ref_test.go`. Each droplet is within the ~80 LOC typical / 200 LOC soft ceiling per CLAUDE.md § \"Drops and Droplets.\""

Drops the false claim about a "WORKFLOW convention." If the dev wants to establish a test-LOC-excluded convention, it should land in CLAUDE.md or WORKFLOW.md first, then be cited from PLAN.md — not invented inside a per-drop `Notes`.

### Counterexample C29 — 3.1.A2 declares `CheckPkg` as a target but does not specify it takes an argument

**PLAN.md line under attack:** 3.1.A2 (`PLAN.md:54`):

> "`next/magefile.go` declares exactly four exported mage targets: `Build`, `Check`, `CheckPkg`, `Fix`."

**Concrete construction.** Go function signatures for mage targets can be:

- `func Build()` — no args, no error return.
- `func Build() error` — no args, error return.
- `func Build(ctx context.Context) error` — ctx, error.
- `func CheckPkg(pkg string) error` — single string arg, error.
- `func CheckPkg(ctx context.Context, pkg string) error` — ctx + string + error.

3.1.A2 says "exported mage targets: ... `CheckPkg`" — doesn't specify the signature. A builder could ship `func CheckPkg()` (zero-arg, dead target — caller has to `mage checkPkg internal/core` but `internal/core` is then ignored because the function takes no parameter). 3.1.A2 still passes literally — `CheckPkg` is declared as an exported target.

But then 3.2.A7's `mage checkPkg internal/core` invocation either errors (mage refuses extra args on a zero-arg target) or silently ignores `internal/core` and runs whatever the function body does. If the function body is the same as `Check`, the invocation reduces to a redundant `Check` run — passes 3.2.A7's "exits 0" but doesn't actually scope to `internal/core`.

This stacks with C27: C27 attacks the argument *form*; C29 attacks the *signature* itself.

**Implication if accepted unchanged.** Build-QA on 3.1 verifies the target list (3.1.A2 passes — four targets exist). Build-QA on 3.2 verifies `mage checkPkg internal/core` exits 0 — passes if the magefile's CheckPkg accepts (and ignores) the arg. Drop ships with a broken `CheckPkg` that doesn't scope. Next drop's per-package gate is unreliable.

**Mitigation.** Either:

1. Tie into C24/C27 mitigations — pin the `func CheckPkg(pkg string) error` signature explicitly in 3.1.A2.
2. Add a positive-behavior bullet on 3.1: "**3.1.A2.1** — `mage checkPkg <pkg>` actually scopes the coverage gate to the named package. Test: invoke `mage checkPkg cmd/hylla` (testless package) and `mage checkPkg internal/core` (test-having package after 3.2 lands) — first is no-op pass, second exits 0 only if coverage ≥70%."

Path 1 is cleaner — fix at the source. Path 2 verifies scoping but requires both droplets to land before the bullet is checkable; that violates the droplet-isolation principle.

### Other open-ended findings that did NOT land a counterexample

- **PLAN.md / SKETCH consistency**: cross-checked SKETCH §9.1-§9.10 locks against PLAN.md `Notes` "Cross-droplet decisions" (`PLAN.md:96-102`). All locks present and consistent. No SKETCH-vs-PLAN drift.
- **PLAN.md `Paths (expected)` header (`PLAN.md:5`)**: lists `next/go.mod`, `next/cmd/hylla/`, `next/internal/core/`, `next/magefile.go`. Droplet `Paths` (3.1: `go.mod`, `magefile.go`, `main.go`; 3.2: `artifact_ref.go`, `artifact_ref_test.go`) cover all four. No path missing from the union.
- **PLAN.md `Packages (expected)` header (`PLAN.md:6`)**: lists three packages. Droplet `Packages` cover all three (3.1's `module root` + `cmd/hylla`; 3.2's `internal/core`). No package missing.
- **`PLAN.md` "Cross-droplet decisions" line about coverage gate (`PLAN.md:101`)**: "Coverage gate scope — per-package, ≥70% floor, applied only to packages with at least one `*_test.go` file. DROP_3 enforces against `internal/core` only (SKETCH §9.5)." Consistent with SKETCH §9.5; consistent with 3.2.A7's per-package gate. No contradiction.
- **`PLAN.md` "Drop-end sentinels" (`PLAN.md:114-122`)**: §8.1 module-isolation grep, §8.2 tree-shape `.go` count, §8.4 v2-allowlist grep, §8.7 no-raw-go-commands audit, §8.9 goreleaser unchanged. Each sentinel is a Phase 6 / Phase 7 check, NOT a droplet acceptance — the plan correctly categorizes them as orchestrator-level. No drift from SKETCH §8.
- **Cycle check on `blocked_by`**: 3.1 → 3.2; 3.1 has no predecessors; 3.2's only predecessor is 3.1. Acyclic. No cycle.
- **CLI-subcommand-test gate substrate check**: CLAUDE.md:203-204 carries the substrate ("CLI-subcommand test gate (polyglot-foundation branch)") per SKETCH §9.8 / R3 M17. PLAN.md `Notes` "Deferrals" line 112 references it. Substrate is in place. No counterexample on enforcement absence.

---

## Mitigations Summary

Concrete PLAN.md / `_BLOCKERS.toml` edits recommended, highest priority first. Numbering continues from M20 (sketch-QA R2 last).

- **M21 (from C21)**: Tighten 3.1.A3 from "prints the literal string `hylla CLI`" to exact-equality: "stdout output is exactly the line `hylla CLI` followed by a single newline; no other output on stdout or stderr." Forecloses the substring loophole that lets positioning prose ride in under the bare-identifier bullet.
- **M22 (from C22)**: Convert 3.2.A6 from a list of "test cases the table should cover" into a positive-presence requirement — name the test functions / table-row names explicitly so build-QA can verify presence. Demote 3.2.A7's coverage gate from gate-of-record to secondary check. Closes the trivially-satisfied-70% loophole.
- **M23 (from C23)**: Add an explicit 3.2.A8 bullet folding the drop-end `mage check` into 3.2's acceptance: "After 3.2 closes, `mage check` from `next/` (cumulative tree) exits 0." Build-QA on 3.2 then covers the full-tree case before Phase 6 fires; closes the silent-handoff between droplet acceptance and drop-end verification.
- **M24 (from C24)**: Rewrite 3.1.A2 to name both Go-source and CLI representations: "declares exactly four exported Go functions: `func Build()`, `func Check()`, `func CheckPkg(pkg string)`, `func Fix()`. `mage -l` output is lowercase: `build`, `check`, `checkPkg`, `fix`." Removes the SKETCH-vs-PLAN casing inconsistency.
- **M25 (from C25)**: Add 3.2.A8/A9 as a positive whitelist on `internal/core`'s package surface: exactly `ArtifactRef`, `Version`, `OpenVersionEnd`, `(ArtifactRef).String()`, optionally `Parse` / `(Version).Open` / `(Version).Contains` per the YAGNI ruling. Any other exported declaration FAILS. Blocks `ArtifactKind` / `IngestMode` / `ArtifactRefStore` / `Logger`-by-different-name scope creep.
- **M26 (from C26)**: Strengthen 3.2.A1's "NOTHING ELSE" to "no other fields, exported or unexported." Removes the unexported-field loophole.
- **M27 (from C27, stacks with M24)**: Pin `CheckPkg`'s argument form in 3.1.A2: "where `pkg` is a module-relative path (`internal/core`, NOT `./internal/core`, NOT the full module path); the implementation resolves to `./<pkg>` internally." 3.2.A7 inherits the unambiguous form.
- **M28 (from C28)**: Strike the "test LOC does not count" claim from `Notes` "Granularity rationale." Rephrase to reflect that DROP_3's actual LOC (production + test) is already within CLAUDE.md's ~80 LOC typical / 200 LOC soft ceiling — no carve-out needed. Forecloses the false-convention precedent.
- **M29 (from C29, stacks with M24/M27)**: Pin `CheckPkg`'s signature (not just the existence) in 3.1.A2: `func CheckPkg(pkg string) error`. Forecloses the zero-arg-target bypass.

**Stacking summary.** M24 + M27 + M29 all sharpen 3.1.A2's specification — they fold cleanly into one rewrite of the bullet. M21 + M22 + M25 + M26 sharpen 3.2's bullets and could be folded into one bigger 3.2 acceptance revision. M23 adds one new bullet (3.2.A8) covering the cumulative-tree `mage check`. M28 is a `Notes` edit.

None of the nine counterexamples is load-bearing in the sketch-QA-R1-C1 sense (no SPEC contradiction, no foundational misframing). They are operational tightenings: every one is a literal loophole in the acceptance bullets that lets a well-intentioned builder ship something the plan didn't intend.

---

## Verdict

**`pass-with-mitigations`** — the PLAN.md decomposition is structurally sound (two droplets, correct chain, correct `_BLOCKERS.toml`, correct path / package coverage, all SKETCH §9 locks faithfully transcribed). The drop ships exactly the shape SKETCH §1 declares (working module + ArtifactRef + Version + help stub + four mage targets). No SPEC contradiction, no missing blocker between siblings sharing a package, no scope-creep on Major-Type axes from the SKETCH-blocked list (StoragePort / Logger / DGraph / ingest / TUI / MCP / tree-sitter / `EnrichmentMode`-by-name / `.goreleaser.yml`).

Nine counterexamples (C21-C29) attack acceptance-bullet loopholes — each is a literal-letter-vs-intent gap that lets a builder pass the bullet textually while violating SKETCH or CLAUDE.md spirit. Cluster:

- **Two trivial-satisfaction gaps**: C21 (substring not exact-match on help stub) and C22 (70% gate too coarse to enforce named tests).
- **One boundary gap**: C23 (cumulative-tree `mage check` not folded into 3.2 acceptance).
- **Three magefile-spec underconstraints**: C24 (casing), C27 (arg form), C29 (signature). All three fold into one 3.1.A2 rewrite.
- **Two scope-creep gaps**: C25 (no whitelist on `internal/core` exports — `ArtifactKind` / `IngestMode` / `ArtifactRefStore` walk in) and C26 (unexported-field loophole on `ArtifactRef`).
- **One folklore-convention gap**: C28 (test-LOC-excluded convention cited but not codified).

No `fail-redesign-required` finding. No `blocked` finding. The PLAN.md decomposition's high-level shape is correct; the required mitigations sharpen specific acceptance-bullet wordings and add one bullet (3.2.A8 covering drop-end `mage check`). Total of ~9 acceptance-bullet edits across the plan, none redesigning the drop.

**Recommended next action**: orchestrator lands M21 + M22 + M23 + M25 + M26 (the five real loophole closures) and folds M24 + M27 + M29 into one consolidated 3.1.A2 rewrite before spawning the first builder for Phase 4. M28 is a `Notes` cleanup the dev can defer to closeout `REFINEMENTS.md` or fold into R2 plan-QA cleanup at no urgency cost.
