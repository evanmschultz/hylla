# DROP_6 Plan-QA Falsification — Round 4

**State:** complete
**Verdict:** PASS — clean (no HIGH/MED/LOW counterexamples)
**Date:** 2026-05-18
**Round context:** R4 absorbed R3's 1 LOW CONFIRMED (`-i` flag missing on all 6 rg sentinels) + 1 NIT (bare dots in domain identifiers needed `\.` escaping in A8/A11/§Notes mirror).

---

## Scope

Attack the R4 planner pass on `DROP_6_LOGGER_PORT/PLAN.md`. R3 closed with two findings; R4 absorbed both. This pass verifies the absorptions are complete, bounded, and introduce no regression — and honestly declares clean if attack-family exhaustion produces no counterexample at any severity above stylistic.

R4 diff inspected via `git show fa4be15`: 12 lines changed across the PLAN.md file (6 insertions, 6 deletions) — exactly the 6 flagged rg-sentinel locations. No other content moved. R4 absorption surgical and bounded.

## Attack Inventory

The spawn prompt enumerated 9 attack vectors. Each is REFUTED below; all six PLAN.md rg invocations identified and verified.

### Inventory of all 6 rg invocations (R4 form)

1. **Line 159 (6.2 A6):** `rg --type go -i "charmbracelet/log" next/internal/ports/` — `-i` present; pattern has no dots requiring escape.
2. **Line 199 (6.3 A7):** `rg --type go -i "charmbracelet/log" next/internal/adapters/log/slog/` — `-i` present; no dots.
3. **Line 200 (6.3 A8):** `rg --type go -i "github\.com/charmbracelet/log|go\.uber\.org/zap|github\.com/rs/zerolog|github\.com/sirupsen/logrus|github\.com/golang/glog|k8s\.io/klog|github\.com/inconshreveable/log15|github\.com/apex/log|github\.com/op/go-logging|golang\.org/x/exp/slog" next/` — `-i` present; all domain dots escaped (`github\.com`, `go\.uber\.org`, `k8s\.io`, `golang\.org`); 10 alternation items confirmed.
4. **Line 203 (6.3 A11):** `rg --type go -i "github\.com/evanmschultz/hylla/internal/" next/` — `-i` present; `github\.com` escaped.
5. **Line 239 (6.4 A5):** `rg --type go -i "charmbracelet/log" next/internal/adapters/log/noop/` — `-i` present; no dots.
6. **Line 295 (§Notes mirror):** Identical canonical form to A8 + A11; both `-i` present; all domain dots escaped.

---

### Attack 1 — `-i` flag scope completeness

**Claim under attack:** All 6 rg invocations carry `-i` flag.

**Attempt:** Enumerated all 6 invocations above. Each opens with `rg --type go -i "..."`. Verified by `rg -n "rg "` against PLAN.md → 6 hits, all in `rg --type go -i` form. Cross-checked R4 diff (`git show fa4be15`) — all 6 R3-form bare `rg --type go "..."` invocations became R4-form `rg --type go -i "..."`. No invocation missed.

**Result:** REFUTED. All 6 rg invocations have `-i` flag.

---

### Attack 2 — Dot-escape completeness across patterns with domain identifiers

**Claim under attack:** All dots in domain identifiers (`github.com`, `go.uber.org`, `k8s.io`, `golang.org`) escaped as `\.` in patterns where they appear; non-domain patterns without dots correctly left bare.

**Attempt:** Walk the 10-item alternation in A8:
1. `github\.com/charmbracelet/log` — `github.com` escaped; `charmbracelet/log` no dots. CLEAN.
2. `go\.uber\.org/zap` — both `go.uber.org` dots escaped. CLEAN.
3. `github\.com/rs/zerolog` — `github.com` escaped. CLEAN.
4. `github\.com/sirupsen/logrus` — `github.com` escaped. CLEAN.
5. `github\.com/golang/glog` — `github.com` escaped. CLEAN.
6. `k8s\.io/klog` — `k8s.io` escaped. CLEAN.
7. `github\.com/inconshreveable/log15` — `github.com` escaped; `log15` has no dot. CLEAN.
8. `github\.com/apex/log` — `github.com` escaped. CLEAN.
9. `github\.com/op/go-logging` — `github.com` escaped; `go-logging` has no dot. CLEAN.
10. `golang\.org/x/exp/slog` — `golang.org` escaped. CLEAN.

A11 pattern: `github\.com/evanmschultz/hylla/internal/` — `github.com` escaped; remaining segments have no dots. CLEAN.

A6/A7/A5 simple `charmbracelet/log` pattern has no dots. Bare form correct; no escaping needed. CLEAN.

§Notes mirror at line 295: identical patterns to A8 + A11; same verification holds. CLEAN.

**Result:** REFUTED. All dots in domain identifiers are escaped; patterns without dots correctly left bare.

---

### Attack 3 — Hidden bare-dot residue (incomplete absorption)

**Claim under attack:** No bare unescaped `.` remains anywhere in any pattern.

