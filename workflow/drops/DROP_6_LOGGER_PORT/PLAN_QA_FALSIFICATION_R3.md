---
drop: DROP_6_LOGGER_PORT
pass: plan-qa-falsification
round: 3
date: 2026-05-18
agent: go-qa-falsification-agent
verdict: PASS
---

# DROP_6 — Plan-QA Falsification (Round 3)

**Verdict:** PASS (zero unmitigated HIGH/MED counterexamples; 1 LOW CONFIRMED advisory + 1 editorial advisory).
**Round:** 3
**Reviewer:** go-qa-falsification-agent
**Date:** 2026-05-18
**Plan under review:** `workflow/drops/DROP_6_LOGGER_PORT/PLAN.md` after R3 absorption of R2 findings:
- Attack-9 absorbed: removed R2 rollup line at top of `## Planner` (forward-looking-only restored).
- Attack-4 absorbed: added `rg --type go` scoping to all four flagged ACs (6.2 A6, 6.3 A7, 6.3 A8, 6.3 A11, 6.4 A5).
- Attack-3 absorbed: extended 6.3 A8 alternation from 6 → 10 loggers (added `inconshreveable/log15`, `apex/log`, `op/go-logging`, `golang.org/x/exp/slog`).
- Attack-2 skipped per Decision-block (rationale adequate-but-could-be-tighter is not a correctness blocker; preserved).

**Authority docs read directly this round:**
- `workflow/drops/DROP_6_LOGGER_PORT/PLAN.md` (post-R3 — full read).
- `workflow/drops/DROP_6_LOGGER_PORT/PLAN_QA_FALSIFICATION_R2.md` (R2 verdict + CE/Attack texts for delta anchoring).
- `workflow/drops/DROP_6_LOGGER_PORT/PLAN_QA_FALSIFICATION.md` (R1 verdict + CE-1/CE-2/CE-3 texts for cross-reference).

---

## Round 3 (Falsification)

### Scope of R3 review

R3 attacks the post-R3-absorption plan against the 10 attack surfaces enumerated in the spawn brief, plus the Section 0 self-attack pass. R3's job:
1. Confirm R3 absorptions landed cleanly (Attack-3 list, Attack-4 scoping, Attack-9 rollup removal).
2. Confirm Attack-2 skip is intentional and the Decision-block content is preserved.
3. Confirm NO new asymmetry or drift introduced by R3 edits.
4. Sanity-check regex correctness on the broadened pattern.
5. Self-attack the verdict.

---

### Attack-1 (REFUTED) — Attack-3 completeness re-check (loggers beyond major 10)

**Attack.** R3 extended 6.3 A8 alternation to 10 loggers. Are STILL OTHER common Go loggers missing?

**Attempt.** Spawn brief lists candidates: `tidwall/log`, `mgutz/logxi`, `daviddengcn/go-colortext`, legacy capitalized `Sirupsen/logrus`. Let me partition:

- `tidwall/log` — niche, low pkg.go.dev import counts. Beyond major-10 scope per spawn brief explicit allowance.
- `mgutz/logxi` — niche, archival. Beyond scope.
- `daviddengcn/go-colortext` — not a logger; a color-output helper. Not a §1.1.19 violation candidate.
- `hashicorp/go-hclog` — moderate-use in Vault/Consul ecosystem. The R2 falsification already raised this and accepted as beyond-major-10 (Attack-3 LOW advisory).

Per spawn brief: "Surface gaps but accept that the pattern can't be exhaustive — anything beyond the major 10 is acceptable scope."

The R3 pattern covers 10 named loggers, which exhausts the major-Go-logger ecosystem within the documented scope. Long-tail loggers (`hclog`, `tidwall/log`, `mgutz/logxi`) are out of scope by design (defense-in-depth at plan level; build-QA falsification re-runs broader checks per DROP_6 cascade discipline).

**Verdict: REFUTED.** R3 pattern is within the documented "major 10" scope. Long-tail gaps are out-of-scope by spawn brief allowance. No counterexample at LOW or above.

**Note (separate CE — see Attack-3 below):** the `sirupsen/logrus` case-folding axis IS in-scope (logrus is one of the major 10) and is a real implementation hole. Covered in Attack-3 below, not here.

---

### Attack-2 (REFUTED) — Test-file scope for §1.1.19 sentinel

