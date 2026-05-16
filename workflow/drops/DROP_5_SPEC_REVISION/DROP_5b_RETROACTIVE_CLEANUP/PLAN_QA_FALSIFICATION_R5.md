# PLAN_QA_FALSIFICATION_R5 — DROP_5b ROUND 5

**Drop:** DROP_5b (DROP_5 retroactive cleanup sweep)
**Round:** 5
**Phase:** Phase 2 plan-QA falsification — attacking R6 mini-absorption (rg pattern extension 5→14 + AC 2 label precision + Notes §10).
**Reviewer:** go-qa-falsification-agent
**Date:** 2026-05-16
**Plan target:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` (post-R6)
**Verdict:** **pass**

---

## Pre-Flight

R6 made three changes to PLAN.md after R4 PASS verdict (driven by orch-direct dispatch citing `feedback_always_lean_clean_consistent`):

1. **AC 2 positive rg patterns extended 5 → 14** — added 9 new patterns covering DROP_6, DROP_7, DROP_11.5, DROP_12, DROP_13, DROP_14, DROP_15, DROP_17, DROP_18.
2. **AC 2 positive-check label tightened** — rewrote the parenthetical label to explicitly distinguish "semantic-alignment-today via SPEC:432/441/553/627/628/704" from "literal-rg-match-post-build via §11.10 renumber".
3. **Notes §10 added** — new R6 absorption record listing the two changes + authority references to `[[always-lean-clean-consistent]]` + `[[nits-first-class]]`.

AC count remains 11. Sub-structure of AC 2 expanded (negative check + 14 positive checks).

R4 reviewers both returned PASS with the two findings flagged "non-blocking" / "optional improvement". R6 absorbed both anyway as a lean/clean tidy.

This round attacks R6's changes specifically. R4-refuted attacks are NOT re-litigated.

---

## Evidence Gathered

Tool-call-verified evidence anchoring every counterexample below:

1. **PLAN.md post-R6 verbatim** — `Read /Users/evanschultz/.../DROP_5b_RETROACTIVE_CLEANUP/PLAN.md`. AC 2 enumerates 14 positive rg patterns + 1 negative rg check; Notes §10 records two absorption items + authority references.
2. **POLYGLOT XII.2:719 verbatim** — `Read POLYGLOT_GDD_DESIGN_NOTES.md:707-786`. Line 719: `**DROP_11.5 — Configuration cascade engine**`. Canonical designator is literal `DROP_11.5` (with period, not `11_5` / `11A` / `11.A`).
3. **POLYGLOT XII.2:723-726 verbatim** — line 723: `DROP_12 — Doc adapter research-spike`; line 724: `DROP_13 — Markdown doc adapter`; line 725: `DROP_14 — HTML doc adapter`; line 726: `DROP_15 — CSS doc adapter`. Confirms AC 2 concept keys.
4. **rg execution against current SPEC.md** — all 14 positive patterns executed cleanly (no syntax errors). 13 of 14 return 0 matches today (post-build constraints); `DROP_10.*[Ss]hadow` returns 1 match at SPEC:441.
5. **Memory file existence** — `ls ~/.claude/projects/-Users-evanschultz-Documents-Code-hylla-hylla/memory/` confirms `feedback_always_lean_clean_consistent.md` (3.9K) AND `feedback_nits_first_class.md` (3.5K) both present.
6. **SPEC §11.10 today-state** — `rg -n "^### 11\.10" SPEC.md` returns SPEC:1681 (heading); §11.10 numbered list at SPEC:1685-1698 still carries stale single-track assignments (`storage adapter`, `ingest pipeline foundation`, `per-language tree-sitter adapters`, `service layer`, `hosted API + cloud-auth`). Line numbers shifted slightly from R4's reference of "1685-1698" — within expected drift from 5b.1-5b.5 edits.

---

## Counterexamples Attempted

### CE-R5.1 — rg pattern completeness (floor coverage 14 patterns vs 14 entries)

**Severity:** EXHAUSTED (no counterexample — coverage is complete).

**Attack:** AC 2 floor enumerates DROP_6 through DROP_18 + DROP_11.5. The prompt asserts this is "12 entries" but the actual prose enumerates 14 distinct DROP_N values: 6, 7, 8, 9, 10, 11, 11.5, 12, 13, 14, 15, 16, 17, 18. R6 added 9 new patterns to 5 existing for 14 total. Does the 14-pattern set cover the 14 floor entries one-to-one?

**Per-entry mapping verified by tool call**:

| Floor entry | Pattern in AC 2 | rg-syntactically-valid | Today-state match |
|---|---|---|---|
| DROP_6 Logger | `DROP_6.*[Ll]ogger` | yes | 0 (post-build constraint) |
| DROP_7 StoragePort | `DROP_7.*StoragePort` | yes | 0 (post-build) |
| DROP_8 Algo registry | `DROP_8.*[Aa]lgorithm registry` | yes | 0 (post-build) |
| DROP_9 Concept registry | `DROP_9.*[Cc]oncept registry` | yes | 0 (post-build) |
| DROP_10 Shadow | `DROP_10.*[Ss]hadow` | yes | 1 (SPEC:441 — pre-existing canonical cross-ref) |
| DROP_11 DGraph | `DROP_11.*DGraph adapter` | yes | 0 (post-build) |
| DROP_11.5 Config | `DROP_11\.5.*[Cc]onfig` | yes (period escaped) | 0 (post-build) |
| DROP_12 Doc adapter | `DROP_12.*[Dd]oc adapter` | yes | 0 (post-build) |
| DROP_13 Markdown | `DROP_13.*[Mm]arkdown` | yes | 0 (post-build) |
| DROP_14 HTML | `DROP_14.*HTML` | yes | 0 (post-build) |
| DROP_15 CSS | `DROP_15.*CSS` | yes | 0 (post-build) |
| DROP_16 Go | `DROP_16.*Go` | yes | 0 (post-build; DROP_16+ at SPEC:553 doesn't match because it reads `(DROP_16+)` parenthetical, not `DROP_16 Go`) |
| DROP_17 TS+JS | `DROP_17.*TypeScript\|DROP_17.*TS` | yes (alternation parsed correctly) | 0 (post-build) |
| DROP_18 Swift | `DROP_18.*Swift` | yes | 0 (post-build) |

14 patterns ↔ 14 floor entries, one-to-one. **No gap.** EXHAUSTED, no counterexample found.

---

### CE-R5.2 — DROP_11.5 half-step canonical form

**Severity:** EXHAUSTED (no counterexample — canonical form confirmed).

**Attack:** Is `DROP_11.5` the actual canonical designator per POLYGLOT XII.2:719? Or is it `DROP_11_5` / `DROP_11A` / `DROP_11.A`?

**Verification:** `Read POLYGLOT_GDD_DESIGN_NOTES.md` line 719 verbatim:

> `7. **DROP_11.5 — Configuration cascade engine** (TOML parser for L0-L3; DGraph mirror writer for L4; effective-config merger for L6; ...)`

Canonical form is literal `DROP_11.5` (period, not underscore, not letter). AC 2's pattern `DROP_11\.5.*[Cc]onfig` correctly escapes the period (treats `.5` as literal `.5` not "any char + 5"). REFUTED.

**Secondary check:** `rg -n "DROP_11\.5" SPEC.md` returns 0 matches today (consistent with §11.10 not yet renumbered). `rg -n "DROP_11\.5" POLYGLOT_GDD_DESIGN_NOTES.md` returns 1 match at line 719. Canonical form is uncontested. EXHAUSTED, no counterexample found.

---

### CE-R5.3 — TS+JS pattern alternation correctness

**Severity:** EXHAUSTED (no counterexample — alternation parses correctly).

**Attack:** AC 2 has `DROP_17.*TypeScript|DROP_17.*TS`. Does rg interpret `|` as alternation, or does it need extended-regex flag, or does it match literal `|`?

**Verification:** Live rg execution against SPEC.md:

```
$ rg "DROP_17.*TypeScript|DROP_17.*TS" SPEC.md
(0 matches, exit code 1 — clean no-match, no syntax error)
```

rg's default regex engine (Rust regex crate) parses `|` as alternation in basic regex mode without any extended-regex flag needed. Pattern compiles cleanly; rg returns exit code 1 (no match) without printing an error. Pattern would also match a line containing only "DROP_17: TypeScript+JavaScript adapter" (matches left alternative) OR only "DROP_17: TS+JS" (matches right alternative). Builder can satisfy with either canonical surface phrasing. REFUTED.

**Sub-attack check:** Would the alternation accidentally match `DROP_17.*TypeScript` AND `DROP_17.*TS` overlapping? rg counts per-line matches, and the `|` alternation is associative-left — a line matching both alternatives counts once per `--count`. No double-counting risk. EXHAUSTED.

---

### CE-R5.4 — Doc adapter pattern collision

**Severity:** EXHAUSTED (no counterexample — patterns are discriminative).

**Attack:** AC 2 has `DROP_12.*[Dd]oc adapter` (research spike), `DROP_13.*[Mm]arkdown`, `DROP_14.*HTML`, `DROP_15.*CSS`. Could `DROP_13.*[Mm]arkdown` accidentally match `DROP_12.*[Dd]oc adapter` content?

**Verification:** Per POLYGLOT XII.2:723-726 verbatim:
- Line 723: `**DROP_12 — Doc adapter research-spike**`
- Line 724: `**DROP_13 — Markdown doc adapter**`
- Line 725: `**DROP_14 — HTML doc adapter**`
- Line 726: `**DROP_15 — CSS doc adapter**`

DROP_13 / DROP_14 / DROP_15 each carry `doc adapter` in the title. Pattern `DROP_12.*[Dd]oc adapter` requires the literal `DROP_12` prefix — it cannot match `DROP_13 — Markdown doc adapter` because `DROP_12` does not appear in that text.

Sub-attack: could `DROP_13.*[Mm]arkdown` over-match? Pattern requires `DROP_13` prefix + (any chars) + `[Mm]arkdown`. If a future SPEC line read "DROP_13 supersedes DROP_X markdown", that would match. But the post-build canonical form per POLYGLOT XII.2:724 is `DROP_13 — Markdown doc adapter` — direct, single-line concept-key. No collision risk on the canonical form. REFUTED.

**Pattern discriminativeness verified.** Each pattern's prefix (`DROP_N`) is the discriminator; concept key suffix is the canonical-content check. EXHAUSTED.

---

### CE-R5.5 — Label precision over-correction

**Severity:** EXHAUSTED — no over-correction, label genuinely tighter.

**Attack:** R6 tightened AC 2 positive-check label. Did the rewrite go TOO FAR — introducing new ambiguity OR making AC harder to read?

**Verification of prior label (pre-R6 form, reconstructed from R4 PROOF/FALSIFICATION):**

> "(canonical assignments present — aligns with existing SPEC cross-refs at SPEC:432/441/553/627/628/704)"

Prior label implied that the 5 cross-ref sites would all match the rg patterns today. R4 PROOF reviewer found only DROP_10/Shadow matches today (`SPEC:441`); DROP_8/9/11/16 patterns don't match because canonical sites use varied surface phrasings (e.g., SPEC:704 reads "concept-registry rebuild drop (DROP_9)" — `DROP_9` after `concept-registry`, so `DROP_9.*[Cc]oncept registry` does NOT match by anchor order).

**Verification of post-R6 label (PLAN.md:201 verbatim):**

> "(canonical assignments present — aligns with the canonical DROP_N→concept mappings already established at SPEC:432/441/553/627/628/704; those sites use the same mappings in varied surface phrasing; the rg patterns below match §11.10 post-build when builder writes entries in 'DROP_N: <concept>' style)"

Post-R6 label is longer but unambiguous:
- "semantic-alignment-today" via SPEC:432/441/553/627/628/704 (canonical mappings exist; surface phrasings vary).
- "literal-rg-match-post-build" via §11.10 renumber in `DROP_N: <concept>` style.

The two states are explicitly distinguished. Reader can verify each independently. Length cost is moderate (~50 words added) but the clarification is genuinely necessary because R4 PROOF surfaced the exact failure mode the label now defends against.

**Could a builder still misread it?** Possible failure mode: builder reads "match §11.10 post-build" but writes entries in narrative form ("DROP_N is responsible for <concept>") instead of "DROP_N: <concept>" style. Then `DROP_N.*[Cc]oncept registry` still matches because `.*` allows interposed text — pattern is robust to multiple surface phrasings. REFUTED — label rewrite is correctly tightened, not over-corrected. EXHAUSTED.

---

### CE-R5.6 — Notes §9 vs Notes §10 overlap / redundancy

**Severity:** EXHAUSTED — sections are sequential round records, not redundant.

**Attack:** Notes §9 records R5 absorption (4 CEs); Notes §10 records R6 absorption (2 LOWs). Any redundancy or cross-reference confusion?

**Verification:** PLAN.md:353-373 (Notes §9) records R5 absorption with CE-R3.1 through CE-R3.4 attribution (the CEs originated in R3 falsification; absorbed in R5). PLAN.md:375-390 (Notes §10) records R6 absorption with CE-R4.1 attribution (originated in R4; absorbed in R6).

**Cross-reference distinct**: §9 covers CE-R3.* (round-3 falsification CEs); §10 covers CE-R4.* (round-4 findings). No CE is double-recorded. The sections are sequential round-by-round absorption records — exact pattern WORKFLOW.md requires for in-place revisions (Phase 3 step 4).

**Authority cross-reference**: §9 cites `feedback_always_lean_clean_consistent`; §10 cites `[[always-lean-clean-consistent]]` + `[[nits-first-class]]`. §9's full-name form vs §10's `[[bracketed]]` form is a minor formatting inconsistency but both reference identifiable memory files (verified to exist below). No semantic redundancy. REFUTED, EXHAUSTED.

---

### CE-R5.7 — Cross-droplet impact of additional rg patterns (Logger collision)

**Severity:** EXHAUSTED — patterns are orthogonal to §1.1.19/§2.9 Logger commitment.

**Attack:** R6 added pattern `DROP_6.*[Ll]ogger`. But Part B (Logger SPEC) already commits §1.1.19 + §2.9 for Logger port. Could builder confuse §11.10 renumber (where DROP_6 = Logger port plan-sequence entry) with §1.1.19+§2.9 (where Logger SPEC text lives)?

**Verification:**

- AC 2 (PLAN.md:201) is scoped to §11.10's 14-item numbered list — pattern `DROP_6.*[Ll]ogger` must match a §11.10 entry like "1. DROP_6 — Logger port (slog-backed)".
- AC 5/6/7 (PLAN.md:218-220) is scoped to §2.9 + §1.1.19 — checks `Rebuild Logger port specification`, `log/slog`, `§1\.1\.19`.

A builder satisfying AC 2 writes Logger as a §11.10 line ("DROP_6 — Logger port") which is a NARRATIVE plan-sequence entry, not a SPEC-prose Logger specification. The Logger SPEC text lives at §2.9 (full port shape, LoggerConfig struct, slog adapter location) and §1.1.19 (hard invariant). These are orthogonal commitments — the §11.10 line POINTS to the §2.9 spec; the §2.9 spec POINTS back to §11.10 plan-sequence.

**Could builder confuse them?** Failure mode: builder writes the full §2.9 Logger spec content INTO §11.10 instead of §2.9. AC 5's `rg -n "^### 2\.9 " SPEC.md = 1` would catch this (it requires a §2.9 header to exist). AC 5 also requires `Rebuild Logger port specification` substring — if builder mistakenly puts that under §11.10 as a header, the `^### 2\.9 ` count check still fails (because §2.9 header is absent). The two ACs are mutually-defending.

