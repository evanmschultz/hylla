# Session Handoff — written at DROP_3 close, target DROP_4

**Authored:** 2026-05-12 at end of HYLLA-NEXT session (which closed DROP_3 — Rebuild scaffolding).
**Read by:** the next orchestrator session cold-starting in this worktree to dispatch DROP_4.
**Replace at each drop close.** Single-instance file. When DROP_4 closes, overwrite with DROP_4-close → DROP_5-target content.

This is supplemental to the canonical recovery procedure in `workflow/drops/WORKFLOW.md` § "Recovery After Restart". Read the canonical recovery first; this file adds context the procedure doesn't surface.

---

## 1. Where we are

### 1.1 Worktree + branch

- Worktree path: `/Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/`. Sibling to `main/`. Bare repo at `/Users/evanschultz/Documents/Code/hylla/hylla/`.
- Branch: `polyglot-foundation`. Created from `main@92a2445` on 2026-05-10. ~17 commits ahead of branch baseline; worktree clean at DROP_3 close.
- `cd` into the worktree before any work. The cascade docs live at worktree root; rebuild Go code lives at `next/`.

### 1.2 Drop tree state (root `PLAN.md`)

| ID | Title | State | Closed |
|---|---|---|---|
| DROP_1 | MCP service-layer extraction (on `main` only — does not apply here) | planning | — |
| DROP_2 | Hylla SPEC.md (foundational specification) | done | 2026-05-11 |
| DROP_3 | Rebuild scaffolding — first cut of `next/` | done | 2026-05-12 |

**DROP_1 is `main`-branch work.** It does not apply to the rebuild and never will. Ignore it on this branch.

### 1.3 What `next/` contains today

```
next/
├── go.mod                              # module github.com/evanmschultz/hylla-next, go 1.26.1, no `require` block
├── magefile.go                         # 4 targets (Build/Check/CheckPkg/Fix); Check is default
├── cmd/hylla/main.go                   # help stub, prints byte-exact "hylla CLI\n" for ANY invocation
└── internal/core/
    ├── artifact_ref.go                 # ArtifactRef (2 fields), Version (separate struct), OpenVersionEnd sentinel, String() method
    └── artifact_ref_test.go            # external core_test package, 3 TestX funcs, 100.0% coverage on the package
```

`mage check` from `next/` passes (0 exit, `internal/core` at 100% coverage, `cmd/hylla` testless-carve-out applied).

### 1.4 Worktree-root state

Files at worktree root that ARE the rebuild's project rules:

- `CLAUDE.md` — project rules, including the Branch Context section explaining the dual-artifact split and the Tests subsection's R3 additions ("No placeholder test files" and "CLI-subcommand test gate (polyglot-foundation branch)"). **Read at session start.**
- `PLAN.md` — drop tree index. Read at session start.
- `SPEC.md` — closed contract source from DROP_2. 904 lines. §3.1.1 (ArtifactRef two-field key), §3.1.2 (version_* schema invariant), §3.1.13 (forward-only ingest), §10 (rebuild phasing) are the load-bearing anchors for the rebuild.
- `workflow/drops/WORKFLOW.md` — cascade lifecycle canonical source. Read at session start.
- `AGENT_CASCADE_DESIGN.md` — cascade concept source.
- `REFINEMENTS.md` — append-only refinement log. DROP_2 + DROP_3 entries present.
- `HYLLA_FEEDBACK.md` — Hylla MCP ergonomic feedback log. DROP_2 + DROP_3 entries present.
- `.audit-allow.txt` — third-party version-ref allow-list (used by audit sentinel greps over `next/` content; landed in DROP_3 R3 polish per sketch-QA C14/C15).
- `.gitignore` — includes `/next/bin/` for the rebuild's binary output dir, `*.out` covers `next/cover.out`.

Old-tree code at worktree root (`cmd/`, `internal/`, `magefile.go`, `Makefile`, `.goreleaser.yml`, etc.) is **reference-only**. Rebuild Go code never imports it. Scheduled for removal in a later cleanup drop.

### 1.5 Hylla artifacts in play

- **`github.com/evanmschultz/hylla@main`** — old-tree reference artifact. Ingested at DROP_2 close (task `task-55a29e9072396e1c`). Use for SPEC-cited current behavior, prior design rationale, old-surface consultation.
- **`github.com/evanmschultz/hylla-next@polyglot-foundation`** — the rebuild artifact. **NOT yet ingested.** DROP_3 deferred ingest because the rebuild has too little surface (4 `.go` files) for semantic search to add value over direct `Read`. When the rebuild grows enough that ingest matters, the invocation hint is in worktree `CLAUDE.md` § "Hylla Self-Ingest Baseline": `hylla_ingest(source_url="https://github.com/evanmschultz/hylla.git", ref=<commit-hash>, branch="polyglot-foundation", artifact_id="github.com/evanmschultz/hylla-next", source_dir="next", enrichment_mode="full_enrichment")`.