**Attack.** R3's rg uses `--type go` scoping. `rg --type go` matches both `*.go` and `*_test.go` files. If a builder writes a `_test.go` test fixture with `import "github.com/charmbracelet/log"` (e.g., to compare old-tree behavior against rebuild behavior), is this OK or a §1.1.19 violation?

**Attempt.** SPEC §1.1.19 (re-read line 50 of PLAN.md §1 Evidence): "Logger backed by stdlib `log/slog`; no Charm-log or other third-party logger dependency in Hylla source. Falsifiable: any `github.com/charmbracelet/log` import OR any non-stdlib logger import in Hylla source."

Key phrase: "Hylla source." Under Go convention, `_test.go` files are part of the Go package source — they compile under `go test`, contribute to module-graph at test time, and require their imports to land in `go.mod`. Importing `github.com/charmbracelet/log` from a `_test.go` file pulls the dep into `go.mod`'s `require` list (or test-only `// indirect`), which IS a Hylla-source dep.

The intent: §1.1.19 is module-graph-level, not file-class-level. `--type go` scoping correctly catches both production and test imports. There is no carve-out for "test-only" imports because the dep manifest doesn't carve them out either.

**Verdict: REFUTED.** Test-file inclusion is correct per SPEC intent. No escape hatch needed; no §1.1.19 hole introduced.

---

### Attack-3 (CONFIRMED, LOW severity) — Case-folding gap on `Sirupsen/logrus` legacy form

**Attack.** R3 pattern uses lowercase `sirupsen/logrus`. The legacy capitalized form `Sirupsen/logrus` (canonical pre-2017) is still imported by older codebases and some stdlib-adjacent libraries. `rg` is case-sensitive by default. Does R3 pattern miss the capitalized form?

**Attempt.** String-match: pattern `sirupsen/logrus` (lowercase first char). Hypothetical import: `github.com/Sirupsen/logrus` (capital `S`). Default `rg` regex is case-sensitive. `s` ≠ `S`. Match fails.

**Concrete counterexample reproduction.** A builder copies a snippet from a legacy 2016-vintage Go project that uses the capitalized import:
```go
import "github.com/Sirupsen/logrus"
```
into `next/internal/adapters/log/slog/adapter.go`. R3 A8 pattern: `rg --type go "...|sirupsen/logrus|..." next/` produces 0 matches (case mismatch). AC A8 passes (false-negative). SPEC §1.1.19 universal clause IS violated (a non-stdlib logger import is in Hylla source) but the per-droplet sentinel doesn't catch it.

**Why this lands.** Spawn brief explicitly noted `Sirupsen/logrus` as a candidate. Spawn brief noted "beyond the major 10 is acceptable scope" — but logrus IS in the major 10 (it's listed in R3's pattern). This is not a beyond-scope long-tail miss; it's an in-scope implementation hole on a covered logger.

**Severity: LOW.** The risk is genuinely low because:
- Modern Go modules canonicalize to lowercase paths since the 2017 community migration.
- A builder importing from a 2016-vintage snippet would have to ignore standard Go tooling warnings (`gopls`/`go mod tidy` discourage the capitalized form).
- `go.mod` `require` directives canonicalize to the form Go modules resolves, which is typically lowercase.
- Build-level checks (`mage check` / `go mod tidy` at drop close) would surface the inconsistency at module-graph level.

But the AC's job is plan-level defense-in-depth, and this is a real gap.

