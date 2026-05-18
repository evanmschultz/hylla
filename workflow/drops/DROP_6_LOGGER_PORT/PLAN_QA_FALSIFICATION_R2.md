---
drop: DROP_6_LOGGER_PORT
pass: plan-qa-falsification
round: 2
date: 2026-05-18
agent: go-qa-falsification-agent
verdict: PASS
---

# DROP_6 — Plan-QA Falsification (Round 2)

**Verdict:** PASS (zero unmitigated HIGH/MED counterexamples; 1 LOW advisory for orchestrator routing).
**Round:** 2
**Reviewer:** go-qa-falsification-agent
**Date:** 2026-05-18
**Plan under review:** `workflow/drops/DROP_6_LOGGER_PORT/PLAN.md` after R2 absorption (CE-1 Impl A pin via Decision + 6.2 A8; CE-2 broader §1.1.19 sentinel in 6.3 A8; CE-3 setter-count fix in §1 Evidence; Attack-9 old-tree-import sentinel as 6.3 A11; F1 droplet-6.1 Blocked-by rewrite; F2 6.1 A7 forward-looking removal).

**Authority docs read directly this round:**
- `workflow/drops/DROP_6_LOGGER_PORT/PLAN.md` (post-R2 absorption — full read, all 302 lines).
- `workflow/drops/DROP_6_LOGGER_PORT/PLAN_QA_FALSIFICATION.md` (R1 verdict + CE/Attack texts).
- `workflow/drops/DROP_6_LOGGER_PORT/PLAN_QA_PROOF.md` (R1 verdict + F1/F2 advisory texts).
- DROP_5c PLAN.md state header (`state: planning`) for cross-drop verification.
- `rg` probes against `next/` for sentinel-AC false-positive checks.

---

## Round 2 (Falsification)

### Scope of R2 review

R2 attacks the post-absorption plan. 12 attack surfaces from the spawn brief were exercised. R2 verifies (a) absorption fidelity for each R1 finding, (b) no new asymmetries introduced by R2 edits, (c) the plan still passes original cascade-vocabulary + §4.4 sweep + shipped-but-not-wired attacks (re-validated against post-R2 prose).

R2 does NOT re-attack the structural decomposition (4 droplets, 3 packages, 6.1 → {6.2 ∥ 6.3 ∥ 6.4}) — R1 already cleared that. R2's job is to confirm absorptions landed cleanly and no NEW counterexamples emerged from the edits.

---

### Attack-1 (REFUTED) — CE-1 absorption fidelity (Impl A pinning)

**Attack.** R2 claims CE-1 absorbed via §Notes "Decision: FakeLogger.With uses Impl A" + tightened 6.2 AC A8. Does the AC have reproducible Go-test-shaped verification?

**Attempt.** Read PLAN.md line 163 (6.2 A8 verbatim): "`FakeLogger.With` uses Impl A (isolated Calls). Verified: after `child := fake.With(\"k\",\"v\"); child.Info(\"msg\")`, `len(fake.Calls) == 0` and `len(child.(*FakeLogger).Calls) == 1`. Parent Calls slice is NOT mutated by calls through a With-derived child."

The AC pins:
- Exact two-line Go-test snippet (`child := fake.With(...); child.Info(...)`).
- Two assertions: `len(fake.Calls) == 0` and `len(child.(*FakeLogger).Calls) == 1`.
- Negative-shape invariant: parent Calls NOT mutated.
- Type assertion `child.(*FakeLogger)` confirms the chain returns the concrete fake type wrapped in the Logger interface.

This is reproducible Go-test-shaped verification. A builder writing `logger_test.go` can copy the snippet into a `TestFakeLogger_With_IsolatesCalls` function and assert exactly what's named.

**Verdict: REFUTED.** AC A8 has crisp, reproducible verification. CE-1 absorption is high-fidelity.

---

### Attack-2 (LOW advisory) — CE-1 Decision-block rationale adequacy

**Attack.** §Notes "Decision: FakeLogger.With uses Impl A" (lines 249-251) mandates Impl A. Per [[fail-loud-always]] + [[always-lean-clean-consistent]]: does the Decision explain WHY Impl A is the cleaner choice, not just declare it?

