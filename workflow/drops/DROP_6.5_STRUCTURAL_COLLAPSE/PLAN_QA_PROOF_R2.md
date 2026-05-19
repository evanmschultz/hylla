# DROP_6.5 — PLAN-QA PROOF REVIEW

## Round 2 (Proof)

**Reviewer:** go-qa-proof-agent (Opus)
**Round:** 2
**Date:** 2026-05-18
**Verdict:** PASS (1 LOW advisory)
**Plan reviewed:** `workflow/drops/DROP_6.5_STRUCTURAL_COLLAPSE/PLAN.md` (post-R1 absorption)

---

### Premise

R1 (PROOF + FALSIFICATION) produced 9 findings the planner agreed to absorb:

- **CE-1 (CRIT)** — CI YAML invokes `mage bootstrap` + `mage checkLive` (undefined in rebuild magefile).
- **CE-2 (MED)** — SPEC.md lines 1752/1757 `next/desktop/` references are Hylla's own paths, not stil-solid.
- **CE-3 (LOW)** — CLAUDE.md `next/` occurrence count undercounted in Audit Summary.
- **CE-4 (LOW)** — `magefile.go:215` comment contains `hylla-next/cmd/hylla` not in 6.5.3 paths.
- **CE-5 (LOW)** — `.gitignore` `/hylla` stale entry not addressed.
- **CE-6 (LOW)** — `cover.out` should be added to `.gitignore` proactively.
- **F1 (MED)** — `internal/core/artifact_ref.go:27` godoc rename gap.
- **F2 (MED)** — root `PLAN.md` lines 19+25 missing from 6.5.4 scope.
- **F3 (LOW)** — A6.5.4.5 `mage check` contradicts markdown-only droplet rule.
- **F4 (MINOR wording)** — `cover.out` "skip" too soft; `next/` must be empty.

This R2 review verifies every absorption landed concretely in the plan.

---

### Per-finding absorption verification

| # | Absorption Claim | Evidence in `PLAN.md` | Pass |
|---|---|---|---|
| CE-1 | `.github/workflows/ci.yml` in 6.5.4 paths; drop `mage bootstrap` + `mage checkLive` refs | Lines 153–155 list `.github/workflows/ci.yml` as path with explicit scope text dropping bootstrap (line 99) + checkLive (lines 207/305) jobs. A6.5.4.4 enforces `rg "mage bootstrap" ci.yml` and `rg "mage checkLive" ci.yml` both return **zero matches** (lines 164). | ✓ |
| CE-2 | SPEC.md 1752/1757 in 6.5.4 paths; `next/desktop/` → `desktop/` | Lines 147–148 explicitly list "Line 1752: `next/desktop/` → `desktop/` (Hylla rebuild's own Wails wiring path; not stil-solid)" and "Line 1757: `next/desktop/` → `desktop/` (same — DROP_9F graph view wiring path)". A6.5.4.2 enforces `rg "next/" SPEC.md` zero matches (line 162). | ✓ |
| CE-3 | CLAUDE.md count corrected to ≥6 with line breakdown | Audit Summary line 56: "≥6 occurrences of `next/` across 3 forward-looking sections: Branch Context § (line 69 ×3 + line 75 ×1), CLI subcommand test gate § (line 206 ×2)." Cross-checked on disk: `rg -o "next/" CLAUDE.md \| wc -l` = 7. The "≥6" floor is satisfied. | ✓ |
| CE-4 | 6.5.3 paths/scope explicitly include `magefile.go:215` | Line 126 droplet 6.5.3 paths: "also update line 215 comment `github.com/evanmschultz/hylla-next/cmd/hylla` → `github.com/evanmschultz/hylla/cmd/hylla` (coverage-profile example in comment; caught by A6.5.3.1 `rg \"hylla-next\" magefile.go` gate)". Cross-checked on disk: `next/magefile.go:215` contains the cited string. | ✓ |
| CE-5 | 6.5.2 .gitignore scope includes `/hylla` removal; A6.5.2.4 `rg "^/hylla$"` zero | Line 100 path entry (2): "remove dead `/hylla` entry (line 53)". A6.5.2.4 (line 106): "`rg \"^/hylla$\" .gitignore` — zero matches". Cross-checked: `.gitignore:53` currently contains `/hylla`. | ✓ |
| CE-6 | 6.5.2 .gitignore scope includes `cover.out` ADD; A6.5.2.4 `rg "^cover\.out$"` one match | Line 100 path entry (3): "add `cover.out` line (below existing `coverage.out` entry)". A6.5.2.4: "`rg \"^cover\\.out$\" .gitignore` — one match". | ✓ |
| F1 | 6.5.3 paths include `internal/core/artifact_ref.go:27` godoc rename | Line 117 droplet 6.5.3 paths: "`internal/core/artifact_ref.go` — update line 27 godoc example string from `\"github.com/evanmschultz/hylla-next\"` to `\"github.com/evanmschultz/hylla\"` (godoc, not test data; NOT exempt)". Cross-checked: `next/internal/core/artifact_ref.go:27` contains the cited string. | ✓ |
| F2 | 6.5.4 paths include root `PLAN.md` 19+25; historical drop rows untouched | Lines 149–152 droplet 6.5.4 paths: "Line 19 area: `next/` reference in Branch Context row → remove `next/` framing post-collapse", "Line 25 area: `next/` reference in Hylla Self-Ingest row → update to root-relative path", "Lines 40/41/49: historical drop rows — DO NOT TOUCH". A6.5.4.3 (line 163) enforces both: forward-looking lines have no `next/`, historical rows untouched. Cross-checked: root PLAN.md lines 19, 25 contain `next/`; lines 40, 41, 49 are historical drop entries. | ✓ |
| F3 | A6.5.4.5 mage-check REPLACED with A6.5.4.7 git-diff-stat zero-go-files | Line 159 droplet 6.5.4: "Packages: N/A — markdown/config only. No `mage check` required." A6.5.4.5 (line 165) is now a README.md descriptive AC (not a `mage check` invocation). A6.5.4.7 (line 167): "`git diff --stat HEAD` (or equivalent) for this droplet's commit shows zero `.go` files in the diff. Markdown/YAML/config only. Phase 6 L1-close `mage check` is the compilation gate." Per memory rule `feedback_no_mage_gate_for_markdown_droplets.md`, this is the correct gate shape. | ✓ |
| F4 | 6.5.2 cover.out path tightened: `next/` MUST be empty post-droplet | Line 97 path entry: "if not tracked, plain `mv` or `rm` — file must leave `next/` either way so `next/` can be deleted". A6.5.2.3 (line 105) enforces: "if tracked, `cover.out` appears at root in `git status` as a rename; if untracked, file was moved or removed so `next/` is clean." A6.5.2.2 (line 104) backstops: "No `next/` directory present." Three-layer enforcement. | ✓ |

