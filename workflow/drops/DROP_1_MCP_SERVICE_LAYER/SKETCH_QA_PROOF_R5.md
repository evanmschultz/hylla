# Drop 1 — SKETCH QA Proof — Round 5

**Verdict:** pass
**Reviewed sketch:** SKETCH.md (post-QA-round-4 revisions, 2026-05-09)
**Round-4 reference:** SKETCH_QA_PROOF_R4.md (verdict: pass) + SKETCH_QA_FALSIFICATION_R4.md (verdict: fail; D1 unmitigated, D2-D7 non-blockers)

The round-4 fix was a single deictic substitution: §2.6 "current branch" → `` `main` `` (backtick-formatted) at 2 occurrences. This round verifies that fix landed cleanly, that earlier-round closures still hold, that the round-4 revision did not introduce new conflicts, and that no memory-rule or adjacent-work conflicts surfaced.

---

## Phase A — Round-4 finding closure

| Finding | Severity | Status | Sketch reference |
|---|---|---|---|
| D1 (current branch → `main`) | major | Closed | §2.6 line 78 (2 occurrences of `` `main` ``); changelog line 7 records the fix |

**D1 closure detail.** §2.6 line 78 reads in full: *"Drop 1 lands on `main`. DROP_2 (per project `PLAN.md` — "Hylla SPEC.md, foundational specification for the rebuild on a new branch") is independent of Drop 1 and tracked separately. Drop 1's service-layer extraction stands alone on `main`; the rebuild branch is DROP_2's territory."*

Both prior "current branch" sites are now `` `main` `` (backtick-formatted, lowercase, consistent). No live "current branch" deictic remains in §2.6. The string "current branch" still appears at line 7 (round-4 changelog quoting the fix) and line 27 (round-2 changelog historical reference) — both inside historical changelog blocks where the string is a quoted reference to what was replaced, not a live deictic. This is correct: changelog blocks document past state and must preserve the original phrasing for audit-trail integrity.

**Sibling-section sweep.** §3 (Tillsyn-side anchor), §6 (Drop 1 Specify block), §7 (Drops 2–5 sketch), §11 (References) carry no "current branch" / "active branch" / "this branch" deictic. §11's Tillsyn citations reference the Tillsyn worktree path `tillsyn/main/...` — a literal directory path, not a branch deictic.

**Backtick-formatting consistency.** Both §2.6 occurrences are `` `main` `` (backticks). No bare `main` slipped in alongside the backticked one.

---

## Phase B — All earlier-round closures still hold

- **A1 (round 1, §6.4.2 four-responsibility expansion):** Closed. §6.4.2 retains subsections (a) explorer rewire, (b) StartMCP/StopMCP unchanged, (c) explorerMCPServer delete, (d) chat-planner unchanged.
- **A2 (round 1, §5 axes reframing):** Closed. §5 still reads "five independent axes with join validation"; §5.1 still owns the validation rule list.
- **A4 (round 1, §2.5 by-domain lock):** Closed. §2.5 retains the by-domain LOCKED declaration with rationale.
- **A10 (round 1, §6.8 `_BLOCKERS.toml` cue):** Closed. §6.8 retains the `_BLOCKERS.toml` ContextBlock and §6.7.9 retains the matching RiskNote.
- **B1 + B9 (round 2, no-new-types invariant):** Closed. §5.1 last paragraph (line 150) still reads *"Drop 1 introduces NO new types and NO new axes — pure refactor. The first axis-introducing drop (Drop 2 — transport + tool list) introduces `core.MCPInstanceConfig`..."*
- **B2 (round 2, Shadow × Tool list rule):** Closed. §5.1 line 147 retains the bidirectional Shadow × Tool list rule with explicit symmetric inverse phrasing.
- **B4 (round 2, §6.7.6 α/β/γ options):** Closed. §6.7.6 retains the α (by service package) / β (by source file) / γ (two-phase) options framing with planner judgment.
- **B7 (round 2, branch policy in body):** Closed. §2.6 declares the branch policy in the boundary section (the C2 fix from round 3, with the D1 fix from round 4 promoting the placeholder to literal `` `main` ``).
- **C1 (round 3, §7.2 type-stub propagation):** Closed. §7.2 line 273 reads *"Drop 2 introduces the type with transport + tool-list fields (per §5.1); Drop 3 extends; Drop 4 adds shadow-mutation fields. Drop 1 introduces NO new types."* No contradiction with §5.1's no-new-types invariant.
- **C2 (round 3, §2.6 branch declaration):** Closed. §2.6 exists and now (post-round-4) uses literal `` `main` ``.
- **C3 (round 3, §5.1 bidirectional lead-in):** Closed. §5.1 line 142 retains *"All rules below are bidirectional."*
- **C5 (round 3, §4.16 forward-looking reframe):** Closed. §4.16 line 124 retains *"introduced in Drop 2 per §5.1; extended in Drops 3-4. Drop 1 introduces NO new config types."*
- **C4 (round 3, accepted, no revision):** Acceptance still consistent — §6.7.6 still presents α/β/γ as planner choice; γ remains an explicit option.
- **D2-D7 (round 4, accepted as non-blockers):** Acceptance recorded at changelog line 8. Sketch body unchanged in those sections per dev sign-off; consistency preserved.