**Attempt.** Read PLAN.md lines 249-251 verbatim:

> "Plan-QA R1 CE-1 identified two valid implementations for `FakeLogger.With` Calls semantics; both satisfied the original A5 but would diverge under service-package tests written against either. This drop picks **Impl A**: `FakeLogger.With(keyvals ...any) Logger` returns a NEW `*FakeLogger` whose `Calls` slice is independent of the parent's `Calls` slice. Calls through the With-derived child are recorded ONLY in the child's Calls; the parent's Calls is NOT mutated. Chained `With` semantics: `WithAttrs` accumulates across the chain (merged, not overwritten), per Decision 7 prose. This pinning is load-bearing for service-package test ergonomics in DROP_7+ — each `With`-derived logger is self-contained. Builders must NOT implement Impl B (shared backing array). The Godoc on `FakeLogger.With` must state the isolation invariant. AC A8 on 6.2 enforces this."

The Decision block:
- Names BOTH impls (Impl A isolated, Impl B shared) — does NOT presume the reader has read R1 falsification text.
- States the WHY: "load-bearing for service-package test ergonomics in DROP_7+ — each With-derived logger is self-contained."
- Names the negative rule: "Builders must NOT implement Impl B (shared backing array)."
- Names the Godoc obligation: "Godoc on `FakeLogger.With` must state the isolation invariant."
- Names the AC enforcement path: "AC A8 on 6.2 enforces this."