**Pattern is orthogonal to Logger SPEC commitment.** REFUTED, EXHAUSTED.

---

### CE-R5.8 — AC 2 readability post-R6

**Severity:** LOW finding (REFUTED as blocking; noted as readability cost).

**Attack:** AC 2 now carries 14 positive rg patterns + 1 negative rg pattern + a 50-word label. Is the AC text still readable, or has it become an unwieldy checklist?

**Observation:** PLAN.md AC 2 (lines 199-215) spans ~17 lines:
- Line 199: prose floor enumeration (DROP_6-18 + DROP_11.5 mappings).
- Line 200: negative check (one line, copy-pasteable).
- Line 201: positive-check label (rewrite from R6, ~3 lines wrapped).
- Lines 202-215: 14 positive patterns as bullet-list (one line per pattern + parenthetical).

**Compared to prior 5-pattern form**: ~8 lines pre-R6 → ~17 lines post-R6. Doubled. But:
- 14 patterns are individually verifiable in <10 seconds each.
- Build-QA reviewer can copy-paste each pattern into terminal to verify.
- The expansion is content (more coverage), not ceremony.

**Build-QA workflow impact:** A reviewer running through AC 2 today must execute 15 rg commands (1 negative + 14 positive) and check exit codes / match counts. That's more work than 6 rg commands pre-R6, but the verification is mechanical and the expansion gives complete floor coverage (which R4 proof flagged as a gap).

