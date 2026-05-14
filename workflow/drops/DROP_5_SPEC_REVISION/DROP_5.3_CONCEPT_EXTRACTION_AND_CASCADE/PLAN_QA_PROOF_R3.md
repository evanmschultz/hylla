## Plan — Round 3

**Reviewer:** go-qa-proof-agent (subagent)
**Date:** 2026-05-14
**Mode:** R2 FIX VERIFICATION + continued completeness sweep per dev directive 2026-05-13 ("DO that with QA following you. Make sure NOTHING is missed!" + "We want our plan files clean and clear. We DON'T want any old or misleading context!")
**Scope:** verify the 8 R2 fixes claimed in absorption commit `645b68e` are durably present in the canonical docs; check that the fixes did not introduce new gaps; confirm no regression against the R2 PASS findings.
**Inputs read:** SKETCH.md (R3 + R2-fix-pass), PLAN.md (R2 + R2-fix-pass), POLYGLOT_GDD_DESIGN_NOTES.md (Part XII.3 row 798 area, Part XVIII.2 OS-junk area, Part XIX.0 line 1428 area), RESEARCH/FILE_UPDATE_TRACKER.md, PLAN_QA_PROOF_R2.md, PLAN_QA_FALSIFICATION_R2.md, `git log --oneline -10`, `git show --stat 645b68e`.

---

## §1. R2 fix verification