**Attempt:** Scan each pattern character-by-character looking for `.` that is NOT preceded by `\`. The full alternation in A8:

```
github\.com/charmbracelet/log
go\.uber\.org/zap
github\.com/rs/zerolog
github\.com/sirupsen/logrus
github\.com/golang/glog
k8s\.io/klog
github\.com/inconshreveable/log15
github\.com/apex/log
github\.com/op/go-logging
golang\.org/x/exp/slog
```

Every `.` in the 10 sub-patterns is preceded by `\`. Same for A11 (`github\.com/evanmschultz/hylla/internal/`). Same for §Notes mirror. No bare dot residue.

**Result:** REFUTED. No incomplete escape.

---

### Attack 4 — `-i` flag interaction with `\.` escape sequence

**Claim under attack:** Combining `-i` (case-insensitive) with `\.` (literal-dot escape) does not break either flag's semantics.

**Attempt:** `\.` in regex (PCRE / Rust regex / ripgrep) is a metasequence meaning "literal dot character." Case-insensitivity applies to alphabetic-character matching only; metasequences and punctuation literals are case-flag-neutral. Therefore `\.` under `-i` still matches exactly a literal `.` character. Orthogonal flags; no interaction issue.

**Result:** REFUTED. `-i` and `\.` are orthogonal; both function as documented.

---

### Attack 5 — Logger pattern count unchanged from R3 (10 items)

**Claim under attack:** R4 only added flags + escape sequences; did NOT add, remove, or modify alternation items. Count remains 10.

**Attempt:** R3 had 10 items (4 added in R3 absorbing R2 finding). R4 diff shows the same 10 items, only differing by `\.` escapes and `-i` flag. Counted: 9 `|` separators in the alternation → 10 items. §Notes mirror at line 295: same 10 items, same separator count. Match.

**Result:** REFUTED. Pattern count preserved at 10.

---

### Attack 6 — A11 module-path narrowness preserved (rebuild vs old-tree distinction)

**Claim under attack:** Escaped pattern `github\.com/evanmschultz/hylla/internal/` matches old-tree imports but does NOT match rebuild imports (`github.com/evanmschultz/hylla-next/internal/`).

**Attempt:** Pattern is substring-matched (no anchors). The pattern requires the sequence `hylla/internal/` — i.e., `hylla` immediately followed by `/internal/`. The rebuild module path is `hylla-next/internal/` — `hylla` followed by `-next/internal/`. The literal `/` in the pattern would NOT match `-` in the rebuild path at the position right after `hylla`. Therefore the pattern would not match the rebuild path as a substring.

Additional check under `-i`: case-insensitivity does not affect the `/` vs `-` distinction (both are non-alphabetic). The rebuild path stays safe.

Cross-check: any false-positive risk from `hylla/internal/` appearing as a substring inside some longer string? Only an explicit old-tree import would carry that exact substring. Rebuild code should never reference the old tree, so a hit means a true positive (rebuild touched old-tree code). Sentinel semantics preserved.

**Result:** REFUTED. A11 sentinel correctly discriminates rebuild from old tree.

---

### Attack 7 — §Notes prose accuracy

**Claim under attack:** The §Notes prose at line 295 accurately describes both `-i` flag intent and the escape-sequence form shown in the regex.

**Attempt:** Read line 295 verbatim: "Scoped to `.go` files via `--type go` and case-insensitive via `-i` to cover legacy-capitalized import forms." The `-i` description matches the actual flag usage. The escape sequences in the regex pattern (`github\.com`, etc.) are shown verbatim in the prose — no separate prose claim about escaping that could drift from reality.

One sub-attack: prose mentions only "legacy-capitalized import forms" as the justification. Is this the only reason for `-i`? Yes — the canonical use case is catching old-import forms with case variation. Plausible justification; not over-claimed.

**Result:** REFUTED. §Notes prose accurate and bounded.

---

### Attack 8 — No regression outside the 6 flagged locations

**Claim under attack:** R4 changed only the 6 flagged rg sentinel locations; nothing else moved.

**Attempt:** `git show fa4be15 --stat` reports `1 file changed, 6 insertions(+), 6 deletions(-)` — exactly 12 line touches (6 swaps in place). `git show fa4be15 -- workflow/drops/DROP_6_LOGGER_PORT/PLAN.md` confirms each diff hunk is a single-line swap on one of the 6 known rg invocations. No other content moved. No new section, no removed AC, no renumbering.

**Result:** REFUTED. R4 absorption surgical and bounded.

---

### Attack 9 — Cascade pressure / diminishing returns

**Claim under attack:** R4 falsification produces no CE above LOW severity; therefore continuing the plan-QA recursion is wasted cost.

**Attempt:** Attacks 1-8 above all REFUTE cleanly. No HIGH, no MED, no LOW counterexample surfaced. No NIT either — the R4 absorption is mechanical and complete. The only remaining surface area is stylistic preference, which is not a CE class.

Diminishing-returns awareness: DROP_6 has run R1 (1 MED + 5 LOW), R2 (4 LOW), R3 (1 LOW + 1 NIT), R4 (0 CE). The severity curve has trended cleanly downward and bottomed at zero. Continuing to R5 would waste orchestrator + planner + 2 QA spawns to find at best stylistic nits — exactly the cost trap the diminishing-returns guideline warns about.

**Result:** REFUTED at attack level (no CE). Cascade discipline: declare PASS clean and route to build.

---

## Honest verdict

Attack-family exhaustion at zero CE severity. R4 absorbed R3's 1 LOW + 1 NIT cleanly; the absorption is bounded, surgical, and introduces no regression. The 6-sentinel rg form is now production-ready: case-insensitive coverage for legacy-capitalized imports, escaped domain dots to prevent `.` wildcard false-positives, 10-item alternation matching SPEC §1.1.19 falsifiability gate, A11 rebuild-vs-old-tree discriminator preserved.

This is exactly the "clean PASS after rigorous exhaustion" signal the falsification role exists to produce. Not a "didn't try hard enough" PASS — every attack vector enumerated in the spawn prompt was attempted and refuted with concrete evidence.

## Verdict

**PASS** — no unmitigated HIGH/MED/LOW counterexamples; absorption complete and bounded; cascade ready to move to build phase.

## Hylla Feedback

N/A — this falsification pass used only `Read`, `Bash` (rg + git), and direct file inspection. Hylla MCP unavailable per spawn prompt override. No fallback miss to report.