All earlier-round closures intact. No regressions detected.

---

## Phase C — New findings from revisions

None.

The round-4 substitution was minimal (two-word literal replacement at 2 occurrences in one sentence) and the round-4 changelog block (lines 5-10) is purely meta-documentation of the D1 fix and D2-D7 acceptance. Neither introduced new claims that contradict the sketch body or earlier-round closures. The changelog's "trajectory converging" framing from round 3 (line 20) was carried forward; round 4's changelog does not repeat that claim, which the round-4 falsification flagged as D4 ("trajectory converging" optimism) and which the dev accepted as non-blocking.

The sentence flow in §2.6 reads identically before and after the substitution — `` `main` `` is a drop-in replacement for "current branch" that removes deictic ambiguity without changing meaning.

---

## Phase D — Memory-rule + adjacent-work

- **v2 naming (`feedback_no_v2_naming.md`):** Clean. SKETCH.md uses "round-4" / "round-5" for QA round numbers, "Drop N" for drop identifiers, and "v0.46.0" / "DGraph v25" for external-library version references (legitimate library version cites, not feature-naming versions). No `v2` / `v3` / `version 2` / `version 3` patterns in feature or API naming. The round-4 changelog uses the "round-N" idiom consistently.
- **Pre-MVP framing (`project_hylla_pre_mvp.md`):** Intact. §7.5 "Drop 6 (DEFERRED — out of MVP)" preserves the pre-MVP / out-of-MVP boundary; trigger criterion is empirical (≥ ~10 concurrent agents OR measured connection-pool exhaustion) rather than time-bound.
- **DROP_2 cross-reference (project `PLAN.md` row 22):** Consistent. SKETCH §2.6 declares Drop 1 lands on `` `main` `` and DROP_2 is "independent of Drop 1 and tracked separately"; project `PLAN.md` row 22 declares DROP_2 is "on a new branch." Drop 1 on `main`, DROP_2 on its own new branch — no conflict. The §2.6 phrasing also explicitly cites the project `PLAN.md` row 22 wording verbatim ("Hylla SPEC.md, foundational specification for the rebuild on a new branch"), tying the two artifacts together.

No memory-rule or adjacent-work conflicts surfaced.

---

## Hylla Feedback

None — this round's verification was pure markdown text inspection (SKETCH.md and PLAN.md) and did not require Hylla queries. SKETCH.md and PLAN.md are non-Go markdown artifacts; per `CLAUDE.md` § "Code Understanding Rules" item 3, non-Go files use `Read` directly without a Hylla fallback miss to log. No bash grep was available (permission denied for grep invocations in this session), but the two files were small enough to inspect in full via `Read`, so the absence of grep did not block the review.
