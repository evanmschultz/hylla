# DROP_6 — Plan-QA Proof Review (Round 4)

**Reviewer role:** plan-qa-proof
**Round:** 4
**Scope:** Verify R3 absorption — R3 LOW CONFIRMED (Sirupsen/logrus case-fold via `-i` on all sentinels) and R3 NIT (escape dots in domain names) are correctly applied. No drift on unflagged ACs.

---

## 1. Verification checklist

### 1.1 All AC `rg` sentinels carry `-i`

PASS. Every `rg --type go` invocation across the five flagged ACs includes `-i`:

- 6.2 A6 (line 159): `` `rg --type go -i "charmbracelet/log" next/internal/ports/` ``.
- 6.3 A7 (line 199): `` `rg --type go -i "charmbracelet/log" next/internal/adapters/log/slog/` ``.
- 6.3 A8 (line 200): `` `rg --type go -i "github\.com/charmbracelet/log|go\.uber\.org/zap|github\.com/rs/zerolog|github\.com/sirupsen/logrus|github\.com/golang/glog|k8s\.io/klog|github\.com/inconshreveable/log15|github\.com/apex/log|github\.com/op/go-logging|golang\.org/x/exp/slog" next/` ``.
- 6.3 A11 (line 203): `` `rg --type go -i "github\.com/evanmschultz/hylla/internal/" next/` ``.
- 6.4 A5 (line 239): `` `rg --type go -i "charmbracelet/log" next/internal/adapters/log/noop/` ``.

Evidence: `rg -n "rg --type go" workflow/drops/DROP_6_LOGGER_PORT/PLAN.md` returns 6 lines; every line uses `-i`. (The sixth match is the §Notes mirror at line 295 — covered by item 1.2.)

### 1.2 §Notes mirror has `-i`

PASS. Line 295 (§"SPEC §1.1.19 falsifiability gate") reads:

`` `rg --type go -i "github\.com/charmbracelet/log|go\.uber\.org/zap|github\.com/rs/zerolog|github\.com/sirupsen/logrus|github\.com/golang/glog|k8s\.io/klog|github\.com/inconshreveable/log15|github\.com/apex/log|github\.com/op/go-logging|golang\.org/x/exp/slog" next/` ``.

The prose immediately following (line 295) explicitly states "case-insensitive via `-i` to cover legacy-capitalized import forms." Justification text now aligned with the flag.

### 1.3 Dots escaped in 6.3 A8

PASS. Inspection of line 200:

- `github\.com/charmbracelet/log` — escaped.
- `go\.uber\.org/zap` — both dots escaped.
- `github\.com/rs/zerolog` — escaped.
- `github\.com/sirupsen/logrus` — escaped.
- `github\.com/golang/glog` — escaped.
- `k8s\.io/klog` — escaped.
- `github\.com/inconshreveable/log15` — escaped.
- `github\.com/apex/log` — escaped.
- `github\.com/op/go-logging` — escaped.
- `golang\.org/x/exp/slog` — both dots escaped.

All 10 paths use `\.`; no bare `.` between domain components remains. Option A from the R3 fix prompt is applied throughout.

### 1.4 Dots escaped in 6.3 A11

PASS. Line 203: `` `rg --type go -i "github\.com/evanmschultz/hylla/internal/" next/` ``. `github\.com` uses `\.`, not bare `.`.

### 1.5 §Notes mirror dot-escaped

PASS. Line 295 mirror pattern is byte-equivalent to 6.3 A8 line 200: every domain dot uses `\.`. No divergence between the AC and the §Notes mirror.

### 1.6 No R4 absorption rollup

PASS. The top of `## Planner` (lines 29-32) opens directly with `### §1 Evidence summary`. No "R4 absorption: ..." rollup line precedes §1. Per [[plan-docs-living-only]], the PLAN.md stays forward-looking; git log carries R3→R4 resolution history.

### 1.7 No drift on unflagged ACs

PASS. Spot-checked the AC text that was not flagged for change:

- 6.1 A1-A7 (lines 117-123): unchanged from R3 — interface/struct/Godoc/`mage checkPkg` content all intact.
- 6.2 A1-A5, A7-A8 (lines 154-158, 160-161): intact — A8 still pins Impl A semantics.
- 6.3 A1-A6, A9-A10 (lines 193-198, 201-202): adapter struct/constructor/buffer-based tests/handler-absence/coverage gate unchanged.
- 6.4 A1-A4, A6-A7 (lines 235-238, 240-241): NoOp adapter scope, no-slog-import rule, coverage gate unchanged.

Only the flagged five ACs (6.2 A6, 6.3 A7, 6.3 A8, 6.3 A11, 6.4 A5) plus the §Notes mirror line 295 changed.

### 1.8 State stays `planning`

PASS. Line 3: `**State:** planning`. Unchanged.

### 1.9 Alternation pattern integrity (6.3 A8)

PASS. Counted the 10 logger paths in line 200:

1. `github\.com/charmbracelet/log`
2. `go\.uber\.org/zap`
3. `github\.com/rs/zerolog`
4. `github\.com/sirupsen/logrus`
5. `github\.com/golang/glog`
6. `k8s\.io/klog`
7. `github\.com/inconshreveable/log15`
8. `github\.com/apex/log`
9. `github\.com/op/go-logging`
10. `golang\.org/x/exp/slog`

Exactly 10 alternates separated by 9 `|` characters. No path dropped during dot-escape. §Notes mirror (line 295) carries the same 10 in the same order.

### 1.10 Old-tree-import scope preserved (6.3 A11)

PASS. Line 203 target is `github\.com/evanmschultz/hylla/internal/` (the OLD module path) and the scope is `next/` (the rebuild tree). Sentinel still guards against accidentally importing the old tree from the rebuild. NOT mistakenly retargeted to `hylla-next/internal/` (the rebuild module path itself).

---

## 2. Findings

None. Every R3 absorption item lands correctly. R3 LOW CONFIRMED (Sirupsen case-fold) is resolved by `-i` on all 5 AC sentinels + §Notes mirror. R3 NIT (regex dot escape) is resolved on every domain dot in 6.3 A8, 6.3 A11, and §Notes mirror. No collateral drift.

---

## 3. Missing evidence

None. All checklist items are observable in `PLAN.md` lines cited above. No external evidence required for R4 (purely text-pattern absorption of R3 findings).

---

## 4. Summary

**Verdict: PASS.**

R4 cleanly absorbs both R3 findings (LOW CONFIRMED + NIT) with no drift. All 5 AC `rg` sentinels carry `-i`. All 10 logger domain paths in 6.3 A8 + the §Notes mirror have escaped dots. 6.3 A11 has its `github.com` dot escaped. §Notes mirror prose now explicitly justifies `-i`. State stays `planning`. No R4 rollup added. No unflagged AC changed.

DROP_6 plan is QA-proof-clear.
