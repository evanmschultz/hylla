# DROP_3 — Rebuild scaffolding (first cut of `next/`)

**State:** done
**Blocked by:** DROP_2 (closed 2026-05-11; SPEC.md is the contract source)
**Paths (expected):** `next/go.mod`, `next/cmd/hylla/`, `next/internal/core/`, `next/magefile.go`
**Packages (expected):** `github.com/evanmschultz/hylla-next` (new module), `.../cmd/hylla`, `.../internal/core`
**PLAN.md ref:** `PLAN.md` → `DROP_3` row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Sketch:** `SKETCH.md` in this dir (authored during Phase 0/1 before planner spawns)
**Started:** 2026-05-12
**Closed:** 2026-05-12

## Scope

First scaffolding drop on the `polyglot-foundation` branch. Establishes the rebuild's minimum tree shape inside `next/`:

- Separate Go module (`github.com/evanmschultz/hylla-next`) with its own `go.mod`. Distinct import paths from the old tree at branch root. Old code never imported by rebuild code.
- Mirrored top-level conventions inside `next/`: `cmd/hylla/`, `internal/core/`, `magefile.go` — only the bones, no concrete adapters.
- SPEC §3.1.1 + §3.1.2 core contracts as Go declarations: `ArtifactRef` + its `version_start` / `version_end` schema window. `StoragePort`, `Logger`, `EnrichmentMode`, and every other port / type are deferred to later drops (see SKETCH §2).
- `mage check` from `next/` passes. `mage build` produces a binary. `next/cmd/hylla --help` prints `"hylla CLI"`.

Deliberately excluded from DROP_3 (each is its own later drop):

- `StoragePort`, `Logger`, `EnrichmentMode`, every other SPEC §2.4 / §2.5 port + service type.
- DGraph storage adapter (real-integration test, schema setup, error wrapping).
- Ingest pipeline (tree-sitter integration, source resolution, structural-vs-enrichment phases).
- TUI (Bubble Tea wiring, screen tree, capability classification).
- MCP server (tools, transport, dynamic config).
- Multi-language tree-sitter ingest beyond Go.
- Any HTTP / WebSocket surface.
- Release-tooling cutover (`.goreleaser.yml` repoint).

DROP_3 is the cascade's first Go-code drop on this branch and acts as the workflow shakedown (per root `PLAN.md` Notes line 27 + this branch's branch-context note). Two droplets, strict chain (`3.1 → 3.2`), ~80-120 LOC net.

See `SKETCH.md` in this directory for the full design sketch — boundary invariants, magefile target list, core-types enumeration, droplet decomposition rationale, acceptance criteria.

## Planner

Two droplets, strict chain `3.1 → 3.2`. Topological dep: 3.2 cannot run `mage checkPkg internal/core` until 3.1's `go.mod` + `magefile.go` exist (SKETCH §7 framing). Packages are disjoint (different package paths inside one module) so the chain is topological, not package-share serialization.

### Droplet 3.1 — module bootstrap

- **State:** done
- **Paths:**
  - `next/go.mod`
  - `next/magefile.go`
  - `next/cmd/hylla/main.go`
- **Packages:**
  - `github.com/evanmschultz/hylla-next` (module root; the magefile compiles under `//go:build mage` build tag, not a normal Go package)
  - `github.com/evanmschultz/hylla-next/cmd/hylla` (the `package main` for the binary)
