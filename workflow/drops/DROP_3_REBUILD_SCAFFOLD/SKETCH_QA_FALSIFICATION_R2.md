# DROP_3 — Sketch QA Falsification (Round 2)

**Reviewer:** sketch-QA falsification subagent (R2 cold read against R2 SKETCH draft)
**Sketch under attack:** `workflow/drops/DROP_3_REBUILD_SCAFFOLD/SKETCH.md` (draft 2, "R2 reconciliation 2026-05-12", 215 lines)
**Authored:** 2026-05-11 (sketch-QA round 2)
**Sources cross-checked:** R2 SKETCH.md, `SKETCH_QA_FALSIFICATION.md` (R1, 329 lines), `SKETCH_QA_PROOF.md` (R1, 265 lines), drop dir `PLAN.md` (45 lines, R2-edited), worktree-root `SPEC.md` §3.1.1/§3.1.2/§3.7, `CLAUDE.md` (worktree root, 294 lines), `.goreleaser.yml` (22 lines), `.golangci.yml` (18 lines), `git log` on `polyglot-foundation` showing 3 DROP_3 commits (f4f4389 sketch-stamp, e739c50 R1 lock, 3d43bec R2), `48b943a` as the branch-scaffold pre-DROP_3 baseline.

This file is the R2 falsification verdict. R1's verdict was `pass-with-mitigations` with 10 counterexamples (C1-C10). R2 SKETCH addresses every R1 finding plus the proof-side blocking findings (F4 axis-name, F6 PLAN.md scope drift). This round asks two questions: (Pass A) did the R2 mitigations actually defeat each R1 counterexample, or did they move the problem somewhere else? (Pass B) did R2 introduce new attackable surface?

---

## Pass A — R1 Mitigation Verification

One row per R1 counterexample. Each row names the R2 SKETCH section claimed to mitigate, the verification trace, and a verdict — `defeated` / `partial` / `moved-elsewhere` / `untouched`.

### C1 — `snapshot_*` axis citation against SPEC §2.4 — verdict: `defeated`

**R2 mitigation surface:** SKETCH §5.1 godoc (lines 96-103), §9.2 LOCKED row (line 189), §1 goal bullet (line 18).

**Verification trace.** SKETCH §1 line 18: `"SPEC §3.1.1 \`ArtifactRef\` exists as a concrete Go type with its \`version_start\` / \`version_end\` schema invariant per SPEC §3.1.2."` — cites §3.1.2 directly, by name, schema-invariant framing. SKETCH §5.1 godoc on `Version` (lines 96-103): `"Version bounds an artifact row's validity window using the version_start / version_end axis per SPEC §3.1.2 schema invariant."` No `snapshot_*` token. No §2.4 citation. SKETCH §9.2 line 189: `"REVERTED R2: \`version_start / version_end\` axis per SPEC §3.1.2 schema invariant. The Round 1 lock on \`snapshot_*\` cited a 'SPEC §2.4 modern axis' that does not exist (§2.4 is about \`internal/ports/*\` interfaces)."` — explicitly retracts the bad cite.

`grep`-equivalent scan over R2 SKETCH: the strings `snapshot_start`, `snapshot_end`, `snapshot_*`, `SPEC §2.4 modern` no longer appear anywhere except in §9.2's apologia explaining the reversion. No orphan `snapshot_*` references survived the R2 edit.

**Verdict: `defeated`.** The mis-citation and inverted-axis framing are removed; SPEC §3.1.2 is the only axis cited; the §9.2 row explicitly records the reversion. No residual surface.

### C2 — Forward-only-ingest reframed as a write constraint not a read constraint — verdict: `defeated`

**R2 mitigation surface:** SKETCH §5.1 godoc (lines 96-103).

**Verification trace.** R1's attack-line `"the rebuild never reads pre-snapshot_* data"` is removed entirely. R2 godoc reads: `"Forward-only ingest per SPEC §3.1.13 means the rebuild only writes monotonically-increasing Start values per (ArtifactID, Branch); time-travel reads (as_of_version) are retained per §3.1.2 + §3.7."` That sentence explicitly names *writes* as monotone, *reads* as retained — exact reversal of the R1 misframing. The `as_of_version` token + `§3.7` cite both appear, matching SPEC line 276.

**Verdict: `defeated`.** Forward-only is now correctly framed as a write constraint; time-travel reads are explicitly retained. No residual surface.

### C3 — `EnrichmentMode` YAGNI — verdict: `defeated`

**R2 mitigation surface:** SKETCH §2.11 (line 38), §9.6 (line 193), §5.2 (line 127 — `"(removed in R2 — \`EnrichmentMode\` deferred per §2.11)"`), §7 (two droplets only, no 3.3), §1 R2-deferral paragraph (line 22).

**Verification trace.** SKETCH §7 lists `§7.1 Droplet 3.1` + `§7.2 Droplet 3.2` only — no `§7.3`. SKETCH §5.2 line 127 is a removal stub. SKETCH §2.11 line 38 names the deferral. SKETCH §9.6 line 193 binds it as a LOCKED decision. SKETCH §1's goal bullet list (lines 13-18) has no `EnrichmentMode` mention; the R2-deferral paragraph (line 22) calls out the removal explicitly.

**Indirect-leak check.** R1 asked: "does §1 'After DROP_3' still mention it indirectly?" — answer: no. Lines 13-18 list three concrete deliverables (working go module, `mage check` green, `hylla` stub, `ArtifactRef` + version-window). Line 22 then explicitly names the deferral. The token `EnrichmentMode` appears in R2 only inside §1's deferral paragraph (line 22), §2.11 (line 38), §5.2's removal stub (line 127), and §9.6 (line 193) — all in retracting / deferring context, never as an active DROP_3 deliverable.

**Verdict: `defeated`.** Removed cleanly from all four surfaces (goal, scope, type list, droplet decomposition). The token only survives in negative / retracting context.

### C4 — `.goreleaser.yml` silent release-tooling coupling — verdict: `partial` (sentinel choice flawed, see C14)

**R2 mitigation surface:** SKETCH §2.10 (line 37), §8.9 (line 182), §9.7 (line 194).

