# DROP_5c — Plan-QA Falsification (Round 2)

**Verdict:** pass
**Round:** 2
**Reviewer:** go-qa-falsification-agent
**Date:** 2026-05-18
**Plan under review:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5c_HEXAGONAL_VIOLATION_FIX/PLAN.md` (R2 — same 3-droplet decomposition as R1, plus R2 absorption header + 3 new §Notes paragraphs + 1 AC wording fix + A9 removal).

---

## Round 2 (Falsification)

### Scope of R2 review

R2 absorbed R1's 5 findings:

| R1 finding | R2 action | R2 site |
|---|---|---|
| CE-1 (MED) — OWNERSHIP_CONTRACT row 70 framing | new §Notes "Closeout commitment" paragraph | PLAN.md:138-140 |
| CE-2 (LOW) — flat-structure convention not pinned for future ports | new §Notes "Future port-drop structure convention" paragraph | PLAN.md:142-144 |
| A13 (LOW) — 5c.3 A9 repo-wide `mage check` redundancy | A9 removed from 5c.3 ACs | PLAN.md:104-112 |
| A15 (LOW) — 5c.1 A1 module-vs-import-path wording | A1 rewritten with import-path-within-module phrasing | PLAN.md:69 |
| A20 (LOW) — `fileURI` URI-vs-path semantics | new §Notes "`fileURI` semantics — LSP URI form" paragraph | PLAN.md:146-148 |

R2 changes are entirely additive (3 new §Notes, 1 new R2-absorption summary at top of `## Planner`) plus 2 surgical edits (5c.1 A1 wording, 5c.3 A9 removal). No droplet was added, removed, or re-split. No `blocked_by` graph change. No path / package change.

R2 falsification re-attacks the new surfaces ONLY — R1's attack matrix on the unchanged decomposition still stands.

---

### Independent evidence (R2 deltas)

Re-verified from disk:

| Claim | Evidence | Verdict |
|---|---|---|
| `next/go.mod` declares `module github.com/evanmschultz/hylla-next` | direct Read | confirmed |
| Old-tree `internal/ports/lsp.go` uses `fileURI string` parameter on Definition / PackageInfo / References / Doc (all 4 methods take `fileURI string`) | direct Read (lines 13, 15, 17, 19) | confirmed |
| Old-tree `internal/ports/parser.go` returns `[]golang.File`; `ParseFiles` does not take a `fileURI` | direct Read | confirmed |
| Today's date is 2026-05-18 | `date "+%Y-%m-%d"` | confirmed |
| R2 absorption commit `d60c9bf` made 2026-05-18 16:00:40 -0700 | `git log --format=%ci d60c9bf` (via `git show d60c9bf --stat`) | confirmed |
| PLAN.md R2 absorption note dates itself "2026-05-16" | direct Read PLAN.md:27 | confirmed |
| SPEC §11.10 names DROP_6 = "Logger port" and DROP_7 = "StoragePort interface" | SPEC.md:1717-1718 | confirmed |
| §Notes structure: all sections use `### <heading>` H3 + prose body; R2 additions match this shape | direct Read PLAN.md:116-148 | confirmed |
| WORKFLOW.md Phase 7 step 1 specifies closeout writes `CLOSEOUT.md` aggregating `## Hylla Feedback` + appending to `REFINEMENTS.md`; does NOT explicitly name "update OWNERSHIP_CONTRACT row text" as a closeout responsibility | direct Read WORKFLOW.md:212-223 | confirmed |

---

### Attack matrix (10 R2-delta attacks attempted)

#### B1 — CE-1 absorption completeness: does §Notes paragraph commit a concrete apply-site?

- **Hypothesis:** §Notes "Closeout commitment" paragraph (PLAN.md:138-140) describes what row 70 must read AFTER drop-close. But unless the §Notes prose names a concrete actor and apply-site, row 70 stays stale and CE-1 is unmitigated.
- **Evidence:** The paragraph reads: "At drop-close (CLOSEOUT.md / L1 closeout sweep), OWNERSHIP_CONTRACT row 70 must be updated to reflect: ..." The apply-site IS named: CLOSEOUT.md (drop-close, Phase 7) or L1 closeout sweep. The replacement framing text is quoted verbatim in the paragraph.
- **Verdict:** **MITIGATED.** Apply-site is explicit, replacement text is verbatim, no ambiguity for the closeout actor.
- **Side observation:** WORKFLOW.md Phase 7 does not list "update OWNERSHIP_CONTRACT row text" as a generic closeout step — it lists CLOSEOUT.md writing + REFINEMENTS.md + HYLLA_FEEDBACK.md appending + state-flip. The row-70 update is a one-off drop-specific commitment, which is exactly what a §Notes "Closeout commitment" paragraph is for. The discoverability path is: Phase 7 actor reads the drop's PLAN.md (canonical truth for drop-specific work) and follows committed closeout actions. This is consistent with the project's MD-driven cascade discipline.