- **Acceptance:**
  - **3.1.A1** — `next/go.mod` declares module path `github.com/evanmschultz/hylla-next` and Go toolchain version `1.26` or higher (per CLAUDE.md § "Tech Stack" → "Go 1.26+", SKETCH §9.1 module-path lock, SKETCH §7.1 bullet 1).
  - **3.1.A2** — `next/magefile.go` declares exactly four exported Go functions as mage targets, with the signatures:
    - `func Build() error`
    - `func Check() error` (mage default target via `var Default = Check`)
    - `func CheckPkg(pkg string) error` (one-arg form so `mage checkPkg internal/core` resolves the `pkg` parameter at the CLI layer)
    - `func Fix() error`

    `mage -l` from `next/` lists exactly these four. Mage lowercases the leading letter in CLI output, so the user-facing target names are `build`, `check`, `checkPkg`, `fix` — both forms are acceptable in build-QA sentinels. The `CheckPkg` argument form is the bare import-relative path `internal/core` (no `./` prefix, no full module path); builder pins this in the target's godoc so 3.2's verification uses the same form. `dev`, `inspect`, `install`, `integration`, `bootstrap`, `ui:*`, `dgraph:*` are NOT present (per SKETCH §6 final paragraph + §2.7). _(R2-mitigation M24+M27+M29 consolidated rewrite per plan-QA falsification C24/C27/C29.)_
  - **3.1.A3** — `next/cmd/hylla/main.go` compiles. After `mage build`, invoking the built binary with `--help` (or `-h`) writes **exactly** `hylla CLI\n` to stdout (a single line terminated by one newline; nothing before, nothing after) and exits 0. Sentinel: the `--help` invocation's stdout byte-string equals `"hylla CLI\n"`. Substring-only matches (e.g. `hylla CLI extended help via 'hylla help'`) FAIL this bullet. No flag parsing beyond `--help` / `-h`. No positioning prose (per SKETCH §9.4 R2 help-stub lock + §8.5 sentinel; rejected draft 1 positioning was a falsification C6 attack). _(R2-mitigation M21 per plan-QA falsification C21.)_
  - **3.1.A4** — `mage check` from `next/` exits 0. With zero `*_test.go` files in this droplet, the per-package coverage gate is a no-op: the gate applies only to packages that have at least one `*_test.go` file (per SKETCH §9.5 + §6 `check` target description). `go vet ./...` (invoked inside `mage check`) passes clean.
  - **3.1.A5** — `mage check` defines `Check` as the default target (per SKETCH §6 — "the default verification target"). Invoking `mage` with no argument from `next/` runs `Check`.
  - **3.1.A6** — No file other than the three listed `Paths` is created by this droplet. In particular, `internal/storage/` is NOT created (per SKETCH §2 boundary invariants and explicit exclusion in this PLAN.md `Paths (expected)` header).
- **Verification:**
  - `mage -l` from `next/` (exactly four targets)
  - `mage build` from `next/` (produces the binary)
  - `./bin/hylla --help` (or equivalent path produced by `mage build`) exits 0 with stdout containing the literal `hylla CLI`
  - `mage check` from `next/` (default target, no-op coverage gate for testless packages)
- **Blocked by:** —

### Droplet 3.2 — `ArtifactRef` + `Version` window

- **State:** done
- **Paths:**
  - `next/internal/core/artifact_ref.go`
  - `next/internal/core/artifact_ref_test.go`
- **Packages:**
  - `github.com/evanmschultz/hylla-next/internal/core`