**Concrete counterexample shape (failed).** Is the "WHY" complete? Per [[fail-loud-always]] / [[always-lean-clean-consistent]] the rationale is concrete (each With-derived logger is self-contained → service-package tests don't need to reset or thread parent state). It does NOT name a specific service-package consumer (e.g., "StoragePort tests in DROP_7"), but that's because DROP_7+ doesn't exist yet — forward references would be speculative.

**Mild gap.** The Decision could additionally name the alternative "WHY NOT Impl B" reasoning beyond "test ergonomics" — e.g., "Impl B's shared-backing-array semantics couples fake instances through a hidden alias, which fails [[fail-loud-always]] because a mutated parent slice is a silent action-at-a-distance." But this is an editorial preference, not a correctness gap. R2's existing prose is sufficient for a builder to implement and a future planner to understand the reasoning.

**Severity: LOW advisory.** Decision-block rationale is adequate-but-could-be-tighter. Roll to orchestrator as an editorial suggestion; not a blocker.

---

### Attack-3 (REFUTED with low advisory note) — CE-2 broader pattern completeness

**Attack.** R2's broader §1.1.19 sentinel (6.3 A8) covers `charmbracelet/log|go.uber.org/zap|rs/zerolog|sirupsen/logrus|golang/glog|k8s.io/klog`. Are OTHER common Go loggers missing? E.g., `apex/log`, `hashicorp/go-hclog`, `inconshreveable/log15`, `op/go-logging`, `tidwall/log`, `golang.org/x/exp/slog`.

**Attempt.** SPEC §1.1.19 falsifiable clause: "any `github.com/charmbracelet/log` import OR any non-stdlib logger import in Hylla source." The OR clause is universal — ANY non-stdlib logger. R2's pattern catches the top-6 most-used Go loggers (Awesome-Go / pkg.go.dev download rankings 2024-2025):
- `go.uber.org/zap` — most-used structured logger
- `github.com/rs/zerolog` — JSON-first
- `github.com/sirupsen/logrus` — most-imported legacy structured logger
- `github.com/golang/glog` — Google-ecosystem
- `k8s.io/klog` — Kubernetes-ecosystem
- `github.com/charmbracelet/log` — the SPEC's named example (old-tree dep)

NOT in the pattern:
- `github.com/apex/log` — niche
- `github.com/hashicorp/go-hclog` — Hashicorp-ecosystem (could realistically appear if a future drop adds Vault/Consul integration)
- `github.com/inconshreveable/log15` — legacy, low-use
- `github.com/op/go-logging` — legacy, low-use
- `github.com/tidwall/log` — niche
- `golang.org/x/exp/slog` — special: this WAS the experimental slog before stdlib promotion in Go 1.21. Since Go 1.21+, the stdlib path is `log/slog`. The experimental path still works (`golang.org/x/exp/slog` re-exports stdlib slog under the `slog` package alias). Importing the experimental path from a Go 1.26 codebase would be a smell but is NOT "non-stdlib" in the structural sense.

R2's pattern doesn't catch the long-tail. SPEC §1.1.19's universal clause does. R2's pattern is a "best-effort defense in depth" — it catches the realistic-accident loggers without requiring a full module-graph traversal.

**Counterexample shape (failed).** A builder accidentally imports `github.com/hashicorp/go-hclog`. R2's 6.3 A8 pattern misses it. SPEC §1.1.19 is violated. The build-QA falsification pass on DROP_6 would catch this on a broader re-check, but the plan-level AC is silent.

**Severity: LOW advisory.** The pattern is broader than R1 yet still narrower than SPEC §1.1.19's universal clause. Two cleaner alternatives exist:
- **Option A:** Use `go list -m all` to enumerate all transitive deps + grep for "log" — module-graph-level falsification.
- **Option B:** Tighten the rg pattern by querying pkg.go.dev's top-N logging libraries periodically (out of scope for DROP_6).

R2's current pattern is "good enough for now" — orchestrator's call whether to add a build-time module-graph check in build-QA. Not a blocker; the build-QA falsification re-runs the SPEC §1.1.19 attack at higher fidelity per cascade discipline.

**Verdict: REFUTED on blocker-worthiness; LOW advisory rolls to orchestrator.**

---

### Attack-4 (CONFIRMED, LOW severity) — CE-2 pattern false-positive risk on non-Go files

**Attack.** R2's broader rg pattern in 6.3 A8 reads `rg "github.com/charmbracelet/log|go.uber.org/zap|github.com/rs/zerolog|github.com/sirupsen/logrus|github.com/golang/glog|k8s.io/klog" next/`. Scope is `next/` — does this include non-Go files (README.md, comments in markdown, future SPEC excerpts)?

**Attempt.** Probed `next/` (`ls next/`): README.md, cover.out, go.mod, magefile.go, plus internal/ + cmd/ + bin/. `rg` without `--type go` recurses into ALL files including README.md, magefile.go, go.mod, cover.out.

Tested actual current state: `rg "github.com/charmbracelet/log|go.uber.org/zap|github.com/rs/zerolog|github.com/sirupsen/logrus|github.com/golang/glog|k8s.io/klog" next/` → 0 matches today.

But the AC is forward-looking: future commits might add discussion of these libraries in README.md, magefile.go comments, or future doc files. Example:
- A future README.md note: "We chose `log/slog` over `go.uber.org/zap` because..." → A8 false-positives.
- A future magefile.go comment: "// alternative: zap (rejected per §1.1.19)" → A8 false-positives.

This is a NON-BLOCKING but real false-positive surface. The check should scope to `.go` files (the SPEC §1.1.19 falsifiable clause is about IMPORTS — only Go source files have imports).

**Concrete counterexample reproduction.** A builder in a future drop adds `// rejected zap` comment to `next/internal/adapters/log/slog/adapter.go`. 6.3 A8 fires (false-positive). The builder must rewrite the comment or scope-down the rg.

**Severity: LOW.** False-positive cost is "edit a comment". Not a correctness failure. But it's also a [[fail-loud-always]] inversion — the sentinel will sometimes fire on legitimate prose, which weakens its signal.

**Mitigation (LOW advisory roll to orchestrator).** Recommend tightening 6.3 A8 (and parallel narrow checks in A7, 6.2 A6, 6.4 A5) to scope: `rg --type go "..."` OR `rg --glob '*.go' "..."`. Same fix for 6.3 A11 (old-tree import sentinel). Either fix-in-plan R2.5 or fix-in-build via build-QA AC tightening — orchestrator's call.

**CONFIRMED counterexample but LOW severity** — does NOT raise the verdict above PASS per the "no unmitigated HIGH/MED" gate.

---

### Attack-5 (REFUTED) — Attack-9 sentinel scope / false-positive on rebuild module path

**Attack.** Per spawn brief: 6.3 A11 reads `rg "github.com/evanmschultz/hylla/internal/" next/`. The rebuild module is `github.com/evanmschultz/hylla-next` (with `-next` suffix). Does A11 false-positive on the rebuild's own module path?

**Attempt.** String-match test:
- A11 pattern: `github.com/evanmschultz/hylla/internal/`
- Rebuild path: `github.com/evanmschultz/hylla-next/internal/`
- After `hylla` in the pattern is `/`. After `hylla` in rebuild path is `-` (in `hylla-next`).
- `hylla/internal/` is NOT a substring of `hylla-next/internal/` because of the `-next` interposition.

Probed live: `rg "github.com/evanmschultz/hylla/internal/" next/` → 0 matches (today). `rg "github.com/evanmschultz/hylla-next/internal/" next/` → 2 matches (rebuild test files, expected).

Pattern is specific enough to discriminate. Old-tree imports trigger; rebuild imports don't.

**Verdict: REFUTED.** A11's pattern correctly discriminates old-tree from rebuild module paths.

**Note.** A11 inherits the same `.go`-scoping false-positive risk as A8 (covered under Attack-4 above) — a markdown file discussing the old-tree path will false-positive. Same LOW-severity mitigation applies.

---

### Attack-6 (REFUTED) — CE-3 setter clarification prose drift

**Attack.** §1 Evidence (line 60) now says "5 setter methods (SetLevel, SetPrefix, SetReportTimestamp, SetReportCaller, SetTimeFormat). SetColorProfile and SetProcessLogStyles are NOT on the port — they are concrete-adapter-only methods..." Did R2's prose-edit accidentally drop OTHER information from the original §1 Evidence line?

**Attempt.** Compared R2 line 60 vs R1 falsification's CE-3 description of the original line:

- R1 CE-3 quoted the ORIGINAL line: "10-method interface including setter methods (SetLevel, SetPrefix, SetReportTimestamp, SetReportCaller, SetTimeFormat, SetColorProfile, SetProcessLogStyles)" — 7 setters claimed (factually wrong).
- R2 post-absorption line: "10-method interface including 5 setter methods (SetLevel, SetPrefix, SetReportTimestamp, SetReportCaller, SetTimeFormat). SetColorProfile and SetProcessLogStyles are NOT on the port — they are concrete-adapter-only methods on the Charm-log-backed `*Logger` struct in `internal/adapters/observability/logger/log.go` (termenv-typed parameters; not port-level). All 5 port setters are moved to LoggerConfig in the rebuild — they do NOT appear on the rebuild's Logger interface."

R2's edit:
- Pins setter count to 5 (matches old-tree port).
- Names the 5 actual port setters (matches old-tree port).
- Clarifies SetColorProfile / SetProcessLogStyles as adapter-only (matches concrete `*Logger` struct).
- Adds new prose: "All 5 port setters are moved to LoggerConfig in the rebuild — they do NOT appear on the rebuild's Logger interface."
- Cites the old-tree file path correctly (`internal/adapters/observability/logger/log.go`).
- Notes "termenv-typed parameters; not port-level" — preserves R1's distinguishing observation.

No information was DROPPED. R2 EXPANDED the line with a clarification. The "10-method interface" framing is preserved. Surrounding context (slog API line, module line, mage gate line) is untouched.

**Verdict: REFUTED.** Prose-edit is additive and accurate.

---

### Attack-7 (REFUTED) — F1 Blocked-by rewrite cascade vocab

**Attack.** Per spawn brief: F1 rewrote 6.1 Blocked-by to "must be fully closed; DROP_5c creates...". Is "fully closed" the right cascade vocab? Cascade convention is `state: done`.

**Attempt.** Read PLAN.md line 108 verbatim: "**Blocked by:** DROP_5c (must be fully closed; DROP_5c creates `next/internal/ports/` package which 6.1 extends after 5c.3 closes)".

Cascade vocabulary survey:
- `PLAN.md` state field uses lowercase string values: `planning`, `building`, `done`, `blocked` (per CLAUDE.md "Drops and Droplets" section).
- WORKFLOW.md Phase 7 is "closeout" — drops "close" at closeout. The verb "closes" is established cascade vocab for the transition into `state: done`.
- `Closed:` field appears in PLAN.md headers (line 21: `**Closed:** —`) — meaning closeout date, not state.
- "fully closed" in prose context is a synonym for "fully complete" — referring to the drop having traversed closeout.

The drop-level Blocked-by (line 4) uses "fully complete". Droplet 6.1 Blocked-by (line 108) uses "fully closed". Both are forms of the same semantic — drop reached `state: done` via closeout.

Is this inconsistency between drop-level and droplet-level a problem? It's a mild prose inconsistency but not a falsification surface. R1's F1 advisory was specifically to fix the contradiction "(complete — ... after 5c.3 closes)" — R2's rewrite resolves that contradiction by saying "must be fully closed ... after 5c.3 closes" (no more "complete" claim conflicting with "after 5c.3 closes" future-looking phrase; both clauses now point at the same future event).

Could the wording be tightened further? "DROP_5c (must be `state: done` — DROP_5c creates `next/internal/ports/`...)" would use exact cascade vocab. But "fully closed" is informally readable and unambiguous in context.

**Verdict: REFUTED.** F1 absorption resolves R1's contradiction; the "fully closed" phrasing is informal-but-cascade-aligned. No counterexample lands.

---

### Attack-8 (REFUTED) — F2 A7 rewrite forward-looking removal

**Attack.** Per spawn brief: F2 rewrote 6.1 A7 to ground the testless-gate justification in current/post-5c state. Is the wording still forward-looking (depends on 5c.3 landing tests)?

**Attempt.** Read PLAN.md line 125 verbatim:

> "`mage checkPkg internal/ports` passes from `next/` (package compiles cleanly; no test file added by this droplet; coverage gate passes because DROP_5c.3 already lands tests in this package, and 6.1 adds zero new statements)."

Wording analysis:
- "DROP_5c.3 already lands tests in this package" — uses present-perfect "already lands" → asserts a fact about state at the time 6.1 builds.
- This is BLOCKER-GATE-RELATIVE forward-looking: at the time 6.1 dispatches (post-DROP_5c closeout per the Blocked-by gate), DROP_5c.3 HAS ALREADY landed tests. So at 6.1 build time, the statement is past-tense.
- "6.1 adds zero new statements" — present-tense fact about 6.1's own scope.

The original R1 F2 finding was that the A7 wording was "forward-looking at authoring time" — i.e., at PLAN.md authoring (R0/R1), DROP_5c hadn't closed yet, so claiming "DROP_5c.3 already lands tests" was a future projection. R2's rewrite still uses "already lands" — which is STILL forward-looking at the time PLAN.md is read pre-build.

But — and this is the key — the cascade contract makes this safe: the Blocked-by gate (6.1 line 108: "DROP_5c must be fully closed") ensures that by the time a builder reads A7 to verify the gate, DROP_5c IS complete. So the temporal reference frame for AC A7's "already lands" is "at builder dispatch time" not "at PLAN.md authoring time".

Per `[[plan-docs-living-only]]`: forward-looking plan prose is fine when the gate enforces the precondition. Past-tense statements that refer to a hypothetical past would be the violation.

**Verdict: REFUTED.** F2 absorption is consistent with cascade gate semantics. The "already lands" wording is correct at the temporal reference frame the AC operates in (builder dispatch time).

---

### Attack-9 (CONFIRMED, LOW severity) — R2 absorption note historical roll-up

**Attack.** Per `[[plan-docs-living-only]]`: PLAN.md R2 absorption note (top of `## Planner`, line 31) must be forward-looking. Read the note — does it enumerate "5 categories of changes" (historical) or commit to forward state (forward-looking)?

**Attempt.** Read PLAN.md line 31 verbatim:

> "**R2 absorption (2026-05-18):** Plan-QA R1 both twins passed. Six findings absorbed: (1) pinned FakeLogger.With to Impl A (isolated Calls per child) via new Decision + tightened 6.2 AC A8; (2) broadened §1.1.19 sentinel in 6.3 to catch non-charmbracelet loggers + added old-tree-import sentinel; (3) corrected §1 Evidence setter count from 7 to 5 with adapter-only clarification; (4) rewrote 6.1 Blocked-by parenthetical (F1); (5) removed forward-looking claim from 6.1 A7 (F2)."

This is a **historical roll-up** — it enumerates 5 (claimed 6) past R2 edits. Per `[[plan-docs-living-only]]` memory rule: "never include 'resolved by prior discussion' rollups in PLAN.md / SKETCH.md / design-notes / handoff docs; git log carries resolution history."

The note serves as a change-summary but VIOLATES the forward-looking-only rule. The same information could be expressed forward-looking by integrating the changes into the relevant sections (which R2 already DID — Decision blocks, AC A8, etc. all carry the new content). The historical roll-up is redundant with the forward state.

Sub-issue: the note says "Six findings absorbed: (1) ... (5) ..." — labels say six but enumeration shows five. Counting:
- (1) Impl A pin (CE-1)
- (2) broader §1.1.19 + old-tree import sentinel (CE-2 + Attack-9 — bundled)
- (3) setter count (CE-3)
- (4) F1
- (5) F2

That's 5 listed items covering 6 findings (CE-2 and Attack-9 are merged into item 2). "Six findings absorbed" is correct count; "(1)...(5)" is correct enumeration count of bundled items. The numbering discrepancy is a minor labeling clarity issue, NOT a substantive defect.

**Concrete counterexample reproduction.** A future planner reading PLAN.md at DROP_7 plan-time will see the R2 absorption note at the top of `## Planner`, which violates living-only doctrine. Either:
- The note becomes stale (correct-as-of-2026-05-18 but plan moves on).
- A future R3/R4 layer adds MORE rollup notes on top, creating an archaeological strata.

Both outcomes are anti-clean. Per `[[always-lean-clean-consistent]]`: the cleanest end-state is no rollup note in PLAN.md, with the changes living forward-only in the relevant sections (already done) and history in `PLAN_QA_FALSIFICATION.md` + `PLAN_QA_PROOF.md` + `PLAN_QA_FALSIFICATION_R2.md` + `PLAN_QA_PROOF_R2.md` + git log.

**Severity: LOW.** The rollup is informative but doctrinally wrong. Build behavior is unchanged. Falsification gate is unaffected.

**Mitigation (LOW advisory roll to orchestrator).** Remove line 31 (the R2 absorption note) entirely. The R2 changes are already integrated into:
- `## Planner` §1 Evidence (CE-3 fix)
- `## Planner` Droplet 6.1 Blocked-by (F1 fix)
- `## Planner` Droplet 6.1 A7 (F2 fix)
- `## Planner` Droplet 6.2 A8 (CE-1 fix)
- `## Planner` Droplet 6.3 A8 (CE-2 fix)
- `## Planner` Droplet 6.3 A11 (Attack-9 fix)
- `## Notes` Decision blocks for Impl A pin + falsifiability gate

The rollup adds no information not present elsewhere. History lives in `PLAN_QA_*.md` and git log.

**CONFIRMED counterexample but LOW severity** — does NOT raise the verdict above PASS.

---

### Attack-10 (REFUTED) — State-stays-`planning`

**Attack.** Per spawn brief: verify PLAN.md state field unchanged (still `planning`).

**Attempt.** Read PLAN.md line 3: "**State:** planning". Confirmed.

R2 absorption is a plan revision, not a drop close. State remaining `planning` is correct — only orchestrator (after both R2 plan-QA twins pass) flips state to `building` to authorize droplet dispatch.

**Verdict: REFUTED.** State correctly preserved.

---

### Attack-11 (REFUTED) — Cross-droplet-AC drift

**Attack.** R2 modified 6.1 A7, 6.2 A8 (new), 6.3 A8 (broadened), 6.3 A11 (new). Did any UNFLAGGED AC accidentally change? Spot-check 6.4 (NoOp adapter) — R2 should not touch 6.4 at all.

**Attempt.** Enumerated all ACs:
- 6.1: A1-A7 (7 ACs) — A7 modified per F2 (expected).
- 6.2: A1-A8 (8 ACs) — A8 ADDED per CE-1 (expected). A1-A7 should be unchanged from R1.
- 6.3: A1-A11 (11 ACs) — A8 broadened per CE-2 (expected); A11 added per Attack-9 (expected). A1-A7, A9, A10 should be unchanged from R1.
- 6.4: A1-A7 (7 ACs) — should be COMPLETELY untouched.

Spot-check via `rg -n "^- A[0-9]+:" workflow/drops/DROP_6_LOGGER_PORT/PLAN.md`:
- 6.4 ACs at lines 237-243. Content:
  - A1: file existence (line 237) — unchanged shape.
  - A2: compile-time assertion (line 238) — unchanged shape.
  - A3: 5-method no-panic (line 239) — unchanged shape.
  - A4: With returns non-nil Logger (line 240) — unchanged shape.
  - A5: zero `charmbracelet/log` imports (line 241) — STILL narrow pattern (not broadened). This is *intentional asymmetry* — per §"SPEC §1.1.19 falsifiability gate" (line 295-297), the canonical broader sentinel is in 6.3 A8 (repo-wide); 6.4's package-local check stays narrow.
  - A6: no `log/slog` import in NoOp source (line 242) — unchanged shape.
  - A7: `mage checkPkg internal/adapters/log/noop` (line 243) — unchanged shape.

6.4 was NOT touched. Correct.

**Verdict: REFUTED.** No collateral AC drift.

---

### Attack-12 (REFUTED, intentional design) — R2-introduced asymmetry

**Attack.** R2 added the broader §1.1.19 sentinel to 6.3 A8 ONLY. If §1.1.19 is a HARD INVARIANT, shouldn't ALL droplets (or at minimum 6.1 + 6.2) also be checked? Per [[always-lean-clean-consistent]] Rule 6: surface if asymmetric application.

**Attempt.** Read PLAN.md §"SPEC §1.1.19 falsifiability gate" (lines 295-297):

> "The canonical §1.1.19 sentinel (6.3 A8) now covers charmbracelet AND the most common non-stdlib loggers: `rg \"github.com/charmbracelet/log|go.uber.org/zap|...\" next/`. The check fires on 6.3's ACs (slog adapter — highest risk of drift) and covers the full `next/` tree. Additionally, 6.3 A11 guards against old-tree cross-imports..."

The asymmetry is **intentional and documented**:
- 6.3 A8 scope is `next/` — repo-wide. A single execution catches violations in 6.1, 6.2, 6.4, and 6.3 itself.
- 6.1/6.2/6.4 have narrower package-local checks (own-file/own-package scope) as defense-in-depth.
- The "canonical" sentinel runs in 6.3 because:
  1. 6.3 is the slog-adapter droplet — highest drift risk (the adapter is where a developer might reach for `zap` or `zerolog` as a "drop-in replacement").
  2. 6.3 imports `log/slog` directly, so a builder authoring 6.3 has the most direct contact with the §1.1.19 contract.
  3. By the time 6.3 verifies, 6.1 and 6.2 are complete (6.3 is blocked_by 6.1, may parallel with 6.2 but both target ports/) — so 6.3's repo-wide check covers any violation that landed in 6.1/6.2.

Per [[always-lean-clean-consistent]] Rule 6 ("surface ALL asymmetries; no role-separation defenses"): I am surfacing this asymmetry. The defense is NOT "different roles" / "different contexts" — it is single-sentinel-hosting-with-repo-wide-scope. The asymmetry is structural (one droplet runs the broader check repo-wide; others run narrower package-local checks for defense-in-depth).

Is this the cleanest design? Alternative: every droplet has the broader check. Cost: 4x cost duplication, 4x re-execution of an identical rg pattern. The single-canonical-sentinel-with-repo-wide-scope is cleaner and the §"SPEC §1.1.19 falsifiability gate" note documents the design choice.

**Is there a counterexample?** A scenario where the asymmetry produces wrong behavior: if 6.3 is skipped or its AC verification fails to run, the repo-wide §1.1.19 check is missed. But this is a meta-concern about gate-execution, not about gate-design. Every drop has the structural risk "what if the AC verification doesn't run?" — that's why the orchestrator runs `mage check` at DROP_6 closeout (line 293) which catches build-level violations regardless of per-droplet AC.

**Verdict: REFUTED.** The asymmetry is intentional, documented, structurally sound, and not defensible-by-role-separation. It's defensible-by-design (single canonical sentinel + repo-wide scope + drop-level mage check as backstop).

---

### Cascade-vocabulary attacks (re-validated post-R2)

- **Droplet-with-children:** 6.1-6.4 all leaves. PASS.
- **Segment path/package overlap without `blocked_by`:** Re-validated — 6.2/6.3/6.4 still disjoint packages with 6.1 as common upstream. PASS.
- **Empty-`blocked_by` confluence:** No confluence drops. PASS.
- **Confluence with partial upstream coverage:** N/A. PASS.
- **Role / structural_type contradictions:** N/A. PASS.

### §4.4 global L1 plan-QA sweep (re-validated)

1. **Blocker-graph acyclicity.** 6.1 → {6.2, 6.3, 6.4}. No cycle. PASS.
2. **Sibling-overlap-without-blockers.** Re-validated. PASS.
3. **Leaf-acceptance-criteria-compose-into-L1-outcome.** Logger interface (6.1) + FakeLogger (6.2) + slog adapter (6.3) + NoOp adapter (6.4) composes into DROP_6's claimed outcome (Logger port shipped per SPEC §2.9). R2 didn't add/remove droplets; composition unchanged. PASS.
4. **Orphan-droplet check.** Every droplet has parent + upstream. PASS.

### Shipped-but-not-wired (re-validated)

DROP_6 ships port + adapters; no consumer-wiring claim. R2 didn't introduce any new wiring claim. PASS.

---

## Verdict

**PASS** — no unmitigated HIGH/MED counterexamples.

**Confirmed counterexamples (LOW only):**
- **Attack-4** (LOW): CE-2 broader rg pattern not scoped to `.go` files; future README/comment additions can false-positive. Same scoping issue applies to A11 (Attack-5 note) and narrow `charmbracelet/log` checks in A7/6.2 A6/6.4 A5. Mitigation: `rg --type go` / `--glob '*.go'` scoping. Builder-discretion AC tightening or fix-in-build via build-QA.
- **Attack-9** (LOW): R2 absorption note (line 31) is a historical roll-up violating `[[plan-docs-living-only]]`. Mitigation: remove the note; the changes are already integrated forward-looking into Decision blocks + ACs + §1 Evidence.

**Advisory:**
- **Attack-2** (advisory): CE-1 Decision-block rationale adequate but could name "WHY NOT Impl B" with [[fail-loud-always]] framing for extra clarity. Editorial preference, not correctness gap.
- **Attack-3** (advisory): CE-2 broader pattern still narrower than SPEC §1.1.19's universal clause; misses long-tail loggers (`hclog`, `apex/log`, etc.). Acceptable as defense-in-depth; build-QA falsification re-runs broader checks. No blocker.

**Refuted attacks:** Attack-1 (CE-1 AC fidelity high), Attack-5 (A11 pattern discriminates correctly), Attack-6 (CE-3 prose-edit is additive, no drift), Attack-7 (F1 absorption resolves R1 contradiction), Attack-8 (F2 absorption consistent with cascade gate semantics), Attack-10 (state preserved), Attack-11 (no collateral 6.4 drift), Attack-12 (asymmetry is intentional + documented + structurally sound).

**No droplet decomposition change recommended.** The 4-droplet, 3-package, 6.1 → {6.2 ∥ 6.3 ∥ 6.4} shape remains correct.

**Routing recommendation:** All 4 LOW items (2 CONFIRMED + 2 advisory) roll to orchestrator. Orchestrator's call whether to do R3 (clean up Attack-9 rollup note + scope-down Attack-4 rg patterns) or absorb into build-QA as builder-discretion AC tightenings. None blocks build dispatch.

---

## Hylla Feedback

N/A — Hylla MCP was unavailable per spawn-prompt override. All evidence gathered via `Read`, `Bash` (`rg`, `ls`, `cat` for `cover.out`), and live false-positive probing against `next/`. No fallback miss to record because the artifact was never queried.
