# DROP_6.5 Plan-QA Falsification — Round 2

## Round 2 (Falsification)

**Reviewer:** go-qa-falsification-agent (opus)
**Date:** 2026-05-18
**Verdict:** FAIL (LOW) — R1's 9 findings (2 critical, 7 low/medium) all materially absorbed by R2 planner edits; the absorption is structurally sound. Three new R2 issues surfaced — one MEDIUM (incomplete AC enforcement on F2 absorption) and two LOW (one redundant gitignore entry from CE-6 absorption, one missing AC backstop for `hylla-next` / `source_dir` strings in CLAUDE.md). Recommend R3 absorption pass; gaps are tight and the plan otherwise reads ship-ready.

**Reviewer evidence basis:** Direct Reads against `PLAN.md` (the drop's PLAN.md + project-root PLAN.md), `SPEC.md` (lines 210-235, 1745-1770), `CLAUDE.md` (lines 65-90, 200-210), `.gitignore` (full), `.github/workflows/ci.yml` (full), `next/magefile.go` (lines 38-52 + 210-225), `next/internal/core/artifact_ref.go` (lines 20-35), `next/README.md` (lines 1-25), `PLAN_QA_PROOF.md` + `PLAN_QA_FALSIFICATION.md` (R1 findings). `rg` evidence for occurrence counts on `next/` and `hylla-next` across the candidate doc set. No Hylla queries (this drop's surface is structural / config / docs; Hylla is Go-only and not productive here).

---

### Section 0 — SEMI-FORMAL REASONING (orchestrator-facing only; not duplicated below)

(See orchestrator response for full 4-pass Section 0 block. This file carries the finalized certificate per project convention.)

---

### R1 absorption verification (R1 issues × R2 status)

| R1 # | Finding | R2 absorption | Status |
|---|---|---|---|
| **CE-1 (CRITICAL)** | CI YAML `mage bootstrap` + `mage checkLive` undefined | 6.5.4 paths added ci.yml scope: drop `mage bootstrap` (line 99 + LLM-job copies) + `mage checkLive` (lines 207/305). AC A6.5.4.4: `rg "mage bootstrap" ci.yml` → 0 AND `rg "mage checkLive" ci.yml` → 0. | **PASS** — AC catches all 3 `mage bootstrap` instances (lines 99/153/251) + both `mage checkLive` (207/305). |
| **CE-2 (CONFIRMED)** | SPEC 1752/1757 `next/desktop/` mis-routed as stil-solid | 6.5.4 paths: lines 1752/1757 added; change `next/desktop/` → `desktop/`. AC A6.5.4.2 covers via `rg "next/" SPEC.md` → 0. | **PASS** — `rg -on "next/" SPEC.md` confirms exactly 5 matches: lines 216/226/228 + 1752/1757. All in scope. |
| **CE-3 (LOW)** | CLAUDE.md occurrence count undercount | Audit summary updated: "≥6 occurrences across 3 sections" (was "3 occurrences"). AC A6.5.4.1 backstop unchanged (`rg "next/" CLAUDE.md` → 0). | **PASS** — `rg -on "next/" CLAUDE.md` confirms 7 matches across 3 lines (69×4, 75×1, 206×2). AC catches all. |
| **CE-4 (LOW)** | magefile.go:215 `hylla-next` substring | 6.5.3 paths now lists line 215 explicitly. AC A6.5.3.1 (`rg "hylla-next" magefile.go` → 0) is the gate. | **PASS** — line 215 comment `github.com/evanmschultz/hylla-next/cmd/hylla` confirmed; AC catches. |
| **CE-5 (LOW)** | `.gitignore` `/hylla` dead entry | 6.5.2 paths now lists `/hylla` removal (line 53). AC A6.5.2.4 (`rg "^/hylla$" .gitignore` → 0) added. | **PASS** — `.gitignore:53` confirmed `/hylla`. AC catches. |
| **CE-6 (LOW)** | `cover.out` not gitignored | 6.5.2 paths adds `cover.out` to .gitignore. AC A6.5.2.4 (`rg "^cover\.out$" .gitignore` → 1) added. | **PASS-WITH-CE** — see R2-CE-B below: existing `*.out` wildcard on `.gitignore:12` already gitignores `cover.out`. Absorption is correct in spirit but introduces a redundant entry. |
| **F1 (MEDIUM)** | artifact_ref.go:27 godoc gap | 6.5.3 paths now explicitly lists `internal/core/artifact_ref.go` line 27 update. AC A6.5.3.1 (`rg "hylla-next" internal/` → 0) is the gate. | **PASS** — line 27 godoc string `"github.com/evanmschultz/hylla-next"` confirmed; AC catches. |
| **F2 (MEDIUM)** | Root PLAN.md lines 19+25 missing | 6.5.4 paths now lists root PLAN.md with explicit "lines 19+25 forward-looking; lines 40/41/49 historical DO NOT TOUCH". AC A6.5.4.3 (`rg "next/" PLAN.md` from root → 0). | **PASS-WITH-CE** — see R2-CE-A below: AC `rg "next/" PLAN.md → 0` does NOT enforce "historical rows untouched"; a builder over-eager on lines 40/41/49 would still pass. |
| **F3 (LOW)** | A6.5.4.5 `mage check` markdown-only contradiction | A6.5.4.5 reused for README content claim; new A6.5.4.7 replaces with `git diff --stat HEAD` for `.go` count zero. | **PASS** — A6.5.4.5/7 reshuffle correct; no mage-check on markdown-only droplet. |
| **F4 minor** | next/cover.out "skip" alternative vs A6.5.2.2 | Tightened to "plain `mv` or `rm` — file must leave `next/` either way so `next/` can be deleted". | **PASS** — either choice satisfies A6.5.2.2 (next/ empty). Builder discretion is acceptable; no further pinning needed. |