**Verification trace.** SKETCH §2.10 is a new explicit boundary invariant: `"DROP_3 does NOT touch \`.goreleaser.yml\`. A future drop (release-flow cutover, scoped separately) repoints the goreleaser config to \`next/cmd/hylla\` once the rebuild has enough surface to release."` SKETCH §8.9 line 182: `"Worktree-root \`.goreleaser.yml\` is unchanged from \`main\` at end of DROP_3. … Sentinel: \`git diff polyglot-foundation^ -- .goreleaser.yml\` shows no changes from the previous DROP_3 commit baseline."` SKETCH §9.7 binds the deferral as a LOCKED decision.

**Partial mitigation — what's defeated.** The deferral itself is explicit (§2.10) and locked (§9.7). The intent — DROP_3 must not touch release tooling — is unambiguous. The boundary invariant fires cleanly: any planner subagent reading SKETCH cannot accidentally generate a `repoint goreleaser` droplet.

**What's left over.** The §8.9 SENTINEL command is broken. `polyglot-foundation^` resolves to the first parent of HEAD-on-`polyglot-foundation`. Verified: `git log --oneline -20` shows HEAD = `3d43bec docs(drop-3): sketch r2 reconciliation`, `HEAD^` = `e739c50 docs(drop-3): lock sketch open questions per dev`. Both `HEAD` and `HEAD^` are themselves DROP_3 commits (the R2 sketch edit and the R1 lock edit). The pre-DROP_3 baseline is `48b943a chore(branch): scaffold polyglot-foundation rebuild root`. So `git diff polyglot-foundation^ -- .goreleaser.yml` compares two arbitrary DROP_3 commits — it does NOT compare current HEAD against the pre-DROP_3 baseline.

If a future DROP_3 commit accidentally touched `.goreleaser.yml` and a LATER DROP_3 commit reverted it, the sentinel would show "no changes" at close time even though the file was perturbed mid-drop. Worse: if `.goreleaser.yml` is touched in a single DROP_3 commit AND that commit is HEAD at close time, `polyglot-foundation^` is the commit-before, and the sentinel correctly fires red — but only for HEAD-touches, not for any-DROP_3-commit-touches.

The correct sentinel is `git diff 48b943a HEAD -- .goreleaser.yml` (or equivalently `git diff main HEAD -- .goreleaser.yml` if `main` tracks the pre-branch state on this worktree, but the safer literal is the commit hash). The `polyglot-foundation^` form is wrong on its face.

**Verified empirically:** `git diff 48b943a HEAD -- .goreleaser.yml` is empty. `.goreleaser.yml` is unchanged from the branch scaffold. So the *fact* the sentinel is meant to assert is currently true — but the sentinel itself wouldn't reliably catch a future violation given DROP_3's multi-commit shape.

**Verdict: `partial`.** Deferral intent is defeated cleanly; sentinel mechanism has a baseline-reference bug. This re-fires as new counterexample C11.

### C5 — Magefile coverage gate semantics ambiguity — verdict: `defeated` for documented edge cases, `partial` for one edge case (see C12)

**R2 mitigation surface:** SKETCH §6 (lines 134-136), §8.6 (line 179), §9.5 (line 192).

**Verification trace.** SKETCH §6 line 134: `"Coverage threshold (70% floor per SPEC §1.2.1) is applied **per-package, only to packages that have test files** — packages with zero \`*_test.go\` files are excluded from the gate (per §9.5 lock). This is Go's standard granularity; per-file thresholds are not enforced."` SKETCH §8.6 line 179: `"\`mage check\` from \`next/\` reports ≥ 70% coverage on every package that has at least one \`*_test.go\` file. Packages with zero test files are excluded from the gate (per §9.5)."` SKETCH §9.5 line 192: `"≥70% per-package on every package that has at least one \`*_test.go\` file; testless packages skipped from the gate (Go's standard granularity, not per-file)."` Three references; they all agree. The R1 contradiction between "enforced even though…" (old §6) and "testless skipped" (old §9.5) is gone — the new §6 wording mirrors §9.5.

The R1 per-file 90% gate that demanded bespoke parsing is dropped — §7.2 acceptance (line 167) now says `"\`mage checkPkg internal/core\` passes with package coverage ≥ 70% (90% target per SPEC §1.2.1)"`. Per-package, not per-file. Go's standard granularity.

**Edge case — package with `_test.go` files but zero test functions.** R1's attack list explicitly raised this. R2 spec says `"every package that has at least one *_test.go file"` (§8.6) — the gate fires on file-existence, not function-existence. So a package with `package_test.go` containing only a package clause + helper imports (no `TestX` / `BenchmarkX` / `ExampleX` functions) WOULD be subject to the gate. `go test` against zero-`TestX` files emits `[no tests to run]` and produces 0% coverage — which fails the 70% gate. This is a real but narrow trap that re-fires as C12.

**Verdict: `defeated`** for the R1-named ambiguity (the per-file / per-package conflict, the zero-test-package skip). **`partial`** for the test-file-without-test-function edge case — re-fires as C12.

### C6 — Help stub positioning leak — verdict: `partial` (still presupposes a CLI shape, see C13)

**R2 mitigation surface:** SKETCH §9.4 (line 191), §8.5 (line 178), §4 tree-block (line 63), §7.1 acceptance (line 153).

**Verification trace.** SKETCH §9.4 line 191: `"RE-LOCKED R2: \`'hylla CLI'\` bare identifier. Round 1's \`'hylla — graph-driven development primitives'\` previewed SPEC §1's mission line as positioning (falsification C6 attack). The bare identifier ships nothing beyond the binary name + the 'this is a CLI' disambiguation."` SKETCH §8.5 line 178: `"\`next/bin/hylla --help\` prints \`'hylla CLI'\` on stdout (locked per §9.4 R2) and exits 0. The bare identifier is checked literally; a positioning string like \`'hylla — graph-driven development primitives'\` (the rejected draft 1 stub) would fail this sentinel."` Three references; all agree.

**Partial — what's defeated.** The R1 mission-statement leak (`"graph-driven development primitives"`) is removed. Re-LOCK is explicit. The token `"hylla CLI"` is two literal words; it does not preview MCP surface, tool names, subcommand names, or design positioning.

**What's left over.** The string `"hylla CLI"` still *presupposes* a particular surface shape: that the binary IS a CLI (as opposed to a TUI, a daemon, an MCP server, a hybrid invocation pattern). R1's exact framing called this out — "the help stub must not preview surface." Per SPEC §3.1.8 the rebuild exposes CLI / TUI / MCP as three coequal surfaces. A stub `--help` text saying `"hylla CLI"` quietly elects "CLI" as the canonical name when the binary may eventually be `hylla mcp serve` / `hylla tui` / `hylla ingest <args>` — the binary IS a CLI in the sense that command-line invocation is the entry point, but the help text is the first place users see the rebuild's interface positioning.