**Hylla `ref` parameter ergonomic gotcha:** must be a commit hash, not a branch name. The schema says `tag/branch/commit` but `main` / `polyglot-foundation` as a literal ref fails resolution. Recorded in HYLLA_FEEDBACK.md (DROP_2 entries) and worktree CLAUDE.md ingest hint.

---

## 2. Conventions and locks that landed during DROP_3

These are now binding across all future rebuild drops:

### 2.1 Module + naming

- Module path: `github.com/evanmschultz/hylla-next` (NOT subdir-rooted at `github.com/evanmschultz/hylla/next`). Distinct identity matches the distinct Hylla artifact.
- No "v2" / "version 2" / "next-gen" / "successor" framing anywhere. Memory `feedback_no_v2_naming.md` is binding. Use "rebuild" / "redesign" / "the new tree" instead.

### 2.2 Schema axis

- Version-window axis: **`version_start` / `version_end`** per SPEC §3.1.2 schema invariant. NOT `snapshot_*` (that's current-tree DQL column naming, not the contract).
- `OpenVersionEnd = int64(^uint64(0) >> 1)` is the open-row sentinel (`math.MaxInt64`).
- Forward-only ingest per SPEC §3.1.13 — write constraint only. `as_of_version` time-travel reads preserved per SPEC §3.1.2 + §3.7.

### 2.3 Type shape locks

- **`ArtifactRef`** is the (artifact_id, branch) **two-field foundation key** per SPEC §3.1.1. NEVER add fields. `Version` is a separate struct, NOT bare fields on `ArtifactRef`.
- `ArtifactRef.String()` empty-Branch elision: omit `@branch` entirely (matches current-tree behavior).
- `internal/core` package surface is locked to: `ArtifactRef`, `Version`, `OpenVersionEnd`, `String()` method. Future drops adding new types in `internal/core` must justify the axis (not just symbol-name).

### 2.4 Build verification

- Drop-end verify is `mage check` from `next/`, NOT from worktree root (the worktree-root mage check would invoke the old-tree magefile). CI on this branch still inherits main's old-tree config; release-flow cutover drop (future) will repoint CI to `next/`.
- Per-droplet verify is `mage checkPkg <pkg>` from `next/`. Bare import-relative path (NO `./` prefix, NO full module path). The `CheckPkg` target has a `filepath.IsLocal` guard that rejects `..`, absolute paths, and Windows-style drive letters (landed in droplet 3.1 R2 per build-QA C30).
- Coverage gate: per-package, ≥70% floor, applied only to packages with at least one `*_test.go` file. Testless packages (e.g. `cmd/hylla`) are carved out from the gate.
- **No placeholder test files** — a `*_test.go` file MUST contain at least one `TestX` function. Codified in worktree CLAUDE.md § "Go Development Rules — Tests" (R3 of DROP_3 sketch).
- **CLI-subcommand test gate** — future drops that add real CLI subcommands to `next/cmd/hylla/` MUST add per-subcommand `*_test.go` files with ≥1 `TestX` function. Codified in worktree CLAUDE.md. DROP_3's `cmd/hylla` help-stub is the only testless-carve-out and is explicitly NOT a permanent escape hatch.

### 2.5 Cascade workflow patterns observed working

- **Sketch-QA twins in parallel, background mode** — proof + falsification dispatched concurrently; per project rule. Round 2 retries on substantive findings; R3 polish without QA when fixes are mechanical.
- **Plan-QA round** — ran once on DROP_3; landed 9 mitigations folded into PLAN R2. No R2 plan-QA needed (mechanical edits only). Pattern: skip R2 plan-QA when mitigations are non-design.
- **Build-QA twins in parallel, background mode** — same pattern as sketch-QA. Counterexamples become R2 builder fixes; R2 build-QA verifies the fix and looks for new attack surface.
- **Strict-verification clauses** (per memory `feedback_subagent_fabrication_failure.md`) — included in every subagent spawn brief. Caught zero fabrications this drop, but the discipline cost nothing and the prior DROP_2 catch validates the pattern.
- **TDD-RED-GREEN** — droplet 3.2 builder used it explicitly and reported the RED-GREEN transition. 100% coverage outcome.
- **Per-droplet acceptance bullet ID convention** (e.g. `3.1.A1`, `3.2.A3`) — makes plan-QA + build-QA citations unambiguous.

### 2.6 Deferred items (track for future drops)

- **C36 — coverage-gate zero-rows error message refinement.** `next/magefile.go:268-289` fires `"no test functions ran (placeholder-test? excluded by build tag?)"` even for legitimate constants-only / types-only packages. Recorded in REFINEMENTS.md. Fix in next magefile-hardening drop: refine message OR replace coverage-rows heuristic with AST-grep for `func TestX(` in `packagesWithTests()` (the C31 option (b) the R2 builder deferred — preferred long-term per build-QA falsification).
- **C32-C35 magefile fragility flags** (from droplet 3.1 build-QA R1 falsification, all dev-deferred):
  - C32 stale `cover.out` shared between `Check` and `CheckPkg`.
  - C33 `Check` fail-fast on `go test` failure bypasses `go vet` (diverges from SKETCH §6 "test PLUS vet" prose).
  - C34 silent profile-parser `continue` paths swallow malformed lines.
  - C35 `coverageGate` + `packagesWithTests` use bare relative paths so they're implicitly CWD-coupled to `next/`.
- **Old-tree code removal.** Worktree root's `cmd/`, `internal/`, `magefile.go`, `Makefile`, `.goreleaser.yml`, etc. — reference-only on this branch but currently still present. A future cleanup drop scrubs them. Until then they're harmless (rebuild code never imports them; CI on this branch tests them harmlessly).
- **Release-flow cutover.** `.goreleaser.yml:5` still points `main: ./cmd/hylla` at the OLD tree. Per SKETCH §2.10 / §8.9, DROP_3 deliberately didn't touch it. A future drop repoints to `next/cmd/hylla` once the rebuild has enough surface to release.
- **Rebuild artifact Hylla reingest pattern.** `github.com/evanmschultz/hylla-next@polyglot-foundation` not yet ingested. When the rebuild has more semantic surface (5+ files with significant content), trigger ingest using the worktree CLAUDE.md invocation hint.

---

## 3. Where we are going — DROP_4

### 3.1 The actual decomposition is a planner call

Do NOT pre-decide DROP_4's content here. Per WORKFLOW.md Phase 1, the planner subagent reads `SPEC.md` + worktree `CLAUDE.md` + `PLAN.md` and emits droplets. This handoff offers **starting context** for the discuss-with-dev step (Phase 1.5-ish), not a prescription.

### 3.2 Candidate scopes for DROP_4 (dev picks; planner refines)

SPEC §10 phasing suggests several plausible next moves. Each is a legitimate DROP_4:

- **(a) `EnrichmentMode` enum** (SPEC §3.1.5) — deferred from DROP_3 per C3 YAGNI. Tiny: ~40 LOC across `next/internal/core/enrichment_mode.go` + test. Lowest-friction shakedown of the cascade's "small follow-up drop" pattern. Lands the enum that an ingest pipeline (later drop) needs.
- **(b) `Logger` port** (SPEC §2.4 — 10 methods, Charm-log-backed in current tree) — interface declaration + minimal struct implementation. Modest size. Foundation for every subsequent subsystem that needs to log.
- **(c) `StoragePort` interface declaration** (SPEC §2.4 — 38 methods) — interface-only, NO implementation. Sets up the contract for the later DGraph adapter drop. Larger surface but no execution path; tests are interface-shape checks (`var _ ports.StoragePort = (*mock)(nil)` compile-time).
- **(d) Hylla MCP service-layer skeleton** — SPEC's primary differentiation axis. Bigger; might decompose into sub-drops.
- **(e) Magefile hardening** — fold in C36 + C32-C35 deferred items as a focused hygiene drop. Mechanical, low-risk, validates "deferred-finding turn-around drop" pattern.

My weak intuition: **(a) `EnrichmentMode` is the cleanest DROP_4** for the cascade's second-time-around shakedown — tiny, well-defined, finishes a piece deferred from DROP_3, and validates the workflow handles a single-droplet drop cleanly (DROP_3 had 2 droplets; we haven't exercised 1-droplet yet).