**Verdict on readability:** REFUTED as blocking — the expansion is justified by the coverage gap it closes. The 14-pattern list is moderately verbose but functional. Build-QA reviewers will adapt; the verification is mechanical.

**Soft observation (not blocking):** if AC 2 readability becomes an ongoing irritation across DROP_5b QA rounds, future DROP_5b retroactive sweep could collapse the 14 positive patterns into a single tabular form. But that's REFINEMENTS.md territory, not a 5b.6 builder blocker.

---

### CE-R5.9 — Notes §10 authority references resolve

**Severity:** EXHAUSTED — both memory files exist.

**Attack:** Notes §10 references `[[always-lean-clean-consistent]]` + `[[nits-first-class]]`. Do these resolve to actual memory files in `~/.claude/projects/-Users-evanschultz-Documents-Code-hylla-hylla/memory/`?

**Verification:** `ls ~/.claude/projects/-Users-evanschultz-Documents-Code-hylla-hylla/memory/`:
- `feedback_always_lean_clean_consistent.md` (3.9K) — present.
- `feedback_nits_first_class.md` (3.5K) — present.

Both files exist. The `[[name]]` bracket convention is the memory-link convention used elsewhere in the codebase (e.g., MEMORY.md entries). References resolve. REFUTED, EXHAUSTED.