| # | Finding | Expected fix | Observed in current docs (verbatim quote) | Verdict |
|---|---|---|---|---|
| F-R2-1 | SKETCH §13.6 sentinel rewritten — `git diff` form returning ≥3, not the `≥7` static threshold | SKETCH.md §13 line for `§13.6`: *"Per plan-QA R2 F-R2-1: SPEC.md currently has ZERO `@index` annotations (schema decorations live in `resources/schema/dgraph_v25.dql`, NOT in SPEC.md narrative). The 5.3 diff ADDS `@index(hash)` annotations in §4.1.1 + §4.2.X + §6.7 inline schema fragments. Sentinel rewrites as: `git diff HEAD SPEC.md \| grep -cE '^\+.*@index\(hash\)'` returns ≥3 (covers `enrichment_algo_provenance`, `enrichment_algo_version`, `node_language` minimum; refined-hybrid §6.7 schema fragments may add more — `target_id`, `parent_id`, etc. if listed)."* (SKETCH.md line 464) | CONFIRMED |
| F-R2-2 | SKETCH §11.1 stale `(5.7 scope)` removed; §11.2 R3-correction paragraph removed | SKETCH.md §11.1 line 427 (verbatim): *"… Concrete falsification clauses, ready-queue scheduler, goroutine pool sizing, and back-pressure are owned by §7."* — terminal phrase is `owned by §7.` with NO trailing `(5.7 scope)`. SKETCH.md §11.2 lines 429-431 (verbatim): *"Per A24 sentinel + plan-QA F3 finding: the §1.1.17 stub MUST NOT contain literal `DROP_5.7` (would trigger A24 no-drop-ID grep). It also MUST NOT contain bare `5.7` token (per plan-QA R2 F-R2-2 — the bare token still trips standing principle against workflow-drop-IDs in SPEC text even if the A24 regex doesn't catch it). Final text uses `owned by §7.` only — no DROP-ID, no bare workflow-version number. §11.1's block-quote above is verbatim-correct."* The R3-correction parenthetical paragraph from prior versions is gone — §11.2 now reads as the authoritative single-paragraph correction, no second "(R3 correction: ...)" block. | CONFIRMED |
| F-R2-3 | PLAN A10 expanded with explicit §6.6.1-§6.6.5 heading texts including "Markdown load-bearing for docs and source-docstrings" for §6.6.4 | PLAN.md A10 lines 111-115 (verbatim): *"- `#### §6.6.1 Doc-format table` — wraps the existing doc-format table … - `#### §6.6.2 Research-spike gate` — wraps the existing research-spike-as-implementation-gate prose. - `#### §6.6.3 Never-use-ta-directly discipline` — wraps the existing import-grep discipline prose. - `#### §6.6.4 Markdown load-bearing for docs and source-docstrings` — wraps the existing markdown-ingestion-load-bearing paragraph (currently SPEC.md ~line 738 …). - `#### §6.6.5 Ingest scope — all-minus-binary-skip-list` — NEW …"* All 5 sub-heading texts pinned by the planner; the §6.6.4 heading text exactly matches the spawn-prompt's expected string "Markdown load-bearing for docs and source-docstrings". | CONFIRMED |
| F-R2-4 | Design notes Part XII.3 row 798 split into two rows: one for edge-level `algo_metadata` (JSON; unchanged) + one for node-level `enrichment_*` (5 flat predicates) | POLYGLOT_GDD_DESIGN_NOTES.md line 798 (verbatim): *"\| **§4.1 (edge-level)** \| Add edge-level `algo_metadata` JSON field on `depends_on` and other edges — algorithm-specific parameters like `{\"embedder_model\": \"starcoder-1.3b\", \"threshold\": 0.78}` per Part IX.4 (UNCHANGED — still JSON; opaque read-back blob; distinct concept from node-level enrichment_*) \| IV.6, IX.4 \|"* and line 799 (verbatim): *"\| **§4.1.1 (node-level NEW per DROP_5.3 R3)** \| Add node-level `enrichment_*` as 5 sibling top-level @index'd predicates per SKETCH R3 §4 + LOCK §14.3 (`enrichment_algo_provenance: string @index(hash)`, `enrichment_algo_version: string @index(hash)`, `enrichment_review_due: bool @index(bool)`, `enrichment_last_reviewed_at: datetime`, `enrichment_review_pass: int`). REPLACES prior `algo_metadata` JSON-wrapper proposal for the node-level re-review-version-dimension role. \| IV.6, IX.4 + SKETCH R3 §4 / §14.3 \|"* The row is split exactly as the fix specified. | CONFIRMED |
| F-R2-6 | PLAN A33 tightened sentinel §13.47.b added catching bare `5.7`-style tokens | PLAN.md A33 line 193 (verbatim): *"Sentinel §13.47.b (tightened per plan-QA R2 F-R2-6): `git diff HEAD SPEC.md \| grep -cE '^\+.*[^§\d]\b5\.[1-7]\b'` returns 0 (catches bare `5.7`-style tokens NOT preceded by `§` or digit; allows legitimate §5.X anchor references and version strings like `v5.2.1`)."* New sentinel is present alongside the original §13.47. The `[^§\d]` negative-class correctly preserves §-anchor + semver exemptions. | CONFIRMED |
| F-R2-7 | PLAN A36 scope extended to §5.X | PLAN.md A36 line 199 (verbatim): *"**A36 — Heading sigil normalization: all §4.X / §5.X / §6.X headings in scope normalized to `### §X.Y` prefix.** Per plan-QA R2 F-R2-7: scope EXTENDED to include §5.X (whatever §5.X headings exist within the touch surface; specifically the §5 area adjacent to the §4.X cadence section and the §6 area touched by 5.3 amendments). The builder normalizes all §4.X headings it touches (§4.1 through at least §4.14 or whatever the new slot is) + all §5.X headings within the touch surface (e.g. §5.1 if currently missing `§`) + all §6.X headings it touches …"* §5.X is now explicitly named in both the heading and the normalization scope. | CONFIRMED |
| Proof 1.1 | Design notes Part XVIII.2 OS-junk group expanded with `basename_prefix match: ._*` + 5-predicate grammar summary | POLYGLOT_GDD_DESIGN_NOTES.md line 1354 (verbatim): *"- **OS junk** (basename_literal match): `.DS_Store`, `Thumbs.db`, `desktop.ini`."* and line 1355 (verbatim): *"- **OS junk** (basename_prefix match): `._*` — Mac resource forks created automatically by macOS on non-HFS filesystems (FAT external drives, SMB shares, NFS mounts). Per plan-QA R1 F7 finding + SKETCH §14.5.1 5-predicate grammar (Updated 2026-05-13)."* and line 1359 (verbatim, summary paragraph): *"**Skip-list predicate grammar** (per SKETCH R3 §14.5.1, plan-QA R1 F7 absorption 2026-05-13): the binary Go const uses 5 literal-only predicates — `basename_literal` (exact filename match), `basename_suffix` (exact extension match), `basename_prefix` (exact filename prefix match — catches Mac `._*`), `dir_component` (any path component equals one of a literal set), `exact_relative_path` (exact relative-path match). NO regex; NO globs. Fail-loud at `mage test` time on cross-predicate duplicates."* The OS-junk row is split into literal + prefix matches, and the 5-predicate grammar summary paragraph is present. | CONFIRMED |
| Proof 1.2 | Design notes line 1428 typo `Part XX(?)` fixed to reference `SKETCH R3 §14.3 LOCK` | POLYGLOT_GDD_DESIGN_NOTES.md line 1432 (verbatim, in the Additional clarifications block whose lead-in is at line 1428): *"- **`enrichment_metadata` JSON-blob shape is REJECTED** — see SKETCH R3 §14.3 LOCK + DROP_5.3 SKETCH R3 §4. Instead: 5 sibling top-level scalar predicates with `@index` …"* No `Part XX(?)` placeholder remains; pointer is now to `SKETCH R3 §14.3 LOCK + DROP_5.3 SKETCH R3 §4`. (Note: the placeholder line index in the spawn prompt was approximate; the fix landed at the new line 1432 inside the "Additional clarifications from research" block, with line 1428 itself now the lead-in `Additional clarifications from research:` heading.) | CONFIRMED |