The fix is small: `"hylla (rebuild scaffolding — pre-MVP)"` or `"hylla (no commands yet)"` — strings that say "this binary is in motion" without electing any surface shape. R1 even proposed both. Re-fires as C13.

**Counter-argument the SKETCH could make.** The binary is invoked as `hylla --help` from a shell. That is, by definition, the CLI surface — even if the binary later spawns a TUI or MCP server, the entry point is the CLI. The string `"hylla CLI"` is descriptive, not prescriptive. Accepting this is reasonable; it's a much weaker leak than R1's positioning string. The verdict is `partial` rather than `untouched` because the size of the residual leak is small and the dev may explicit-accept it.

**Verdict: `partial`** — the load-bearing positioning leak (the mission-statement string) is defeated; the residual is a narrow surface-shape presupposition. Re-fires as C13.

### C7 — 3.2 → 3.3 over-serialization — verdict: `defeated`

**R2 mitigation surface:** SKETCH §7 (line 144) + §7.2 `Blocked by: 3.1` (line 168).

**Verification trace.** SKETCH §7 lists exactly two droplets (3.1 and 3.2) with `3.1 → 3.2` chain. With droplet 3.3 removed (per C3 mitigation), there is no 3.2 → 3.3 over-serialization to worry about. Droplet 3.2 is now `Blocked by: 3.1` (line 168), and §7 prelude (line 144) names the rationale: `"Same Go module — serialized per project CLAUDE.md 'Package-share serialization' rule … the bootstrap droplet writes only \`module-root\` and \`cmd/hylla\`, droplet 3.2 writes \`internal/core\` — different packages, but the magefile + go.mod themselves are shared infrastructure that 3.2 imports, so serialization still applies)."` 

**Does the new rationale hold?** Yes — 3.2 cannot run `mage checkPkg internal/core` without `next/go.mod` and `next/magefile.go` existing, because mage needs the module rooted to even discover the package. The prompt explicitly asks me to verify this; it holds. The rationale stretches the literal CLAUDE.md "Package-share serialization" rule (which is about same-package compile contention) to cover "shared infrastructure dependency" — that's slightly different, but the conclusion (mandatory `blocked_by`) is correct, just for the right reason (the import-graph dependency from `internal/core` on the module's existence) rather than the literal "same package" reason. SKETCH §7's prose acknowledges this: `"different packages, but the magefile + go.mod themselves are shared infrastructure that 3.2 imports."` — i.e. SKETCH itself flags that the rule application is by analogy.

**Verdict: `defeated`.** Two droplets, blocked_by chain is mandatory because of the module-bootstrap dependency, prose is honest about the reasoning. No residual surface.

### C8 — `v2` allow-list mechanism — verdict: `partial` (allow-list file unspecified, see C15)

**R2 mitigation surface:** SKETCH §8.4 (line 177).

**Verification trace.** SKETCH §8.4 line 177: `"**Allow-list mechanism:** third-party version refs (e.g. \`GoReleaser v2\`, \`golangci-lint v2\`, \`Dgraph v25\`, \`Bubble Tea v2.x\`) are pre-known and allow-listed in a small \`.sketch-audit-allow.txt\` file at drop dir root (one literal substring per line). The grep filters out any line containing an allow-list substring before counting matches."`

**Partial — what's defeated.** R1's attack was that no allow-list mechanism was specified at all. R2 names a file (`.sketch-audit-allow.txt`), names a location (drop dir root), names a format (one literal substring per line), names a filter algorithm (grep -v matched substrings). The mechanism is now concrete enough for a builder to implement.

**What's left over.** Multiple concrete unknowns:

1. **The file does not exist.** Verified by direct `ls` on `workflow/drops/DROP_3_REBUILD_SCAFFOLD/.sketch-audit-allow.txt` — `No such file or directory`. The SKETCH names a file that doesn't ship with the drop. Who creates it? At what phase? The R2 SKETCH itself ships without creating the file it cites — meaning sentinel §8.4 will fail at close time if it tries to read it (or pass trivially by reading an empty file). Either way, undefined.
2. **The file's lifecycle.** Per-drop file vs project-root file. SKETCH calls it "per drop dir root" but the audit pattern (no `v2` / `successor` / `next-gen` framing in rebuild prose) is a project-wide invariant. Every future drop that ships rebuild prose will need the same allow-list. If the file is per-drop, every drop re-authors it from scratch (cost + drift). If it's project-root, only one place to maintain. The R1 attack named the trade-off; R2 picks "per drop dir root" without naming why. Re-fires as C15.
3. **No template.** `workflow/drops/_TEMPLATE/` was checked: `BUILDER_WORKLOG.md`, `CLOSEOUT.md`, `PLAN.md` — no `.sketch-audit-allow.txt` template. Future drops won't auto-receive the file.

**Verdict: `partial`** — the mechanism is named; the operational details are not. Re-fires as C15.

### C9 — `ArtifactRef` vs window-type Go shape ambiguity — verdict: `partial` (shape still deferred to planner, see C16)

**R2 mitigation surface:** SKETCH §5.1 (lines 111-116) + §9.2 (line 189).

**Verification trace.** SKETCH §5.1 lines 111-116: `"Exact final shape is the planner's call. Two viable shapes: - \`Version\` as a separate struct with \`Start\` / \`End int64\` fields (above). Composable; methods like \`Open()\` / \`Contains(int64)\` attach naturally. - Bare \`VersionStart\` / \`VersionEnd int64\` fields on \`ArtifactRef\` itself. Simpler; matches current-tree \`internal/cli/mcp_queries.go\` filter shape directly."` §9.2 line 189: `"\`Version{Start, End int64}\` struct OR bare \`VersionStart\` / \`VersionEnd\` fields on \`ArtifactRef\` — planner picks the exact shape during Phase 1."`

**Partial — what's defeated.** R1's specific attack was that the second shape (bare fields on `ArtifactRef`) would conflict with SPEC §3.1.1's `(artifact_id, branch)` two-field foundation framing — the bare-fields shape makes `ArtifactRef` a four-field type, not a two-field type, which inverts the SPEC. R2 SKETCH §5.1 still presents both shapes as viable without addressing this SPEC-alignment argument. The R1 mitigation recommended "lock the shape against SPEC §3.1.1 directly" — that recommendation is NOT taken in R2.