But this is a real dev call. Other choices have merit:
- (e) magefile hardening compounds: fix C36 + C32-C35 + the broader magefile clean-up in one focused pass.
- (b) Logger unblocks every later drop.
- (c) StoragePort sets the stage for the storage adapter (biggest unbuilt piece).

Recommend asking the dev directly which axis to pick before spawning the planner.

### 3.3 First-move procedure for the next session

1. **`cd` into the worktree:** `cd /Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/`.
2. **Read at session start (per CLAUDE.md discipline):** `CLAUDE.md`, `PLAN.md`, `workflow/drops/WORKFLOW.md`. Skim `SPEC.md` §3.1 + §10 if DROP_4 will touch types/phasing.
3. **Read THIS file** (`SESSION_HANDOFF.md`) for cross-session context not in the canonical recovery procedure.
4. **Ask the dev: "DROP_4 scope?"** Surface the §3.2 candidates above with brief tradeoffs. Get a pick.
5. **Stamp the drop dir:** `cp -r workflow/drops/_TEMPLATE workflow/drops/DROP_4_<NAME>/`. Add the row to root `PLAN.md` drop tree. Commit `docs(workflow): scaffold drop dir from template`.
6. **Author SKETCH.md** — orch + dev discussion. Then sketch-QA twins (parallel, background).
7. **Continue Phase 1-7 lifecycle.** Same patterns as DROP_3 worked cleanly.