---

### CE-R5.10 — Was R6 actually needed? Over-engineering check

**Severity:** EXHAUSTED — R6 is net-positive (closes verified coverage gap).

**Attack:** R4 reviewers both returned PASS calling the 2 findings "non-blocking" / "optional improvement". R6 was dispatched directly by orchestrator citing `feedback_always_lean_clean_consistent`. Did R6 introduce MORE complexity than it removed (over-engineering)? Or is the 14-pattern coverage genuinely cleaner than 5-pattern + prose floor?

**Verification via comparative analysis:**

**Pre-R6 state (5 patterns + AC 2 prose floor):**
- 5 positive patterns: DROP_8, DROP_9, DROP_10, DROP_11, DROP_16.
- AC 2 prose floor enumerates DROP_6 through DROP_18 + DROP_11.5 (14 entries).
- **Gap**: 9 floor entries (DROP_6, DROP_7, DROP_11.5, DROP_12, DROP_13, DROP_14, DROP_15, DROP_17, DROP_18) had NO machine-verifiable check. Builder could satisfy 5 rg patterns and omit those 9 from §11.10 entirely — only human prose-read by QA reviewer would catch it.

**Post-R6 state (14 patterns):**
- 14 positive patterns, one per floor entry.
- Build-QA reviewer can execute the verification entirely via rg commands; no human prose-cross-check needed.
- Notes §10 records the absorption with date + dev directive authority.

