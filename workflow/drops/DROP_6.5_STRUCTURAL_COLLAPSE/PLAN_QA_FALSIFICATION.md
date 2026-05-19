# DROP_6.5 Plan-QA Falsification

## Round 1 (Falsification)

**Verdict:** FAIL — two CONFIRMED counterexamples (one critical) plus several lower-severity findings.

**Reviewer evidence basis:** Hylla MCP not consulted (this drop is markdown/Go-import surgery; no Hylla queries productive); Read tool against every flagged file; grep blocked by sandbox hook (worked around via Read-by-line for spot checks). Direct file Reads: `next/internal/core/artifact_ref_test.go`, `next/internal/core/enrichment_mode_test.go`, `next/internal/adapters/log/{noop,slog}/adapter*.go`, `next/internal/ports/{logger,ports}_test.go`, `next/internal/ports/*.go`, `next/cmd/hylla/main.go`, `next/magefile.go`, `next/go.mod`, `next/README.md`, `SPEC.md` (lines 1-100, 210-235, 1700-1760), `CLAUDE.md` (lines 55-90, 130-150, 195-230), `.gitignore`, `.golangci.yml`, `.goreleaser.yml`, `.github/workflows/ci.yml`, `workflow/drops/_TEMPLATE/{PLAN,BUILDER_WORKLOG,CLOSEOUT}.md`. `git ls-files` checked for `next/cover.out` and `next/bin/`.

---

### CE-1 (CRITICAL CONFIRMED) — CI YAML invokes mage targets the rebuild's magefile does not define

**Attack family:** Spec-vs-final-state drift; CI-after-collapse will hard-fail.

**Plan claim:** `## Notes` (line 165) + Audit Summary line 62: "**CI YAML:** No `next/` references. Uses `go-version-file: go.mod` (root) and `mage check` (root) — both correct post-collapse. No YAML changes needed." Planner flagged only the LLM-trigger path-globs as out-of-scope (underfire = safe).

**Evidence:**
- `.github/workflows/ci.yml:99` — `run: mage bootstrap` (after `mage --version`).
- `.github/workflows/ci.yml:207` — `run: mage checkLive` (provider-live job).
- `.github/workflows/ci.yml:305` — `run: mage checkLive` (mcp-live job).
- `next/magefile.go` exported funcs (read in full): `Build`, `Check`, `CheckPkg`, `Fix`. **No `Bootstrap`. No `CheckLive`.**

**Trace:** After 6.5.3 closes locally, `mage check` PASSES from worktree root (rebuild magefile, rebuild Go tree). Drop closes Phase 6 with `git push`. CI runs. Job `check` step "Install pinned Go tools" calls `mage bootstrap` → undefined target → CI HARD FAILS. Drop verification cannot clear Phase 6 / CI green. Drop cannot close.

The `llm-provider-live` and `llm-mcp-live` jobs additionally call `mage checkLive` — but they are gated on the `changes.outputs.llm_*` filter and the planner is right those would not fire on a pure-collapse changeset. The `mage bootstrap` failure in the `check` job is the blocking one — it runs on every PR/push.

**Conclusion (CONFIRMED):** The CI YAML claim is materially wrong. This must be addressed inside this drop, not deferred. Two acceptable shapes:
- (a) Add `Bootstrap` (and optionally `CheckLive`) targets to the rebuild's magefile as part of a new droplet 6.5.5 (or fold into 6.5.3 mage strings scope).
- (b) Update `ci.yml` in 6.5.4 to drop the `mage bootstrap` + `mage checkLive` steps (and the dependent `Install pinned Go tools` semantics), since rebuild doesn't yet need pinned-tool bootstrapping.

(b) is cleaner per `[[always-lean-clean-consistent]]` — rebuild doesn't need gofumpt/gopls/golangci-lint pinning yet, and `mage check` in the rebuild magefile is the deterministic verification target. The `mage bootstrap` + "Show pinned tool versions" + `Install pinned Go tools` steps are old-tree-shaped CI scaffolding that should follow the old-tree to the grave. Same for `mage checkLive` job-gating jobs (those won't fire anyway under the underfire-globs ruling).