**Mitigation paths (orchestrator's call):**
- **Option A:** Add `Sirupsen/logrus` explicitly to the alternation: `...|sirupsen/logrus|Sirupsen/logrus|...`.
- **Option B:** Use `rg -i --type go` (case-insensitive). Cost: may over-match unrelated strings; but on these specific module-path-shaped patterns, false-positives are unlikely.
- **Option C:** Defer to build-QA falsification per existing R2 cascade discipline — the build-QA pass re-runs broader checks anyway.

R3's current pattern is workable but has this documented in-scope hole. CONFIRMED LOW — does NOT raise verdict above PASS per the "no unmitigated HIGH/MED" gate.

---

### Attack-4 (REFUTED with editorial advisory) — Regex dot interpretation in module paths

**Attack.** R3 pattern includes `go.uber.org/zap`, `k8s.io/klog`, `golang.org/x/exp/slog`. The `.` is a regex metacharacter (matches any single char). Does this cause false-positives or false-negatives?

**Attempt.** rg default regex syntax (Rust regex). `.` matches any char (excluding newline unless `(?s)` flag). Pattern `go.uber.org/zap` matches:
- `go.uber.org/zap` ✓ (intended)
- `goXuberXorgYzap` ✓ (false-positive in theory)

Realistic false-positive in Go source code: near-zero. Go import paths are quoted strings with strict canonical form. No plausible Go identifier, comment, or string literal would naturally form `goXuberXorg/zap`-shaped accidents for arbitrary `X`/`Y` chars.

Realistic false-negative: zero. The `.` regex metachar is a SUPERSET of the literal `.` character, so the pattern still matches the intended path.

**Editorial advisory.** Per [[fail-loud-always]], strict regex correctness would escape: `go\.uber\.org/zap`. But in `rg` default syntax with `--type go` scoping, the unescaped form is functionally equivalent for this domain. Tightening to `rg -F` (literal-string mode with `|` alternation handled via `-e` per-pattern) would be cleaner but more verbose. Either form is defensible.

**Verdict: REFUTED on correctness.** No actual false-positive or false-negative under realistic Go-source content. Editorial preference (escape the dots or use `-F`) noted as a NIT-tier advisory — orchestrator may absorb into a future drop-style sweep if a pattern-correctness convention is established, but not a blocker.

---

### Attack-5 (REFUTED) — R3 rollup re-introduction check

**Attack.** R3 removed the R2 rollup line from `## Planner` opening (Attack-9 absorption). Did R3 accidentally introduce its OWN rollup (e.g., an "R3 absorption: ..." preamble) at top of `## Planner`?

**Attempt.** Read PLAN.md lines 29-32 verbatim:

```
## Planner

### §1 Evidence summary
```

Line 29: section header `## Planner`. Line 30: blank. Line 31: `### §1 Evidence summary` (immediate subsection header). Line 32: blank.

No "R3 absorption" prose between `## Planner` and `### §1 Evidence summary`. R3 cleanly opens with evidence-summary content — forward-looking-only restored.

Cross-check `§Notes` (lines 245-299): scan for "R3 absorbed" / "previously" / "fixed in R3" / similar historical prose. The §Notes section contains:
- Decision blocks (forward-looking design choices)
- Parallelization graph (forward-looking)
- Mage targets table (forward-looking)
- "SPEC §1.1.19 falsifiability gate" prose (forward-looking — describes current gate state, not historical contrast)
- "Hylla Feedback" section (process notes, not plan rollup)

No new rollup in §Notes either. R3 absorption is doctrinally clean per `[[plan-docs-living-only]]`.

**Verdict: REFUTED.** No rollup re-introduction. Forward-looking-only doctrine preserved.

---

### Attack-6 (REFUTED) — §Notes "SPEC §1.1.19 falsifiability gate" prose alignment with 6.3 A8

**Attack.** R3 updated §Notes "SPEC §1.1.19 falsifiability gate" prose. Verify the prose pattern matches 6.3 A8 verbatim and references (a) broader pattern, (b) `--type go` scoping, (c) 6.3 A11 old-tree-import reference.

**Attempt.** Read PLAN.md line 295 verbatim:

> "The canonical §1.1.19 sentinel (6.3 A8) covers charmbracelet AND the most common non-stdlib loggers including long-tail: `rg --type go \"github.com/charmbracelet/log|go.uber.org/zap|github.com/rs/zerolog|github.com/sirupsen/logrus|github.com/golang/glog|k8s.io/klog|github.com/inconshreveable/log15|github.com/apex/log|github.com/op/go-logging|golang.org/x/exp/slog\" next/`. Scoped to `.go` files via `--type go` to prevent false-positives from README or comment prose. The check fires on 6.3's ACs (slog adapter — highest risk of drift) and covers the full `next/` tree. Additionally, 6.3 A11 guards against old-tree cross-imports (`rg --type go \"github.com/evanmschultz/hylla/internal/\" next/` — wrong module path for the rebuild)."

Compare to 6.3 A8 (line 200): `rg --type go "github.com/charmbracelet/log|go.uber.org/zap|github.com/rs/zerolog|github.com/sirupsen/logrus|github.com/golang/glog|k8s.io/klog|github.com/inconshreveable/log15|github.com/apex/log|github.com/op/go-logging|golang.org/x/exp/slog" next/` returns 0 matches.

Pattern: **identical** between prose and AC. 10 alternation items. `--type go` scoping. `next/` scope.

Prose covers:
- (a) Broader pattern — explicit: "covers charmbracelet AND the most common non-stdlib loggers including long-tail."
- (b) `--type go` scoping — explicit: "Scoped to `.go` files via `--type go`."
- (c) Old-tree-import A11 reference — explicit: "Additionally, 6.3 A11 guards against old-tree cross-imports."

R2's "now covers" historical-contrast phrasing was replaced with "covers" (no historical comparison). Doctrinally clean per `[[plan-docs-living-only]]`.

**Verdict: REFUTED.** Prose update fully consistent with AC. All three elements present.

---

### Attack-7 (REFUTED) — 6.3 A8 alternation item count = 10

**Attack.** Verify by reading 6.3 A8 verbatim. Count alternation items.

**Attempt.** Read PLAN.md line 200 verbatim:

> "A8: Repo-wide SPEC §1.1.19 sentinel (broader — covers charmbracelet AND common non-stdlib loggers including long-tail): `rg --type go \"github.com/charmbracelet/log|go.uber.org/zap|github.com/rs/zerolog|github.com/sirupsen/logrus|github.com/golang/glog|k8s.io/klog|github.com/inconshreveable/log15|github.com/apex/log|github.com/op/go-logging|golang.org/x/exp/slog\" next/` returns 0 matches."

Pipe-separated alternation items:
1. `github.com/charmbracelet/log`
2. `go.uber.org/zap`
3. `github.com/rs/zerolog`
4. `github.com/sirupsen/logrus`
5. `github.com/golang/glog`
6. `k8s.io/klog`
7. `github.com/inconshreveable/log15` (R3 NEW)
8. `github.com/apex/log` (R3 NEW)
9. `github.com/op/go-logging` (R3 NEW)
10. `golang.org/x/exp/slog` (R3 NEW)

**Exactly 10 items.** R3 added 4 new loggers (items 7-10). Pattern matches the spawn brief's listed additions.

**Verdict: REFUTED.** Count correct, all 4 R3 additions present.

---

### Attack-8 (REFUTED) — Pure-prose ACs upgraded to explicit rg with `--type go`

**Attack.** Verify 6.2 A6 + 6.3 A7 + 6.3 A11 + 6.4 A5 (the four narrow-pattern ACs flagged in R2 Attack-4) now have concrete `rg --type go ...` commands.

**Attempt.** Re-read each flagged AC:

- **6.2 A6** (line 159): `Zero occurrences of github.com/charmbracelet/log in either new file — verified by rg --type go "charmbracelet/log" next/internal/ports/ returning 0 matches.` ✓ — explicit rg with `--type go`.

- **6.3 A7** (line 199): `Zero occurrences of github.com/charmbracelet/log in any file under next/internal/adapters/log/slog/ — verified by rg --type go "charmbracelet/log" next/internal/adapters/log/slog/ returning 0 matches.` ✓ — explicit rg with `--type go`.

- **6.3 A11** (line 203): `rg --type go "github.com/evanmschultz/hylla/internal/" next/ returns 0 matches (old-tree-import sentinel — guards rebuild-vs-old-tree separation; the rebuild module is github.com/evanmschultz/hylla-next).` ✓ — explicit rg with `--type go`.

- **6.4 A5** (line 239): `Zero occurrences of github.com/charmbracelet/log in any file under next/internal/adapters/log/noop/ — verified by rg --type go "charmbracelet/log" next/internal/adapters/log/noop/ returning 0 matches.` ✓ — explicit rg with `--type go`.

All 4 flagged ACs now carry concrete `rg --type go` invocations. Attack-4 absorption is high-fidelity.

**Verdict: REFUTED.**

---

### Attack-9 (REFUTED) — Decision-block for Impl A unchanged (Attack-2 skip preserved)

**Attack.** R3 skipped Attack-2 (CE-1 Decision rationale advisory). Verify the Decision-block content for "FakeLogger.With uses Impl A" is preserved unchanged from R2.

**Attempt.** Read PLAN.md lines 247-249 verbatim:

> "### Decision: FakeLogger.With uses Impl A (isolated Calls per With-child)
>
> Plan-QA R1 CE-1 identified two valid implementations for `FakeLogger.With` Calls semantics; both satisfied the original A5 but would diverge under service-package tests written against either. This drop picks **Impl A**: `FakeLogger.With(keyvals ...any) Logger` returns a NEW `*FakeLogger` whose `Calls` slice is independent of the parent's `Calls` slice. Calls through the With-derived child are recorded ONLY in the child's Calls; the parent's Calls is NOT mutated. Chained `With` semantics: `WithAttrs` accumulates across the chain (merged, not overwritten), per Decision 7 prose. This pinning is load-bearing for service-package test ergonomics in DROP_7+ — each `With`-derived logger is self-contained. Builders must NOT implement Impl B (shared backing array). The Godoc on `FakeLogger.With` must state the isolation invariant. AC A8 on 6.2 enforces this."

Compare to R2 (line 249 of `PLAN_QA_FALSIFICATION_R2.md` quotes this verbatim). **Content identical.** Attack-2 skip is intentional and preserved cleanly.

**Verdict: REFUTED.** Decision-block content preserved.

---

### Attack-10 (REFUTED) — State `planning` unchanged

**Attack.** Verify PLAN.md state field still `planning`.

**Attempt.** Read PLAN.md line 3: `**State:** planning`. Confirmed.

R3 absorption is a plan revision, not a drop close. State remaining `planning` is correct — only orchestrator (after both R3 plan-QA twins pass) flips state to `building`.

**Verdict: REFUTED.**

---

### Attack-11 (Bonus) — Cross-droplet drift on unflagged ACs

**Attack.** R3 modified 6.2 A6 (`--type go`), 6.3 A7 (`--type go`), 6.3 A8 (`--type go` + 4 new loggers), 6.3 A11 (`--type go`), 6.4 A5 (`--type go`). Did any UNFLAGGED AC accidentally change?

**Attempt.** Enumerate ACs and verify only flagged items shifted:

- **6.1 A1-A7** (lines 117-123): R3 should NOT touch. R3 didn't flag any 6.1 AC.
  - A1: file existence + `package ports` — unchanged shape ✓
  - A2: `Logger` interface 5 methods, no setters — unchanged ✓
  - A3: `With` returns `Logger` interface — unchanged ✓
  - A4: `LoggerConfig` struct fields — unchanged ✓
  - A5: imports `log/slog`, no charmbracelet — unchanged ✓
  - A6: Godoc on every exported decl — unchanged ✓
  - A7: `mage checkPkg internal/ports` (F2 carve-out) — unchanged from R2 ✓

- **6.2 A1-A8** (lines 154-161): only A6 flagged. Spot-check A1-A5, A7, A8:
  - A1: file existence — unchanged ✓
  - A2: compile-time assertion — unchanged ✓
  - A3: test file with TestX — unchanged ✓
  - A4: FakeLogger.Debug semantics — unchanged ✓
  - A5: FakeLogger.With non-nil return — unchanged ✓
  - A6 (flagged): `rg --type go ...` ✓
  - A7: mage checkPkg + coverage — unchanged ✓
  - A8: Impl A isolation invariant — unchanged ✓

- **6.3 A1-A11** (lines 193-203): A7, A8, A11 flagged. Spot-check A1-A6, A9, A10:
  - A1: file existence + package — unchanged ✓
  - A2: New constructor signature — unchanged ✓
  - A3: compile-time assertion — unchanged ✓
  - A4: Debug writes to buffer — unchanged ✓
  - A5: With + Info writes "k" key — unchanged ✓
  - A6: nil Output → os.Stderr — unchanged ✓
  - A7 (flagged): `rg --type go "charmbracelet/log" next/internal/adapters/log/slog/` ✓
  - A8 (flagged): broader pattern + `--type go` ✓
  - A9: no handler files under `next/internal/adapters/log/` beyond slog/noop — unchanged ✓
  - A10: mage checkPkg + coverage — unchanged ✓
  - A11 (flagged): old-tree-import sentinel with `--type go` ✓

- **6.4 A1-A7** (lines 235-241): only A5 flagged. Spot-check A1-A4, A6, A7:
  - A1: file existence + package — unchanged ✓
  - A2: compile-time assertion — unchanged ✓
  - A3: 5-method no-panic — unchanged ✓
  - A4: With returns non-nil — unchanged ✓
  - A5 (flagged): `rg --type go "charmbracelet/log" next/internal/adapters/log/noop/` ✓
  - A6: no `log/slog` import in NoOp source — unchanged ✓
  - A7: mage checkPkg + coverage — unchanged ✓

**No collateral drift detected.** R3 edits are surgical — only the 5 flagged ACs (6.2 A6, 6.3 A7, 6.3 A8, 6.3 A11, 6.4 A5) changed, plus the §Notes prose for §1.1.19 falsifiability gate, plus the rollup-line removal.

**Verdict: REFUTED.** No collateral AC drift.

---

### Cascade-vocabulary attacks (re-validated post-R3)

- **Droplet-with-children:** 6.1-6.4 all leaves. PASS.
- **Segment path/package overlap without `blocked_by`:** Re-validated — 6.2 (ports), 6.3 (adapters/log/slog), 6.4 (adapters/log/noop) still disjoint packages with 6.1 as common upstream. PASS.
- **Empty-`blocked_by` confluence:** No confluence drops. PASS.
- **Role / structural_type contradictions:** N/A. PASS.

### §4.4 global L1 plan-QA sweep (re-validated)

1. **Blocker-graph acyclicity.** 6.1 → {6.2, 6.3, 6.4}. No cycle. PASS.
2. **Sibling-overlap-without-blockers.** 6.2 / 6.3 / 6.4 in disjoint packages. PASS.
3. **Leaf-acceptance-criteria-compose-into-L1-outcome.** Logger interface (6.1) + FakeLogger (6.2) + slog adapter (6.3) + NoOp adapter (6.4) composes into DROP_6's claimed outcome. R3 didn't add/remove droplets or change composition. PASS.
4. **Orphan-droplet check.** Every droplet has parent + upstream. PASS.

### Shipped-but-not-wired (re-validated)

DROP_6 ships port + adapters; no consumer-wiring claim. R3 didn't introduce any new wiring claim. PASS.

---

## Verdict

**PASS** — no unmitigated HIGH/MED counterexamples.

**Confirmed counterexamples (LOW only):**
- **Attack-3** (LOW CONFIRMED): R3 pattern uses lowercase `sirupsen/logrus` only. Legacy capitalized form `Sirupsen/logrus` (canonical pre-2017) escapes the case-sensitive `rg` match. A builder copying a legacy snippet with capital `S` import would pass AC A8 (false-negative) while still violating SPEC §1.1.19. Mitigation options: add `Sirupsen/logrus` explicitly OR use `rg -i`. Orchestrator's call whether to absorb into R4, or push to build-QA falsification, or accept as documented LOW-risk hole.

**Advisory (editorial, not a counterexample):**
- **Attack-4** (advisory): regex `.` metacharacter in `go.uber.org`, `k8s.io`, `golang.org/x/exp/slog` is technically loose but practically tight (no realistic Go-source false-positives or false-negatives). Optional improvement: escape dots (`go\.uber\.org`) or use `rg -F` literal-string mode. NIT-tier; not a blocker.

**Refuted attacks:** Attack-1 (major-10 coverage adequate within documented scope), Attack-2 (test-file inclusion is correct per SPEC intent), Attack-5 (no R3 rollup re-introduction), Attack-6 (§Notes prose matches AC + covers all 3 required elements), Attack-7 (10 alternation items confirmed, 4 R3 additions present), Attack-8 (all 4 flagged ACs have explicit `rg --type go`), Attack-9 (Decision-block for Impl A preserved unchanged), Attack-10 (state `planning` preserved), Attack-11 (no collateral drift on unflagged ACs).

**No droplet decomposition change recommended.** The 4-droplet, 3-package, 6.1 → {6.2 ∥ 6.3 ∥ 6.4} shape remains correct.

**Routing recommendation:** 1 LOW CONFIRMED (Attack-3 case-fold) + 1 editorial advisory (Attack-4 regex dot escape). Both are below the HIGH/MED blocker threshold. Orchestrator's call whether to:
- (a) absorb into R4 plan-QA round (tighten 6.3 A8 to include capitalized `Sirupsen/logrus` or `rg -i`),
- (b) push to build-QA falsification as builder-discretion AC tightening,
- (c) accept the documented LOW-risk holes and dispatch builders.

Per `[[always-lean-clean-consistent]]`: option (a) produces the cleanest end-state. But the risk floor is genuinely low (modern Go modules canonicalize to lowercase; `mage check` / `go mod tidy` would surface capitalized-form imports at build time regardless). Option (b) or (c) are also defensible given the case-fold gap's narrow surface.

---

## Hylla Feedback

N/A — Hylla MCP was unavailable per spawn-prompt override. All evidence gathered via `Read` of PLAN.md (post-R3) and `PLAN_QA_FALSIFICATION_R2.md` (delta anchoring). No fallback miss to record because the artifact was never queried.