**Is the 9-pattern expansion over-engineering?** Test: would a builder under R5 (pre-R6) pass build-QA if §11.10 omitted DROP_11.5? Under pre-R6 rules: AC 2 prose floor enumeration would catch it via human QA inspection; rg layer would NOT. R6 closes the machine-verification gap. This is the EXACT pattern the `feedback_always_lean_clean_consistent` directive targets — when there's a gap between "what spec says" and "what automation verifies", close the gap rather than rely on human attentiveness.

**Authority-check on the directive application:** `feedback_always_lean_clean_consistent` (verified present in memory dir) — the principle is "preserve internal consistency by eliminating gaps between contract and automated verification". R6's expansion satisfies this exactly. The complexity added (9 rg patterns) is proportionate to the coverage gap closed (9 unverified floor entries). Not over-engineered.

**Net assessment: R6 is net-positive.** REFUTED as over-engineering. EXHAUSTED.

---

### CE-R5.11 — Notes §10 "12 floor-entry slots" numeric inconsistency

**Severity:** LOW (CONFIRMED, non-blocking).

**Attack:** Notes §10 (PLAN.md:382) states "All 14 distinct DROP_N values across the 12 floor-entry slots now have a corresponding machine-verifiable rg check." But the 14 patterns map to 14 distinct floor entries (DROP_6, 7, 8, 9, 10, 11, 11.5, 12, 13, 14, 15, 16, 17, 18 = 14 entries), not 12.

**Verification:** PLAN.md:199 AC 2 prose enumerates: "DROP_6=Logger port, DROP_7=StoragePort interface, DROP_8=Algorithm registry skeleton, DROP_9=Concept registry+canonical-ID, DROP_10=Shadow-graph, DROP_11=DGraph adapter, DROP_11.5=Config cascade, DROP_12-15=Doc adapters, DROP_16=Go adapter, DROP_17=TS+JS adapter, DROP_18=Swift adapter".