**Counter-argument.** R2 added §9.2's prose `"\`OpenVersionEnd = int64(^uint64(0) >> 1)\` is the open-row sentinel. Matches the const of the same name in \`internal/service/scope/filter.go\` on \`main\`."` — i.e. the bare-fields shape has a current-tree precedent. So planner CAN pick either with grounded evidence on both sides. But the SPEC-alignment argument from R1 is still live: SPEC §3.1.1 names `ArtifactRef = (artifact_id, branch)` as a two-field foundation key, and the bare-fields shape extends that to four fields. The SKETCH should at minimum name the SPEC-alignment trade-off, not just the implementation-simplicity trade-off.

**Verdict: `partial`** — the dollar question (which shape?) is still deferred to planner without a decision rule. The deferral is more defensible than R1 (both shapes have current-tree grounding) but the SPEC §3.1.1 attack survives. Re-fires as C16.

### C10 — Future-drop CLI test gate is documentation-only — verdict: `partial` (enforcement mechanism still missing, see C17)

**R2 mitigation surface:** SKETCH §9.8 (line 195).

**Verification trace.** SKETCH §9.8 line 195: `"§9.5's testless carve-out applies ONLY in DROP_3 for \`cmd/hylla\` (stub). Future drops that add real CLI subcommands to \`next/cmd/\` MUST add per-subcommand tests; the carve-out is not a permanent escape hatch (falsification C10 mitigation). This binds future drops, not DROP_3 itself."`

**Partial — what's defeated.** R1's attack was that §9.5 had a verbal "later drops bring real tests" promise with no enforcement. R2 narrows the carve-out to DROP_3 only and names a positive obligation for future drops. That's a sharper rule than R1.

**What's left over.** Where does the future-binding live? It currently lives in this drop's SKETCH.md §9.8 — which is a per-drop file. When a future CLI subcommand drop's planner runs, they read THEIR drop's SKETCH.md, not DROP_3's. So §9.8 binds future drops only if future drops know to look back at DROP_3's SKETCH. The only places the binding could live durably are:
- `WORKFLOW.md` (canonical lifecycle doc, every drop reads it).
- `CLAUDE.md` (project rules, auto-loaded).
- `_TEMPLATE/` (per-drop scaffolding).

R2 SKETCH does not propose adding the binding to any of those. The binding is decorative until it lives somewhere durable. R1's mitigation explicitly called this out: "binding is decorative unless it's a hook / pre-commit / WORKFLOW.md update."

**Verdict: `partial`** — the per-drop scope of the carve-out is fixed; the future-drop binding mechanism is still verbal. Re-fires as C17.

---

## Pass B — New R2 Counterexamples

R2 introduced new surface: §2.10 (goreleaser deferral), §2.11 (EnrichmentMode deferral), §8.4 allow-list file, §8.5 literal-match sentinel, §8.9 goreleaser diff sentinel, §9.6-§9.8 locks. Attack each.

### C11 — `git diff polyglot-foundation^ -- .goreleaser.yml` is the wrong baseline reference

**SKETCH lines under attack:** §8.9 (line 182):
> `"Sentinel: \`git diff polyglot-foundation^ -- .goreleaser.yml\` shows no changes from the previous DROP_3 commit baseline."`

**Concrete construction.** Verified via `git log --oneline -20`:
- `3d43bec docs(drop-3): sketch r2 reconciliation` — current HEAD.
- `e739c50 docs(drop-3): lock sketch open questions per dev` — HEAD^.
- `f4f4389 docs(drop-3): stamp dir + author sketch` — HEAD^^.
- `48b943a chore(branch): scaffold polyglot-foundation rebuild root` — the pre-DROP_3 baseline.

So `polyglot-foundation^` from current HEAD resolves to `e739c50`, which is itself a DROP_3 commit (the R1 lock). Comparing HEAD to HEAD^ catches only changes between two arbitrary DROP_3 commits — it does NOT catch changes between current HEAD and the pre-DROP_3 baseline.

Hypothetical: at DROP_3 close time the orchestrator (or an enthusiastic builder) accidentally repoints `.goreleaser.yml:5` from `./cmd/hylla` to `./next/cmd/hylla` in an early DROP_3 commit, then later reverts it in a separate DROP_3 commit. The `polyglot-foundation^` sentinel at close time sees "no diff between HEAD and HEAD^" (because the revert landed in HEAD) and passes — but the file's history within DROP_3 contains a violation.

Worse hypothetical: the planner generates a single droplet that touches `.goreleaser.yml`, builds it, that commit is `HEAD` at close time. `polyglot-foundation^` is the previous commit. The sentinel correctly fires red on that case. But if the touch happens at commit N and N+1, N+2, N+3 are subsequent DROP_3 commits without touching `.goreleaser.yml`, the sentinel at close time sees "no diff between HEAD and HEAD^" and passes — the touch is two commits back and invisible to `HEAD^`.

**Implication if accepted unchanged.** The sentinel is unreliable for the deferral's actual intent (DROP_3 must NOT touch `.goreleaser.yml` at all, not "the most recent DROP_3 commit must match the prior DROP_3 commit"). It catches HEAD-touch only; non-HEAD-touch slips through.

**Mitigation.** Replace `polyglot-foundation^` with the pre-DROP_3 baseline commit hash: `git diff 48b943a HEAD -- .goreleaser.yml` (the literal commit hash of the branch scaffold). Or, more robustly: `git diff $(git merge-base polyglot-foundation main) HEAD -- .goreleaser.yml` — though `48b943a` is simpler and the branch is short-lived. SKETCH §8.9 should name the baseline as a hash, not as `polyglot-foundation^`.

The fact-on-the-ground check (`git diff 48b943a HEAD -- .goreleaser.yml` returns empty) confirms the file IS unchanged at this moment — so the deferral is currently honored. The sentinel mechanism just won't reliably catch future violations.

### C12 — `*_test.go` exists without `TestX` functions → 0% coverage gate trap

**SKETCH lines under attack:** §6 line 134 + §8.6 line 179 + §9.5 line 192.

**Concrete construction.** The R2 gate rule is: "every package that has at least one `*_test.go` file is subject to the 70% gate; packages with zero `*_test.go` files are skipped." File-existence, not function-existence.

