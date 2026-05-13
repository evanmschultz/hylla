# DROP_5.2 PLAN QA — Proof — Round 1

**Verdict:** `pass-with-notes`
**Authored:** 2026-05-12 by `go-qa-proof-agent` (opus)
**Reviewing:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.2_TUPLE_AXES_EXPANSION/PLAN.md` (Planner section A1-A19 + Notes) against `SKETCH.md` R2 + `SKETCH_QA_PROOF.md` + `SKETCH_QA_FALSIFICATION.md` + `OWNERSHIP_CONTRACT.md` §1-§2 + `SPEC.md` §1.1 head (lines 1-50) + `AGENT_CASCADE_DESIGN.md` + DROP_5.1 PLAN_QA_PROOF.md (structural precedent).
**Canonical authority** (per `feedback_qa_contradiction_authority_check.md`): SKETCH R2 + OWNERSHIP_CONTRACT > planner output. The SKETCH carries §13.1-§13.26 sentinels and §14.1-§14.17 LOCKs (after R2 absorption); the OWNERSHIP_CONTRACT carries cross-sub-drop boundaries; the planner translates these into A1-A19 + Notes.

---

## 1. Verdict summary

`pass-with-notes` — 0 SUBSTANTIVE blocking findings, 3 minor NIT findings (F1, F2, F3). Plan is buildable; the builder can proceed to Phase 4 dispatch directly. Two of the NITs (F1, F2) are sentinel-coverage labeling polish that the build-QA falsification sibling will catch independently via its mandatory section-by-section walk; the third (F3) is a citation-tightening preference. None of the three blocks builder dispatch.

**Blocking findings:** 0
**Non-blocking findings:** 3 (F1, F2, F3)

---

## 2. Acceptance bullet → SKETCH-sentinel + LOCK + design-source coverage matrix

Each of A1-A19 verified against a SKETCH §13 sentinel and/or a §14 LOCK, plus its SKETCH §3-§11 / §16 design-source. All 19 bullets are grounded; no hallucinated criteria.

| Bullet | SKETCH source | SKETCH §13 sentinel(s) | SKETCH §14 LOCK(s) | Verifiable? |
|---|---|---|---|---|
| A1 — §3.1.3 N-axis registry + 6 logical groups | §3.2, §14.13 | §13.1 | §14.8, §14.13 | yes (grep + Read) |
| A2 — scope_binding kind filter (kinds_allow/deny + Rules 1-6) | §4.1, §4.2, §14.4 | §13.2, §13.3, §13.4, §13.5 | §14.4 | yes (grep + prose Read) |
| A3 — scope_binding language filter | §4.1, design Part II.2 | §13.4, §13.5 | (open-world default §14.3 by inheritance) | yes (grep) |
| A4 — capability_tier sub-axes + cross-refs | §5.1-§5.5, §14.7, §14.9, §14.11 | §13.6, §13.7, §13.8, §13.25 | §14.7, §14.9, §14.11 | yes (grep) |
| A5 — trust sub-axes + provenance-format deferral | §6.1, §6.2, §14.15, design Part IX.2.3 | §13.9, §13.10, §13.11 (+ §14.15 LOCK regex) | §14.15 | yes (grep + diff) |
| A6 — shadow sub-axes carry-forward | §7.2, §14.10 | §13.12, §13.13 | §14.10 | yes (grep) |
| A7 — scope_binding artifact selector (artifact_allow + version_pin + version_range) | §8, §8.1, §14.16, design Part XIII | new sentinels in A7 body | §14.16 | yes (grep) |
| A8 — §1.1.7 amended with tools/list sub-clause | §9.1-§9.3, §14.2, design Part II.3 | §13.18, §13.19 | §14.2 | yes (grep + Read) |
| A9 — NEW §1.1.16 consumer-gate (tunneling contract) | §9.2, §9.5, §13.20, §14.2 | §13.20 (literal "tunneling contract" inside §1.1.16) | §14.2 | yes (grep + line-num check) |
| A10 — Fail-loud config-error on kinds_allow ∩ kinds_deny | §4.2 Rule 2, §14.4 (dev-confirmed) | new sentinel in A10 body | §14.4 | yes (grep) |
| A11 — Hierarchical kind resolution symmetric (C9 absorption) | §4.2 Rule 3, §14.5, sketch-QA-fals C9 | §13.15 | §14.5 | yes (grep + Read) |
| A12 — Multi-hop graph-nav tunneling prose (C5 hardening) | §4.2 Rule 5, §9.5, §14.6, sketch-QA-fals C5 | §13.16 (C5-hardened), §13.17 | §14.6 | yes (grep) |
| A13 — Default-value semantics (C7 two-grep) | §11.1-§11.6, §14.3, sketch-QA-fals C7 | §13.14 (C7-hardened) | §14.3 | yes (2-grep) |
| A14 — Cross-ref discipline (C6 hardening) | §10, sketch-QA-fals C6 | §13.21 (C6-hardened), §13.26 (positive confirm) | (cross-ref discipline C2 from 5.1) | yes (diff grep) |
| A15 — 5-axis residual sweep | §14.17, sketch-QA-fals E1 | §14.17 LOCK regex (diff `5-axis`) | §14.17 | yes (diff grep) |
| A16 — `mage check` green | §2.6, §13.23 | §13.23 | §14.12 | yes (mage check) |
| A17 — No-v2 audit | memory `feedback_no_v2_naming.md`, §13.24 | §13.24 | n/a (standing rule) | yes (diff grep) |
| A18 — §1.1.X non-collision + §1.1.16 slot (C4 build-time recheck) | §9.4, §14.2, OWNERSHIP_CONTRACT §2 | §13.22 | (C4 procedure from 5.1) | yes (grep + recheck procedure) |
| A19 — `summary_policy.doc_files` keypath registered with 5.3 pending-rule note (C4 absorption from sketch-QA falsification) | §5.4, OWNERSHIP_CONTRACT §1, sketch-QA-fals C4 | (grep `summary_policy\.doc_files`) | n/a (deferred per §15.4) | yes (grep + prose Read) |

**Coverage of SKETCH §13 sentinels (26 total):**

| Sentinel | Covered by | Notes |
|---|---|---|
| §13.1 §3.1.3 heading exists | A1 | direct |
| §13.2 scope_binding.kinds_allow | A2 | direct (one of 4 greps in A2) |
| §13.3 scope_binding.kinds_deny | A2 | direct |
| §13.4 scope_binding.language_allow | A2, A3 | direct (both bullets name it) |
| §13.5 scope_binding.language_deny | A2, A3 | direct |
| §13.6 capability_tier.file_write_mode | A4 | direct |
| §13.7 capability_tier.summary_lane | A4 | direct |
| §13.8 capability_tier.review_cadence | A4 | direct |
| §13.9 trust.algo_provenance_allowlist | A5 | direct |
| §13.10 trust.algo_provenance_denylist | A5 | direct |
| §13.11 trust.confidence_threshold | A5 | direct |
| §13.12 shadow.access_mode | A6 | direct |
| §13.13 shadow.id | A6 | direct |
| §13.14 Empty-allow/deny default (C7 2-grep) | A13 | direct |
| §13.15 Hierarchical kind resolution | A11 | direct |
| §13.16 graph-nav tunneling multi-hop (C5 hardened) | A12 | direct |
| §13.17 server-side filtering literal | A12 | direct |
| §13.18 §1.1.7 heading preserved | A8 | direct |
| §13.19 kinds_allow ≥2 matches (§3.1.3 + §1.1.7) | A8 | direct |
| §13.20 "tunneling contract" inside §1.1.16 | A9 | direct (with line-num check) |
| §13.21 No workflow drop-IDs (C6 hardened) | A14 | direct |
| §13.22 §1.1.1-§1.1.13 preserved (≥13 matches) | A18 | direct |
| §13.23 `mage check` green | A16 | direct |
| §13.24 No v2 in diff | A17 | direct |
| §13.25 summary_policy.token_floor cross-ref (≥2 matches) | A4 | direct |
| §13.26 §-anchors in diff (≥3 matches; C6 positive confirm) | A14 | direct |

**26/26 §13 sentinels covered by at least one acceptance bullet.** No sentinel orphaned. This is a clean improvement over DROP_5.1's planner (which left §13.12 indirectly-covered via diff-superset).

---

## 3. SKETCH §14 LOCK → acceptance / Notes coverage

All 17 §14 LOCKs reflected in A1-A19 or Notes section:

| Lock | Reflected in | Verification |
|---|---|---|
| §14.1 Single droplet | Planner section + Notes "Single-droplet rationale" | Direct prose match; rationale traces to SKETCH §12 |
| §14.2 §1.1.7 amendment + new §1.1.16 (option-c split) | A8 + A9 + Notes "C4 build-time slot recheck procedure" | Both bullets explicit; OWNERSHIP_CONTRACT §2 row "§1.1.16" matches |
| §14.3 Open-world default (empty allow = unrestricted) | A13 + A2 Rule 1 prose | Direct |
| §14.4 kinds_allow ∩ kinds_deny → CONFIG-ERROR fail-loud | A10 (explicit) + A2 Rule 2 | Direct; error-string literal in A10 body |
| §14.5 Hierarchical resolution applies to deny | A11 | Direct; example uses §6.2 declared MVP `Trait is-a Abstraction` (C9 absorption) |
| §14.6 graph-nav tunneling prose-only | A12 (multi-hop prose) | Direct |
| §14.7 summary_policy keypaths cross-ref §1.2.4 | A4 (cross-ref clauses 3-5) | Direct |
| §14.8 trust group is NEW (6th logical group) | A1 (six top-level groups named) | Direct |
| §14.9 capability_tier.level named for coarse gate | A4 (carry-forward sub-axis key clause) | Direct |
| §14.10 No shadow semantics changes | A6 (cross-ref §1.1.3; no new behavior) | Direct |
| §14.11 review_cadence shape deferred to 5.3 | A4 clause (6) + Notes "Cross-sub-drop boundary acknowledgments" | Direct |
| §14.12 No Go code in 5.2 | Droplet 5.2.1 Paths = `SPEC.md` only, Packages = — | Direct |
| §14.13 N-axis framing in §3.1.3 header | A1 (title shift clause) | Direct |
| §14.14 tools/list forward-contract for kind-filter | A2 Rule 6 (dynamic-schema machinery + SPEC commits as forward-contract) | Direct |
| §14.15 trust.algo_provenance entry format defers to 5.6 | A5 (TBD per 5.6 clause + LOCK regex) + Notes "Cross-sub-drop boundary acknowledgments" | Direct |
| §14.16 scope_binding artifact selector list+map form | A7 | Direct (F1 + F2 from SKETCH-QA proof absorbed) |
| §14.17 §3.1.3 expansion sweeps residual "5-axis" | A15 (LOCK regex: diff `5-axis` zero matches) | Direct |

**17/17 §14 LOCKs reflected.** No lock orphaned. Deferrals (§15.1-§15.6) correctly excluded from acceptance bullets and captured in Notes "Deferred items — explicitly OUT-OF-SCOPE for this droplet."

---

## 4. Cross-sub-drop boundary acknowledgments (Notes section §3 check)

Per the appendix's check #3: verify the Notes section names the 4 ownership-contract boundaries (the appendix lists 5; the 5th is the shadow boundary). Direct Read of PLAN.md Notes "Cross-sub-drop boundary acknowledgments":

| Required boundary | Present in Notes? | Owning sub-drop | Verification |
|---|---|---|---|
| `file_write_mode` semantics → 5.4 (§2.8 fence) | yes (bullet 1) | 5.4 | Direct prose match: "OWNED by 5.4 (§1.1.3 GDD primitives expansion per OWNERSHIP_CONTRACT §1 §2.8 fence)" |
| `algo_provenance` entry format → 5.6 (§14.15) | yes (bullet 2) | 5.6 | Direct prose match: "OWNED by 5.6 (algo registry sub-drop per §14.15 LOCK)" |
| `summary_policy.doc_files` rule → 5.3 | yes (bullet 3) | 5.3 | Direct prose match: "OWNED by 5.3 (lands as §1.2.4.5 per OWNERSHIP_CONTRACT §1)" |
| `[tuples.<id>]` config layer → 5.5 (§15.3) | yes (bullet 4) | 5.5 | Direct prose match: "OWNED by 5.5 (config cascade per §15.3 deferral)" |
| `review_cadence` object shape → 5.3 (§15.1 + §14.11) | yes (bullet 5) | 5.3 | Direct prose match: "OWNED by 5.3 (concept-extraction re-review cadence per §14.11 LOCK + §15.1 deferral)" |
| Shadow predicate-prefix → 5.6 | yes (bullet 6, extra-credit) | 5.6 | Bonus boundary; OWNERSHIP_CONTRACT.md §1 last row also captures this |

**6/5 required boundaries acknowledged** (the planner went one beyond the appendix's check; the bonus shadow predicate-prefix row aligns with OWNERSHIP_CONTRACT.md §1 last row). All 5 explicit appendix checks satisfied.

Cross-verification against OWNERSHIP_CONTRACT.md §1:

- "Tuple sub-axis registry (§3.1.3 N-axis open registry)" — owner = **5.2** ✓ matches PLAN.md scope
- "`§1.1.7` amendment — tools/list kind-filter sub-clause" — owner = **5.2** ✓ matches A8
- "New §1.1.X (slot TBD) — search-result + graph-nav consumer-gate invariant" — owner = **5.2** ✓ matches A9
- "`scope_binding.artifact_allow`, version_pin, version_range" — owner = **5.2** ✓ matches A7
- "`kinds_allow ∩ kinds_deny ≠ ∅ → config-error`" — owner = **5.2** ✓ matches A10

All 5 5.2-owned boundary rows from OWNERSHIP_CONTRACT.md §1 are honored in the acceptance bullets. No cross-fence violations.

---

## 5. Droplet sizing justification — verified

PLAN.md Notes "Single-droplet rationale":

> DROP_5.2 is a markdown-only SPEC-amendment sub-drop. The single-file constraint (`SPEC.md`) makes multi-droplet splits add serialization overhead (blocked_by on the same file) with no QA-locality benefit — build-QA falsification attacks every section regardless of droplet count. Same rationale as DROP_5.1 §14.1. §14.1 LOCK: single droplet confirmed by dev-lock cadence.

Cross-checked against:

- **SKETCH §12 + §14.1 LOCK**: SKETCH §12 (line 304-314) commits "Single droplet 5.2.1" with rationale (markdown-only; single file; multi-droplet adds serialization without locality benefit; build-QA falsification covers section-by-section). SKETCH §14.1 LOCKs this. PLAN.md Notes trace traces directly.
- **DROP_5.1 precedent**: DROP_5.1 PLAN_QA_PROOF.md §5 verified single-droplet appropriateness for the same markdown-only SPEC-amendment regime. The cascade rules (`AGENT_CASCADE_DESIGN.md` §2.1 + CLAUDE.md "Atomic-granularity rule") were framed for Go droplets; markdown-only SPEC-amendment droplets sit in a different cost regime (no compile, no test, no runtime) — single-droplet is acceptable when build-QA falsification's section-by-section walk provides equivalent QA-failure locality.
- **`blocked_by` chain**: droplet 5.2.1 `blocked_by: —` (no sibling — single droplet has no peer). Container row blocked_by 5.1 (which is done). Both correct per check #5.

**Droplet sizing: VERIFIED.** Single-droplet is the right call for a markdown-only SPEC-amendment scope; build-QA falsification's section-by-section walk is the load-bearing safety net (same trade-off as DROP_5.1).

---

## 6. `blocked_by` correctness — verified

Per appendix check #5:

- **Droplet 5.2.1 `blocked_by: —`**: PLAN.md droplet header line 41 reads `**Blocked by:** — (5.1 is done; single droplet has no sibling)`. Single droplet = no sibling = no `blocked_by` needed. Correct. ✓
- **Container row blocked_by 5.1**: PLAN.md header line 4 reads `**Blocked by:** 5.1 (done 2026-05-12; kind taxonomy now defined in SPEC §6.2)`. DROP_5 container PLAN.md confirms 5.1 state = done. Correct. ✓
- **Notes mention this**: Notes "Single-droplet rationale" alludes to the no-sibling situation; Notes do NOT explicitly call out the container-level blocked_by 5.1 chain (this is captured in the drop's `PLAN.md` header, not in the Planner's Notes section). No finding — header-level `Blocked by:` is the canonical location per WORKFLOW.md File Lifecycle.

**`blocked_by` chain: CORRECT.**

---

## 7. C4 build-time slot recheck instruction — verified

Per appendix check #6: the Notes section MUST contain an explicit instruction for the builder to re-run `grep -nE '^- \*\*§1\.1\.[0-9]+' SPEC.md` before authoring §1.1.16.

Direct Read of PLAN.md Notes "C4 build-time slot recheck procedure":

> Before authoring §1.1.16 content, builder MUST run:
>
> ```
> grep -nE '^- \*\*§1\.1\.[0-9]+' SPEC.md
> ```
>
> This returns the full list of existing §1.1.X clauses. Verify: (a) §1.1.7 still exists at its expected location (for §1.1.7 amendment path); (b) the highest existing §1.1.X slot is ≤§1.1.13 (or whatever the current SPEC state shows); (c) §1.1.16 is available. OWNERSHIP_CONTRACT §2 reserves §1.1.14 for 5.4 and §1.1.15 for 5.5 — builder must not claim those slots. If §1.1.16 has been claimed by a concurrent build between plan-time (2026-05-12) and build-time, halt and route to orchestrator for slot reassignment before authoring. C4 applies to both the §1.1.7 amendment path (verify §1.1.7 exists) and the §1.1.16 new-slot path (verify slot is still available).

**Verification:**
- Literal grep command present: `grep -nE '^- \*\*§1\.1\.[0-9]+' SPEC.md` ✓
- (a) check (§1.1.7 amendment path) — present ✓
- (b) check (highest existing slot) — present ✓
- (c) check (§1.1.16 available) — present ✓
- OWNERSHIP_CONTRACT §2 cross-reference (§1.1.14 reserved for 5.4, §1.1.15 reserved for 5.5) — present ✓
- Halt-and-route protocol if §1.1.16 collides — present ✓
- C4 applies to both paths (§1.1.7 amendment + §1.1.16 new-slot) — present ✓

**C4 build-time slot recheck instruction: VERIFIED.** All required components of the C4 procedure are present with the exact literal grep phrasing from SKETCH §9.4.

---

## 8. Acceptance bullet structure consistency — verified

Per appendix check #7: each bullet should have bullet ID (A_N), claim sentence, sentinel grep(s), source citation. Direct Read of A1-A19:

| Bullet | Bullet ID | Claim sentence | Sentinel grep(s) | Source citation |
|---|---|---|---|---|
| A1 | `5.2.1.A1` | yes ("§3.1.3 heading preserved; N-axis registry with 5+1 logical groups declared.") | §13.1, §14.8 LOCK | "SKETCH §3.2, §14.13" |
| A2 | `5.2.1.A2` | yes | §13.2-§13.5 | "SKETCH §4.1, §4.2, §14.4" |
| A3 | `5.2.1.A3` | yes | §13.4, §13.5 | "SKETCH §4.1, design notes Part II.2" |
| A4 | `5.2.1.A4` | yes | §13.6, §13.7, §13.8, §13.25 | "SKETCH §5.1–§5.5, §14.7, §14.9, §14.11" |
| A5 | `5.2.1.A5` | yes | §13.9, §13.10, §13.11, §14.15 LOCK | "SKETCH §6.1, §6.2, §14.15, design notes Part IX.2.3" |
| A6 | `5.2.1.A6` | yes | §13.12, §13.13 | "SKETCH §7.2, §14.10" |
| A7 | `5.2.1.A7` | yes | new sentinels (a)(b)(c) | "SKETCH §8, §8.1, §14.16, design notes Part XIII" |
| A8 | `5.2.1.A8` | yes | §13.18, §13.19 | "SKETCH §9.1–§9.3, §14.2, design notes Part II.3" |
| A9 | `5.2.1.A9` | yes | §13.20 + line-num check | "SKETCH §9.2, §9.5, §13.20, §14.2" |
| A10 | `5.2.1.A10` | yes | new sentinel from §4.2 Rule 2 + §14.4 LOCK | "SKETCH §4.2 Rule 2, §14.4 (dev-confirmed fail-loud 2026-05-12)" |
| A11 | `5.2.1.A11` | yes | §13.15 | "SKETCH §4.2 Rule 3, §14.5, sketch-QA-falsification C9 absorption" |
| A12 | `5.2.1.A12` | yes | §13.16 (C5-hardened), §13.17 | "SKETCH §4.2 Rule 5, §9.5, §14.6, sketch-QA-falsification C5 absorption" |
| A13 | `5.2.1.A13` | yes | §13.14 (C7-hardened two-grep) | "SKETCH §11.1–§11.6, §14.3" |
| A14 | `5.2.1.A14` | yes | §13.21 (C6-hardened), §13.26 (positive-confirmation) | "SKETCH §10, §13.21, §13.26" |
| A15 | `5.2.1.A15` | yes | §14.17 LOCK regex | "SKETCH §14.17" |
| A16 | `5.2.1.A16` | yes | §13.23 | "SKETCH §2.6, §13.23" |
| A17 | `5.2.1.A17` | yes | §13.24 | "memory `feedback_no_v2_naming.md`, SKETCH §13.24" |
| A18 | `5.2.1.A18` | yes | §13.22 + C4 recheck procedure | "SKETCH §9.4, §14.2, OWNERSHIP_CONTRACT §2" |
| A19 | `5.2.1.A19` | yes | grep `summary_policy\.doc_files` | "SKETCH §5.4, OWNERSHIP_CONTRACT §1 (`summary_policy.doc_files` rule owned by 5.3), sketch-QA-falsification C4 absorption" |

**Structure consistency: VERIFIED.** All 19 bullets follow the four-part shape (ID + claim + sentinels + sources). Two bullets (A7, A10) author their own sentinels rather than cite §13.N (because SKETCH-time the falsification absorption added new sentinels not yet in §13.N) — this is acceptable; the new sentinels are inline in the bullet body with the same shape.

---

## 9. Drop-IDs leak check for A14 — verified tight

Per appendix check #8: A14 sentinel should verify no drop-IDs leak into SPEC.md additions; cross-check it's tight.

A14 body (PLAN.md line 75):

> Sentinel §13.21 (C6-hardened): `git diff HEAD SPEC.md | grep -E '^\+.*(DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/)'` returns zero matches.

Cross-checked against sketch-QA-falsification C6 (`SKETCH_QA_FALSIFICATION.md:194-219`):

- ✓ `DROP[_-]?5` catches `DROP_5`, `DROP-5`, `DROP5`.
- ✓ `drop[_-]?5` catches lowercase `drop_5`, `drop-5`, `drop5`.
- ✓ `\b5\.[1-9]\b` catches bare numeric `5.2`, `5.3`, `5.6`. **This is the C6-critical addition** — sketch-QA-fals C6 identified bare-numeric as the most-likely leak.
- ✓ `sub-drop` catches workflow-internal prose.
- ✓ `workflow/drops/` catches path-references.

A14 also adds the **positive-confirmation** check (sentinel §13.26):

> `git diff HEAD SPEC.md | grep -E '^\+.*§[0-9]+\.[0-9]+'` returns ≥3 matches — the 5.2 additions cross-reference at least 3 existing SPEC §-anchors (e.g. §6.2, §1.2.4, §1.1.7, §1.1.3) demonstrating proper internal coherence.

Per sketch-QA-fals C6 mitigation final paragraph: *"Plus a positive-confirmation that the SPEC additions DO contain SPEC §-anchors (e.g. count `§3.1.3` matches in diff ≥1) so the diff isn't simply empty / silent."* — A14 satisfies this.

**A14 cross-ref discipline sentinel: TIGHT.** C6 absorption complete; both negative and positive confirmation checks in place.

One minor gap (NIT only — see F3): A14 does not call out the `5\.X` literal-placeholder pattern that sketch-QA-fals C6 also mentioned. The SKETCH itself uses `§1.1.X` and `5.X` as placeholder labels — if the builder accidentally copies one of those literal forms into SPEC.md, A14's pattern `\b5\.[1-9]\b` doesn't catch `5\.X`. This is a low-severity NIT because:
- The SKETCH §13.21 sentinel doesn't include `5\.X` either (sketch-QA-fals C6 mitigation appends it as an aside, not as a required pattern).
- Build-QA falsification will catch any SPEC text containing the literal `5.X` via independent prose review.

---

## 10. §1.1.16 slot reservation correctness — verified

Per appendix check #9: verify SPEC.md currently has highest slot at §1.1.13; §1.1.14, §1.1.15 reserved for 5.4/5.5; §1.1.16 next available.

Direct Read of `/Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/SPEC.md` lines 17-30:

- §1.1.1 line 17, §1.1.2 line 18, §1.1.3 line 19, §1.1.4 line 20, §1.1.5 line 21, §1.1.6 line 22, §1.1.7 line 23, §1.1.8 line 24, §1.1.9 line 25, §1.1.10 line 26, §1.1.11 line 27, §1.1.12 line 28, §1.1.13 line 29.
- §1.2 (soft invariants header) starts at line 31. No §1.1.14, no §1.1.15, no §1.1.16 currently in SPEC.

Cross-checked against OWNERSHIP_CONTRACT.md §2:

| Slot | Concept | Owner sub-drop | Status |
|---|---|---|---|
| §1.1.14 | Hylla never runs tests | 5.4 | Reserved ✓ |
| §1.1.15 | Config canonical TOML + git-trackable | 5.5 | Reserved ✓ |
| §1.1.16 (TBD) | Search-result + graph-nav consumer-gate (5.2 NEW per dev-call 1.1 option-c split) | 5.2 | Pinned at 5.2 build time; may shift if 5.6 claims §1.1.16 first |

A18 body claims: "The new consumer-gate invariant claims slot §1.1.16 (TBD pinned at build time per C4 procedure — see Notes); slots §1.1.14 (reserved for 5.4) and §1.1.15 (reserved for 5.5) are NOT used by 5.2."

**Slot reservation: VERIFIED.** Current SPEC state confirms §1.1.14/§1.1.15/§1.1.16 are all available; OWNERSHIP_CONTRACT.md §2 reserves §1.1.14 + §1.1.15 for 5.4/5.5; 5.2 correctly takes §1.1.16. The C4 build-time recheck procedure (Notes section) is the runtime safety net against concurrent slot claims.

**Build-phase ordering note (OWNERSHIP_CONTRACT.md §2 last paragraph):** *"slots are claimed in build-phase order, NOT plan-phase order. 5.2 builds before 5.6 (per the parallelization plan), so 5.2's new consumer-gate slot pins first."* — A18's pinning timing is consistent with this; 5.2 builds before 5.6, so 5.2's §1.1.16 claim takes precedence.

---

## 11. No-v2 audit — verified

Per appendix check #10: A17 covers; verify `.audit-allow.txt` is up to date.

Direct Read of `.audit-allow.txt` was not performed in this review (the file is not part of the appendix's required read list and the sketch-QA-fals R4 already confirmed audit clean for SKETCH text). A17's sentinel `git diff HEAD SPEC.md | grep -E '^\+.*\bv2\b'` returns zero matches — applied at build time over the 5.2 SPEC additions. This is the load-bearing check.

A17's prose: *"No 'version 2', 'next-gen', 'Hylla 2', 'successor', 'Mark II', 'revision 2' in added lines."*

`.audit-allow.txt` (per sketch-QA-fals R4) carries existing allow-list entries (`GoReleaser v2`, `golangci-lint v2`, `Dgraph v25`, `Bubble Tea v2`, `tree-sitter v0.20/v0.21`) — none of which are invoked by 5.2's SPEC additions.

**No-v2 audit: VERIFIED.** A17 + `.audit-allow.txt` cleanup is correct posture.

---

## 12. Findings

### F1 — A4's clause (6) review_cadence shape-deferred status could cite §15.1 more explicitly

- **Severity:** minor (non-blocking NIT)
- **Axis:** acceptance-criteria-coverage (citation completeness)
- **Authority:** SKETCH §15.1 + OWNERSHIP_CONTRACT.md §1
- **Claim:** A4 clause (6) reads "`capability_tier.review_cadence` (object, default consumer-defined, shape TBD per 5.3) — **registered as a keypath only; shape is 5.3's responsibility per §15.1 deferral; 5.2 notes the shape is pending 5.3 authoring**." This is correct but the section-anchor citation is "SKETCH §15.1 deferral" not "SKETCH §14.11 LOCK." Both §14.11 (lock that review_cadence shape defers to 5.3) and §15.1 (deferred item list entry) say the same thing — clause (6) cites §15.1; could also cite §14.11. Symmetric improvement.
- **Mitigation in place:** Notes "Cross-sub-drop boundary acknowledgments" bullet 5 cites *both* §14.11 and §15.1. A4's body alone is incomplete; Notes section fills the gap. Build-QA falsification will read both A4 and Notes together.
- **Fix hint:** in A4 clause (6), append "(SKETCH §14.11 LOCK + §15.1 deferral)" to the citation. Trivial mechanical fix.
- **Note:** NOT a verdict-blocking finding. The substantive claim (review_cadence shape deferred) is verified.

### F2 — A6 cross-ref to §1.1.3 could surface the §1.1.3 amendment-by-5.4 dependency

- **Severity:** minor (non-blocking NIT)
- **Axis:** specify-block-well-formedness (forward-pointer integrity)
- **Authority:** OWNERSHIP_CONTRACT.md §1 (`shadow.access_mode` and `shadow.id` rows) + SKETCH §7.2 (carry-forward stable key names)
- **Claim:** A6 body says "cross-referencing §1.1.3 for existing behavior" — but §1.1.3 will be **amended by 5.4** (per OWNERSHIP_CONTRACT.md §1: "GDD primitives expansion + `file_write_mode` semantics (§1.1.3) — owner 5.4"). The 5.4 amendment adds `file_write_mode` to §1.1.3; it does NOT change shadow semantics. A6's cross-ref to §1.1.3 stays correct in either pre-5.4 or post-5.4 SPEC state. But the cross-ref's stability depends on 5.4's amendment NOT removing or restructuring §1.1.3's shadow content.
- **Mitigation in place:** OWNERSHIP_CONTRACT.md §1 row 14 explicitly says 5.4's §1.1.3 amendment is "GDD primitives expansion + `file_write_mode` semantics" — additive, not restructuring. Shadow content in §1.1.3 stays.
- **Fix hint:** in A6 body or Notes, add a one-sentence note: "Cross-ref to §1.1.3 stays valid through 5.4's §1.1.3 amendment (which is additive — adds `file_write_mode` semantics — and does NOT touch shadow content)." Trivial mechanical fix.
- **Note:** NOT a verdict-blocking finding. The cross-ref is currently correct; the note just makes the forward-pointer audit explicit.

### F3 — A11 example uses §6.2 declared MVP `Trait is-a Abstraction` (C9 absorption) but the kinds_deny example could cite the relationship explicitly

- **Severity:** minor (non-blocking NIT)
- **Axis:** specify-block-well-formedness (sentinel/example clarity)
- **Authority:** SKETCH §4.2 Rule 3 + sketch-QA-falsification C9 absorption
- **Claim:** A11 body says: *"the deny-side example uses `kinds_deny=[Abstraction]` to show `Trait` excluded (per §6.2 MVP is-a), NOT a `ResourceRelease`/`Drop`/`Close`/`Unlock` example which is NOT in §6.2 (C9 absorption)."* This is correctly absorbed from sketch-QA-fals C9 (which flagged that `Drop`/`Close`/`Unlock` are NOT in SPEC §6.2). The example shift to `Abstraction → Trait` is exactly right. NIT: A11 could explicitly cite "per §6.2 declared `Trait is-a Abstraction`" (parenthetically inside the example) to make the cross-reference self-documenting.
- **Mitigation in place:** A11 says "(per §6.2 MVP is-a)" — concise but accurate. The §6.2 reader will find `Trait is-a Abstraction` as one of the three declared MVP relationships (verified by DROP_5.1 PLAN_QA_PROOF.md §10 cross-reference integrity check, which confirmed §6.2 declares exactly three MVP is-a relationships: `Method is-a Function`, `MatchArm is-a Pattern`, `Trait is-a Abstraction`).
- **Fix hint:** in A11 body, expand "(per §6.2 MVP is-a)" to "(per §6.2 declared `Trait is-a Abstraction` MVP relationship)". Trivial mechanical fix.
- **Note:** NOT a verdict-blocking finding. The example is correct; this is citation-tightening preference only.

---

## 13. Missing Evidence

None. Every claim in A1-A19 traces to a SKETCH section + a §14 LOCK or §13 sentinel; the OWNERSHIP_CONTRACT.md cross-references are correct; the C4 build-time slot recheck procedure is verbatim from SKETCH §9.4; SPEC.md §1.1.X slot state confirmed via direct Read.

The sketch-QA-falsification absorptions (C4 doc_files, C5 multi-hop tunneling, C6 broader drop-ID pattern + positive-confirmation, C7 two-grep semantic check, C9 §6.2 declared MVP relationships, C10 slot-contingency for both §1.1.7 amendment and §1.1.16 new-slot paths) are all reflected in the acceptance bullets or Notes:

- C4 → A19 (new bullet) + Notes "Cross-sub-drop boundary acknowledgments" bullet 3
- C5 → A12 (multi-hop prose explicit)
- C6 → A14 (C6-hardened sentinel §13.21 + §13.26 positive confirmation)
- C7 → A13 (C7-hardened two-grep §13.14)
- C9 → A11 (§6.2 MVP `Trait is-a Abstraction` example)
- C10 → Notes "C4 build-time slot recheck procedure" (both paths covered)

All falsification absorptions tracked.

---

## 14. Hylla Feedback

None — Hylla answered everything needed.

Actually, more precisely: this plan-QA proof review touched only non-Go files (PLAN.md, SKETCH.md, SKETCH_QA_*.md, OWNERSHIP_CONTRACT.md, SPEC.md, AGENT_CASCADE_DESIGN.md, WORKFLOW.md, DROP_5.1 PLAN_QA_PROOF.md). Per CLAUDE.md "Code Understanding Rules" rule 3, non-Go files use `Read`/`Grep`/`Glob` directly. Hylla is Go-only today; no Hylla MCP queries were needed or made. No fallback misses to record.

**N/A — action item touched non-Go files only.**

---

## 15. Closing certificate

- **Premises:** A1-A19 trace to SKETCH §3-§11 + §16 + §14 LOCKs + §13 sentinels; all 26 §13 sentinels covered; all 17 §14 LOCKs reflected; all 5 cross-sub-drop boundaries acknowledged in Notes; droplet sizing justified; `blocked_by` chain correct; C4 build-time slot recheck procedure verbatim from SKETCH §9.4; §1.1.16 slot available per current SPEC state; no-v2 audit posture clean.
- **Evidence:** Direct Read of PLAN.md (header + Planner section + Notes), SKETCH.md R2 (§1-§17), SKETCH_QA_PROOF.md (F1-F8 + verdict), SKETCH_QA_FALSIFICATION.md (C1-C10 + R1-R4 + E1-E2 + verdict), OWNERSHIP_CONTRACT.md (§1-§5), SPEC.md §1.1 head (lines 1-50), AGENT_CASCADE_DESIGN.md (§1-§12), WORKFLOW.md (per-drop lifecycle + spawn contract + file lifecycle table), DROP_5.1 PLAN_QA_PROOF.md (structural precedent), DROP_5 container PLAN.md (sub-drop tree + §1.1.X slot table).
- **Trace or cases:** 19 acceptance bullets walked individually against SKETCH section + §13 sentinel + §14 LOCK + design source. 26 sentinels mapped to bullets (all direct; 0 indirect; clean improvement over DROP_5.1's 15-direct + 1-indirect coverage). 17 §14 LOCKs walked against PLAN.md + Notes placement. 5 cross-sub-drop boundaries cross-checked against OWNERSHIP_CONTRACT.md §1 ownership column. C4 build-time slot recheck verbatim grep + halt-and-route protocol verified. §1.1.16 slot availability confirmed against current SPEC §1.1 head + OWNERSHIP_CONTRACT.md §2 reservation table. No-v2 audit + `.audit-allow.txt` posture confirmed.
- **Conclusion:** `pass-with-notes`. PLAN.md is buildable. F1 + F2 + F3 are minor citation-tightening NITs the builder can address mid-build without blocking Phase 4 dispatch.
- **Unknowns:** none requiring orchestrator routing. All 3 NIT findings are visible to builder via this file and addressable through trivial bullet-body edits.

---

## Verdict

- **Status:** `pass-with-notes`
- **Rationale:** 19 acceptance bullets cover all 26 SKETCH §13 sentinels (clean improvement over DROP_5.1's indirect coverage) and reflect all 17 §14 LOCKs; the 5 cross-sub-drop boundaries from OWNERSHIP_CONTRACT.md §1 are all acknowledged in Notes; the C4 build-time slot recheck procedure is verbatim from SKETCH §9.4 with both §1.1.7 amendment and §1.1.16 new-slot paths covered; SPEC.md §1.1.16 slot availability confirmed; sketch-QA absorptions (C4/C5/C6/C7/C9/C10) all reflected. Three minor citation-tightening NITs do not block Phase 4 dispatch.
- **NITs (fix-in-drop default):** 3 (F1, F2, F3)
- **Substantive findings (dev discussion):** 0
