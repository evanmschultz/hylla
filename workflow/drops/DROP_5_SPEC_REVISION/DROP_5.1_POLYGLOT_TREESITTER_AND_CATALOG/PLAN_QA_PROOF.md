# DROP_5.1 PLAN QA — Proof — Round 1

**Verdict:** `pass-with-notes`
**Authored:** 2026-05-12 by `go-qa-proof-agent` (opus)
**Reviewing:** `PLAN.md` (planner output, Phase 1) against `SKETCH.md` R3 + `POLYGLOT_GDD_DESIGN_NOTES.md` Parts I-III + `SPEC.md` §1.1 head
**Canonical authority** (per `feedback_qa_contradiction_authority_check.md`): SKETCH > planner output. SKETCH R3 is the spec; planner translates SKETCH §3-§11 into A1-A15 + sentinels §13.1-§13.16 + locks §14.1-§14.16.

---

## 1. Verdict summary

`pass-with-notes` — 2 minor non-blocking findings (F1, F2). Neither blocks builder Phase 4 dispatch. Both are visible to builder and trivially addressable mid-build (single grep-clarification or single prose tightening). Plan-QA round 1 closes; no R2 round needed unless the falsification sibling raises a contradictory blocking finding.

**Blocking findings:** 0
**Non-blocking findings:** 2 (F1, F2)

---

## 2. Acceptance bullet → SKETCH + design-notes trace

Each acceptance bullet A1-A15 verified against SKETCH section + design-notes Part by direct Read. All 15 bullets are grounded; no hallucinated criteria.

| Bullet | SKETCH source | Design-notes source | Sentinels cited | Verifiable? |
|---|---|---|---|---|
| A1 — §6.2 3-tier catalog | §3 | Part I.3 | §13.9 (INCLUDES), §13.15 (kindregistry) | yes (grep + Read) |
| A2 — §6.1 LSP-required + tier-2 emission | §4 | Part III.2 | §13.7 | yes (grep) |
| A3 — §6.5 12+8 languages | §5 | Part III.1 | §13.6 | yes (grep) |
| A4 — §6.6 doc-format table + research-spike + never-use-ta | §6 | Part VI.2 + VI.5 | §13.5 | yes (grep) |
| A5 — NEW §6.8 LSP shipping 3-tier | §7 | Part III.3 | §13.2 (+ body terms) | yes (grep) |
| A6 — NEW §6.9 hierarchical-ID | §8 | Part II + VI.3 | §13.3 (+ ta-inspired phrase) | yes (grep) |
| A7 — NEW §6.10 token-count splitting | §9 | Part VI.4 (R3 metadata absorption) | §13.4, §13.16 | yes (grep) |
| A8 — §1.2.4 three composable summary rules | §10 | Part I.2 + §14.4b | §13.10 (3 distinct matches) | yes (grep) |
| A9 — NEW §1.1.11 LSP-required invariant | §11 | Part III.2 | (implicit via §13.7 + slot claim) | yes (Read) |
| A10 — NEW §1.1.12 dist-bundles-LSPs / GO-binary-single-static | §11 | Part III.3 | (implicit via slot claim) | yes (Read) |
| A11 — NEW §1.1.13 no-SQLite | §11 + §14.6b | (dev policy + Part XIV.3) | §13.8 (verbatim "SQLite explicitly NOT used") | yes (grep) |
| A12 — `mage check` from `next/` exits 0 | §2.11 + §13.11 | n/a (trivially green) | §13.11 | yes (run target) |
| A13 — no SPEC §6 sub-headings deleted | §13.13 (F4 fix) | n/a | §13.13 (`git diff` ... `^-## `) | yes (git diff) |
| A14 — no v2/successor framing in additions | §13.14 + memory `feedback_no_v2_naming.md` | n/a | §13.14 (allow-list grep, inline phrase list in A14) | yes (grep) |
| A15 — cross-section coherence + §1.1.X slot match | §14.11 | (M9 absorption) | (slot-table match check) | partially (see F2) |

**Coverage of SKETCH §13 sentinels (16 total):**