Consider a future drop K that adds package `internal/streaming` and ships `streaming_test.go` containing only:
```go
package streaming

import "testing"

// fixtures + helpers will land in droplet K.2; droplet K.1 ships the
// production code + a placeholder test file that owns the package's
// test surface.
```
Zero `TestX` / `BenchmarkX` / `ExampleX` functions. `go test ./internal/streaming` emits `[no tests to run]` and produces 0% coverage. The gate fires red despite the file existing because file-existence triggers the gate but zero test functions produce zero coverage.

A builder hits this on droplet K.1. They either (a) merge K.1 + K.2 into one larger droplet (over-decomposition fix), (b) delete the placeholder file (defeats the point of declaring the test surface), or (c) add a trivial `TestNothing(t *testing.T) {}` (covers nothing but bypasses the gate).

None of (a)/(b)/(c) is the intent. The gate's intent is "every package with real tests must meet 70% coverage" — but the file-existence signal can't distinguish "placeholder test file" from "real test file."

**Implication if accepted unchanged.** Future drops that decompose package tests across droplets will hit this trap when a placeholder test file lands first. The DROP_3 SKETCH doesn't ship a placeholder; DROP_3 itself is safe. The trap fires on the cascade-shakedown's first downstream drop that decomposes tests within a package.

**Mitigation.** SKETCH §9.5 should clarify the gate's trigger: "Coverage gate applies to packages with at least one `*_test.go` file containing at least one `TestX` / `BenchmarkX` / `ExampleX` function." OR explicitly say: "Placeholder `*_test.go` files containing only `package foo` and imports are NOT a permitted pattern in the rebuild — every `*_test.go` file ships with real test functions." Either rule is implementable; the current SKETCH allows the trap to fire.

Pragmatic mitigation that doesn't expand DROP_3's scope: defer the clarification to whichever future drop first hits the case. But name the unknown explicitly in §9.5 so future planners don't bake in placeholder test files casually.

### C13 — `"hylla CLI"` help stub still presupposes the CLI surface shape

**SKETCH lines under attack:** §9.4 line 191 + §8.5 line 178 + §7.1 line 153.

**Concrete construction.** Already detailed in Pass A C6 — the literal string `"hylla CLI"` quietly elects "CLI" as the canonical surface name when SPEC §3.1.8 names CLI / TUI / MCP as three coequal read paths. A user running `hylla --help` after DROP_3 sees `"hylla CLI"` — they form a mental model that the rebuild is "a CLI tool," which is narrower than the rebuild's actual three-surface architecture.

Counter-argument: any binary invoked via the command line IS a CLI invocation. The text is descriptive of the entry-point form, not prescriptive of the surface shape. Reasonable; but the help-text is the user's first read of the rebuild's positioning, and the wording matters more here than in code comments.

**Implication if accepted unchanged.** Low-impact. The next help-stub update (whenever the rebuild has real surface) overwrites the text. The leak is short-lived. But it's a textbook example of "smallest concrete design" tension: ship the smallest non-empty stub vs ship a maximally surface-agnostic stub.

**Mitigation (optional, dev call).** Two candidates:
1. `"hylla (rebuild scaffolding — pre-MVP)"` — explicit maturity signal, no surface shape.
2. `"hylla — no commands yet (rebuild scaffolding)"` — same idea, different word order.

If dev keeps `"hylla CLI"`, accept the small surface-shape presupposition as a known weakness and document it explicitly in §10 (currently §10's "help stub is content-neutral" attack is mitigated by R2's bare-identifier choice, but a stricter reading of "content-neutral" still favors a surface-agnostic stub).

**Status:** weaker than C6 R1 in severity. Explicit-accept is reasonable.

### C14 — `.sketch-audit-allow.txt` file is named but does not exist

**SKETCH lines under attack:** §8.4 line 177.

**Concrete construction.** Verified by direct `ls` on `workflow/drops/DROP_3_REBUILD_SCAFFOLD/.sketch-audit-allow.txt` — `No such file or directory`. The SKETCH §8.4 sentinel calls for a file `.sketch-audit-allow.txt` at drop dir root, "one literal substring per line." The file does not currently exist in DROP_3's directory.

