# PLAN_QA_PROOF_R2.md — DROP_5c hexagonal violation fix

**Round:** 2
**Verdict:** **PASS**
**Reviewer role:** plan-qa-proof
**Reviewed plan:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5c_HEXAGONAL_VIOLATION_FIX/PLAN.md` (post-R2 absorption state, commit `d60c9bf`)
**R1 baseline:** `PLAN_QA_PROOF.md` (verdict PASS, 1 MED CE-equivalent + 4 LOW from combined R1 proof + falsification sibling)
**Date:** 2026-05-18

---

## Round 2 (Proof)

### 1. Summary

R2 absorption verification confirms the planner correctly applied all 5 R1 plan-QA items (CE-1, CE-2, A13, A15/Proof-1.1, A20) to `PLAN.md`. Every absorption is grounded in current PLAN.md text and verifiable by direct `Read`. No drift on unflagged R1 content; the unchanged 5c.1 A2-A5, 5c.2 A1-A7, and 5c.3 A1-A8 sections retain their R1 wording. The only structural change to ACs is the removal of 5c.3 A9 (redundant repo-wide `mage check`); the only wording change to ACs is 5c.1 A1 (module-vs-import-path clarification). Three new §Notes paragraphs commit forward-looking changes (closeout reframe, flat-structure convention, fileURI LSP-URI semantics) without enumerating resolved-historical findings. State remains `planning`. **PASS.**

---

### 2. Checklist verification (10 items, all green)

#### 2.1 R2 absorption note present at top of `## Planner` section

- PLAN.md line 27 carries the R2 absorption note immediately under the `## Planner` heading (line 25).
- Note enumerates all 5 items by tag: CE-1, CE-2, A13, A15/Proof-1.1, A20.
- Verbatim: *"**R2 absorption (2026-05-16):** CE-1 routed to closeout — PLAN.md §Notes commits to OWNERSHIP_CONTRACT row 70 framing update at drop-close; CE-2 pinned flat-structure convention for future port drops in §Notes; A13 dropped redundant repo-wide `mage check` from 5c.3 A9 (touched-package gate only; repo-wide is Phase 6 drop-close); A15/Proof-1.1 wording precision applied to 5c.1 A1 (module-vs-import-path); A20 fileURI URI semantics committed in §Notes with Godoc mandate on LSPPort method signatures."*
- **Status:** GREEN.

#### 2.2 CE-1 absorption — Closeout commitment paragraph in §Notes

- PLAN.md lines 138-140 carry `### Closeout commitment: OWNERSHIP_CONTRACT row 70 framing update (CE-1)`.
- Paragraph specifies the new framing text: *"DROP_5c LANDED — CREATED clean language-neutral ports in `next/internal/ports/` (paths were absent in `next/` pre-drop; violations remain only in old-tree reference tree and are pre-fixed by design via correct rebuild architecture). DROP_6+ precondition met."*
- Commits the change to drop-close (CLOSEOUT.md / L1 closeout sweep) — not to this drop's PLAN edits.
- **Status:** GREEN.

#### 2.3 CE-2 absorption — Flat-structure convention paragraph in §Notes

- PLAN.md lines 142-144 carry `### Future port-drop structure convention (CE-2)`.
- Paragraph pins flat structure for `next/internal/ports/` (`<port>.go` interface + `<port>_fake.go` fake, all in package `ports`).
- Extends convention to DROP_6 Logger, DROP_7 StoragePort, and later service-layer ports.
- Documents whole-tree-refactor exception: *"When a future drop introduces a sub-package split, that drop refactors the whole `internal/ports/` tree to match the new shape in the same droplet, avoiding mixed flat-and-nested asymmetry per `[[always-lean-clean-consistent]]` Rule 6."*
- **Status:** GREEN.

#### 2.4 A13 absorption — 5c.3 A9 removed; A8 sole gate

- PLAN.md droplet 5c.3 (lines 96-112) ACs end at A8 (line 112).
- `rg -n "mage check" PLAN.md` returns 6 matches; **zero** are inside any droplet's AC bank. The two AC-level matches (lines 73, 92) are `mage checkPkg internal/ports` (5c.1 A5, 5c.2 A7 — correct, untouched from R1). The remaining matches are: R2 absorption note (line 27), §Notes "Mage context" (line 136 — descriptive, not an AC), §1 SPEC constraints (line 50 — descriptive listing).
- No 5c.3 A9 exists. A8 (line 112) reads: *"A8: `mage checkPkg internal/ports` passes from `next/` with coverage ≥ 70% on the `ports` package (fake methods + test assertions provide statement coverage)."*
- **Status:** GREEN.

#### 2.5 A15 absorption — 5c.1 A1 wording (import-path-vs-module)