| Sentinel | Covered by |
|---|---|
| §13.1 §6.2 header + 3-tier + tables | A1 (implicit — A1 prose names §6.2 + 3-tier; build-QA must grep header) |
| §13.2 §6.8 header + Tier A/B/C + body terms | A5 (explicit) |
| §13.3 §6.9 header + ta-inspired phrase | A6 (explicit) |
| §13.4 §6.10 header + body terms | A7 (explicit) |
| §13.5 NEVER USE ta DIRECTLY | A4 (explicit) |
| §13.6 12 MVP languages | A3 (explicit) |
| §13.7 LSP-required-from-day-one | A2 (explicit) |
| §13.8 SQLite explicitly NOT used | A11 (explicit) |
| §13.9 parent's content INCLUDES | A1 (explicit) |
| §13.10 token_floor + in_code_prose + per_kind | A8 (explicit) |
| §13.11 `mage check` from `next/` exits 0 | A12 (explicit) |
| §13.12 `^## 6\. Polyglot tree-sitter ingestion` preserved | **NOT directly cited** — see F1 |
| §13.13 no `^-## ` in `git diff` | A13 (explicit) |
| §13.14 no v2 framing | A14 (explicit) |
| §13.15 kindregistry mention in §6.2 | A1 (explicit) |
| §13.16 `split_exhausted` mention | A7 (explicit) |

15/16 sentinels directly cited by an acceptance bullet. §13.12 is the only gap.

---

## 3. Findings

### F1 — §13.12 sentinel not directly cited in any acceptance bullet

- **Severity:** minor (non-blocking)
- **Axis:** specify-block-well-formedness / acceptance-criteria-coverage
- **Authority:** SKETCH §13.12 (`grep -E '^## 6\. Polyglot tree-sitter ingestion' SPEC.md` still matches)
- **Claim:** A1-A15 do not name §13.12. Build-QA falsification could run §13.12 as part of its mandatory section-by-section walk, but the proof-side bullet does not call it out.
- **Mitigation in place:** A13's `git diff SPEC.md | grep -E '^-## '` check is a *superset* — any deletion of the `## 6.` parent header would surface as a `-## ` line in the diff. Thus §13.12's positive existence-check is functionally guaranteed by A13's negative-deletion check (as long as the section existed before this drop, which it does — SPEC.md is at SKETCH-time state).
- **Fix hint:** in A13, add one line: `Cross-check: A13's no-heading-deletion is the mechanical mirror of §13.12's "## 6. parent header preserved" sentinel; both pass together.` OR add a 16th bullet A16 explicitly invoking §13.12. Either resolves; no SKETCH change needed.
- **Note:** this is NOT a verdict-blocking finding. The check is performed, just not labeled. Builder can pass §13.12 verification at build-QA without any source edit.

### F2 — A15 prose-judgment clause for forward-references not mechanically verifiable