**Severity:** CRITICAL — directly blocks Phase 6 CI-green gate. Must be added to scope before build.

---

### CE-2 (CONFIRMED) — SPEC.md lines 1752/1757 `next/desktop/` reference Hylla's own `next/`, NOT a stil-solid project's `next/`

**Attack family:** SPEC-vs-final-state drift; planner mis-identifies the SPEC's intent.

**Plan claim:** `## Planner` "Forward-looking docs requiring update" section (line 58): "SPEC.md lines 1752/1757 — references to `next/desktop/` in stil-solid Track 2 context; these are a DIFFERENT `next/` (future Tauri desktop app in the stil-solid project); do NOT update". Reinforced in 6.5.4 path list (line 148): "Lines 1752/1757 (`next/desktop/` in stil-solid Track 2 context) — DO NOT TOUCH". AC A6.5.4.2 reinforces: "only lines 1752/1757 (stil-solid Track 2 context, NOT this drop's concern) remain".

**Evidence (SPEC.md §11.11 Track 2, lines 1750-1758, read directly):**
- Line 1752: "Components-first architecture — components built in `stil-solid` (shared substrate); strict wiring only in `next/desktop/`. FE agents work across `stil` + `stil-solid` + `hylla-vim` simultaneously."
- Line 1756: "**DROP_8F — Hylla Wails desktop app skeleton.** Wails Go backend + Astro/Solid frontend skeleton wiring stil-solid components + hylla-vim engine."
- Line 1757: "**DROP_9F — Hylla desktop app graph view** (`<GraphView/>` in stil-solid, wired in `next/desktop/`)."