- PLAN.md line 69 (5c.1 A1) reads verbatim: *"A1: `next/internal/ports/types.go` exists and declares package `ports` (import path `github.com/evanmschultz/hylla-next/internal/ports` within module `github.com/evanmschultz/hylla-next`)."*
- Matches the spawn prompt's prescribed form ("import path X within module Y") exactly.
- Does NOT use the old wrong form ("module `github.com/evanmschultz/hylla-next/internal/ports`").
- R1 finding 3.1 (PROOF.md lines 106-110) is fully resolved.
- **Status:** GREEN.

#### 2.6 A20 absorption — fileURI semantics paragraph in §Notes

- PLAN.md lines 146-148 carry `### `fileURI` semantics — LSP URI form (A20)`.
- Defines `fileURI` as LSP wire-protocol form: *"`file:///absolute/path/to/file.go`, per the Language Server Protocol specification §3.14 `TextDocumentIdentifier`. This is distinct from a bare filesystem path (`/absolute/path/to/file.go`)."*
- Mandates Godoc on every `fileURI string` parameter in `LSPPort`, with an explicit Godoc example.
- Documents caller obligations on both ends (encode when constructing, strip `file://` when consuming).
- **Status:** GREEN.

#### 2.7 R2 absorption note is forward-looking, not historical

- The R2 absorption note (line 27) is a single inline summary — no separate "resolved findings" subsection, no historical roll-up of R1-CE-vs-R1-LOW listings.
- The note uses imperative-tense verbs describing current PLAN.md state changes ("routed", "pinned", "dropped", "applied", "committed") and forward commitments (closeout reframe in §Notes, flat-structure convention in §Notes, Godoc mandate on LSPPort). It documents what the absorption produces, not the historical lineage of R1 findings.
- Per [[plan-docs-living-only]]: PLAN.md is forward-looking; resolution history lives in git log (`git log --oneline workflow/drops/.../PLAN.md` shows commits `7761834` R1 → `d60c9bf` R2).
- **Status:** GREEN.

#### 2.8 Proof 1.2 correctly deferred (no new DROP_9+ sentinel content)

- R1 proof finding 3.2 (PROOF.md lines 112-116) recommended adding a `go/ast` / `go/token` / `go/types` import-absence sentinel to the future DROP_9+ plan as a build-QA check. Recommendation is OUT-OF-SCOPE for DROP_5c (a DROP_9+-author obligation).
- PLAN.md §Notes "Decision: `go/ast`/`go/token`/`go/types` violations are pre-fixed by design" (lines 122-124) is unchanged from R1. No new DROP_9+-targeted sentinel added to 5c PLAN.
- The R2 absorption note correctly omits Proof 1.2 from the absorption list (1.2 was a forward-routing advisory, not a 5c-PLAN change request).
- **Status:** GREEN.

#### 2.9 No drift on unflagged R1 ACs

- **5c.1 A2-A5** (lines 70-73): unchanged from R1 — verified by content comparison against the R1 PROOF.md citation pattern. AC bank still has 5 entries ending at A5.
- **5c.2 A1-A7** (lines 86-92): unchanged from R1 — AC bank still has 7 entries; `rg "golang\."` sentinel (A3) and `rg "lang/go"` sentinel (A4) preserved.
- **5c.3 A1-A8** (lines 105-112): unchanged from R1 except for A9 removal — A1 through A8 wording matches R1; compile-time assertions (A4, A5), placeholder-test rule (A3), coverage gate (A8) all retained.
- **§1 Audit findings, SPEC constraints, DTO design scope, Coverage gate consideration**: unchanged content (lines 31-54).
- **§Notes "Decision" subsections** (lines 118-136): R1 wording retained verbatim; the three new R2 paragraphs (lines 138-148) are additions, not edits to existing content.
- **Status:** GREEN.

#### 2.10 PLAN.md state still `planning`

- PLAN.md line 3 — `**State:** planning`.
- R2 absorption does not advance the drop to `building`; the planning phase remains open pending R2 plan-QA twin closure (this file + R2 falsification sibling).
- **Blocked by:** `DROP_5b (closed 2026-05-16)` (line 4) — unchanged.
- **Status:** GREEN.

---

### 3. Findings

**None.** All 10 checklist items verified GREEN. No new findings introduced in R2; R1's two LOW advisories (3.1 module-path wording, 3.2 forward-looking DROP_9+ claim) are either resolved (3.1) or correctly carried as out-of-scope routing for the DROP_9+ author (3.2).

---

### 4. Verdict

**PASS.** R2 absorption is complete, surgical, and aligned with R1's recommended changes. The plan is ready for build dispatch pending the R2 falsification sibling's independent verdict. State remains `planning`; advancement to `building` awaits both R2 plan-QA twins closing green.

---

## Hylla Feedback

N/A — Hylla MCP disconnected this session per spawn prompt override. All evidence sourced via `Read` and `Bash` (rg) on `PLAN.md`, `PLAN_QA_PROOF.md`, and `git log`. R2 absorption verification is structurally markdown-only and did not require Hylla.