Three resolution paths:
1. The file is meant to be created by the builder during DROP_3 (added to droplet 3.1's paths). SKETCH §7.1 paths list (line 148) is `next/go.mod`, `next/magefile.go`, `next/cmd/hylla/main.go` — no `.sketch-audit-allow.txt`. Not in droplet scope.
2. The file is meant to exist by orchestrator hand-creation at sketch-QA close. Not named anywhere in SKETCH or WORKFLOW.md.
3. The file is implicitly optional — if it doesn't exist, the sentinel treats it as an empty allow-list. Then any third-party version ref (e.g. `golangci-lint v2.x` in a future droplet) re-triggers the C8 R1 trap that R2 was meant to fix.

**Implication if accepted unchanged.** At sketch-QA close time, sentinel §8.4 either:
(a) attempts to read the file, fails (`grep: .sketch-audit-allow.txt: No such file or directory`), and the audit pipeline either crashes or silently treats it as empty.
(b) checks for file existence first and gates accordingly — but the SKETCH doesn't say which.

For DROP_3 specifically, no third-party `v2` pins are in scope (the only Go code is `ArtifactRef` + `Version` + `main.go` stub + magefile; no goreleaser, no golangci-lint config inside `next/`). So the empty-allow-list case is currently safe. But the mechanism's fragility is real: any drop that adds a `golangci-lint v2.x` or `goreleaser v2.x` pin inside `next/` re-triggers the C8 R1 trap unless the allow-list file ships first.

**Mitigation.** Three small edits to SKETCH §8.4:
1. Name who creates the file and when. (Recommendation: orchestrator creates an empty `.sketch-audit-allow.txt` at sketch-QA-close, as a precondition for Phase 4. Add to WORKFLOW.md Phase 3's "cleanup" step.)
2. Specify the sentinel's behavior when the file is missing. (Recommendation: missing file = empty allow-list = no whitelist filter applied.)
3. Decide whether the file is per-drop or project-root. (See C15.)

Or: drop §8.4's allow-list mechanism entirely for DROP_3 (no third-party `v2` pins in scope) and re-introduce it in the first drop that actually needs it.

### C15 — Per-drop `.sketch-audit-allow.txt` will drift / be re-authored every drop

**SKETCH lines under attack:** §8.4 line 177 — `"at drop dir root."`

**Concrete construction.** The `v2` / `next-gen` / `successor` audit pattern is a project-wide invariant per `feedback_no_v2_naming.md` ("no 'v2' in code, dirs, drop names, commits, branches, or doc text"). The allow-list of legitimate third-party version refs (`GoReleaser v2`, `golangci-lint v2`, `Dgraph v25`, `Bubble Tea v2.x`, plus future additions like `tree-sitter v0.x`, `Charm-log v2`, etc.) is a project-wide set, not a per-drop set. Every future drop's sketch-audit needs the same allow-list.

If the file lives "at drop dir root" (R2's choice), then:
- Future DROP_K stamps a new dir from `_TEMPLATE/`. No allow-list file in the template (verified — `_TEMPLATE/` ships only `BUILDER_WORKLOG.md`, `CLOSEOUT.md`, `PLAN.md`).
- DROP_K's planner / orch re-authors the file from DROP_3's copy (manual copy = drift risk).
- Updates to the allow-list (e.g. a new third-party tool reaches v2) require per-drop edits ad infinitum.

Alternative: file at project root (e.g. `workflow/drops/.sketch-audit-allow.txt` or `.sketch-audit-allow.txt` at worktree root). Every drop's audit reads the same file. Updates land once and propagate.

**Implication if accepted unchanged.** Per-drop authoring is non-DRY. As the rebuild grows and more third-party `v2` refs accumulate, the allow-list drifts across drop dirs. Audits start passing some drops and failing others on legitimate version refs because the per-drop file is stale.

**Mitigation.** Two viable paths:
1. **Move the file to project root.** `.sketch-audit-allow.txt` at worktree root (alongside `PLAN.md`, `WORKFLOW.md`, `CLAUDE.md`). Every drop's audit reads the same file. R2 SKETCH §8.4 line 177 updates: `"at worktree root."` Stricter mitigation: add `.sketch-audit-allow.txt` to the worktree-root file list in CLAUDE.md.
2. **Defer the mechanism until the second drop needs it.** DROP_3 doesn't need the allow-list (no third-party `v2` pins in scope). DROP_K (first drop that adds such a pin) decides the location based on the actual case.

Path 1 is cleaner. Path 2 is YAGNI-conservative and matches the "smallest concrete design" rule — but R2 already invested in the mechanism, so undoing it costs more than just relocating the file.

### C16 — §5.1 still defers the `ArtifactRef` Go shape to planner without a SPEC-alignment decision rule

**SKETCH lines under attack:** §5.1 lines 111-116 + §9.2 line 189.

Already detailed in Pass A C9. Restated as a Pass-B counterexample because R2's failure to pick a shape stands on its own as residual surface.

**Concrete construction.** SPEC §3.1.1 names `ArtifactRef = (artifact_id, branch)` — two fields. SPEC §3.1.1 also names `(artifact_id, branch, version_start, version_end)` as "the load-bearing index" — four fields. These two sentences are saying different things: the `ArtifactRef` Go type is two fields; the SCHEMA INDEX is four columns. The bare-fields shape (R2 SKETCH §5.1 second option) collapses the schema-index columns onto the `ArtifactRef` Go type, conflating identity and time-window. The struct-separate shape (R2 SKETCH §5.1 first option) keeps `ArtifactRef` as two-field identity and adds `Version{Start, End int64}` as a separate cursor type.

The two have measurably different downstream consequences:
- Bare-fields: callers pass `ArtifactRef` and the time-window travels with it implicitly. `ArtifactRef` is no longer a stable handle — same `(id, branch)` with different windows produces different `ArtifactRef` values.
- Struct-separate: callers pass `(ArtifactRef, Version)` as two arguments. `ArtifactRef` is a stable handle for the (id, branch) identity; `Version` is the cursor.

SPEC §3.1.1's literal reading is the struct-separate shape: `ArtifactRef = (artifact_id, branch)` is two fields, full stop. The four-field "load-bearing index" is the schema, not the Go type.

**Implication if accepted unchanged.** Planner Phase 1 reads SKETCH §5.1 + §9.2 and picks one shape from two equally-supported options. If they pick bare-fields, plan-QA round 1's falsification subagent (probably this same agent under a different prompt) fires C16 against the planner's output, the plan loops, the cascade-shakedown drop spends planner-rounds on a sketch ambiguity.

**Mitigation.** SKETCH §5.1 + §9.2 LOCK the shape against SPEC §3.1.1 directly: `"\`ArtifactRef = (ArtifactID, Branch)\` is two fields per SPEC §3.1.1. The version-window axis is a separate type (\`Version{Start, End int64}\`). \`ArtifactRef\` never carries the version-window."` 

Or, much cleaner: defer the version-window type out of DROP_3 entirely (R1 C1 mitigation option 2 — drop the window from DROP_3's scope; it lands with the storage adapter drop where the schema is real). That would collapse DROP_3 to one droplet (module bootstrap only with stub `ArtifactRef = (ArtifactID, Branch)`) and DROP_3 becomes irreducibly minimal. The dev can re-evaluate whether the extra droplet is worth its cost on a shakedown drop.

**Status:** explicit-accept is reasonable if dev wants to retain both droplets and prefers planner judgment over sketch lock. But name the SPEC-alignment trade-off in §5.1 if so, not just the implementation-simplicity trade-off.

### C17 — §9.8 future-drop CLI test gate has no enforcement mechanism

**SKETCH lines under attack:** §9.8 line 195.

Already detailed in Pass A C10. Restated as a Pass-B counterexample because R2's failure to name an enforcement substrate stands on its own as residual surface.

**Concrete construction.** Future-binding promises in per-drop sketches don't bind future drops unless they live in a durable place every drop reads. The only durable substrates available:
- `CLAUDE.md` — orchestrator rules, auto-loaded.
- `WORKFLOW.md` — per-drop lifecycle, every drop reads at Phase 0.
- `_TEMPLATE/` — per-drop scaffolding, copied at Phase 1 start.

R2 §9.8 doesn't propose adding the binding to any of those. The binding lives in DROP_3's SKETCH.md §9.8 only. When DROP_K (first CLI subcommand drop) runs, their planner reads DROP_K/SKETCH.md, not DROP_3/SKETCH.md. DROP_K's sketch-QA agents read DROP_K's docs + project-root rules; they don't backtrack to DROP_3.

So §9.8 is a verbal promise with no execution surface. It's documentation, not enforcement.

**Implication if accepted unchanged.** When DROP_K (probably DROP_5 or DROP_14 per SPEC §10.10) adds `hylla ingest <args>`, the droplet may ship without a test, and the QA agents may pass it because they have no §9.8-equivalent rule to attack against.

**Mitigation.** Three viable substrates:
1. **`WORKFLOW.md` § Phase 1 step 5 acceptance:** add "every droplet that adds a `cmd/hylla/<subcommand>` file must also add a `<subcommand>_test.go` in the same package — sketch-QA fails if not." DROP_3's R2 §9.8 then cross-references the WORKFLOW.md rule rather than asserting the binding standalone.
2. **`CLAUDE.md` § Tests:** add a CLI-coverage bullet alongside the existing "CLI help coverage" rule — `"every \`cmd/hylla\` subcommand has at least one integration test."` Auto-loaded; every agent sees it.
3. **`_TEMPLATE/SKETCH_CHECKLIST.md` (new):** ship a checklist file in the template that future-drop sketches must satisfy. Includes the CLI-subcommand-test gate.

Path 1 is cleanest because it lands at the LLM-QA gate, which is where the rule actually fires. R2 SKETCH §9.8 line 195's binding becomes durable by linking from `WORKFLOW.md`.

**Status:** strong recommendation, low cost, prevents a future trap. Dev call whether to land it as part of DROP_3 closeout or as a closeout `REFINEMENTS.md` follow-up.

### C18 — §2.10 goreleaser deferral creates hidden phase-ordering assumption

**SKETCH lines under attack:** §2.10 line 37.

**Concrete construction.** SKETCH §2.10 says: `"A future drop (release-flow cutover, scoped separately) repoints the goreleaser config to \`next/cmd/hylla\` once the rebuild has enough surface to release."` This implies a future drop sequence: DROP_3 → … → "release-flow cutover drop" → first rebuild release.

The implicit assumption is that the rebuild will NOT release any binaries until the release-flow cutover drop lands. If someone runs `goreleaser` from `polyglot-foundation` worktree root mid-rebuild (before the cutover drop), goreleaser silently builds the OLD-tree binary and tags it as `hylla-vX.Y.Z`. The release tagging doesn't know which tree it's building from.

Looking at root `PLAN.md`: no "release-flow cutover" drop is named in any plan. The release-flow cutover is implicit — it lives only in DROP_3's SKETCH §2.10 prose.

**Implication if accepted unchanged.** If the rebuild reaches feature parity in (say) DROP_10 and the dev decides "let's ship a prerelease tag from this branch to test," they run `goreleaser` from worktree root, get the OLD-tree binary tagged as a prerelease, and don't notice until the binary doesn't have the expected surface. The deferral is silent about WHEN the cutover drop is scheduled.

**Mitigation.** Two small edits:
1. SKETCH §2.10 last sentence: name the cutover-drop's prerequisite. "The cutover drop fires once `next/cmd/hylla` reaches subcommand parity with the OLD tree, NOT before. Until then, releases from `polyglot-foundation` are not supported." Strong assertion.
2. Add a follow-up entry to `REFINEMENTS.md` (project root): "release-flow cutover drop must land before any release tag is cut from `polyglot-foundation`." Or — cleaner — add a `release-blocked.txt` sentinel file at worktree root that goreleaser pre-flight checks.

The §8.9 sentinel in C11 partially covers this (asserts `.goreleaser.yml` is unchanged within DROP_3) but does NOT block someone from running `goreleaser` against the unchanged config. That's a different concern — the §8.9 sentinel is about DROP_3 hygiene; this counterexample is about release-flow safety mid-rebuild.

**Status:** narrow but real. Easy to mitigate with a one-sentence addition to §2.10 and/or a `release-blocked.txt` sentinel.

### C19 — §7.1 droplet shared-infrastructure rationale stretches the CLAUDE.md "Package-share serialization" rule

**SKETCH lines under attack:** §7 prelude (line 144).

**Concrete construction.** Project CLAUDE.md line 27 says: `"Droplets are sub-package — many droplets can target files in one Go package, and they serialize with explicit \`blocked_by\` because a Go package shares one compile."` The rule's literal reading: same Go *package* → mandatory serialization.

R2 SKETCH §7 prelude says: `"Same Go module — serialized per project CLAUDE.md 'Package-share serialization' rule (the rule fires when droplets share a Go *package*; the bootstrap droplet writes only \`module-root\` and \`cmd/hylla\`, droplet 3.2 writes \`internal/core\` — different packages, but the magefile + go.mod themselves are shared infrastructure that 3.2 imports, so serialization still applies)."`

The R2 prose argues: 3.1 and 3.2 don't share a Go package, but they share "infrastructure" (the module's `go.mod` and `magefile.go`), so the package-share rule applies by analogy. This is a stretch — the literal rule talks about "same Go package shares one compile." 3.1 and 3.2 don't share a compile; they share a *dependency* (3.2 needs 3.1's `go.mod` to exist for `mage` to find `internal/core`).

The right way to phrase the serialization is: 3.2 has a *build-time dependency* on 3.1's `go.mod` + `magefile.go`. That's a normal `blocked_by` reason — "droplet B cannot start until droplet A creates a file droplet B needs." The "package-share serialization" rule is the wrong rule to invoke; this is just sequential dependency.

**Implication if accepted unchanged.** Low. The conclusion (`3.2 blocked_by 3.1`) is correct, regardless of which rule justifies it. But future planners reading SKETCH §7 may apply the "package-share serialization" rule liberally — e.g. "this droplet imports a function from another package that was modified by an earlier droplet, so we serialize per package-share." That's also wrong (would over-serialize parallel-eligible cases). The right framing is "dependency-graph topological order via `blocked_by`," not "package-share-by-analogy."

**Mitigation.** SKETCH §7 prelude rewrite: `"Two droplets, strict chain \`3.1 → 3.2\`. 3.2 has a build-time dependency on 3.1: \`mage checkPkg internal/core\` requires \`next/go.mod\` and \`next/magefile.go\` to exist first. The 'Package-share serialization' rule does NOT apply (different packages); this is normal topological ordering."` Removes the rule-stretch; names the actual reason.

**Status:** narrow, prose-level. Easy fix. Worth landing because the rule-stretch pollutes the cascade's planner-precedent for future drops.

### C20 — `EnrichmentMode` deferral target ("whichever later drop first needs it") is vague

**SKETCH lines under attack:** §1 line 22 + §2.11 line 38 + §9.6 line 193.

**Concrete construction.** All three R2 references defer `EnrichmentMode` with the phrase "whichever later drop first needs it." No drop number, no plan-level marker, no entry in root `PLAN.md`.

R1's C3 mitigation pointed at SPEC §10.10's drop sequence: DROP_5 (core types + config) or DROP_7 (ingest pipeline). R2 SKETCH dropped that specificity. Now the deferral target is unbound.

**Implication if accepted unchanged.** When DROP_5 (or whatever the first core-types drop is called) runs, its planner has to decide whether `EnrichmentMode` falls in scope. The planner could reasonably defer it further (no consumer in DROP_5 either; same YAGNI argument R1 made against DROP_3). DROP_7 (ingest pipeline) could then defer it again ("we'll add the enum when the first ingest mode actually branches"). The deferral chain is brittle.

R1's mitigation explicitly named the target: "Defer to DROP_5 or DROP_7 per SPEC §10.10." R2 dropped the target. That removes a useful planner anchor.

**Implication scale.** Small but real. R2's "whichever later drop" is correct in spirit (defer to first consumer) but loses the planner-hint about where the consumer is likely to land.

**Mitigation.** Add the SPEC §10.10 hint back into SKETCH §9.6: `"Deferred to whichever later drop first needs it — likely DROP_5 (core types + config per SPEC §10.10) or DROP_7 (ingest pipeline) where the first \`structural_only\` / \`embeddings_only\` / \`full_enrichment\` branch fires."` One-sentence addition; restores the planner-hint.

**Status:** narrow, doc-quality. Easy fix.

---

## Mitigations summary

Concrete SKETCH edits recommended (highest priority first):

- **M11 (from C11)**: Replace `polyglot-foundation^` in §8.9 sentinel with the pre-DROP_3 baseline hash (`48b943a`). Sentinel becomes `git diff 48b943a HEAD -- .goreleaser.yml` (or commit-hash equivalent). Catches any-DROP_3-commit-touch, not just HEAD-touch.
- **M12 (from C12)**: §9.5 clarifies the gate's trigger condition — function-existence, not file-existence — or explicitly bans placeholder `*_test.go` files. Or defer the clarification to the first downstream drop that hits the case; name the unknown in §9.5 either way.
- **M14 (from C14)**: Decide who creates `.sketch-audit-allow.txt` and when. Add to `_TEMPLATE/` if every drop is to have one. Specify sentinel behavior on missing file (empty allow-list).
- **M15 (from C15)**: Move `.sketch-audit-allow.txt` to project root (worktree root or `workflow/drops/`). One file, project-wide invariant. SKETCH §8.4 wording updates: `"at worktree root."`
- **M17 (from C17)**: Land the §9.8 future-drop CLI test gate in `WORKFLOW.md` § Phase 1 acceptance OR `CLAUDE.md` § Tests OR `_TEMPLATE/SKETCH_CHECKLIST.md`. Per-drop SKETCH §9.8 reference becomes a cross-link rather than the rule's authoritative location.
- **M13 (from C13, optional / dev call)**: Re-LOCK §9.4 to a deliberately-bland string that doesn't presuppose a surface shape. Candidates: `"hylla (rebuild scaffolding — pre-MVP)"` or `"hylla (no commands yet)"`. Or explicit-accept the small surface-shape presupposition.
- **M16 (from C16, optional / dev call)**: §5.1 + §9.2 LOCK the `ArtifactRef` Go shape against SPEC §3.1.1's two-field foundation framing OR name the SPEC-alignment trade-off explicitly. Or defer the window type out of DROP_3 entirely (R1 C1 option 2) and ship one droplet.
- **M18 (from C18)**: §2.10 last sentence names the cutover-drop prerequisite ("once `next/cmd/hylla` reaches subcommand parity") and notes releases from `polyglot-foundation` are not supported pre-cutover. Optional `release-blocked.txt` sentinel.
- **M19 (from C19)**: §7 prelude rewrites the 3.1→3.2 rationale as topological ordering, not "package-share by analogy." Removes a misleading planner-precedent.
- **M20 (from C20)**: §9.6 adds the SPEC §10.10 hint back ("likely DROP_5 or DROP_7"). Restores the planner anchor R2 dropped.

**Stacking summary.** M11 + M14 + M15 + M17 are load-bearing — they each leave a real mechanism broken (bad sentinel reference / missing file / per-drop drift / unenforced binding). M12 is load-bearing for the first downstream drop that hits the placeholder-test-file case. M13 + M16 + M18 + M19 + M20 are narrow polish edits — small per-edit, but collectively they tighten the SKETCH's signal-to-noise.

---

## Verdict

**`pass-with-mitigations`** — R2 SKETCH successfully defeats the load-bearing R1 findings (C1, C2, C3, C7 all `defeated`). R2 also makes meaningful progress on the medium-severity R1 findings (C4, C5, C6, C8, C9, C10 all `partial` — each retains some residual surface but the load-bearing part is fixed).

Ten new counterexamples (C11-C20) attack the R2-introduced surface. None are load-bearing in the C1-C3 sense (no SPEC contradiction, no YAGNI on a major type). The new counterexamples cluster around:

- **One broken mechanism**: §8.9 baseline reference (C11) — fix is a hash substitution.
- **One missing file**: `.sketch-audit-allow.txt` (C14) — fix is template + lifecycle spec.
- **One file-location wrinkle**: per-drop vs project-root allow-list (C15) — fix is a one-word edit.
- **One missing enforcement substrate**: future-drop CLI test gate (C17) — fix is a `WORKFLOW.md` or `CLAUDE.md` addition.
- **One coverage-gate edge case**: placeholder test files (C12) — fix is a §9.5 clarification or defer.
- **Four prose-level polish edits**: C13 / C16 / C18 / C19 / C20 — none load-bearing; all small.

No `fail-redesign-required` finding. R2 SKETCH's high-level shape (two droplets, defer EnrichmentMode + goreleaser, lock version_* axis, bare-identifier help stub) is sound and SPEC-aligned. The required mitigations sharpen specific mechanisms and add a couple of enforcement substrates; they don't redesign the drop.

No `blocked` finding. All evidence cited above was read directly from worktree files (paths cited inline), git history (`git log --oneline -20`, commit hashes verified), and direct `ls` on the drop dir. No tool failures.

**Recommended next action**: orchestrator lands M11 + M14 + M15 + M17 (the four real mechanism fixes) before spawning the planner for Phase 1. M12 + M13 + M16 + M18 + M19 + M20 are optional polish that the dev / orchestrator can choose to fold into R3 or defer to closeout `REFINEMENTS.md`.