- **Acceptance:**
  - **3.2.A1** — Exported `ArtifactRef` struct in `package core`. Fields: **exactly two** — `ArtifactID string` (exported) and `Branch string` (exported). No other fields, exported OR unexported. No embedded types. No method that surfaces a hidden field. Per SPEC §3.1.1 — `ArtifactRef = (artifact_id, branch)` is the two-field foundation key; SKETCH §5.1 R3 pre-lock forbids embedding `version_*` fields on this struct. Godoc on the type cites SPEC §3.1.1. _(R2-mitigation M26 per plan-QA falsification C26.)_
  - **3.2.A1b** — `internal/core` package surface contains **only** the symbols this drop declares: `ArtifactRef` (struct), `Version` (struct), `OpenVersionEnd` (const), and the methods listed in 3.2.A2 + optional helpers per YAGNI rulings below. No other exported or package-private types, no other exported funcs, no other exported vars. Specifically NOT permitted: `ArtifactKind`, `IngestMode`, `EnrichmentMode`, `Logger`, `ArtifactRefStore`, any storage / port / interface declarations. _(R2-mitigation M25 per plan-QA falsification C25 — axis-based scope lock, not name-based.)_
  - **3.2.A2** — Method `func (r ArtifactRef) String() string` returns `"<ArtifactID>@<Branch>"` when `Branch != ""` and returns `"<ArtifactID>"` (no `@` suffix) when `Branch == ""` (per SKETCH §5.1 contract + §9.3 R1 empty-branch lock). Godoc explains the empty-branch elision.
  - **3.2.A3** — Exported `Version` struct in `package core` declared as a SEPARATE struct (NOT bare fields on `ArtifactRef`), with exported fields `Start int64` and `End int64`. Godoc cites SPEC §3.1.2 schema invariant (`version_start` / `version_end` time-travel axis) and SPEC §3.1.13 forward-only ingest. (Per SKETCH §5.1 R3 pre-emptive shape lock + §9.2 R2 axis-name lock; rationale: adding two more fields directly to `ArtifactRef` would reshape the (id, branch) two-field foundation key from SPEC §3.1.1.)
  - **3.2.A4** — Exported constant `OpenVersionEnd = int64(^uint64(0) >> 1)` in `package core`. Godoc states it is the open-row sentinel equivalent to `math.MaxInt64` (per SKETCH §5.1 `OpenVersionEnd` definition).
  - **3.2.A5** — Godoc in `artifact_ref.go` literally contains the string `SPEC §3.1.13` at least once (per SKETCH §8.8 sentinel: `grep -E "SPEC §3\.1\.13" next/internal/core/artifact_ref.go` returns ≥1 match — the forward-only invariant must be cited in the version-window type's contract).
  - **3.2.A6** — Table-driven test file `artifact_ref_test.go` (builder picks `package core` vs `package core_test` per Go test-package convention; choice recorded in `BUILDER_WORKLOG.md`) with at least one `TestX` function (per CLAUDE.md § "Go Development Rules — Tests" → "No placeholder test files"; SKETCH §9.9). **Each enumerated case below must have at least one explicit assertion** — total-coverage % alone does NOT discharge this bullet; case-level assertions do (R2-mitigation M22 per plan-QA falsification C22). Build-QA falsification asserts the builder's bounded picks + per-case assertion presence (R2-mitigation F1 per plan-QA proof F1):
    - `ArtifactRef.String()` with empty `Branch` returns `"<ArtifactID>"` (no `@` suffix).
    - `ArtifactRef.String()` with populated `Branch` returns `"<ArtifactID>@<Branch>"`.
    - `ArtifactRef.String()` empty-`ArtifactID` behavior — builder picks: (a) returns `""` / `"@<Branch>"`, OR (b) panics / returns a sentinel. Pick recorded in godoc on `String()` AND in `BUILDER_WORKLOG.md`; test exercises the recorded branch.
    - `OpenVersionEnd == math.MaxInt64` (single sanity-check assertion).
    - `Version` zero-value behavior and at least one populated `Version` case. SKETCH §5.1's `Open()` / `Contains(int64)` helpers are SUGGESTIONS — builder picks; if added, table-driven coverage required; if not, literal-value struct assertions only. Pick recorded in `BUILDER_WORKLOG.md`.
  - **3.2.A7** — `mage checkPkg internal/core` from `next/` exits 0. Per-package coverage on `github.com/evanmschultz/hylla-next/internal/core` is ≥70% (per SPEC §1.2.1 hard floor; SKETCH §9.5 + §8.6 sentinel). `go vet` (inside `mage check` / `mage checkPkg`) passes clean.
  - **3.2.A8** — Drop-end cumulative `mage check` from `next/` exits 0 with the rebuild's full tree state (post-3.2). This is the Phase 6 verify gate: it covers what 3.1.A4 covered initially plus the now-added `internal/core` package. Per-package coverage gate applies to `internal/core` (≥70%); `cmd/hylla` remains testless-carve-out per §9.5. _(R2-mitigation M23 per plan-QA falsification C23 — closes the "3.1.A4 invariant overwritten by 3.2" gap.)_
- **Verification:**
  - `mage checkPkg internal/core` from `next/` (per CLAUDE.md § "Build Verification" — per-droplet verification uses `mage checkPkg <pkg>`)
  - `mage check` from `next/` (drop-end full verification per WORKFLOW.md Phase 6 — applied at drop close, not per droplet)
- **Blocked by:** 3.1

## Notes

### Cross-droplet decisions (folded from SKETCH §9)

- **Module path** — `github.com/evanmschultz/hylla-next` (SKETCH §9.1, locked R1).
- **Version-window axis** — `version_start` / `version_end` per SPEC §3.1.2 (SKETCH §9.2, reverted R2 — the Round 1 `snapshot_*` lock cited a non-existent SPEC anchor).
- **`Version` shape** — separate struct (NOT bare `VersionStart` / `VersionEnd` fields on `ArtifactRef`). Locked by SKETCH §5.1 R3 to honor SPEC §3.1.1's two-field foundation key. Builder does NOT re-decide.
- **`ArtifactRef.String()` empty branch** — omit `@branch` entirely (SKETCH §9.3, locked R1).
- **Help stub literal** — `hylla CLI` bare identifier (SKETCH §9.4 re-locked R2; the rejected draft 1 positioning string was a falsification C6 attack).
- **Coverage gate scope** — per-package, ≥70% floor, applied only to packages with at least one `*_test.go` file. DROP_3 enforces against `internal/core` only (SKETCH §9.5).
- **No placeholder test files** — every `*_test.go` MUST contain at least one `TestX` function (CLAUDE.md § "Go Development Rules — Tests"; SKETCH §9.9).

### Deferrals (NOT in this drop — each is a later drop)

- **`EnrichmentMode`** (SPEC §3.1.5) — deferred per SKETCH §2.11 / §9.6. Unreachable in DROP_3's scope; lands alongside the structural-ingest / enrichment pipeline drops.
- **`StoragePort`, `Logger`, DGraph adapter, ingest pipeline, MCP, TUI, tree-sitter** — each excluded per SKETCH §2.1-§2.6. Separate later drops.
- **`Config` / `GraphConfig` / `ArtifactUpdatePolicy`** — SKETCH §2.8 / §2.9. Later drops.
- **`.goreleaser.yml` repoint** — NOT modified in DROP_3 (SKETCH §9.7 / §2.10). A future release-flow cutover drop repoints `main:` to `next/cmd/hylla`. Sentinel: `.goreleaser.yml`'s `main: ./cmd/hylla` line must be unchanged at drop close (SKETCH §8.9, content-based grep).
- **`internal/storage/`** — NOT created in DROP_3 (per sketch-QA Round 1 F6 fix; the drop's `Paths (expected)` header excludes it).
- **Magefile targets beyond the four** — `dev`, `inspect`, `install`, `integration`, `bootstrap`, `ui:*`, `dgraph:*` arrive when their dependencies do (SKETCH §6 / §2.7).
- **Real CLI subcommands** — DROP_3 ships only the help stub. Future drops that add real CLI subcommands to `next/cmd/hylla/` MUST add per-subcommand `*_test.go` files with ≥1 `TestX` function (CLAUDE.md § "Go Development Rules — Tests — CLI-subcommand test gate"; SKETCH §9.8). DROP_3's testless `cmd/hylla` carve-out is for the help stub only and does not extend to future CLI work.

### Drop-end sentinels (run during Phase 6 / Phase 7 verify + closeout, NOT per droplet)

Per SKETCH §8 — orchestrator-level checks, not droplet acceptance:

- **§8.1** Module isolation: `grep -r "github.com/evanmschultz/hylla[^-]" next/` returns zero matches.
- **§8.2** Tree shape: `find next/ -type f -name '*.go'` returns exactly 4 `.go` files (`magefile.go`, `cmd/hylla/main.go`, `internal/core/artifact_ref.go`, `internal/core/artifact_ref_test.go`). `go.mod` is not counted (not a `.go` file).
- **§8.4** No `v2` / successor framing: `grep -ri 'v2\|version 2\|next-gen\|successor' next/` returns zero matches against rebuild-authored content after filtering through `.audit-allow.txt` at worktree root.
- **§8.7** No raw `go` commands outside mage targets in any rebuild verification path.
- **§8.9** `.goreleaser.yml` `main:` line unchanged (content-based grep).

### YAGNI rulings

- **`Parse(string) (ArtifactRef, error)`** — SKETCH §5.1 lists it as "worth considering"; this PLAN intentionally does NOT require it. The builder MAY add it if a test case needs round-trip parsing, but it is not in the acceptance bar. SPEC ergonomic surface uses `artifact_id@branch` literal strings, but no DROP_3 consumer needs `Parse` yet.
- **`Version.Open()` / `Version.Contains(int64)`** — SKETCH §5.1 lists these as SUGGESTIONS. Builder decides whether to add either; if added, table-driven coverage is required (folded into 3.2.A6). If not added, the bare struct's fields are exercised by literal-value test assertions.

### Granularity rationale (per CLAUDE.md § "Drops and Droplets")

Two droplets, both well under the ≤3-file / ~80 LOC typical droplet ceiling:

- **3.1**: 3 files (`go.mod`, `magefile.go`, `main.go`). `go.mod` is generated by `go mod init` (effectively zero hand-LOC). Magefile is ~60-80 LOC (four small target funcs + a coverage-gate helper). `main.go` is ~10-20 LOC (parse `--help`/`-h`, print literal, exit).
- **3.2**: 2 files (`artifact_ref.go`, `artifact_ref_test.go`). Production ~30-40 LOC (struct + struct + const + one method + godoc). Test ~50-80 LOC (table-driven).

Net drop total: ~150-220 LOC across 4 `.go` files + `go.mod`, comfortably under the SKETCH §2 "~80-120 LOC net" target band. (Earlier draft prose claimed a "WORKFLOW droplet-sizing convention" carving test LOC out of the ceiling — that carve-out is NOT codified in `WORKFLOW.md` or `CLAUDE.md`; removed in R2 per plan-QA falsification C28. If the production+test total grows past the soft ceiling in a later droplet, split the droplet rather than invoking a carve-out.)