**Trace:**
- The context is "DROP_6F/7F/8F/9F — FE drops for the **Hylla** rebuild's Wails desktop app". DROP_8F is "Hylla Wails desktop app skeleton" with "**Wails Go backend** + Astro/Solid frontend".
- The `<GraphView/>` component lives in `stil-solid` (correct — that's the shared FE substrate package), but it is **wired in `next/desktop/`** — i.e. inside Hylla's own `next/` subdirectory.
- Planner's claim "these are a DIFFERENT `next/` (future Tauri desktop app in the stil-solid project)" is materially wrong on two counts:
  1. SPEC text says "Wails Go backend" (line 1756), not Tauri.
  2. The wiring repo is Hylla (the rebuild adds a `desktop/` subtree under `next/`), not stil-solid (stil-solid is the component substrate, not a wiring host with a `next/desktop/`).
- After this drop closes, Hylla's `next/` ceases to exist. The SPEC's "`next/desktop/`" path reference becomes broken — it should become `desktop/` (or whatever the Wails-skeleton drop chooses; that's DROP_8F's call).

**Conclusion (CONFIRMED):** Plan must update SPEC.md lines 1752 and 1757 — change `next/desktop/` to `desktop/` (or strike the path entirely and let DROP_8F choose). Planner's "DO NOT TOUCH" rule on these lines is wrong and would leave stale `next/desktop/` paths in the SPEC after the rebuild's `next/` is collapsed away.

**Severity:** Medium — SPEC integrity issue; not a build-time failure but a forward-looking-doc-correctness violation per `[[always-lean-clean-consistent]]`. Must be folded into 6.5.4's SPEC.md update scope.

---

### CE-3 (CONFIRMED LOW) — CLAUDE.md `next/` occurrence count undercounted; AC interpretation is loose

**Attack family:** Audit count drift.

**Plan claim:** Audit Summary line 56: "CLAUDE.md — 3 occurrences of `next/` in forward-looking sections (Branch Context §, CLI subcommand test gate §, Hylla Self-Ingest §)". AC A6.5.4.1: "`rg \"next/\" CLAUDE.md` — zero matches in forward-looking contexts."

**Evidence (CLAUDE.md, read directly):**
- Line 67: section heading "Branch Context — polyglot-foundation".
- Line 69: 3 occurrences in one sentence — "`**next/**`", "`next/README.md`", "`next/`".
- Line 75: 1 occurrence — "`next/` subdirectory of this worktree".
- Line 78: 1 occurrence — `source_dir="next"` (no trailing slash; would not match `next/` grep but is still part of the stale Hylla Self-Ingest invocation example).
- Line 206: 2 occurrences — `next/cmd/hylla/` twice (CLI subcommand test gate).

Total `next/` literal grep matches: at least 6 (lines 69 ×3, 75, 206 ×2). Planner's "3 occurrences" is wrong; the planner conflated "3 forward-looking SECTIONS containing `next/`" with "3 occurrences of `next/`".

**Conclusion (CONFIRMED LOW):** The planner's section-level intent (Branch Context, CLI subcommand test gate, Hylla Self-Ingest) covers the right places. The numeric count is wrong. AC A6.5.4.1's `rg "next/" CLAUDE.md` check is a backstop, but the planner should fix the count in the audit summary to avoid confusing the build-QA round (e.g. a QA agent verifying "3 occurrences updated" against the actual ~6 may flag a false positive).

**Severity:** Low — not a correctness break since the AC check is the gate. Recommend the planner update the audit-summary count in R2. Could also defer if QA agents understand "all next/ refs" semantics.

---

### CE-4 (CONFIRMED LOW) — `magefile.go` stale-string scope misses line 215 `hylla-next` substring

**Attack family:** Token-level audit drift.

**Plan claim:** 6.5.3 paths list (line 125): "`magefile.go` — update stale `next/` references in docstrings (package-level comment line 3, binDir comment referencing `next/bin/hylla`, CheckPkg error message `\"must be inside next/\"`, any other `next/`-prefixed strings in comments)". AC A6.5.3.3: "`rg \"next/\" magefile.go` — zero matches".

**Evidence (next/magefile.go, read in full):**
- Line 3: `// Package main defines Mage targets for the rebuild tree under next/.` (planner cited)
- Line 40: `// binDir is the rebuild's local binary output directory under next/.` (planner cited)
- Line 42: `// `mage build` writes the hylla binary to next/bin/hylla.` (planner cited)
- Line 113: `return fmt.Errorf("checkPkg: %q is not a local package path (must be inside next/)", pkg)` (planner cited)
- Line 215: `// github.com/evanmschultz/hylla-next/cmd/hylla).` — comment giving an example coverage-profile import-path string. This contains `hylla-next` (not `next/`), so AC A6.5.3.1 (`rg "hylla-next" magefile.go` → zero) WOULD catch it. But the planner's path-list explicitly enumerates the docstring sites and didn't mention this one.

**Trace:** AC A6.5.3.1 covers this: "`rg \"hylla-next\" go.mod internal/ cmd/ magefile.go` — zero matches in import paths and module declarations." The build-QA falsification round would catch line 215. So this is not a blocking gap, but it's an audit-quality issue.

Also the magefile body itself has a number of other stale comment references to the old tree ("DROP_3", "DROP_3 PLAN.md", "next/", etc.) that, post-collapse, will look weird. Most are historical and acceptable, but worth a QA pass for any that read as PRESENT-tense after collapse.

**Conclusion (CONFIRMED LOW):** AC is the gate, not the path-list. Builder will catch via AC. Low-severity audit slip; recommend planner add line 215 to 6.5.3 paths in R2 for completeness.

**Severity:** Low — covered by AC, but planner audit should be tighter.

---

### CE-5 (CONFIRMED LOW) — `.gitignore` `/hylla` stale entry not addressed

**Attack family:** Dead-config detritus.

**Plan claim:** 6.5.1 paths (line 77): "`hylla` (delete root-level compiled binary if present on disk; gitignored so no `git rm`)". 6.5.2 .gitignore update: "`/next/bin/` entry replaced with `/bin/`". The `/hylla` line in `.gitignore` is not addressed.

**Evidence:**
- `.gitignore` line 53: `/hylla`.
- Pre-collapse semantics: old tree's root magefile writes the compiled binary to root `/hylla` (matching the 72.5M file the planner spotted).
- Post-collapse semantics: rebuild's magefile writes to `bin/hylla`. Root `/hylla` is never created again. The `/hylla` gitignore line becomes dead.

**Trace:** Dead gitignore entries are not strictly broken (they harmlessly match nothing). But per `[[always-lean-clean-consistent]]` the post-collapse state should not carry forward dead old-tree config.

**Conclusion (CONFIRMED LOW):** Recommend the planner add removal of the `/hylla` gitignore line to 6.5.2 (alongside the `/next/bin/` → `/bin/` swap) for clean post-state. Skip-acceptable but inconsistent.

**Severity:** Low — clean-consistent principle, not a build/test break.

---

### CE-6 (CONFIRMED LOW) — `cover.out` should be added to `.gitignore` proactively, not "if builder finds it tracked"

**Attack family:** Generated-file leak risk.

**Plan claim:** Notes line 169: "If the file was previously committed by mistake, the `git rm` in 6.5.2 corrects it." 6.5.2 paths (line 97): "`next/cover.out` → `cover.out` (git mv only if `git ls-files next/cover.out` confirms it is tracked; if not tracked, plain `mv` or skip)".

**Evidence:**
- `git ls-files next/cover.out` returned empty (verified during this review) — NOT tracked.
- `.gitignore` line 62: `coverage.out` — does NOT match `cover.out`.
- `next/magefile.go` line 78, 84: writes `cover.out` (via `go test -coverprofile=cover.out`).
- After collapse, every `mage check` run from worktree root will produce a fresh `cover.out` at root. Without `.gitignore` coverage, `git status` shows it dirty every run, and a careless `git add .` would commit it.

**Trace:** Risk: a future builder running `mage check` writes `cover.out` to root; next commit picks it up; coverage profile leaks into git history. The planner says "builder adds `cover.out` to the gitignore if it should not be tracked" — runtime determination — but the determination is already knowable now (it's a generated coverage profile, should never be tracked).

**Conclusion (CONFIRMED LOW):** Recommend the planner pre-commit `cover.out` to `.gitignore` in 6.5.2 (next to `coverage.out`). Removes a future foot-gun without adding ambiguity. Builder-runtime determination becomes a hard rule.

**Severity:** Low — preventable foot-gun; deferring it is acceptable but inconsistent with `[[fail-loud-always]]`-flavored prevention.

---

### Attack-family exhaustion summary

For completeness — every attack surface flagged in the orchestrator's prompt:

| # | Attack | Result | Reason |
|---|--------|--------|--------|
| 1 | Hidden `hylla-next` refs beyond 8-site count | EXHAUSTED | Read every file in `next/internal/`, `next/cmd/`, `next/magefile.go`, `next/go.mod`. Confirmed exactly 8 Go source files contain `hylla-next` import statements plus `next/go.mod` module decl. Test-fixture string literals in `artifact_ref_test.go` are NOT imports. Magefile line 215 has `hylla-next` in a comment (covered by CE-4). No additional hidden import sites. |
| 2 | String-literal test-data preservation | REFUTED | `next/internal/core/artifact_ref_test.go` lines 33-39 contain `"github.com/evanmschultz/hylla-next"` and `"github.com/evanmschultz/hylla-next@polyglot-foundation"` as test fixture data for `ArtifactRef.String()` — exercising empty-Branch elision. Line 11 is the actual import. Planner correctly identifies the fixture-vs-import distinction. |
| 3 | SPEC.md lines 1752/1757 attack | CONFIRMED | See CE-2. Lines are about Hylla's Wails desktop app wiring, not stil-solid. Planner mis-routes. |
| 4 | CI YAML staleness | CONFIRMED CRITICAL | See CE-1. `mage bootstrap` + `mage checkLive` are not defined in rebuild magefile. Drop hard-blocks at Phase 6 CI gate. |
| 5 | `magefile.go` stale strings in 6.5.3 scope | REFUTED | 6.5.3 paths correctly target the new (post-6.5.2) root `magefile.go` path. Minor count gap in CE-4. |
| 6 | `.gitignore` `/next/bin/` → `/bin/` timing | REFUTED | Planner places it in 6.5.2 alongside the binary moves. Timing correct. |
| 7 | README content rewrite scope creep | REFUTED | Content rewrite is necessary, not scope creep — the existing `next/README.md` body explains WHY there's a `next/` subdirectory, which becomes obsolete after collapse. A "no-rewrite" choice would leave a misleading root README. Rewrite is the minimal correct change. |
| 8 | 6.5.3 might fail if 6.5.2 missed a file | EXHAUSTED | The 8-file count + AC A6.5.2.2 (`ls` confirms no `next/` directory) + A6.5.3.2 (`mage check` PASS) collectively gate this. A missed file would fail mage check loudly. Acceptable risk profile. |
| 9 | Non-compiling intermediate state (post-6.5.1, pre-6.5.3) | REFUTED | Planner explicitly accepts this with A6.5.1.3/A6.5.2.5 ("no mage check — root has no valid Go module"). Recovery via `git reset HEAD~1` per droplet is the documented fallback. Acceptable. |
| 10 | `git mv` directory rename preserving per-file history | REFUTED | Git's rename detection is heuristic-based on commit/log time (not stored). `git log --follow internal/core/artifact_ref.go` would trace back through the rename. Fine in practice. |
| 11 | `workflow/drops/_TEMPLATE/PLAN.md` `next/` refs | REFUTED | Read all 3 template files — zero `next/` references. Planner's "possible update target" is conservatively correct (no update needed). |
| 12 | `.golangci.yml` / `.goreleaser.yml` spot-check scope | REFUTED | Read both files. Zero `next/` references. `.goreleaser.yml` line 5 `main: ./cmd/hylla` is already root-relative, compatible with collapse. AC spot-check is defensive and fine. |
| 13 | DROP_5c learnings — magefile testless-package gate carried forward | REFUTED | Read `next/magefile.go` lines 108-132 + 280-318. The 5c.1.5 fix (per-package walkRoot scoping in `coverageGate` / `packagesWithTests`) is in the current `next/magefile.go`. Collapse moves this same file to root. No regression risk. |
| 14 | DROP_5c + DROP_6 code regression after collapse | REFUTED | A6.5.3.2 `mage check` PASS gates this — if `internal/ports/` or `internal/adapters/log/{noop,slog}/` fail, the drop fails. Implicit but adequate coverage. |
| 15 (own) | CLAUDE.md occurrence undercount | CONFIRMED LOW | See CE-3. |
| 16 (own) | `.gitignore` `/hylla` dead entry | CONFIRMED LOW | See CE-5. |
| 17 (own) | `cover.out` gitignore proactive coverage | CONFIRMED LOW | See CE-6. |

---

### Verdict — overall

**FAIL.** One CRITICAL counterexample (CE-1, CI hard-failure post-collapse) and one CONFIRMED counterexample (CE-2, SPEC lines 1752/1757 mis-routing). Three CONFIRMED-LOW audit-quality issues (CE-3/5/6). Plan requires R2 revisions before build can start.

**Required R2 revisions:**
1. CE-1 (CRITICAL) — Either add a droplet 6.5.5 (or fold into 6.5.4) to either (a) update `ci.yml` to drop `mage bootstrap` + `mage checkLive` steps, OR (b) extend rebuild's magefile to define `Bootstrap` + `CheckLive`. Option (a) is `[[always-lean-clean-consistent]]`-preferred.
2. CE-2 — Add SPEC.md lines 1752, 1757 to 6.5.4's update list. Change `next/desktop/` → `desktop/` (or strike path; let DROP_8F choose).

**Recommended R2 revisions:**
3. CE-3 — Fix CLAUDE.md occurrence count in audit summary (≥6, not 3).
4. CE-4 — Add `magefile.go:215` to 6.5.3 paths.
5. CE-5 — Add removal of `.gitignore` `/hylla` entry to 6.5.2 scope.
6. CE-6 — Add proactive `cover.out` line to `.gitignore` in 6.5.2.

After R2 absorption, this plan is sound. The droplet sequencing (1 delete-old → 2 move-new → 3 module-rename + mage check gate → 4 forward-doc updates) is the right shape. The mage-check skip semantics on 6.5.1/6.5.2 are correctly justified. Per-file edit over global sed (A6.5.3.4) is right discipline. Strict sequential ordering is intrinsic and correctly called out.

### Hylla Feedback

N/A — review touched markdown / SPEC / config / non-Go magefile content + read Go files only for import-block inspection (no Hylla query productive for that). Hylla is Go-only and this drop's surface is structural / config / docs.