**§1 verdict:** all 8 R2 fixes are durably present in the named canonical docs. Absorption commit `645b68e docs(drop-5.3): plan qa r2 + 8 finding fixes absorbed` (5/13 03:10) is the load-bearing landing. The fix to Proof 1.2 went one line below the address in the spawn prompt (line 1432 instead of 1428) because R2-fix-pass restructured the block; content match is exact.

---

## §2. No-regression spot-check

### §2.1 Sentinel-to-A-bullet mapping (sample of 10)

| Sentinel | Sentinel intent | A-bullet | Still mapped? | Evidence |
|---|---|---|---|---|
| §13.1 | `algo_provenance=llm-concept-extraction` ≥1 | A1 | yes | PLAN.md line 69 carries the sentinel verbatim |
| §13.4 | 5 enrichment_* predicates each named | A3 | yes | PLAN.md line 77 references sentinel §13.4 + lists all 5 predicates in code-fence at lines 79-85 |
| §13.5 | `@index(bool)` ≥1 in §4.1.1 | A4 | yes | PLAN.md line 89 carries sentinel §13.5 verbatim |
| §13.6 | NEW form: `git diff` count ≥3 | A4 | yes (form REWRITTEN per F-R2-1; A4 prose at PLAN.md line 89 still maps, sentinel rewriting lives in SKETCH §13.6 line 464) | A4 cites "sentinel §13.6" inline; SKETCH §13.6 now uses the diff form |
| §13.15 | 5 predicate grammar terms each ≥1 | A12 | yes | PLAN.md line 121 carries sentinel §13.15 and names all 5 predicates incl. `basename_prefix` |
| §13.17 | `refined-hybrid` ≥1 in §6.7 | A14 | yes | PLAN.md line 129 carries sentinel §13.17 verbatim |
| §13.29 | `target_id: string @index(hash)` ≥1 | A21 | yes | PLAN.md line 149 carries sentinel §13.29 verbatim |
| §13.34 | `node_language: string @index(hash)` ≥1 | A24 | yes | PLAN.md line 159 carries sentinel §13.34 verbatim |
| §13.45 | §6.3 `[FUTURE §1.1.17]` → `§1.1.17` two-halves | A9 | yes | PLAN.md line 103 carries sentinel §13.45 two-half form |
| §13.47 | No workflow drop-IDs in diff | A33 | yes | PLAN.md line 193 carries sentinel §13.47 PLUS new §13.47.b per F-R2-6 |

All 10 sample mappings hold post-fix-pass. No mapping was broken by the R2 absorption.

### §2.2 LOCK-to-doc reflection (sample of 5)

