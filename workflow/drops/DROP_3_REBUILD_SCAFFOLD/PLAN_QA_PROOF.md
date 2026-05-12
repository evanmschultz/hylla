# DROP_3 — Plan QA Proof (Round 1)

**Reviewer:** plan-QA-proof subagent (proof-oriented pass, R1)
**Subject:** `workflow/drops/DROP_3_REBUILD_SCAFFOLD/PLAN.md` (filled `## Planner` + `## Notes`, 137 lines) + `_BLOCKERS.toml` (14 lines)
**Sources cross-checked:**
- `workflow/drops/DROP_3_REBUILD_SCAFFOLD/SKETCH.md` (draft 3, 214 lines).
- `workflow/drops/DROP_3_REBUILD_SCAFFOLD/SKETCH_QA_PROOF_R2.md` (R2 verdict `pass-with-notes`).
- `workflow/drops/DROP_3_REBUILD_SCAFFOLD/SKETCH_QA_FALSIFICATION_R2.md` (R2 verdict `pass-with-mitigations`).
- `workflow/drops/WORKFLOW.md` §"`_BLOCKERS.toml` — Sibling Blocker Ledger" + Phase 1 deliverable rules.
- `SPEC.md` §1.1.10, §1.2.1, §3.1.1, §3.1.2, §3.1.5, §3.1.13, §3.7.
- Worktree-root `CLAUDE.md` § "Go Development Rules — Tests" (lines 194-204).
- Worktree-root `.audit-allow.txt` (25 lines, 8 entries).
- Worktree-root `.goreleaser.yml` (line 5 `main: ./cmd/hylla`).

This file is the QA-proof Round 1 verdict on the planner subagent's `PLAN.md` decomposition. Asks: (1) is every acceptance bullet mechanically verifiable from committed source files? (2) does every SPEC / SKETCH / CLAUDE.md citation resolve? (3) does the union of droplet acceptance discharge SKETCH §1's stated goal? (4) is anything in SKETCH §2's exclusion list smuggled into 3.1 / 3.2 scope? (5) does `_BLOCKERS.toml` match WORKFLOW.md's schema + match PLAN.md's chain? (6) is the chain rationale topological-not-package-share? (7) are the four-target + four-Go-file invariants honored? (8) is the SKETCH §5.1 R3 pre-lock landed in 3.2.A3?

---

## SKETCH Goal Coverage Audit

SKETCH §1 (lines 12-19) names four concrete deliverables for DROP_3. Mapping each onto droplet acceptance:

| # | SKETCH §1 goal bullet | Discharged by |
|---|---|---|
| G1 | "`next/` is a working Go module that builds." | 3.1.A1 (declares module path + Go toolchain version) + 3.1.A3 (main.go compiles, `mage build` produces a binary) |
| G2 | "`mage check` from `next/` passes green." | 3.1.A4 (`mage check` exits 0; no-op coverage gate for testless pkgs) + 3.1.A5 (`Check` is the default target) + 3.2.A7 (`mage checkPkg internal/core` passes; ≥70% coverage; drop-end `mage check` discharged via this droplet's full-package coverage trace) |
| G3 | "`hylla` binary (the rebuild's CLI) compiles and returns a stub `--help`." | 3.1.A3 (built binary's `--help` prints literal `hylla CLI`, exits 0; no flag parsing beyond `--help` / `-h`) |
| G4 | "SPEC §3.1.1 `ArtifactRef` exists as a concrete Go type with its `version_start` / `version_end` schema invariant per SPEC §3.1.2." | 3.2.A1 (`ArtifactRef` struct with `ArtifactID` + `Branch` only) + 3.2.A2 (`String()` method) + 3.2.A3 (`Version` struct with `Start` + `End`, SPEC §3.1.2 + §3.1.13 godoc) + 3.2.A4 (`OpenVersionEnd` constant) + 3.2.A5 (SPEC §3.1.13 forward-only cite required in godoc) + 3.2.A6 (table-driven tests) |

**Drop-end sentinels** (per SKETCH §8) are pulled out of droplet acceptance and placed in the Notes section as Phase 6 / Phase 7 orchestrator-level checks. PLAN.md lines 116-122 list them: §8.1 module isolation, §8.2 tree shape, §8.4 v2-grep + allow-list, §8.7 no raw `go`, §8.9 goreleaser sentinel. This is correct cascade discipline: per-droplet acceptance is mechanically verifiable from that droplet's own paths; drop-end sentinels span the whole drop and live at the orchestrator level.

**Conclusion:** every SKETCH §1 goal bullet has at least one droplet acceptance bullet that discharges it. No goal slips through.

---

## Acceptance Bullet QA-Verifiability Audit

For each acceptance bullet, the concrete mechanical check a build-QA-falsification agent runs to confirm or refute.

### Droplet 3.1 — module bootstrap

| Bullet | Mechanical verification | Verdict |
|---|---|---|
| 3.1.A1 | Read `next/go.mod`; `awk '/^module/{print $2}'` returns `github.com/evanmschultz/hylla-next`; `awk '/^go /{print $2}'` returns `1.26` or later semver. | mechanically verifiable |
| 3.1.A2 | From `next/`, run `mage -l`; parse output; assert the exported target set equals `{Build, Check, CheckPkg, Fix}` exactly (case-insensitive matching at minimum; mage exports first-letter-uppercase targets via the Go-func-name convention). | mechanically verifiable |
| 3.1.A3 | From `next/`, run `mage build`; locate produced binary; invoke binary with `--help`; assert stdout contains literal `hylla CLI` (whitespace-trimmed substring match per SKETCH §8.5 sentinel) and exit code is 0. Optionally also assert invocation with `-h` produces same output. | mechanically verifiable |
| 3.1.A4 | From `next/`, run `mage check`; assert exit code 0. Assert `go vet` (called inside `mage check`) reports no findings. With zero `*_test.go` files in scope, the coverage gate is a no-op per SKETCH §9.5 — verifiable by reading the magefile's coverage helper to confirm it skips testless packages. | mechanically verifiable |
| 3.1.A5 | From `next/`, run `mage` (no args); assert it produces the same exit code and output as `mage check`. Inspect `magefile.go` to verify the `// mage:default` annotation (or `var Default = Check` assignment) is present. | mechanically verifiable |
| 3.1.A6 | After droplet 3.1 commit, run `git diff --name-only HEAD~1..HEAD -- next/`; assert the changed set equals `{next/go.mod, next/magefile.go, next/cmd/hylla/main.go}` exactly. Specifically assert `next/internal/storage/` is absent (covered by SKETCH §8.2 drop-end sentinel as well). | mechanically verifiable |

### Droplet 3.2 — `ArtifactRef` + `Version` window

| Bullet | Mechanical verification | Verdict |
|---|---|---|
| 3.2.A1 | Read `next/internal/core/artifact_ref.go`; parse via `gopls` or `go/ast` (build-QA's `LSP` tool); assert exported type `ArtifactRef` is a struct with exactly two exported fields named `ArtifactID` (string) and `Branch` (string), zero embedded fields, zero other fields. Assert godoc on the type contains the string `SPEC §3.1.1`. | mechanically verifiable |
| 3.2.A2 | Locate method `func (r ArtifactRef) String() string` via `LSP` or AST parse; inspect body (or run the produced binary's test) to assert: input `{ArtifactID: "x", Branch: ""}` returns `"x"`, input `{ArtifactID: "x", Branch: "y"}` returns `"x@y"`. Test file 3.2.A6 will exercise this directly. Godoc on `String()` must mention the empty-branch elision; check by `grep -E "empty.*[Bb]ranch" next/internal/core/artifact_ref.go`. | mechanically verifiable |
| 3.2.A3 | Inspect the package's exported types; assert `Version` exists as a separate top-level struct (not an anonymous field on `ArtifactRef`, not a field of `ArtifactRef`); assert it has exactly two exported fields `Start int64` and `End int64`. Assert `ArtifactRef`'s field list does NOT contain `Start`, `End`, `VersionStart`, `VersionEnd`, or `Version`. Assert godoc on `Version` cites both `SPEC §3.1.2` and `SPEC §3.1.13` (latter discharged by 3.2.A5 sentinel). | mechanically verifiable |
| 3.2.A4 | Inspect exported declarations; assert `OpenVersionEnd` is a top-level exported untyped or `int64` constant equal to `int64(^uint64(0) >> 1)` (or any expression evaluating to `math.MaxInt64`). Test 3.2.A6 asserts the runtime value equals `math.MaxInt64`. | mechanically verifiable |
| 3.2.A5 | Run `grep -E "SPEC §3\.1\.13" next/internal/core/artifact_ref.go`; assert ≥1 match. (This is the SKETCH §8.8 sentinel — mechanical and binary.) | mechanically verifiable |
| 3.2.A6 | Inspect `next/internal/core/artifact_ref_test.go`; assert file contains at least one `func TestX(t *testing.T)` declaration per CLAUDE.md §"No placeholder test files." Assert the test cases declared in the bullet (empty-branch, populated-branch, empty-ArtifactID-builder-pick, `OpenVersionEnd == math.MaxInt64`, `Version` zero-value + populated) all have at least one table row or test function each. Run `mage checkPkg internal/core`; coverage on `internal/core` ≥ 70%. **One ambiguity (see F1 below):** "builder picks" between two empty-ArtifactID behaviors and "builder picks" between adding `Open()` / `Contains(int64)` helper methods or not — both shift the verification onto build-QA's reading of the builder's recorded choice. Verifiable, but the falsification agent must check the builder's recorded choice in `BUILDER_WORKLOG.md` + godoc rather than against a fixed expectation. | mechanically verifiable with the caveat in F1 |
| 3.2.A7 | From `next/`, run `mage checkPkg internal/core`; assert exit code 0; parse coverage output; assert per-package coverage on `github.com/evanmschultz/hylla-next/internal/core` ≥ 70%. Assert `go vet` (inside) reports no findings. | mechanically verifiable |

**Conclusion:** every acceptance bullet is mechanically verifiable from committed source files plus mage output, with one minor caveat on 3.2.A6 (planner-deferred builder choice — see F1). No bullet requires subjective judgment.

---

## Citation Audit

For each PLAN.md cite, the resolution result and the quoted source text confirming the cite.

### SPEC.md cites

- **SPEC §3.1.1** (cited in 3.2.A1, 3.2.A3 rationale, Notes line 98). `SPEC.md:198`: *"§3.1.1 `ArtifactRef = (artifact_id, branch)` as the foundation key. Every artifact identified by (id, branch). The `(artifact_id, branch, version_start, version_end)` shape is the load-bearing index for time-travel + multi-branch + cross-snapshot queries."* → **resolves**. PLAN's framing — `ArtifactRef` is two-field, the four-field shape is the schema INDEX — is exact.
- **SPEC §3.1.2** (cited in 3.2.A3 godoc requirement). `SPEC.md:199`: *"§3.1.2 `version_start` / `version_end` time-travel schema. Reads default to 'current' (`version_end IS NULL`); explicit `as_of_version` queries see prior rows. Schema invariant."* → **resolves**. PLAN cites it as the time-travel axis grounding `Version.Start / End`.
- **SPEC §3.1.13** (cited in 3.2.A3 godoc requirement + 3.2.A5 grep sentinel). `SPEC.md:210`: *"§3.1.13 Forward-only ingest semantics. Per dev direction 2026-05-09: an `(artifact_ref, branch)` snapshot moves FORWARD only — once a commit is ingested, you cannot ingest an EARLIER commit. See §3.7; roadmap-deferred re-ingest of older states per §11."* → **resolves**. PLAN requires the godoc to literally contain `SPEC §3.1.13` — the forward-only invariant is on record in the contract surface.
- **SPEC §1.2.1** (cited in 3.2.A7 coverage floor). `SPEC.md:30`: *"§1.2.1 Coverage: 70% per-package floor; 90% target for service packages."* → **resolves**. PLAN cites the 70% hard floor; the 90% target is explicitly named in PLAN as an aspiration (line 86), not a gate.
- **SPEC §3.1.5** (cited in Notes line 106 as `EnrichmentMode` deferral source). `SPEC.md:202`: *"§3.1.5 The `EnrichmentMode` axis (`structural_only` / `embeddings_only` / `full_enrichment`) per `internal/core/ingest_modes.go`."* → **resolves**.

### SKETCH cites

- **SKETCH §5.1 R3 pre-lock** (Notes line 98, 3.2.A1 + 3.2.A3 rationale). SKETCH lines 112-114: *"**Pre-emptive shape lock (R3 per sketch-QA proof F16 / falsification C16):** the planner picks `Version` as a separate struct (above), NOT bare `VersionStart` / `VersionEnd` fields on `ArtifactRef`. Rationale: SPEC §3.1.1 frames `ArtifactRef = (artifact_id, branch)` as the **two-field foundation key**..."* → **resolves**. PLAN faithfully transcribes the lock: 3.2.A3 line 77 says "declared as a SEPARATE struct (NOT bare fields on `ArtifactRef`)."
- **SKETCH §9.2 R3 tightened wording** (Notes line 97-98 reference). SKETCH §9.2 line 187: *"**§9.2 Version-window axis** — REVERTED R2 + SHAPE-LOCKED R3: `version_start / version_end` axis per SPEC §3.1.2 **schema invariant**. ... **R3 shape lock per §5.1 pre-emption (F16 / C16):** `Version` is a SEPARATE struct, NOT bare `VersionStart` / `VersionEnd` fields on `ArtifactRef` — adding fields to `ArtifactRef` would reshape SPEC §3.1.1's `(artifact_id, branch)` two-field foundation key."* → **resolves**. PLAN's Notes line 98 transcribes the lock verbatim.
- **SKETCH §9.4 R2 help stub literal** (3.1.A3, Notes line 100). SKETCH §9.4 line 189: *"RE-LOCKED R2: `\"hylla CLI\"` bare identifier."* → **resolves**.
- **SKETCH §6** (3.1.A2 four-target list). SKETCH lines 131-134: lists `build`, `check`, `checkPkg`, `fix` — four targets exactly. PLAN's 3.1.A2 line 54 says "exactly four exported mage targets: `Build`, `Check`, `CheckPkg`, `Fix`." → **resolves**. Capitalization differs (SKETCH uses lowercase prose; PLAN uses Go-exported titlecase). This is a notation choice not a semantic mismatch — mage exports Go function names, which conventionally start with uppercase. Acceptable.
- **SKETCH §9.5 coverage carve-out** (3.1.A4 + 3.2.A7 + Notes line 101). SKETCH §9.5 line 190: *"≥70% per-package on every package that has at least one `*_test.go` file; testless packages skipped from the gate (Go's standard granularity, not per-file). DROP_3 enforces against `internal/core` only."* → **resolves**.
- **SKETCH §9.9 no placeholder test files** (3.2.A6 + Notes line 102). SKETCH §9.9 line 194: *"a `*_test.go` file must contain at least one `TestX` function. Empty / skeleton test files are banned."* → **resolves**.
- **SKETCH §8.5 / §8.6 / §8.8 sentinels** (referenced in 3.1.A3, 3.2.A5, 3.2.A7). SKETCH §8 lines 176-181 verify each sentinel command. → **resolves**.
- **SKETCH §9.1 module-path lock** (3.1.A1). SKETCH §9.1 line 186: *"LOCKED R1, unchanged: `github.com/evanmschultz/hylla-next`."* → **resolves**.
- **SKETCH §9.3 empty-branch lock** (3.2.A2). SKETCH §9.3 line 188: *"LOCKED R1, unchanged: omit `@branch` entirely."* → **resolves**.
- **SKETCH §10 attack vectors prior reference** (Notes line 100 "the rejected draft 1 positioning string was a falsification C6 attack"). SKETCH_QA_FALSIFICATION_R2.md C6 verification trace (line 142) confirms the C6 attack on positioning. → **resolves**.

### CLAUDE.md cites

- **CLAUDE.md § "Tech Stack" → "Go 1.26+"** (3.1.A1 toolchain version). Worktree-root `CLAUDE.md:149`: *"**Go 1.26+**"* → **resolves**.
- **CLAUDE.md § "Go Development Rules — Tests" → "No placeholder test files"** (3.2.A6, Notes line 102, future-drop deferrals line 112). Worktree-root `CLAUDE.md:203`: *"**No placeholder test files.** A `*_test.go` file must contain at least one `TestX` function. Empty / skeleton test files game the coverage gate..."* → **resolves**.
- **CLAUDE.md § "Go Development Rules — Tests" → "CLI-subcommand test gate"** (Notes line 112). Worktree-root `CLAUDE.md:204`: *"**CLI-subcommand test gate (polyglot-foundation branch).** When a future drop adds a real CLI subcommand to `next/cmd/hylla/` (anything beyond the help stub from DROP_3), it MUST add a co-located `*_test.go` for that subcommand."* → **resolves**.
- **CLAUDE.md § "Build Verification"** (3.2 verification section line 88). Worktree-root `CLAUDE.md:159`: *"Per-droplet verification (during build-QA, Phase 5 of WORKFLOW.md): builder runs `mage checkPkg <pkg>` for the touched Go package."* → **resolves**.

**Conclusion:** all 18 cites resolve verbatim against the named source files. No mis-cites, no phantom anchors.

---

## Scope-Exclusion Audit

Walk SKETCH §2's 11 exclusion bullets and check none appear in PLAN.md's 3.1 / 3.2 paths or acceptance.

| § | Excluded item | PLAN.md 3.1 paths/accept | PLAN.md 3.2 paths/accept | Verdict |
|---|---|---|---|---|
| §2.1 | `StoragePort` | absent | absent | clean |
| §2.2 | `Logger` | absent | absent | clean |
| §2.3 | DGraph adapter | absent | absent | clean |
| §2.4 | Ingest pipeline, parser, LSP, enrichment, embeddings, git-diff | absent | absent | clean |
| §2.5 | MCP server, CLI subcommands beyond help stub, TUI | absent (only the `--help` / `-h` stub per 3.1.A3) | absent | clean |
| §2.6 | Tree-sitter | absent | absent | clean |
| §2.7 | Magefile targets beyond `build` / `check` / `checkPkg` / `fix` | 3.1.A2 explicitly forbids `dev`, `inspect`, `install`, `integration`, `bootstrap`, `ui:*`, `dgraph:*` | absent | clean — exclusion is *enforced* by 3.1.A2 |
| §2.8 | `Config` / `GraphConfig` | absent | absent | clean |
| §2.9 | `ArtifactUpdatePolicy*` | absent | absent | clean |
| §2.10 | Release-tooling cutover (`.goreleaser.yml` repoint) | absent | absent | clean — drop-end sentinel SKETCH §8.9 (cited in PLAN.md line 122) enforces this at Phase 6/7 |
| §2.11 | `EnrichmentMode` | absent (no `enrichment_*.go` paths) | absent | clean — Notes line 106 explicitly defers it |

**Internal-storage cross-check.** PLAN.md `Paths (expected)` header (line 5) lists only `next/go.mod`, `next/cmd/hylla/`, `next/internal/core/`, `next/magefile.go` — no `next/internal/storage/`. 3.1.A6 explicitly states "`internal/storage/` is NOT created." This closes R1 F6's leak.

**Conclusion:** every SKETCH §2 exclusion is honored. The PLAN.md scope is tight against the SKETCH boundary.

---

## Chain + Blockers Audit

### `_BLOCKERS.toml` schema match

WORKFLOW.md § "`_BLOCKERS.toml` — Sibling Blocker Ledger" lines 69-78 give the canonical schema:

```toml
# _BLOCKERS.toml — workflow/drops/DROP_N_<NAME>/
# Immediate-children sibling blocker ledger.
# Mirrors inline `Blocked by:` bullets in PLAN.md; PLAN.md is truth.

[[blockers]]
node = "1.3"
blocked_by = ["1.1", "1.2"]
reason = "file foo.go written by 1.1, test harness set up by 1.2"
```

Inspection of the drop's `_BLOCKERS.toml` (lines 1-14):

- Header comments match the canonical template (`# _BLOCKERS.toml — workflow/drops/DROP_3_REBUILD_SCAFFOLD/`, `# Immediate-children sibling blocker ledger.`, `# Mirrors inline 'Blocked by:' bullets in PLAN.md; PLAN.md is truth.`) — **schema-match**.
- `[[blockers]]` array-of-tables form used — **schema-match**.
- Each entry has the three required fields (`node`, `blocked_by`, `reason`) and only those — **schema-match**.
- `node` values are strings (`"3.1"`, `"3.2"`) — **schema-match**.
- `blocked_by` values are lists of strings (`[]` for 3.1, `["3.1"]` for 3.2) — **schema-match**.

### Inline-bullet ↔ TOML synchronization

PLAN.md droplet rows:
- Droplet 3.1 line 64: `**Blocked by:** —` (no blocker) ↔ `_BLOCKERS.toml` `node = "3.1"` with `blocked_by = []`. **Matches.**
- Droplet 3.2 line 90: `**Blocked by:** 3.1` ↔ `_BLOCKERS.toml` `node = "3.2"` with `blocked_by = ["3.1"]`. **Matches.**

WORKFLOW.md `_BLOCKERS.toml` rule (line 80) says: *"if the two disagree, `PLAN.md` is truth and `_BLOCKERS.toml` is stale (regenerate from `PLAN.md`)."* No drift here — they agree.

### Chain rationale soundness — topological vs package-share

WORKFLOW.md Phase 1 step 5 (line 153): *"Droplets sharing a package MUST have explicit `blocked_by` between them."* CLAUDE.md line 27 frames the rule as *"droplets share a Go *package*."*

PLAN.md line 40 frames the 3.1 → 3.2 chain explicitly: *"Topological dep: 3.2 cannot run `mage checkPkg internal/core` until 3.1's `go.mod` + `magefile.go` exist (SKETCH §7 framing). Packages are disjoint (different package paths inside one module) so the chain is topological, not package-share serialization."*

Verification of "packages are disjoint":
- Droplet 3.1 Packages (line 50-51): `github.com/evanmschultz/hylla-next` (module root) + `github.com/evanmschultz/hylla-next/cmd/hylla` (`package main` binary).
- Droplet 3.2 Packages (line 73): `github.com/evanmschultz/hylla-next/internal/core`.

`cmd/hylla` (`package main`) and `internal/core` (`package core`) are different Go packages. The "share one compile" package-serialization rule does NOT fire. The reason 3.2 is blocked by 3.1 is genuinely topological: `mage checkPkg internal/core` needs the magefile to exist AND `go build internal/core/...` needs `go.mod` to exist to resolve the module path. PLAN.md's framing is sound.

`_BLOCKERS.toml` line 13 echoes the same framing: *"topological dep — 3.2 writes next/internal/core/{artifact_ref.go,artifact_ref_test.go} and verifies via `mage checkPkg internal/core`, which requires 3.1's go.mod + magefile.go to exist; packages are disjoint (cmd/hylla vs internal/core) so this is topological, not package-share serialization."* This explicitly closes R2-falsification C19 (the prose was previously framed as a "package-share by analogy" stretch in SKETCH §7 prelude).

### Cycle / DAG check

The blocked_by graph is `3.1 ← 3.2` with `3.1` having no incoming edges. Trivially acyclic. Single-source DAG.

**Conclusion:** `_BLOCKERS.toml` matches WORKFLOW.md schema, mirrors PLAN.md inline bullets exactly, and the chain rationale correctly frames topological-not-package-share serialization. No cycles, no drift.

---

## Internal Consistency Audit

Pulled out as a standalone section because several SKETCH-level invariants need double-checking against PLAN.md:

### Four-target invariant (SKETCH §6 R2)

SKETCH §6 (lines 129-134) declares exactly four magefile targets: `build`, `check`, `checkPkg`, `fix`. PLAN.md 3.1.A2 (line 54) requires exactly four exported targets — `Build`, `Check`, `CheckPkg`, `Fix`. **Match.** Drop-end sentinel SKETCH §8.3 ("`mage -l` returns exactly four targets") cited in 3.1.A2 — internally consistent across the three references.

### Four-Go-file invariant (SKETCH §4 R3)

SKETCH §4 (line 71): *"Files: 3 production `.go` + 1 test `.go` + `go.mod` + `magefile.go`. (The earlier draft prose said '4 production + 1 test' — `go.mod` is not a Go source file; per §8.2 sentinel the count is 'exactly 4 `.go` files.')"* — this is the R3-polished prose that closes R2-proof F17.

The four `.go` files: `magefile.go`, `cmd/hylla/main.go`, `internal/core/artifact_ref.go`, `internal/core/artifact_ref_test.go`. Droplet 3.1 ships three of them (`magefile.go` + `cmd/hylla/main.go` + `go.mod`); droplet 3.2 ships two of them (`artifact_ref.go` + `artifact_ref_test.go`). Total `.go` files written across the drop: 4 (counting `magefile.go` from 3.1 plus the three from `main.go`, `artifact_ref.go`, `artifact_ref_test.go`). `magefile.go` IS counted as a Go file by `find ... -name '*.go'` (its `//go:build mage` tag is a build constraint, not a file-extension rename).

PLAN.md drop-end sentinel reference (line 119): *"`find next/ -type f -name '*.go'` returns exactly 4 `.go` files (`magefile.go`, `cmd/hylla/main.go`, `internal/core/artifact_ref.go`, `internal/core/artifact_ref_test.go`). `go.mod` is not counted (not a `.go` file)."* → **internally consistent with SKETCH §4 / §8.2**.

### SKETCH §5.1 R3 pre-lock landed in 3.2.A3

SKETCH §5.1 R3 (lines 112-114) declares the pre-lock: `Version` MUST be a separate struct. SKETCH §9.2 (line 187) reinforces with `R3 shape lock per §5.1 pre-emption (F16 / C16)`. The planner-picks-shape framing from R2 (`§9.2 ... struct OR bare fields — planner picks`) was tightened to a hard SHAPE-LOCK in R3.

PLAN.md 3.2.A3 (line 77): *"Exported `Version` struct in `package core` declared as a SEPARATE struct (NOT bare fields on `ArtifactRef`), with exported fields `Start int64` and `End int64`. ... (Per SKETCH §5.1 R3 pre-emptive shape lock + §9.2 R2 axis-name lock; rationale: adding two more fields directly to `ArtifactRef` would reshape the (id, branch) two-field foundation key from SPEC §3.1.1.)"* → **R3 lock fully transcribed; no remaining planner-picks-shape ambiguity**.

PLAN.md Notes line 98: *"**`Version` shape** — separate struct (NOT bare `VersionStart` / `VersionEnd` fields on `ArtifactRef`). Locked by SKETCH §5.1 R3 to honor SPEC §3.1.1's two-field foundation key. Builder does NOT re-decide."* → Notes section reinforces the lock and explicitly disclaims builder-side discretion.

**Conclusion:** the R3 pre-lock is landed. The R2-proof F16 / R2-falsification C16 ambiguity is fully closed. The builder does not get to pick the bare-fields option.

---

## Finding F1 — `pass-with-notes`: 3.2.A6 carries two "builder picks" sub-decisions; each is recorded in `BUILDER_WORKLOG.md` + godoc, which makes verification process-dependent rather than mechanical-against-fixed-expectation

**Subject** (PLAN.md 3.2.A6 lines 80-85):

> "Table-driven test file `artifact_ref_test.go` in `package core` (or `package core_test`; builder picks per Go test-package convention) with at least one `TestX` function ... `ArtifactRef.String()` empty-`ArtifactID` behavior — builder picks: (a) returns `""` / `"@<Branch>"`, OR (b) panics / returns a sentinel. The choice is recorded in godoc on `String()`. ... `Version` zero-value behavior and at least one populated `Version` case (the builder picks whether to add a `Contains(int64)` or `Open()` helper method; if added, it gets table-driven coverage; if not added, the bare struct is exercised by literal-value assertions only — SKETCH §5.1's `Open()` / `Contains(int64)` are SUGGESTIONS, not required)."

Three "builder picks" inside one acceptance bullet:

1. `package core` vs `package core_test` for the test file.
2. Empty-`ArtifactID` behavior: returns `""` / `"@<Branch>"` OR panics / sentinel.
3. Whether to add `Open()` / `Contains(int64)` helper methods.

**Why this is `pass-with-notes` and not `fail`:**

- The pick set for each is bounded and the verification path is well-defined: build-QA reads `BUILDER_WORKLOG.md` (and the godoc on `String()`) to see which choice the builder made, then checks the tests cover that specific choice's behavior. This is mechanical, just one layer of indirection.
- All three picks are well-grounded in Go convention or SKETCH precedent:
  - The `core` vs `core_test` test-package choice is a standard Go decision driven by whether the tests need access to unexported package state.
  - The empty-`ArtifactID` behavior is named in SKETCH §5.1 line 120 (R3 polished): *"empty ArtifactID — planner declares whether this is a valid input (returns `\"\"`) or an invariant violation (panics / returns sentinel). Document the choice."* The PLAN.md acceptance defers the declaration to the builder (one level down from "planner"); this is consistent with R2-proof F9's `acceptable defer` verdict.
  - The `Open()` / `Contains(int64)` helper methods are explicitly SUGGESTIONS in SKETCH §5.1 + R2-proof's review.
- A `fail` verdict would require the bullet to ALSO fail on subjective judgment — e.g. "godoc is sufficient." 3.2.A6 instead pins each choice to a binary observable (file inspection of the test file's package clause / godoc literal / tests-cover-choice-X), so build-QA can mechanically verify "the builder picked X and the test covers X."

**Recommendation (non-blocking):** add to PLAN.md 3.2.A6 a one-sentence clarification that build-QA falsification asserts (a) the builder's recorded choice in `BUILDER_WORKLOG.md` is one of the enumerated options, (b) the test file's table covers the chosen branch. That tightens the verification spec without removing the builder's room to pick.

**Verdict: pass-with-notes.** The bullet is acceptable as-is; the recommendation is a sharpening, not a gate.

---

## Finding F2 — `pass`: PLAN.md correctly distinguishes per-droplet `mage checkPkg internal/core` from drop-end `mage check`, but the prose could be sharpened slightly

**Subject** (PLAN.md 3.2 Verification section lines 87-89):

> "- `mage checkPkg internal/core` from `next/` (per CLAUDE.md § "Build Verification" — per-droplet verification uses `mage checkPkg <pkg>`)
> - `mage check` from `next/` (drop-end full verification per WORKFLOW.md Phase 6 — applied at drop close, not per droplet)"

The two-line split correctly applies the per-droplet vs drop-end gates per WORKFLOW.md Phase 5 / Phase 6. `mage checkPkg internal/core` is the per-droplet gate; `mage check` is the drop-end gate. This is right.

3.1's Verification section (lines 60-63) lists `mage check` (line 63) under per-droplet verification. Is this an inconsistency? Inspection: 3.1 ships zero test files, so the coverage gate is a no-op (per 3.1.A4) — `mage check` from `next/` for droplet 3.1 IS effectively `mage checkPkg <all-packages-3.1-touched>` for testless packages. The droplet does not have an `internal/core` to `checkPkg`, so running the broader `mage check` is the equivalent. Not an inconsistency, just a notation choice.

**Verdict: pass.** No edit required. Mentioning it here so the build-QA agents understand why 3.1's verification list is `mage check` and 3.2's is `mage checkPkg internal/core` + drop-end `mage check`.

---

## Finding F3 — `pass`: PLAN.md's "Drop-end sentinels" Notes subsection (lines 114-122) correctly pulls drop-end checks out of droplet acceptance

This is a structural observation rather than a finding. SKETCH §8 lists nine sentinels — five (§8.1, §8.2, §8.4, §8.7, §8.9) are genuinely drop-end (they scan the entire `next/` tree, the worktree root, or repo-wide history; they cannot be discharged by one droplet's acceptance because each droplet ships only its own files); four (§8.3, §8.5, §8.6, §8.8) are droplet-local (they can be discharged by inspecting the droplet's own files post-write). PLAN.md correctly:

- Folds §8.3 (mage -l target count) into 3.1.A2 — droplet-local.
- Folds §8.5 (help-stub literal) into 3.1.A3 — droplet-local.
- Folds §8.6 (coverage floor on tests-having packages) into 3.2.A7 — droplet-local.
- Folds §8.8 (SPEC §3.1.13 grep) into 3.2.A5 — droplet-local.
- Lists §8.1 / §8.2 / §8.4 / §8.7 / §8.9 as drop-end Notes (lines 118-122) — orchestrator-level Phase 6 / Phase 7 checks.

**Verdict: pass.** Drop-end vs per-droplet sentinel split is sound. Build-QA agents and the orchestrator both have clear surfaces to verify.

---

## Verdict

**`pass`** — every SKETCH §1 goal bullet is discharged by at least one acceptance bullet; every acceptance bullet is mechanically verifiable (with one minor `pass-with-notes` caveat on 3.2.A6's builder-picks); every SPEC / SKETCH / CLAUDE.md cite resolves verbatim against the named source files; no SKETCH §2 exclusion is smuggled into 3.1 / 3.2 scope; `_BLOCKERS.toml` matches WORKFLOW.md's canonical schema and mirrors PLAN.md's inline `Blocked by:` bullets exactly; the chain rationale correctly frames 3.1 → 3.2 as topological-not-package-share (different packages, but 3.2's `mage checkPkg internal/core` requires 3.1's `go.mod` + `magefile.go`); SKETCH §6's four-target invariant is honored in 3.1.A2 (and 3.1.A2's prohibition list explicitly forbids the §2.7-deferred targets); SKETCH §4 R3 four-`.go`-file invariant is consistent across SKETCH §8.2 sentinel and PLAN.md line 119; SKETCH §5.1 R3 pre-lock + §9.2 R3 SHAPE-LOCK are fully transcribed in 3.2.A3 + Notes line 98 — no remaining "planner picks shape" ambiguity from R2.

The three findings (F1 / F2 / F3) are all non-blocking notes; none warrant a `fail` or a planner re-spawn round.

**Recommendation to orchestrator:** advance to Phase 3 discussion. Dev approval can be sought on the F1 sharpening recommendation, but it is not a gate. Pair this verdict with the falsification-QA Round 1 output before deciding whether to loop back to the planner or move directly into Phase 4 (build).