#### B2 — CE-2 forward convention as scope creep on future planners

- **Hypothesis:** §Notes "Future port-drop structure convention" paragraph commits that DROP_6 (Logger), DROP_7 (StoragePort), and "any later service-layer ports" adopt flat structure. DROP_5c's planner is reaching beyond its drop scope to bind future planners. Is this an over-reach?
- **Evidence:** Per `[[always-lean-clean-consistent]]` Rule 6, asymmetry within a single tree (`next/internal/ports/`) is the explicit harm being prevented. The paragraph documents a CONVENTION for THIS tree, not a SPEC rule — and provides an explicit escape hatch: "unless port-specific complexity — for example, multiple variant implementations needing isolation, or a port's fake requiring so many internal helpers that a sub-package is cleaner — explicitly justifies a sub-package split. When a future drop introduces a sub-package split, that drop refactors the whole `internal/ports/` tree to match the new shape in the same droplet." A future drop can pick sub-package if it justifies AND refactors whole-tree. That's not a lock-in; it's a coordination convention against half-state asymmetry.
- **Verdict:** **MITIGATED.** The convention is correctly scoped to the `next/internal/ports/` tree, not to SPEC. The escape hatch (whole-tree refactor in the same droplet) is explicit. DROP_6 / DROP_7 planners reading PLAN.md before authoring will see this convention; if they disagree they can refactor in the same drop. No over-reach.
- **LOW advisory (deferred only):** discoverability of this convention from DROP_6+ relies on the future planner reading DROP_5c/PLAN.md §Notes during their planning Phase 1. PLAN.md (the active drop's own plan) is the natural place for THIS convention. Hoisting into CLAUDE.md / WORKFLOW.md would be premature for a one-shot 2-port tree.

#### B3 — A13 absorption: only A9 removed; check for other misplaced repo-wide gates

- **Hypothesis:** R2 dropped A9 (`mage check` repo-wide) from 5c.3. Did any other droplet smuggle in a repo-wide gate that R2 missed?
- **Evidence:** Re-scanned all 3 droplets' ACs for `mage check` (repo-wide):
  - 5c.1 A5: `mage checkPkg internal/ports` — touched-package only. ✓
  - 5c.2 A7: `mage checkPkg internal/ports` — touched-package only. ✓
  - 5c.3 A1-A8 (post-A9-removal): A8 is `mage checkPkg internal/ports` with 70% coverage — touched-package only. ✓
  - No droplet AC references `mage check` (repo-wide) post-R2.
- **Verdict:** **MITIGATED.** Per-droplet ACs uniformly use `mage checkPkg internal/ports`. Phase 6 drop-close picks up repo-wide `mage check` per WORKFLOW.md:206 — that's the correct division.

#### B4 — A15 wording precision: module path correctness

- **Hypothesis:** R2's new A1 wording is "import path `github.com/evanmschultz/hylla-next/internal/ports` within module `github.com/evanmschultz/hylla-next`". The module name must match `next/go.mod` exactly.
- **Evidence:** `next/go.mod:1` declares `module github.com/evanmschultz/hylla-next`. R2's A1 wording matches verbatim.
- **Verdict:** **MITIGATED.** Module identifier is correct; import path is the canonical concatenation `<module>/internal/ports`.

#### B5 — A20 `fileURI` semantics: anchor correctness

- **Hypothesis:** §Notes "`fileURI` semantics — LSP URI form" paragraph says "every `fileURI string` parameter in the LSPPort interface Godoc." But 5c.2 hasn't been written yet — does the OLD-tree LSPPort actually use `fileURI string`, justifying this Godoc mandate? Or does it use `golang.Position` such that `fileURI` won't even appear in the rebuild signatures?
- **Evidence:** Direct Read of old-tree `internal/ports/lsp.go:11-20`:
  - `Definition(ctx, fileURI string, pos golang.Position) (golang.Definition, error)`
  - `PackageInfo(ctx, fileURI string) (golang.PackageInfo, error)`
  - `References(ctx, fileURI string, pos golang.Position) ([]golang.Reference, error)`
  - `Doc(ctx, fileURI string, pos golang.Position) (string, error)`
  - All 4 methods take `fileURI string` (not `golang.URI` or filesystem path). The string parameter already IS language-neutral and IS preserved by 5c.2 AC A2 ("4 methods from the old-tree shape ... using language-neutral DTO parameter and return types").
- **Verdict:** **MITIGATED.** Old-tree shape carries `fileURI string` on every LSPPort method; rebuild preserves the shape; the Godoc mandate is correctly anchored. Builder will see `fileURI string` parameters and the §Notes paragraph tells them what semantics to document.
- **Side observation:** §Notes paragraph says "for example `References`, `Definition`, and `Doc`" — omits `PackageInfo` from the example list. PackageInfo also takes `fileURI string`. Minor wording imprecision — the "for example" qualifier preserves correctness (it's an open list, not closed), and the directive ("every `fileURI string` parameter in the LSPPort interface Godoc") covers all 4. Not blocking.

#### B6 — Three new §Notes paragraphs: structural parallelism

- **Hypothesis:** R2 added 3 new §Notes paragraphs (Closeout commitment, Future port-drop convention, `fileURI` semantics). Are they structurally parallel — same heading depth, same prose form — with the pre-existing §Notes paragraphs?
- **Evidence:** All 7 §Notes sections (4 pre-R2 + 3 new) use `### <heading>` H3 + paragraph(s) of prose. All start with a descriptive H3 (Decision / Mage context / Closeout commitment / Future port-drop / `fileURI` semantics / Hylla Feedback). No section uses a different shape.
- **Verdict:** **MITIGATED.** R2 §Notes additions match pre-existing §Notes shape exactly. No new structural asymmetry.

#### B7 — R2 absorption header at top of `## Planner`: forward-vs-resolved framing

- **Hypothesis:** Per `[[plan-docs-living-only]]`: plan docs are forward-looking only; "resolved/applied" rollups belong in git log. The R2 absorption note at PLAN.md:27 reads: "**R2 absorption (2026-05-16):** CE-1 routed to closeout — ...; CE-2 pinned flat-structure convention ...; A13 dropped ...; A15/Proof-1.1 wording precision applied ...; A20 fileURI URI semantics committed ...". This enumerates 5 ITEMS as if they were historical resolutions. Is this prohibited?
- **Evidence:** Re-read `[[plan-docs-living-only]]` framing: "never include 'resolved by prior discussion' rollups in PLAN.md / SKETCH.md / design-notes / handoff docs; git log carries resolution history." The R2 absorption note does carry the form of a historical rollup. However, two mitigations apply:
  - **Functional difference:** R2 absorption maps R1 findings → R2 PLAN.md sites (where each absorption LANDED). That's a forward-looking navigation aid for the next reader ("CE-1 → see §Notes Closeout commitment"). It's not "resolved by prior discussion" — it's "where the absorption text lives in THIS document." That's an index, not history.
  - **Project precedent:** R1 falsification (PLAN_QA_FALSIFICATION.md:38-205) is durable per the WORKFLOW.md file-lifecycle table (never `git rm`d). The R2 absorption note pointing at R1 findings does not duplicate them; it indexes them. Git log alone cannot tell a future reader where in PLAN.md a finding's absorption text landed.
- **Verdict:** **MITIGATED — LOW advisory.** The R2 absorption note is borderline; it could be sharpened to read more like a forward-pointing index ("CE-1 absorption: see §Notes Closeout commitment; CE-2 absorption: see §Notes Future port-drop convention; ...") and less like a past-tense list of completed actions. Not blocking — current wording is intelligible and the forward-pointing intent is clear from the §Notes targets being named. If the dev considers this a `[[plan-docs-living-only]]` violation in spirit, a wording sweep at next plan revision would resolve cleanly.

#### B8 — R2 commit drift on unchanged sections

- **Hypothesis:** Did R2 inadvertently drift any of: §1 audit findings (lines 29-55), 5c.1 A2-A5, 5c.2 A1-A7, 5c.3 A1-A8?
- **Evidence:** `git diff fc5c4ac d60c9bf -- workflow/drops/DROP_5_SPEC_REVISION/DROP_5c_HEXAGONAL_VIOLATION_FIX/PLAN.md` shows only:
  - +1 R2 absorption header (line 27).
  - 5c.1 A1 wording fix (single-line replace).
  - 5c.3 A9 line removed.
  - 3 new §Notes paragraphs appended at lines 138-148.
  - Net: +15 -2.
- **Verdict:** **MITIGATED.** Zero drift on unchanged sections. R2 is surgically additive.

#### B9 — Date format consistency: "2026-05-16" in R2 absorption note vs today 2026-05-18

- **Hypothesis:** The spawn prompt notes "orch-direct fixed a 2026-05-18 typo at commit `*` — verify the corrected date is correctly 2026-05-16." Today's date is 2026-05-18. The R2 absorption commit (`d60c9bf`) was made on 2026-05-18 16:00:40 -0700. PLAN.md:27 currently reads "**R2 absorption (2026-05-16):**".
- **Evidence:**
  - `date "+%Y-%m-%d"` → `2026-05-18`.
  - `git show d60c9bf --stat` → commit date `Mon May 18 16:00:40 2026 -0700`.
  - PLAN.md:27 R2 absorption note → `2026-05-16`.
  - Adjacent date references: PLAN.md:16 "Started: 2026-05-16" (drop start); PLAN.md:4 "Blocked by: DROP_5b (closed 2026-05-16)" (DROP_5b close date).
- **Analysis:** The R2 absorption happened on 2026-05-18 (today, per the commit timestamp and the `date` command). Dating the R2 absorption note "2026-05-16" predates the absorption commit by 2 days — that's neither today's date nor the absorption commit's date. The spawn prompt's "verify the corrected date is correctly 2026-05-16" instruction is ambiguous: if "corrected" means "matches the original drop-start date for consistency," 2026-05-16 is intentional; if "corrected" means "matches the actual R2 absorption date," 2026-05-18 would be correct.
- **Verdict:** **MITIGATED — LOW advisory.** This is a dev-direction call rather than a falsification gate. Both interpretations have a defensible logic:
  - **Drop-internal consistency** (current `2026-05-16`): PLAN.md elsewhere dates events at 2026-05-16 (drop start, DROP_5b close); the R2 absorption is part of the same "drop calendar day" from the planning narrative's POV.
  - **Wall-clock truth** (`2026-05-18`): commit date and current date both confirm R2 absorption happened on 2026-05-18, two days after drop start.
  - If the dev wants the date to reflect actual commit wall-clock, change to 2026-05-18; if drop-internal narrative consistency wins, leave at 2026-05-16. Either is defensible. Not blocking the verdict; flagged as an advisory for dev disposition.

#### B10 — Apply-site discoverability across three §Notes obligations

- **Hypothesis:** Each new §Notes paragraph describes an obligation. Verify each has a discoverable apply-site so the obligation is NOT lost between R2-plan-pass-close and actual application.
  - CE-1 → closeout actor (Phase 7).
  - CE-2 → future DROP_6 / DROP_7 planners (their Phase 1 PLAN.md authoring).
  - A20 → builder of 5c.2 (Phase 4 build).
- **Evidence:**
  - **CE-1:** §Notes "Closeout commitment" names "CLOSEOUT.md (or L1 closeout sweep)" as the apply-site. Phase 7 actor (orch or commit-builder) reading PLAN.md before writing CLOSEOUT.md sees this. ✓
  - **CE-2:** §Notes "Future port-drop structure convention" applies to "Future port drops (DROP_6 Logger, DROP_7 StoragePort, and any later service-layer ports)." Discoverability path is the future planner reading DROP_5c/PLAN.md during their drop's Phase 1 (because their drop touches `next/internal/ports/` which DROP_5c authored). Future planners SHOULD read the existing tree's plan as part of their own audit (`### §1 Audit findings`). The convention lives where future planners will look — in the plan that established the structure. ✓
  - **A20:** §Notes "`fileURI` semantics — LSP URI form" specifies a Godoc mandate on every `fileURI string` parameter in LSPPort. Discoverability path is the 5c.2 builder reading PLAN.md (their assigned droplet's plan) before writing `next/internal/ports/lsp.go`. The Builder Spawn Contract per WORKFLOW.md requires reading the drop's PLAN.md and the droplet row excerpt — §Notes is part of the same PLAN.md, naturally read in same pass. ✓
- **Verdict:** **MITIGATED.** All 3 obligations have a discoverable apply-site reachable by the natural-flow reader of PLAN.md. No obligation orphaned.
- **LOW advisory:** CE-2 discoverability for a planner 2+ drops out (DROP_7+) is structurally weaker than CE-1 / A20 because more time and planning rounds elapse before the next port drop. If the convention becomes more widely-relevant (3+ ports), hoisting into CLAUDE.md `Project Structure` section or WORKFLOW.md would harden discoverability. Premature for a 2-port tree; not blocking.

---

### Counterexample summary

| ID | Severity | Subject | Status |
|---|---|---|---|
| B1 | — | CE-1 absorption — apply-site is named (CLOSEOUT.md / L1 sweep), replacement text quoted verbatim | MITIGATED |
| B2 | — | CE-2 forward convention — escape hatch (whole-tree refactor) explicit, not over-reach | MITIGATED |
| B3 | — | A13 absorption — all 3 droplets uniformly use touched-package gate; no misplaced repo-wide gates | MITIGATED |
| B4 | — | A15 wording — module path matches `next/go.mod` verbatim | MITIGATED |
| B5 | — | A20 `fileURI` anchor — old-tree LSPPort confirmed to use `fileURI string` on all 4 methods | MITIGATED |
| B6 | — | §Notes structural parallelism — all 7 sections use H3 + prose, additive shape match | MITIGATED |
| B7 | LOW | R2 absorption note at top of `## Planner` could read more clearly as forward-pointing index | open — wording sweep candidate; not blocking |
| B8 | — | R2 diff scope — no drift on unchanged sections | MITIGATED |
| B9 | LOW | R2 absorption note dates "2026-05-16" while commit date is 2026-05-18 (today) | open — dev disposition (drop-internal-narrative vs wall-clock) |
| B10 | LOW | CE-2 discoverability for DROP_7+ planners structurally weaker than CE-1 / A20 | open — premature to hoist; would harden at 3+ ports |

**No HIGH or MED counterexamples.** Three LOW advisories (B7, B9, B10) — none blocking.

---

### Asymmetries scanned per `[[always-lean-clean-consistent]]` Rule 6 (R2 deltas only)

- **§Notes section shape:** all 7 sections (4 pre-R2 + 3 new) use H3 + prose. Consistent.
- **AC gate scope (touched-package):** 5c.1 A5, 5c.2 A7, 5c.3 A8 all use `mage checkPkg internal/ports`. Post-A9-removal: uniform.
- **Date references in PLAN.md:** drop-start `2026-05-16`, DROP_5b close `2026-05-16`, R2 absorption `2026-05-16` — drop-internal consistency. Wall-clock asymmetry against today/commit date is B9 (advisory, dev-disposition).
- **R1 → R2 absorption-note style:** new pattern (top-of-Planner R2 absorption summary). No prior R2-style absorption in this drop family to compare against; precedent for future R3+/R4+. Pattern setter — acceptable.

No `[[always-lean-clean-consistent]]` Rule 6 asymmetries triggered by R2's changes.

---

### Hylla Feedback

N/A — Hylla MCP was unavailable this session per spawn prompt overrides. R2 falsification grounded in direct `Read`, `Bash` (date / git log / git diff / git show / rg), and direct PLAN.md / SPEC.md / WORKFLOW.md / `next/go.mod` / old-tree `internal/ports/*.go` reads. No Hylla-MCP friction to report.

---

### Verdict

**PASS** with 3 LOW advisories (no HIGH, no MED).

- **R2 absorbed all 5 R1 findings cleanly.** CE-1 has a named apply-site (CLOSEOUT.md / L1 closeout) + verbatim replacement text. CE-2 pinned with an explicit whole-tree-refactor escape hatch. A13 removed redundant repo-wide gate (touched-package gate uniform across all 3 droplets). A15 wording matches `next/go.mod` module identifier exactly. A20 anchor verified against old-tree LSPPort (all 4 methods take `fileURI string`).
- **No new structural asymmetries introduced.** R2's 3 new §Notes paragraphs match the pre-existing §Notes shape (H3 + prose); no drift on §1 audit findings, droplet ACs (other than A1 wording / A9 removal), or `blocked_by` graph.
- **LOW advisories (rollable to orchestrator):**
  - **B7** — R2 absorption note at PLAN.md:27 reads borderline-historical; could be sharpened to forward-pointing index style at next plan revision.
  - **B9** — R2 absorption note dates "2026-05-16" while commit date and today's wall-clock are both 2026-05-18; dev-disposition call (drop-internal narrative vs wall-clock truth).
  - **B10** — CE-2 forward-convention discoverability for DROP_7+ planners relies on natural-flow PLAN.md read; would harden at 3+ ports via CLAUDE.md hoist, but premature for the 2-port `next/internal/ports/` tree.

All attacks attempted; none escalate to HIGH or MED. Plan-QA R2 falsification gate clears.

DROP_5c plan-QA R2 ready to proceed to Phase 4 (build) pending sibling Plan-QA-Proof R2 verdict.