| LOCK | Concept | Reflection | Still present? | Evidence |
|---|---|---|---|---|
| §14.3 | enrichment_* 5 sibling top-level predicates | PLAN A3/A4 + design notes XII.3 row 799 (new) + XIX.0 line 1432 | yes | All three locations carry the flat-predicate framing; XIX.0 pointer now correctly resolves to `SKETCH R3 §14.3 LOCK` per Proof 1.2 fix |
| §14.5.1 | 5-predicate skip-list grammar (Mac fix) | PLAN A12 + SKETCH §14.5.1 (lines 548-554) + design notes XVIII.2 lines 1354-1355 + 1359 | yes | All three locations now name `basename_prefix` explicitly post-fix-pass |
| §14.15 | Forward-pointer `[FUTURE §X]` bracket-marker | PLAN A2, A33, A35 | yes | PLAN.md lines 71, 193, 197 all carry the bracket-marker form |
| §14.16 | Refined-hybrid (c') + 3 polyglot corrections | SKETCH §7 + PLAN A14/A15 + design notes XIX.0 banner | yes | SKETCH §7 preamble (line 199), PLAN A14 (line 129), design notes XIX.0 (lines 1420-1426) all carry the c' framing |
| §14.19 | KEEP parent_id (containment direction) | PLAN A38 + SKETCH §7.11/§14.19 | yes | PLAN.md line 203 carries A38 retention bullet; SKETCH §7.11 (lines 326-329) + §14.19 (line 620) match |

All 5 sample LOCK reflections hold post-fix-pass. The Proof 1.2 fix (Part XIX.0 typo) actually *improved* the §14.3 reflection by replacing the placeholder pointer with a concrete cross-ref.

---

## §3. New findings (introduced by the fix-pass)

None substantive. Two micro-observations recorded for orchestrator visibility, neither blocking:

- **N3.1 — Spawn-prompt address drift for Proof 1.2 (informational, not a finding).** The spawn prompt named "line 1428 typo `Part XX(?)`"; the fix landed correctly but at line 1432 inside an "Additional clarifications from research:" sub-block (line 1428 is now the sub-block heading after the R2 fix-pass added the corrections). Verdict still CONFIRMED — content match is exact. No action.
- **N3.2 — Proof 1.2 fix points to "SKETCH R3 §14.3 LOCK + DROP_5.3 SKETCH R3 §4" (a 2-cite pointer), while the spawn prompt expected single-pointer `SKETCH R3 §14.3 LOCK`.** This is strictly *more* informative, not less — Stream A canonical anchor + recipe anchor both named. Verdict still CONFIRMED. No action.

---

## §4. UNKNOWNS

- **U1 — Whether the line 1428 lead-in `Additional clarifications from research:` was already there pre-fix-pass or added by the fix-pass.** The fix-pass commit touched POLYGLOT_GDD_DESIGN_NOTES.md +10/-? lines (per `git show --stat 645b68e`); I did not diff the pre/post to enumerate. Not blocking — the canonical anchor at line 1432 is correct; whether 1428 was renamed or pre-existing is academic for verification purposes.
- **U2 — Carry-forward from R2 PROOF UNKNOWN U1 (builder-side Context7 verification of `@facets(eq(...))` filter syntax).** Still routed via PLAN A16 Path A/B + Notes "@facets filter syntax — build-time Context7 verification" (PLAN.md lines 251-253). Not affected by R2 fix-pass. Carries forward to Phase 4.
- **U3 — Carry-forward from R2 PROOF UNKNOWN U2 (§4.X slot recheck at build time).** Still routed via PLAN Notes "Build-time slot recheck procedures" (PLAN.md lines 217-225). Not affected by R2 fix-pass. Carries forward to Phase 4.

---

## §5. Overall verdict

**PASS R3** — all 8 R2 fixes are durably absorbed in the canonical docs; no-regression spot-checks clear (10/10 sentinel mappings + 5/5 LOCK reflections still hold); no new findings introduced. The two micro-observations in §3 are informational not actionable.

Rationale:
- §1 R2 fix verification: 8/8 CONFIRMED. SKETCH §13.6 sentinel rewritten to `git diff` form. SKETCH §11.1 ends `owned by §7.` cleanly. SKETCH §11.2 carries the consolidated correction without a second R3-correction parenthetical. PLAN A10 names all 5 §6.6.1-§6.6.5 sub-heading texts incl. §6.6.4 verbatim from the spawn prompt. Design notes XII.3 row split into edge-level + node-level rows. PLAN A33 carries new §13.47.b regex. PLAN A36 names §5.X explicitly. Design notes XVIII.2 names `basename_prefix match: ._*` + 5-predicate summary. Design notes line 1432 (formerly addressed as 1428) points to `SKETCH R3 §14.3 LOCK + DROP_5.3 SKETCH R3 §4` instead of `Part XX(?)`.
- §2 no-regression: 15/15 spot-checks confirmed.
- §3 new findings: none substantive; 2 micro-observations.
- §4 unknowns: carry-forward from R2 only (build-time @facets verification + §4.X slot recheck); no new unknowns introduced by the fix-pass.

Orchestrator may dispatch builder to Phase 4 (SPEC.md amendments) once falsification R3 also clears.

---

## Hylla Feedback

N/A — plan-QA R3 fix verification touched non-Go files only (PLAN.md, SKETCH.md, POLYGLOT_GDD_DESIGN_NOTES.md, RESEARCH/FILE_UPDATE_TRACKER.md, PLAN_QA_*.md). Hylla MCP is Go-only today; per memory `feedback_hylla_feedback_rebuild_only`, N/A is the correct entry when no MCP queries were run.