### 3.4 Things that should be EASIER in DROP_4 than DROP_3

DROP_3 was the workflow shakedown — established conventions that DROP_4 inherits:

- The cascade machinery is now proven to work end-to-end on this branch. Lower friction on every phase.
- `.audit-allow.txt` exists; sentinel greps need no per-drop allow-list authoring.
- Coverage-gate + magefile + go.mod + CLI stub are all in place; DROP_4's builder doesn't have to bootstrap them.
- "No placeholder test files" + "CLI-subcommand test gate" rules are codified in CLAUDE.md; subagents inherit them.
- Type shapes for `ArtifactRef` + `Version` + `OpenVersionEnd` are committed; later types compose against them.

### 3.5 Things to watch for in DROP_4

- **gopls / LSP staleness** on the `next/` module. The pre-agent LSP refresh hook fires for `*qa-proof*` / `*qa-falsification*` subagent types — should keep agents seeing fresh diagnostics. Manual `pkill gopls` or session restart from `polyglot-foundation/` cwd is the manual fallback.
- **Sandbox limitations on Bash from inside subagents** — droplet 3.1 builder couldn't run `./bin/hylla --help` directly; orch did the runtime byte-diff. Pattern: orch runs runtime verifications that subagent sandbox declines.
- **Hylla MCP queries on the rebuild artifact** — won't work (artifact not ingested). Use direct `Read` for `next/` code, Hylla for `github.com/evanmschultz/hylla@main` references only.
- **C36 deferred** — if DROP_4's package has zero production statements but real tests, the magefile error misleads. No current scenario in scope for DROP_4 candidates (a)-(e); but worth keeping in mind if the planner picks something exotic.

---

## 4. Quick-reference: last commits at DROP_3 close

(Run `git log --oneline -15` for the full picture. Highlights:)

- `docs(drop-3): closeout, advance plan` — final commit of DROP_3.
- `docs(drop-3): droplet 3.2 qa green` — droplet 3.2 R1 build-QA clean.
- `feat(core): add ArtifactRef Version and OpenVersionEnd` — droplet 3.2 implementation.
- `docs(drop-3): droplet 3.1 qa green` — droplet 3.1 closed (R2 fixes + C36 deferred).
- `docs(drop-3): record build qa droplet 3.1 round 2` — R2 build-QA artifacts.
- `fix(next): magefile checkpkg path guard and coverage zero-rows gate` — droplet 3.1 R2 magefile patch.
- `feat(next): bootstrap module magefile and help stub` — droplet 3.1 initial implementation.
- `docs(drop-3): plan accepted, advance to building` — Phase 3 close.
- `docs(drop-3): plan r2 tighten per plan-qa` — plan-QA R1 mitigations folded.
- `docs(drop-3): record plan qa round 1` — plan-QA R1 artifacts.
- `docs(drop-3): planner fills plan and creates blockers` — Phase 1 close.
- `docs(drop-3): sketch r3 polish + audit allow-list` — R3 SKETCH + worktree-root `.audit-allow.txt`.
- `docs(drop-3): record sketch qa rounds 1 + 2` — sketch-QA artifacts.
- `docs(drop-3): sketch r2 reconciliation` — R2 SKETCH after sketch-QA R1 verdict.
- `docs(drop-3): stamp dir + author sketch` — DROP_3 kickoff.

## 5. Memories worth re-reading at session start

The auto-memory at `/Users/evanschultz/.claude/projects/-Users-evanschultz-Documents-Code-hylla-hylla/memory/` loads via `MEMORY.md` automatically. Worth re-reading specifically:

- `feedback_subagent_fabrication_failure.md` — the 5 strict-verification clauses. Include verbatim in every research / builder / QA spawn brief.
- `feedback_no_v2_naming.md` — no "v2" framing anywhere.
- `project_hylla_pre_mvp.md` + `project_hylla_rebuild_gdd_vision.md` — context for the rebuild's identity.
- `feedback_hylla_feedback_rebuild_only.md` — what goes in HYLLA_FEEDBACK.md.
- `feedback_tldr_section_numbering.md` — strict TN↔§N mapping rule.