R1 absorption: 9 of 9 issues structurally addressed. Two carry forward as R2 CEs because the absorption introduces or fails to fully close net-new issues.

---

### R2-CE-A (MEDIUM CONFIRMED) — AC A6.5.4.3 does not enforce "historical drop rows untouched"

**Attack family:** Incomplete AC enforcement on absorbed scope.

**Plan claim:** 6.5.4 paths line 149-152 — "Line 19 area: `next/` reference in Branch Context row → remove `next/` framing post-collapse; Line 25 area: `next/` reference in Hylla Self-Ingest row → update to root-relative path; Lines 40/41/49: historical drop rows — DO NOT TOUCH". AC A6.5.4.3: "`rg \"next/\" PLAN.md` from project root — lines 19+25 (Branch Context + Self-Ingest) show no `next/` path references; historical drop rows (lines 40/41/49) untouched."

**Evidence (project-root PLAN.md, read in full):**
- Line 19: `next/` in Branch Context paragraph (forward-looking, in scope).
- Line 25: `next/` + `hylla-next` in Hylla Self-Ingest artifact bullet (forward-looking, in scope).
- Line 40: `next/` inside historical DROP_3 row text (historical, OUT of scope).
- Line 41: `next/internal/core/` inside historical DROP_4 row text (historical, OUT of scope).
- Line 49: `next/` in `## Notes` history bullet about DROP_3 scaffolding being first cascade Go drop (historical, OUT of scope).

**Trace:** A builder following the path narrative correctly updates lines 19 + 25 and leaves 40/41/49 alone. AC `rg "next/" PLAN.md → 0` then FAILS (lines 40/41/49 still contain `next/`). To make AC PASS, builder would have to either:
(a) update lines 40/41/49 too — violating the path narrative's "DO NOT TOUCH" rule and rewriting drop history, OR
(b) accept AC FAIL with manual justification.

The AC and the narrative directly contradict. After R2 absorption the contradiction is now durable in the plan: the path narrative says "5 lines: update 2, leave 3 untouched"; the AC says "rg returns 0 matches" which requires updating all 5.

**Conclusion (CONFIRMED MEDIUM):** AC A6.5.4.3 must be rewritten. Two acceptable shapes:

- (a) Split into two ACs: `rg -n "next/" PLAN.md | head -5` returns ONLY lines 40/41/49 (historical untouched, forward-looking updated); plus a path-specific check on lines 19+25 (forward-looking updated).
- (b) Change AC to a structured diff check: `git diff HEAD PLAN.md` shows only forward-looking sections changed; historical rows in DROP_3/4 sections + Notes bullet are byte-identical.

(b) is `[[always-lean-clean-consistent]]`-preferred — it enforces the narrative directly. Builder reads diff, verifies forward-looking-only changes, AC passes.

**Severity:** MEDIUM — the AC is the build-QA gate; an AC that contradicts the narrative is a latent silent-failure mode. Recommend R3 absorption.

---

### R2-CE-B (LOW CONFIRMED) — CE-6 absorption introduces redundant `cover.out` gitignore entry

**Attack family:** R2 absorption introduces net-new dead-config detritus.