- **Severity:** minor (non-blocking)
- **Axis:** specify-block-well-formedness (yes/no verifiability)
- **Authority:** SKETCH §14.11 + the cascade rule that acceptance bullets must be mechanically yes/no verifiable.
- **Claim:** A15 contains the clause "Forward-references to 5.2 (tuple keypath syntax) and 5.5 (config storage layer) in §1.2.4 prose are scoped as forward-references, not stale pointers." The check "scoped as forward-references, not stale pointers" is **prose-judgment**, not grep-mechanical. Build-QA would have to read the §1.2.4 prose and decide whether a reference to "5.2"/"5.5" reads as forward-pointer or stale-pointer.
- **The rest of A15 is mechanically verifiable:** (a) §1.1.11/12/13 number match against DROP_5 container PLAN.md slot table — grep + table compare; (b) cross-references from §6.2/§6.9/§6.10 to §6.6 ("NEVER USE ta DIRECTLY") — grep each section for `§6.6` or the discipline phrase.
- **Mitigation in place:** SKETCH R3 absorbed M3 ("§10 keypath references → 5.5 cross-ref") — the planner inherited this scope-fence as "5.1 has the rules; 5.2 has the tuple syntax; 5.5 has the storage layer" (SKETCH §10 closing paragraph). Builder writes the §1.2.4 prose carrying this scope-fence verbatim; build-QA reads §1.2.4 and verifies the literal phrasing matches the scope-fence statement.
- **Fix hint:** tighten A15's clause to: `Forward-references to 5.2 and 5.5 in §1.2.4 are present as the literal sentence (or close paraphrase) from SKETCH §10's closing scope-fence: "5.1 has the rules; 5.2 has the tuple syntax; 5.5 has the storage layer." (grep `5\.2.*tuple|5\.5.*storage|5\.5.*config` returns ≥1 match in §1.2.4.)` Mechanical.
- **Note:** this is also NOT a verdict-blocking finding. Builder can pass it cleanly by copying SKETCH §10's closing sentence into §1.2.4 prose.

---

## 4. §1.1.11/12/13 slot availability — verified

Direct Read of `/Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/SPEC.md` lines 17-27:

- §1.1.1 line 17, §1.1.2 line 18, ..., §1.1.10 line 26.
- §1.2 starts at line 28 (empty space at line 27).
- Slots §1.1.11, §1.1.12, §1.1.13 are **available** in SPEC.md.
- The slot reservation in DROP_5 container PLAN.md (`workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` §"§1.1.X invariant slot reservation") matches: §1.1.11 → LSP-required, §1.1.12 → distribution-bundles-LSPs / GO-binary-single-static, §1.1.13 → no-SQLite. **Slot claim VERIFIED.**

A9 / A10 / A11's slot assertions and A15's slot-match cross-check are correctly grounded.

---

## 5. Single-droplet decomposition appropriateness — verified

SKETCH §14.1 (LOCKED): single droplet; trade-off acknowledged via mandatory build-QA falsification section-by-section walk; mitigation is explicit.

Scope analysis:
- SPEC.md edits span 10 sections: §1.1.11 (NEW), §1.1.12 (NEW), §1.1.13 (NEW), §1.2.4 (expand), §6.1 (amend), §6.2 (replace), §6.5 (replace), §6.6 (expand), §6.8 (NEW), §6.9 (NEW), §6.10 (NEW). That is 4 net-new sections + 6 amended sections.
- Estimated LOC: SKETCH §3 alone (the §6.2 replacement) carries 7 bullet groups (tier 1 code-side, tier 2 code-side, doc-side, content-duplication invariant, kind-hierarchy resolution, kind-registry clause, table refs to Parts I.3.1/I.3.2/I.3.3) — likely 80-150 LOC of SPEC text. Adding §6.1 (10-20 LOC), §6.5 (5-10 LOC), §6.6 (30-50 LOC), §6.8 (40-60 LOC), §6.9 (40-60 LOC), §6.10 (20-30 LOC), §1.2.4 (40-60 LOC), §1.1.11/12/13 (3 × 5-10 LOC = 15-30 LOC) lands roughly 270-450 LOC of net SPEC text in one builder pass.
- Per cascade rules (`AGENT_CASCADE_DESIGN.md` + CLAUDE.md "Atomic-granularity rule"), the ~80 LOC typical / ~200 LOC soft-ceiling guidance was originally framed for Go droplets. SPEC-amendment droplets sit in a different cost regime — they are markdown-only, no compile, no test, no runtime. The "atomic builder subagent finishes cleanly" criterion governs.
- SKETCH §14.1 explicitly accepts the trade-off: multi-droplet would localize QA failures (§6.2 regression localizes to droplet 5.1.1.a vs 5.1.1.b vs 5.1.1.c) but adds coordination overhead (10 droplets vs 1) for a single-file diff. The mitigation is build-QA falsification's mandatory section-by-section walk, which gives the same QA-failure-locality without multiplying droplets.
- Planner correctly transcribed this trade-off into Notes (`Single-droplet design per SKETCH §12.1` + the build-QA falsification mitigation sentence).

**Decomposition appropriateness: VERIFIED.** Single-droplet is the right call given SPEC-amendment-only scope, §14.1 LOCK, and the build-QA falsification mitigation. Build-QA falsification's section-by-section walk is the load-bearing safety net — if that walk fails to actually walk section-by-section, the trade-off acceptance breaks. Falsification spawn must enforce this; out of scope for proof.

---

## 6. §14 lock coverage — verified

All 16 §14 locks (§14.1-§14.16, including §14.4b and §14.6b) reflected in PLAN.md:

| Lock | Reflected in |
|---|---|
| §14.1 single droplet | Planner section + Notes ("Single-droplet design per SKETCH §12.1") |
| §14.2 3-tier boundary | A1 ("3-tier hierarchical catalog") |
| §14.3 content-duplication | A1 (INCLUDES sentinel + content-duplication prose) |
| §14.4 in-code-prose skip-summary | A8 (b) clause |
| §14.4b tier-2 always-skip-summary | A8 (d) clause |
| §14.5 LSP-required | A9 |
| §14.6 dist-bundles-LSPs / GO-binary-single-static | A10 |
| §14.6b no SQLite | A11 |
| §14.7 never-use-ta | A4 |
| §14.8 12 MVP + 8 post-MVP | A3 |
| §14.9 doc-adapter research-spike | A4 |
| §14.10 tokenizer deferred | implicit in A7 (planner does not pin tokenizer; SKETCH §9 says "rebuild-drop decision") |
| §14.11 §1.1.X slot pre-reservation | A15 (slot match) |
| §14.12 NO Go code in 5.1 | Droplet Paths = `SPEC.md` only; Packages = empty |
| §14.13 hylla-project.md cleanup DONE R3 | Notes (deferred-items list) |
| §14.14 LSP Tier-A specific bundle manifest deferred | Notes (deferred-items list) |
| §14.15 ta-import sentinel deferred to first language-adapter drop | Notes (deferred-items list) |
| §14.16 kind-registry implementation deferred to DROP_13 | Notes (deferred-items list) |

No §14 lock orphaned. No deferral (§14.13-§14.16) incorrectly elevated to acceptance bullet.

---

## 7. Hallucinated-criteria audit

For each A1-A15, the source citation in the bullet's "Sources:" line maps to a real SKETCH section + a real design-notes Part. Cross-checked by direct Read:

- A1 → SKETCH §3 ✓, design notes Part I.3 ✓
- A2 → SKETCH §4 ✓, design notes Part III.2 ✓
- A3 → SKETCH §5 ✓, design notes Part III.1 ✓
- A4 → SKETCH §6 ✓, design notes Part VI.2 + VI.5 ✓
- A5 → SKETCH §7 ✓, design notes Part III.3 ✓
- A6 → SKETCH §8 ✓, design notes Part II ✓ (Part II.x covers passage-tier framing; VI.3 covers the actual hierarchical-ID pattern — planner cites Part II broadly which is acceptable since II includes the passage-tier framing that makes the hierarchical-ID coherent; a tighter citation would be VI.3)
- A7 → SKETCH §9 ✓ (planner does not explicitly cite a Part; SKETCH §9 covers it; design-notes Part VI.4 holds the same content)
- A8 → SKETCH §10 ✓, design notes Part I.2 ✓
- A9 → SKETCH §11 ✓, design notes Part III.2 ✓
- A10 → SKETCH §11 ✓ (planner cites only SKETCH §11; design notes Part III.3 also covers but not cited — acceptable)
- A11 → SKETCH §11 + §14.6b ✓ (both cited)
- A12 → SKETCH §2.11 + §13.11 ✓
- A13 → SKETCH §13.13 ✓
- A14 → SKETCH §13.14 + memory `feedback_no_v2_naming.md` ✓
- A15 → SKETCH §14.11 ✓

**No hallucinated criteria.** Two bullets (A6, A10) could carry a tighter design-notes citation, but the existing citations are not wrong — they reference a real Part that contains the relevant content. Not a finding.

---

## 8. Sentinel verbatim-phrase trap (A11) — coherence check

PLAN.md Notes section's last bullet: "Acceptance bullet A11 sentinel note. The literal phrase 'SQLite explicitly NOT used' must appear somewhere in §1.1.13 text (not just 'does NOT use SQLite') per sentinel §13.8's exact grep pattern. Builder must include that phrase verbatim."

Direct Read of SKETCH §11 §1.1.13 prose (line 144): the prose says *"Hylla does NOT use SQLite under any condition. No SQLite for config storage, no SQLite for graph data, no SQLite for on-disk caches..."* — the verbatim phrase "SQLite explicitly NOT used" does NOT appear in the SKETCH's §1.1.13 prose as written.

Direct Read of SKETCH §13.8 sentinel: `grep -E 'SQLite explicitly NOT used' SPEC.md` returns ≥1 match.

**The trap is real.** If the builder writes §1.1.13 verbatim from SKETCH §11, the §13.8 sentinel will FAIL. The planner correctly flagged this in Notes; A11's body restates the requirement ("The literal phrase 'SQLite explicitly NOT used' must appear in the invariant text").

Planner's trap-flag is **coherent and correct.** Builder is warned both at A11 body level and Notes level. Build-QA falsification will run §13.8 grep and catch any miss.

---

## 9. Out-of-scope deferrals — correctly excluded

SKETCH §14.13-§14.16 deferrals are NOT promoted to acceptance bullets:

- §14.13 (hylla-project.md cleanup DONE R3) — captured in Notes, no acceptance bullet. ✓
- §14.14 (LSP Tier-A specific manifest deferred) — captured in Notes, no acceptance bullet. ✓
- §14.15 (ta-import sentinel deferred to first language-adapter drop) — captured in Notes, no acceptance bullet. ✓
- §14.16 (kind-registry Go package implementation deferred to DROP_13) — captured in Notes, no acceptance bullet. SKETCH §3.5 + §14.16 are clear that 5.1 declares the registry in SPEC text only — A1's "kindregistry" clause is the SPEC declaration, not Go-code-shipping. ✓

No deferral leaked into acceptance criteria.

---

## 10. Cross-reference integrity — verified

- PLAN.md "A11 sentinel verbatim phrase trap" Note: present and correctly described (Section 8 above).
- PLAN.md Scope section cross-refs to §6.X / §1.1.X / §1.2.4 / Parts I/II/III: all match SKETCH §1 + §11.
- PLAN.md "Deferred to later sub-drops" list: matches DROP_5 container PLAN.md's sub-drop scope tables (5.2-5.6).
- PLAN.md Notes "§1.1.11/12/13 slot availability confirmed": cites "lines 15-27 in the file"; my Read confirmed §1.1.1 starts line 17 and §1.1.10 ends line 26, §1.2 starts line 28. Planner's line numbers are within tolerance (off by 2 — likely planner included blank lines + the heading line in the count). Minor — not a finding because the substantive claim (slots available) is verified.

---

## 11. Hylla Feedback

None — this is a markdown-only sub-drop and the proof review queried no Hylla artifacts. Acceptance bullets, SKETCH cross-refs, and SPEC.md slot verification are all direct-Read on the working tree. N/A — action item touched non-Go files only.

(Hylla self-ingest is Go-only; SPEC.md / SKETCH.md / PLAN.md / POLYGLOT_GDD_DESIGN_NOTES.md are markdown. No Hylla query was relevant.)

---

## 12. Closing certificate

- **Premises:** A1-A15 must trace to SKETCH + design-notes; 16 sentinels must be sentinel-covered; §14 locks must be reflected; deferrals must be out-of-scope; §1.1.11/12/13 slots must be available in SPEC.md.
- **Evidence:** Direct Read of PLAN.md (all 15 bullets + Notes), SKETCH.md R3 (§1-§14 + §13.1-§13.16), POLYGLOT_GDD_DESIGN_NOTES.md (Parts I.1.4 + I.2 + I.3 + II + III.1 + III.2 + III.3 + IV.2 + V.1 + VI.1 + VI.2 + VI.3 + VI.4 + VI.5), SPEC.md §1.1 head (lines 1-120). DROP_5 container PLAN.md slot reservation table. Project-root PLAN.md (DROP_5 row + branch context).
- **Trace or cases:** 15 acceptance bullets walked individually against SKETCH section + design-notes Part. 16 sentinels mapped to bullets (15 direct, 1 indirect via diff superset). 16 §14 locks walked against PLAN.md placement. 4 deferrals confirmed out-of-acceptance. §1.1.11/12/13 slots confirmed empty in SPEC.md.
- **Conclusion:** `pass-with-notes`. PLAN.md is buildable. F1 + F2 are minor notes the builder will hit at build-QA but neither blocks Phase 4 dispatch.
- **Unknowns:** none requiring orchestrator routing. Both findings are visible to builder via this file.