Counting distinct DROP_N values: 6, 7, 8, 9, 10, 11, 11.5, 12, 13, 14, 15, 16, 17, 18 = **14 distinct entries** (DROP_12-15 expands to 4 distinct values: 12, 13, 14, 15).

Notes §10 says "12 floor-entry slots". This is internally inconsistent — should read "14 floor-entry slots" OR "14 distinct DROP_N values across 14 floor-entry slots". The current wording "14 distinct DROP_N values across the 12 floor-entry slots" is mathematically nonsensical (14 values can't fit in 12 slots one-to-one).

**Origin trace:** the prompt that dispatched R5 attack also said "AC 2 floor enumerates DROP_6 through DROP_18 + DROP_11.5 = 12 entries" — this appears to be the source of the "12" wording, possibly a miscount in R6 planner spawn that propagated into Notes §10.

**Impact:** Cosmetic only. The 14 patterns themselves are correct and complete. The "12" wording in Notes §10 is documentation drift, not a content gap. AC 2 itself does not carry the "12" wording (AC 2 lists 14 patterns directly).

**Mitigation options:**
- (a) Defer to REFINEMENTS.md as documentation polish.
- (b) Quick R7 mini-fix replacing "12 floor-entry slots" with "14 floor-entry slots" in Notes §10.
- (c) Accept as-is — Notes are historical absorption record; correcting in-place would itself need recording.

Per dev's `feedback_nits_first_class` principle (verified present in memory dir), the default disposition is fix-in-drop. Per `feedback_closeout_streamline`, mini-fixes for cosmetic Notes-section drift are NOT mandatory and can be deferred.

**Verdict:** CONFIRMED finding (numeric inconsistency), non-blocking (cosmetic only, does not affect builder execution or AC verification). Routes to orchestrator as a low-priority disposition decision: fix-in-place via R7 mini-revision, defer to REFINEMENTS.md, or accept as-is.

---

## Hylla Feedback

N/A — this round attacked only markdown (PLAN.md, SPEC.md, POLYGLOT_GDD_DESIGN_NOTES.md, memory files). Hylla MCP not consulted; non-Go content is out of Hylla's indexing scope. No fallback miss to record.

---

## Verdict

**Verdict: pass**
**Round: 5**
**Counterexamples attempted: 11**
**Unmitigated: 0**
**Mitigated/EXHAUSTED: 10**
**CONFIRMED non-blocking: 1 (CE-R5.11, cosmetic numeric drift in Notes §10)**

**R6 net-positive determination: YES.** R6 closed a verified machine-verification coverage gap (9 floor entries had no rg pattern). The 14-pattern expansion is proportionate to the gap (one pattern per uncovered floor entry). Pattern syntax is correct across all 14 (period escaping in `DROP_11\.5` confirmed; `|` alternation in `DROP_17.*TypeScript|DROP_17.*TS` parses correctly per live rg execution). Authority directive `feedback_always_lean_clean_consistent` correctly applied. Notes §10 records the absorption with proper authority cross-reference. Memory file references resolve. Label rewrite tightens semantic-today vs literal-post-build distinction without introducing new ambiguity.

The single CONFIRMED LOW (CE-R5.11) is a cosmetic numeric drift in Notes §10 prose ("12 floor-entry slots" should be "14 floor-entry slots") — does NOT affect AC 2 content, builder execution, or build-QA verification. Routes to orchestrator for disposition (fix-in-place mini-revision, defer to REFINEMENTS, or accept).

R6 is clean and net-positive. Plan is ready for builder dispatch.

---

## Convergence

- **QA Falsification (a)**: 11 attack vectors attempted; 10 EXHAUSTED with no counterexample; 1 CONFIRMED LOW non-blocking (cosmetic numeric drift, not a builder blocker). No unmitigated blocking counterexample to the PASS verdict.
- **QA Proof (b)**: Evidence completeness verified — PLAN.md AC 2 + Notes §10 read verbatim; POLYGLOT XII.2:719 + XII.2:723-726 read verbatim; all 14 rg patterns executed live against current SPEC.md; memory file existence confirmed via ls.
- **Unknowns routed (c)**: CE-R5.11 (cosmetic "12 vs 14 floor-entry slots" wording in Notes §10) routed to orchestrator as a low-priority disposition decision. No other Unknowns.

Convergence achieved. PASS.

---

## Remaining Unknowns

1. **Notes §10 numeric drift disposition** — orchestrator decides: R7 mini-fix in PLAN.md, defer to REFINEMENTS.md, or accept. Cosmetic only; does not block builder.