**Plan claim:** 6.5.2 paths line 100 — ".gitignore — three edits: (1) `/next/bin/` entry → `/bin/`; (2) remove dead `/hylla` entry (line 53); (3) add `cover.out` line (below existing `coverage.out` entry)". AC A6.5.2.4: "`rg \"^cover\\.out$\" .gitignore` — one match." Notes line 178: "`cover.out` is now explicitly added to `.gitignore` in 6.5.2 (proactive; rebuild's `mage check` writes it to root on every run; without the gitignore entry a careless `git add .` would commit it). The existing `coverage.out` entry does not cover `cover.out`."

**Evidence (.gitignore, read in full):**
- Line 11-12: `# Output of the go coverage tool, specifically when used with LiteIDE\n*.out`.
- Line 62: `coverage.out`.

The `*.out` wildcard on line 12 is a gitignore pattern that matches ANY file ending in `.out` at ANY directory depth (gitignore default behavior; no leading slash anchor, no negation). This already gitignores:
- `cover.out` (rebuild magefile's coverage output)
- `coverage.out` (old-tree magefile's coverage output)
- Any future `*.out` file

The R1 falsification CE-6 evidence and R1 proof minor finding both claimed "`.gitignore` line 62: `coverage.out` — does NOT match `cover.out`" — but both reviewers missed the upstream `*.out` wildcard on line 12. The planner inherited the incorrect premise into R2.

**Trace:** Builder follows R2 absorption and adds `cover.out` to .gitignore (per A6.5.2.4). Resulting state:
- Line 12: `*.out` (matches both)
- Line 62: `coverage.out` (redundant — already matched by line 12)
- New line (~63): `cover.out` (redundant — already matched by line 12 AND by line 62's neighborhood pattern)

Two redundant entries post-R2; one pre-existing (`coverage.out`), one new (`cover.out`). Violates `[[always-lean-clean-consistent]]` Rule 6 by adding dead config.

Note: this is NOT a build-time correctness break. `cover.out` IS gitignored either way (via `*.out`). The redundancy is a clean-consistency issue.

**Conclusion (CONFIRMED LOW):** Recommend R3 absorption — either:

- (a) Remove CE-6 absorption from 6.5.2 entirely. Update plan notes to acknowledge `*.out` already covers it. Optionally also remove the dead `coverage.out` line 62 alongside the `/hylla` line 53 removal (one cleanup pass) — `[[always-lean-clean-consistent]]`-preferred since both lines are already redundant with `*.out`.
- (b) Keep the absorption but tighten Notes (line 178) to acknowledge `*.out` coverage AND explain why an explicit `cover.out` line is still desirable (e.g., grep-discoverability for the rebuild's specific coverage filename). This is the weaker option; explicit beats redundant only when explicit adds documentation value, which is marginal here.

(a) is cleaner. Bonus: removing `coverage.out` line 62 is a clean tidying that fits 6.5.2's "delete dead old-tree gitignore detritus" theme alongside `/hylla` removal.

**Severity:** LOW — clean-consistency principle; not a build break.

---

### R2-CE-C (LOW CONFIRMED) — CLAUDE.md AC A6.5.4.1 misses `hylla-next` + `source_dir="next"` strings

**Attack family:** Incomplete AC backstop on multi-string absorption.

**Plan claim:** 6.5.4 paths line 141-144 — "CLAUDE.md — all `next/` references in forward-looking sections updated (≥6 occurrences across 3 sections): ... 3. Hylla Self-Ingest section (lines 75/78 area): update `source_dir` / `next/` references; `github.com/evanmschultz/hylla-next` artifact ref → `github.com/evanmschultz/hylla` (rebuild artifact is now same as main artifact post-collapse)". AC A6.5.4.1: "`rg \"next/\" CLAUDE.md` — zero matches. All ≥6 forward-looking occurrences updated (3 sections: Branch Context, CLI subcommand test gate, Hylla Self-Ingest)."

**Evidence (CLAUDE.md, read directly + `rg`):**
- Line 75: `**Rebuild artifact**: github.com/evanmschultz/hylla-next@polyglot-foundation — ingested from the next/ subdirectory of this worktree (source_dir + artifact_id override on hylla_ingest).` — contains `next/`, `hylla-next`, both flagged by path narrative.
- Line 78: `Ingest invocation hint (rebuild artifact): hylla_ingest(source_url="https://github.com/evanmschultz/hylla.git", ref=<commit-hash>, branch="polyglot-foundation", artifact_id="github.com/evanmschultz/hylla-next", source_dir="next", enrichment_mode="full_enrichment").` — contains `hylla-next` and `source_dir="next"` (NO trailing slash → NOT matched by `rg "next/"`).

`rg "hylla-next" CLAUDE.md` returns 2 matches (lines 75, 78). `rg "next/" CLAUDE.md` returns 3 matches (lines 69, 75, 206). Line 78 contains `hylla-next` and `source_dir="next"` but NO `next/` literal.

**Trace:** Builder updates line 75 (caught by `next/` rg) and line 206 (caught by `next/` rg) and line 69 (caught by `next/` rg) — all good. But line 78's `source_dir="next"` and `artifact_id="github.com/evanmschultz/hylla-next"` are NOT caught by AC A6.5.4.1's `rg "next/"` check. If builder relies on AC as the gate (rather than reading the path narrative carefully), line 78 silently survives.

**Conclusion (CONFIRMED LOW):** AC A6.5.4.1 needs a second backstop. Recommend either:

- (a) Add explicit AC backstop: `rg "hylla-next" CLAUDE.md` → 0 matches. Catches lines 75 + 78.
- (b) Add explicit AC backstop: `rg "source_dir.*next" CLAUDE.md` → 0 matches. Catches line 78's `source_dir="next"` string.
- (c) Both (a) AND (b) for thorough coverage. The Hylla Self-Ingest section currently uses three distinct stale strings (`next/`, `hylla-next`, `source_dir="next"`); a single rg backstop catches only one of three.

(c) is cleanest. Adds two AC bullets; trivial planner edit.

**Severity:** LOW — narrative is correct; missing the AC backstop means builder must read narrative carefully. Realistic builders do this, so practical risk is low. Adding the backstop closes the gap with no downside.

---

### Attack-family exhaustion summary (R2-specific surfaces from orchestrator prompt)

| # | Attack | Result | Reason |
|---|--------|--------|--------|
| 1 | CE-1 CI YAML absorption completeness (multiple `mage bootstrap` instances) | EXHAUSTED — REFUTED | `rg -n "mage bootstrap\|mage checkLive" ci.yml` confirms exactly 3 + 2 instances. AC A6.5.4.4 (rg → 0) catches all 5. No missed instances. |
| 2 | CE-2 SPEC.md absorption depth (other `next/` refs missed) | EXHAUSTED — REFUTED | `rg -on "next/" SPEC.md` returns exactly 5 matches: lines 216/226/228/1752/1757. All 5 in 6.5.4 scope. No hidden references. |
| 3 | CE-3 audit-summary correction adequacy | REFUTED | AC A6.5.4.1 backstop catches all 7 `next/` matches across 3 lines (69×4, 75×1, 206×2). Summary count is informational only. |
| 4 | CE-4 magefile.go:215 absorption | REFUTED | Line 215 confirmed; AC A6.5.3.1 (`rg "hylla-next" magefile.go` → 0) catches. Redundant path-list addition is defensive but not load-bearing. |
| 5 | CE-5 `.gitignore` consolidation completeness (3 edits) | REFUTED | A6.5.2.4 checks all 3: `^/next/bin/$` → 0, `^/hylla$` → 0, `^cover\.out$` → 1. (cover.out redundancy flagged separately in R2-CE-B.) |
| 6 | F1 artifact_ref.go:27 godoc backstop | REFUTED | AC A6.5.3.1 (`rg "hylla-next" go.mod internal/ cmd/ magefile.go` → 0) catches godoc strings regardless of placement (godoc is content in a `.go` file, covered by `rg internal/`). |
| 7 | F2 root PLAN.md "historical untouched" enforcement | **CONFIRMED MEDIUM** | See R2-CE-A above. AC contradicts narrative. |
| 8 | F3 mage-check removal verifiability | REFUTED | A6.5.4.7 (`git diff --stat HEAD` for zero `.go` files) is yes/no-verifiable via stdout count parsing. Clean replacement. |
| 9 | F4 cover.out determinism (mv vs rm) | REFUTED | Both `mv` and `rm` satisfy A6.5.2.2 (next/ empty). cover.out is gitignored via `*.out` either way (see R2-CE-B); builder discretion is acceptable. |
| 10 | 6.5.4 disproportionate growth | REFUTED | 6.5.4 covers 7 files of markdown/config find-replace work — well within single-builder atomicity for a no-Go-compile droplet. `[[no-mage-gate-for-markdown-droplets]]` standing rule applies. |
| 11 | Recursive-CE risk on SPEC 1752/1757 absorption | REFUTED | SPEC 1756 (DROP_8F creates `desktop/`) + 1757 (DROP_9F wires GraphView in `desktop/`) are internally consistent post-rename. No dangling references. |
| 12 (own) | CE-6 absorption introduces redundant gitignore entry | **CONFIRMED LOW** | See R2-CE-B above. `*.out` line 12 already gitignores `cover.out`. |
| 13 (own) | CLAUDE.md `hylla-next` / `source_dir="next"` AC backstop | **CONFIRMED LOW** | See R2-CE-C above. AC A6.5.4.1 catches only `next/` literal; misses `hylla-next` (lines 75/78) and `source_dir="next"` (line 78). |
| 14 (own) | Forward-looking docs at root missed | REFUTED | `rg -l "next/\|hylla-next"` across all top-level `.md` files returns: CLAUDE.md, PLAN.md, SPEC.md, SESSION_HANDOFF.md. First three in scope. SESSION_HANDOFF.md is a historical 2026-05-14 DROP_5.3-era session-handoff doc, stale-by-design; not a forward-looking doc. Acceptable scope. (Could be a NIT to explicitly mention SESSION_HANDOFF.md as out-of-scope-historical in plan Notes.) |
| 15 (own) | next/README.md content rewrite scope creep | REFUTED | Existing content (lines 1-25 read) is entirely about WHY `next/` exists — content rewrite is necessary, not optional. R1 already exhausted; R2 keeps the rewrite scope. |
| 16 (own) | golangci/goreleaser stale refs | REFUTED | `rg "next/\|hylla-next" .golangci.yml .goreleaser.yml` returns 0. Defensive AC A6.5.4.6 is correctly defensive. |

---

### Diminishing-returns assessment

The R2 absorption is **structurally sound** across all 9 R1 findings. The remaining gaps are:

- **One MEDIUM (R2-CE-A)** — F2 AC enforcement gap that creates a contradiction between path narrative and AC backstop. Recommend R3 to harden.
- **Two LOW (R2-CE-B, R2-CE-C)** — CE-6 absorption introduces a redundant gitignore entry (cover.out already covered by `*.out`); CLAUDE.md AC missing backstops for `hylla-next` + `source_dir="next"` strings.

These are tight gaps. Per the standing rule (`[[NITs are first-class fixes]]`) all three should be absorbed in R3 by default — they're in-drop fix-in-place candidates, not REFINEMENTS.md deferrals. None are scope-broadening or contradiction-introducing; all are surgical AC tightenings or single-line plan-text edits.

Per the diminishing-returns directive from the orchestrator prompt: had only LOW-NIT-stylistic attacks landed, this round would be a clean PASS. Because R2-CE-A is MEDIUM (AC-vs-narrative direct contradiction, creates silent-failure mode), the verdict is FAIL-LOW with targeted R3 ask.

---

### Required R3 absorptions

1. **R2-CE-A (MEDIUM)** — Rewrite AC A6.5.4.3 to enforce "historical rows untouched" alongside "forward-looking rows updated". Recommended shape: `git diff HEAD PLAN.md` shows only forward-looking sections (lines ~17-26) changed; DROP_3/4 rows (lines 40/41) and Notes bullet (line 49) byte-identical.

### Recommended R3 absorptions

2. **R2-CE-B (LOW)** — Remove the `cover.out` add from 6.5.2's .gitignore edits (already covered by `*.out` line 12). Optionally also remove the pre-existing redundant `coverage.out` line 62 in the same edit cluster (clean-consistent tidying alongside `/hylla` line 53 removal). Update 6.5.2 Notes accordingly.

3. **R2-CE-C (LOW)** — Add two AC backstops to A6.5.4.1: (a) `rg "hylla-next" CLAUDE.md` → 0 matches; (b) `rg "source_dir.*next" CLAUDE.md` → 0 matches. Closes line 78 coverage gap.

After R3 absorption, this plan is ship-ready. The droplet sequencing, scope partitioning, sequential `blocked_by` chain, and intermediate-non-compile-state acceptance remain correctly designed. Only the AC backstops need tightening.

---

### Verdict — overall

**FAIL (LOW)** — One MEDIUM CE + two LOW CEs net-new in R2. R1 absorption itself is structurally sound (9 of 9 issues addressed). Targeted R3 absorption pass should close.

---

## Hylla Feedback

None — this review touched markdown / SPEC / config / `.gitignore` / non-Go magefile content and only read Go source lines for embedded-string-literal evidence inspection (no graph-query angle productive for that). Hylla is Go-only and this drop's surface is structural / config / docs; standing rule per CLAUDE.md "Non-Go code" routes through Read / Grep / Glob directly.