---

### State + structural checks

| Check | Result |
|---|---|
| `**State:** planning` (line 3) | ✓ planning |
| No R2 rollup line interposed at top of `## Planner` | ✓ Line 17 (`## Planner`) → line 18 blank → line 19 `### Audit Summary (Phase 1 evidence)` — no rollup interposed. |
| All droplets still `state: todo` | ✓ Lines 70, 90, 114, 139 — all four droplets remain `todo`. |
| `blocked_by` chain intact | ✓ 6.5.1: `—`; 6.5.2: `6.5.1`; 6.5.3: `6.5.2`; 6.5.4: `6.5.3`. Strict sequential chain confirmed (line 182 reaffirms). |

---

### Cross-tree evidence cross-check (sanity)

| Claim | On-disk reality | Match |
|---|---|---|
| CLAUDE.md `next/` ≥6 | `rg -o "next/" CLAUDE.md \| wc -l` = 7 | ✓ |
| SPEC.md 1752/1757 contain `next/desktop/` | Read confirmed both lines have `next/desktop/` | ✓ |
| `.gitignore:53` = `/hylla` | Confirmed; line 53 = `/hylla` | ✓ |
| `.gitignore` lacks `cover.out` (only `coverage.out` line 62) | Confirmed | ✓ |
| `next/internal/core/artifact_ref.go:27` has `hylla-next` godoc | Confirmed | ✓ |
| `next/magefile.go:215` has `github.com/evanmschultz/hylla-next/cmd/hylla` | Confirmed | ✓ |
| root `PLAN.md:19` + `PLAN.md:25` reference `next/` | Confirmed | ✓ |
| `ci.yml` has `mage bootstrap` + `mage checkLive` lines | Confirmed (5 matches: 99, 153, 207, 251, 305 — A6.5.4.4 contract is total-zero, catching all five) | ✓ |

---

### 1. Findings

#### Advisory (LOW)

- 1.1 [Axis: spec-conformance] [severity: low] Audit Summary line 56 contains historical wording: "The audit originally cited '3 occurrences' conflating section count with occurrence count..." → `PLAN.md:56` → per memory rule `feedback_plan_docs_living_only.md` (no "resolved by prior discussion" rollups), rewrite as a pure current-state statement, e.g. "CLAUDE.md has ≥6 `next/` occurrences across 3 forward-looking sections (Branch Context § line 69 ×3 + line 75 ×1, CLI subcommand test gate § line 206 ×2); the `rg \"next/\" CLAUDE.md` AC backstop (A6.5.4.1) catches all of them." This is a wording tweak inside the audit, not a structural defect; AC contracts are unaffected. Does not block PASS.

### 2. Missing Evidence

None. Every claim in the plan was either backed by explicit AC backstop or verified against on-disk tree state.

### 3. Summary

**PASS.**

All 9 R1 findings (CE-1..6, F1..F4) are concretely absorbed into PLAN.md with both path-list inclusion AND AC backstop. Cross-checked against on-disk reality: every cited file/line/string exists where the plan says it does. State remains `planning`; no R2 rollup line at top of `## Planner`; sequential `blocked_by` chain intact.

One LOW-severity advisory on stylistic wording inside the Audit Summary (forward-looking-only rule). Not a blocker.

Falsification sibling fires in parallel.

---

## Hylla Feedback

N/A — action item touched non-Go files only (PLAN.md markdown review). Evidence-gathering used `Read` for markdown and `rg` for line-counts; Hylla MCP not invoked because target artifacts are markdown + YAML + gitignore + go source files queried by exact line number (Read tool is the correct primitive for that).

---

## TL;DR

- **T1** — Verdict: **PASS** with one LOW-severity stylistic advisory (Audit Summary line 56 contains historical "originally cited" wording violating the forward-looking-only rule; does not block).
- **T2** — All 9 R1 findings (CE-1..6 + F1..F4) concretely absorbed: each has both path-list inclusion AND AC backstop in PLAN.md.
- **T3** — Cross-tree evidence cross-checked: every cited file/line/string (CLAUDE.md `next/` count = 7 ≥ 6, SPEC.md 1752/1757, `.gitignore:53`, `artifact_ref.go:27`, `magefile.go:215`, root `PLAN.md:19/25`, `ci.yml` mage refs) confirmed against on-disk tree state.
