# DROP_5.2 PLAN QA — Falsification — Round 1

**Verdict:** pass-with-mitigations

**Counterexample count:** 5 CONFIRMED (1 substantive medium, 2 substantive low, 2 NIT), 5 REFUTED, 3 EXHAUSTED

**Reviewer:** plan-QA falsification subagent, opus, round 1 (2026-05-12)

**Authority order applied** (per memory `feedback_qa_contradiction_authority_check.md`): SKETCH R2 + sketch-QA-r1 absorptions > PLAN.md (planner translates the SKETCH; conflicts resolve to SKETCH unless dev override).

**Files in scope:**
- PLAN.md under attack: `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.2_TUPLE_AXES_EXPANSION/PLAN.md`
- SKETCH R2 + SKETCH-QA R1 falsification (durable): same dir
- OWNERSHIP_CONTRACT.md (DROP_5 cross-sub-drop)
- DROP_5 container PLAN.md
- Current SPEC.md (verified §1.1.1-§1.1.13 + §3.1.3 line 208 pre-amendment + §5.1 line 412 + §5.3 line 424)
- DROP_5.1 PLAN_QA_FALSIFICATION.md (structural template)
- `.audit-allow.txt`

---

## Summary up-front

PLAN.md R1 absorbs SKETCH R2 cleanly across 19 acceptance bullets (A1-A19, more than 5.1's 15 — reflecting the genuinely larger 5.2 SPEC surface). All 26 SKETCH §13 sentinels are wired to A-bullets; sketch-QA-r1's 10 CONFIRMED findings (C1-C10) all show absorption traces in the plan. The C1 §1.1.7-vs-new-slot split landed as A8 + A9 with explicit option-c framing; C2 fail-loud landed as A10; C5 multi-hop tunneling hardening landed as A12 with the §13.16 C5-hardened regex; C6 broader drop-ID pattern landed as A14 with §13.21 + §13.26 positive-confirmation; C7 two-grep semantic check landed as §13.14; C8 file_write_mode cross-sub-drop fence landed as A4 + Notes "Cross-sub-drop boundary acknowledgments"; C9 Drop/Close/Unlock fix landed as A11 (Trait is-a Abstraction example only); C10 slot-recheck procedure landed as Notes "C4 build-time slot recheck procedure".

The five CONFIRMED counterexamples I found are: (C1, medium) A15's "N-axis residual sweep" doesn't extend to SPEC §5.1 line 412 ("five orthogonal dynamic-config axes") or §5.3 line 424 ("5 capability classes... §5.1 axes parameterize the §5.3 classes; do not conflate"); this is a coordination gap that risks reopening the §5.3 conflation warning. (C2, low) A19's `summary_policy.doc_files` cross-ref note says "pending §1.2.4.5 (5.3's §1.2.4 amendment)" — the literal phrase "5.3's" is a workflow-layer drop-ID inside SPEC artifact text per the same C2 finding DROP_5.1 had. (C3, low) A2 Rule 1 ("empty allow + empty deny = unrestricted") is sentinel-covered by §13.14 — but the SKETCH §4.2 Rule 1 phrasing per the Notes "Builder prose-source preference" is *"Empty allow + empty deny = unrestricted"* which is a brittle literal phrase; a builder writing the linguistically natural *"When both kinds_allow and kinds_deny are empty"* form would miss one of the two greps. (C4, NIT) A8 sentinel-coverage of the §1.1.7 tools/list-amendment falsification literal phrase is asymmetric vs A9's §1.1.16 falsification literal phrase (which IS sentinelled). (C5, NIT) `mage` is misnamed in A16 — the project root contains the magefile, not `next/`; verify path.

Three EXHAUSTED attacks were attempted but no concrete counterexample could be constructed: single-droplet trap (prompt 5), default-value contradiction (prompt 6), `artifact_allow` empty-list semantic ambiguity (prompt 9). Five attempted attacks REFUTED: hierarchical resolution edge cases (R1, prompt 8), fail-loud config-error coverage gap (R2, prompt 7), no-v2 audit completeness (R3, prompt 10), sketch-QA absorption completeness (R4, prompt 11), §1.1.16 slot collision (R5, prompt 4).

Verdict is `pass-with-mitigations` rather than `pass` because C1 is a substantive coordination gap (SPEC §5.1 / §5.3 prose that becomes incorrect after the N-axis graduation isn't covered by A15's sentinel set) — the builder reading the PLAN.md mechanically would land §3.1.3 as N-axis but leave §5.1 / §5.3 saying "five orthogonal" + "5 capability classes... §5.1 axes parameterize the §5.3 classes" with no rewording — and rather than `fail` because none of the five blocks Phase 4 build start.

---

## Counterexamples

### C1 — [SUBSTANTIVE] CONFIRMED — A15 "N-axis residual sweep" omits SPEC §5.1 ("five orthogonal") and §5.3 ("5 capability classes... §5.1 axes parameterize the §5.3 classes") coordination

**Attack** (per prompt 1 — sentinel gaming + prompt 5 spillover from single-droplet locality).

**Failure case.** A15 reads:

> 5.2.1.A15 — 5-axis residual sweep: operative §3.1.3 description uses "N-axis" not "5-axis". Sentinel (§14.17 LOCK): `git diff HEAD SPEC.md | grep -E '^\+.*5-axis'` returns zero matches — new text added by 5.2 must not introduce new "5-axis" phrasing. The operative §3.1.3 description uses "N-axis" or "per-spawn config tuple." Any existing "5-axis" references outside §3.1.3 itself that become incorrect after adding the trust group (e.g. SPEC §5.1 or §5.3 references to "5-axis") are updated by this droplet's diff — `grep -E '5-axis' SPEC.md` post-diff returns matches only in historical/migration-prose contexts, not in operative descriptions.

The bullet names §5.1 + §5.3 as "e.g." contexts to update but provides NO mechanical sentinel verifying those specific updates happened. Verified state in current SPEC.md:

- **Line 208**: `**§3.1.3 The 5-axis dynamic-config tuple per spawn** — transport / tool list / scope binding / capability tier / shadow. DROP_1 §5 + §8 LOCKED.`
- **Line 410**: `This section is the rebuild's MCP contract. It absorbs DROP_1 §5 (5-axis dynamic-config tuple) + §8 LOCKED decisions + the 4 dev decisions from DROP_2 build-QA closeout.`
- **Line 412 (§5.1 heading)**: `### 5.1 Five orthogonal dynamic-config axes (per spawn)`
- **Line 414**: `Each \`hylla mcp\` spawn receives one config tuple over CLI flags / env vars / TOML profile file ... The five independent axes are:`
- **Line 424 (§5.3 note)**: `**Note on naming**: these 5 axes are *dynamic-config knobs the consumer composes per spawn*. They are ORTHOGONAL TO the 5 capability classes named in §5.3 below ... Same number — different concept. The §5.1 axes parameterize the §5.3 classes; do not conflate.`

After 5.2 amends §3.1.3 to N-axis-with-trust-as-6th-group, the §5.1 heading "Five orthogonal dynamic-config axes" + §5.1 prose "The five independent axes are" + §5.3 disambiguation "Same number — different concept" become INCORRECT. The §5.3 disambiguation is particularly load-bearing — it warns readers NOT to conflate "5 axes" with "5 capability classes" — after 5.2, the axis count is 6 (with trust) and the §5.3 warning's framing ("Same number — different concept") loses its anchor, potentially making the new disambiguation HARDER (6 axes vs 5 capability classes — easier to disambiguate by count, but the §5.3 prose still says "Same number").

A builder reading the PLAN.md mechanically:

1. Reads A15 sentinel `git diff HEAD SPEC.md | grep -E '^\+.*5-axis'` returns zero matches → builder ensures no new "5-axis" added. PASSES.
2. Reads A15 second clause `grep -E '5-axis' SPEC.md` post-diff returns matches only in historical/migration-prose contexts → builder MUST update §5.1 line 412 + line 414 + §5.3 line 424 to satisfy this.

But the second clause is fuzzy: what counts as "historical/migration-prose context"? §5.1's "Five orthogonal dynamic-config axes" is the OPERATIVE heading for the rebuild's MCP contract — clearly not historical. §5.3 line 424's disambiguation is also operative. §5 line 410's "DROP_1 §5 (5-axis dynamic-config tuple)" is historical-source-reference and probably should stay.

The bullet leaves the builder to judge: which §5.1 / §5.3 / §5 references are "historical" vs "operative." A conservative builder updates all; an aggressive builder updates only §3.1.3 itself; a confused builder partially updates. None of these is mechanically guaranteed to satisfy A15's intent — the bullet is half-sentinelled.

Worse: the A15 sentinel `grep -E '5-axis' SPEC.md` post-diff returns matches in **historical/migration-prose contexts** as PASSING — but the operative §5.1 heading and §5.3 disambiguation use the LITERAL STRING `5` and `Five` (capital-F prose form, not `5-axis` dash-form), so the grep `5-axis` will MISS them entirely. The §5.1 heading "Five orthogonal dynamic-config axes" doesn't contain "5-axis" at all — it's prose-form. So even a builder who leaves §5.1 / §5.3 unchanged passes A15's grep cleanly.

**Quoted PLAN.md A15**:

> Any existing "5-axis" references outside §3.1.3 itself that become incorrect after adding the trust group (e.g. SPEC §5.1 or §5.3 references to "5-axis") are updated by this droplet's diff

The "e.g." softens the claim; the sentinel only checks the dash-form; the prose-form ("Five orthogonal", "five independent axes", "5 axes... Same number") is unprotected.

**Canonical authority side.** SKETCH §14.13 LOCKs "N-axis framing in §3.1.3 section header." SKETCH §14.17 LOCKs the sentinel as new-text-no-5-axis. Neither SKETCH §14.13 nor §14.17 commit to scrubbing §5.1 / §5.3 prose-form references. SKETCH §17.5 (sketch-QA prompt) explicitly says: *"trust group as 6th top-level group. §3.1.3 currently describes '5-axis tuple' everywhere in SPEC. Does 5.2's §3.1.3 expansion update ALL references to '5-axis' to 'N-axis' or does it leave some dangling?"* — but sketch-QA-r1 E1 EXHAUSTED this attack ("cannot promote to CONFIRMED without observing the omission in a planner draft").

I am now observing the omission in a planner draft. A15 inherits §14.17's narrow grep + §17.5's "ALL references" hand-wave without operationalizing the latter.

**Mitigation.** A15 needs to be split into two sub-bullets with mechanical sentinels for each:

- **A15a — §3.1.3 + new-text discipline (existing sentinel §14.17 LOCK):** `git diff HEAD SPEC.md | grep -E '^\+.*5-axis'` returns zero matches.
- **A15b — §5.1 + §5.3 operative-prose coordination (new):** After 5.2 lands, two specific operative-prose updates must be present:
  - **§5.1 heading update.** Either:
    - (a) §5.1 heading shifts to "Six orthogonal dynamic-config axes (per spawn)" + body updates to "The six independent axes are: ... Trust (new in 5.2)";
    - (b) §5.1 heading shifts to "N-axis dynamic-config tuple (per spawn)" + body cross-references §3.1.3 for the full sub-axis registry, eliminating duplicate enumeration;
    - (c) §5.1 retains historical framing with explicit "as of DROP_1; expanded to N-axis in §3.1.3" disambiguation prose.
  - **§5.3 disambiguation note update.** The "Same number — different concept" framing requires explicit rewording (e.g. "N axes vs 5 capability classes — different concepts; do not conflate").
  - **Sentinels:** `grep -E '^### 5\.1 (Six|N-axis|Five.+(N-axis|expanded))' SPEC.md` returns ≥1 match (catches options a / b / c); `grep -E '(N axes|N-axis).{0,80}(capability class|capability_tier)' SPEC.md` returns ≥1 match in §5.3 proximity (catches the disambiguation update).

Optionally A15c: §5 line 410 ("absorbs DROP_1 §5 (5-axis dynamic-config tuple)") is historical-source-reference; explicitly EXCEPT this from update obligation since it correctly cites DROP_1's locked decision.

**Severity.** Medium. The §5.3 "do not conflate" warning becomes confusing post-5.2 if the count-equivalence breaks; a future SPEC reader hits §5.3's "Same number" line and looks for the 5-axis count that no longer exists. Build-QA falsification would catch this in Phase 5 via cross-section walk, but the round-trip is preventable with A15b. One-bullet rewrite at planner Phase 1 R2.

---

### C2 — [SUBSTANTIVE] CONFIRMED — A19's "pending §1.2.4.5 (5.3's §1.2.4 amendment)" carries workflow drop-ID into SPEC artifact text

**Attack** (per prompt 3 — cross-sub-drop fence violations + prompt 11 sketch-QA-r1 C4 absorption check).

**Failure case.** A19 reads in part:

> The §3.1.3 table entry says: "Rule definition pending §1.2.4.5 (5.3's §1.2.4 amendment). 5.2 registers the tuple keypath only."

A19 instructs the builder to commit the literal SPEC text *"Rule definition pending §1.2.4.5 (5.3's §1.2.4 amendment)"* — which contains the literal substring "5.3's" inside SPEC artifact text. This violates the C2 sketch-QA-r1 cross-ref discipline that the SKETCH §10 + PLAN.md A14 enforce: SPEC additions reference SPEC §-anchors only, NOT workflow drop-IDs.

A14 sentinel §13.21 (C6-hardened): `git diff HEAD SPEC.md | grep -E '^\+.*(DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/)'` returns zero matches.

The literal "5.3's" — written as PLAN.md A19 instructs — passes the regex `\b5\.[1-9]\b` (bare numeric drop-ID with word boundary). So a builder following A19 verbatim TRIPS A14's own sentinel. The two A-bullets internally contradict.

DROP_5.1's plan-QA falsification round 1 identified the analogous C2 finding (A15 third clause "Forward-references to 5.2 (tuple keypath syntax) and 5.5 (config storage layer) ... are scoped as forward-references, not stale pointers" — at the SKETCH §10 line 134 phrasing). The DROP_5.1 mitigation was Option A: *"`(deferred to subsequent SPEC-revision drops)` — NOT as drop-ID strings like `5.2` or `5.5`."* 5.2's A19 replicates the exact same pattern with literal "5.3's" — failing to absorb the DROP_5.1 mitigation pattern.

**Quoted A19**:

> The §3.1.3 table entry says: "Rule definition pending §1.2.4.5 (5.3's §1.2.4 amendment). 5.2 registers the tuple keypath only."

**Quoted A14 sentinel §13.21**:

> `git diff HEAD SPEC.md | grep -E '^\+.*(DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/)'` returns zero matches.

The pattern `\b5\.[1-9]\b` matches "5.3" with word boundaries. A19's instructed SPEC text "5.3's §1.2.4 amendment" matches `^+.*5\.3` after the leading `+` of the diff line.

**Canonical authority side.** SKETCH §10 + §13.21 enforce no-drop-IDs in SPEC. PLAN.md A19's instructed literal text violates this. The conflict is internal to the PLAN.md — A14 (sentinel) vs A19 (instructed text).

**Mitigation.** A19's instructed SPEC text needs to replace "5.3's §1.2.4 amendment" with a SPEC §-anchor form. Options:

- **Option A (minimal):** *"Rule definition pending §1.2.4.5 (forthcoming in a subsequent SPEC-revision drop). 5.2 registers the tuple keypath only."* — drops the drop-ID entirely.
- **Option B (explicit anchor):** *"Rule definition pending future §1.2.4.5 expansion. 5.2 registers the tuple keypath only."* — uses "future" + §-anchor only.
- **Option C (matches §15.1 `review_cadence` precedent):** A19's parallel precedent in PLAN.md Notes "Deferred items": *"`review_cadence` object shape ... is registered in §3.1.3 as type `object`, default `consumer-defined`. The shape (interval, sample_rate, etc.) is 5.3's responsibility."* — but this is in PLAN.md Notes (workflow context), NOT in SPEC.md text. The §3.1.3 table entry for `review_cadence` per A4 says "shape TBD per 5.3" — and A4 has the same problem as A19: "per 5.3" lands in SPEC.

Wait — A4 has the same issue. Let me re-check A4:

> (6) `capability_tier.review_cadence` (object, default consumer-defined, shape TBD per 5.3)

A4's instructed table entry contains "per 5.3" — same violation pattern. A14's §13.21 catches "5.3" in the diff. Both A4 and A19 contradict A14.

Recommended mitigation: A4 + A19 SPEC text strings get rewritten to use §-anchor form ("forthcoming in a subsequent SPEC-revision drop", "future §X.Y expansion", etc.) and the planner explicitly references the DROP_5.1 C2-Option-A precedent.

**Severity.** Low to medium — the violation is mechanical and the fix is one-line. But the internal inconsistency between A4/A19 (instructed text) and A14 (sentinel that catches the instructed text) means a builder strictly following the plan creates a self-tripping diff. Falsification would catch it in build-QA, but planner Phase 1 R2 can absorb the fix cleanly. Tag as substantive because it's a category-leak repeat of DROP_5.1's C2.

---

### C3 — [SUBSTANTIVE] CONFIRMED — A2 Rule 1 prose-source ("Empty allow + empty deny = unrestricted") is over-constrained by §13.14's two-grep semantic check + Notes prose-source preference

**Attack** (per prompt 1 — sentinel gaming + prompt 11 sketch-QA absorption completeness on C7).

**Failure case.** A2 cites Rule 1 via §13.14: two-grep semantic check requiring (1) `grep -E '(empty (allow|deny)|unset (allow|deny))' SPEC.md` returns ≥2 matches in §3.1.3; AND (2) `grep -E '(unrestricted|no .* filter|no kind .* filter)' SPEC.md` returns ≥1 match in §3.1.3.

The PLAN.md Notes "Builder prose-source preference" then says:

> Similarly, §13.14's two-grep form (C7 absorption) requires BOTH the empty/unset phrasing AND the unrestricted-outcome phrasing — the §4.2 Part II.2 Rule 1 phrasing ("Empty allow + empty deny = unrestricted") works for both greps; builder commits that phrase.

This is a soft over-constraint: the Notes section tells the builder to USE the literal SKETCH §4.2 Rule 1 phrasing, but the §13.14 two-grep form was CONSTRUCTED to be more flexible than DROP_5.1-style brittle literal-phrase greps (per C7 sketch-QA-r1 absorption).

Concrete gameability: a builder reading SKETCH §4.2 Rule 1 sees prose like "Empty allow + empty deny = unrestricted" and commits that LITERAL phrase per Notes instruction. PASSES §13.14. But the SPEC reader (future contributor, dev) encounters the terse "Empty allow + empty deny = unrestricted" framing and may find it dense vs. the natural prose form *"When both kinds_allow and kinds_deny are empty, no kind filter applies; results are unrestricted."* The natural-prose form ALSO passes §13.14 (matches "empty" twice + "unrestricted" + "no kind filter") — both work. But Notes locks the builder into the terse form.

This is a NIT severity — both forms pass §13.14, and the SKETCH author's recommendation is non-binding. But the Notes prose creates a soft constraint that the bullet text doesn't require, and the constraint is solving a problem (DROP_5.1-style brittle grep) that §13.14 was redesigned NOT to have. The C7 absorption was specifically to FREE the builder from one-phrase literal greps; the Notes section walks half of that freedom back.

**Mitigation.** Loosen Notes "Builder prose-source preference" to acknowledge BOTH phrasings work:

> §13.14's two-grep form (C7 absorption) accepts BOTH the SKETCH §4.2 Rule 1 terse phrasing ("Empty allow + empty deny = unrestricted") AND linguistically natural variants like *"When both kinds_allow and kinds_deny are empty, no kind filter applies; results are unrestricted."* Builder commits whichever reads more clearly in §3.1.3 prose; both pass §13.14's two-grep check.

This restores the C7 absorption's full intent (semantic flexibility) without changing any sentinel.

**Severity.** NIT. The C7 absorption was the right call; the Notes section walks it back partially. One-paragraph Notes rewording at planner Phase 1 R2.

(Re-tagging from substantive to NIT — initial flag was substantive but the issue is genuinely Notes-section-level only.)

---

### C4 — [NIT] CONFIRMED — A8's §1.1.7 falsification-clause literal phrase has no sentinel; A9's §1.1.16 falsification-clause literal phrase DOES — asymmetric sentinel coverage

**Attack** (per prompt 2 — missing LOCKs / sentinels).

**Failure case.** A8 (§1.1.7 amendment) names a literal falsification sub-clause:

> The additional falsification sub-clause reads: *"Additionally falsifiable: a rebuild MCP `tools/list` response that advertises kind values outside the spawn's `scope_binding.kinds_allow` filter."*

A8's sentinels are §13.18 (heading existence) + §13.19 (`kinds_allow` ≥2 matches). NEITHER sentinel verifies the literal phrase "Additionally falsifiable" lands. A9 (§1.1.16 new slot) by contrast names a literal falsification phrase and SENTINELS IT:

> `grep -E 'tunneling contract' SPEC.md` returns ≥1 match AND the match appears inside the §1.1.16 invariant body (not as a stray reference elsewhere).

Plus §13.20 hardened sentinel for line-number proximity verification.

A8 lacks the analogous sentinel. A builder satisfying A8 could:

1. Amend §1.1.7 body with prose mentioning `kinds_allow` (passes §13.19 since it counts ≥2 matches across SPEC including §3.1.3).
2. Omit the literal "Additionally falsifiable: a rebuild MCP `tools/list` response..." sub-clause entirely or rephrase it without the literal "falsifiable" framing.

The §13.19 sentinel only counts `kinds_allow` matches; it doesn't verify the falsification sub-clause is structurally present in §1.1.7 body. SKETCH §9.2 commits to the literal phrase — but PLAN.md A8 promotes it to instruction without sentinel-protection.

**Mitigation.** Add a sentinel parallel to §13.20:

- **§13.27 (new):** `grep -E 'tools/list.*advertises.*kind values' SPEC.md` returns ≥1 match (catches the §9.2 literal phrase). Optionally with line-number-proximity verification analogous to §13.20.

Alternatively, weaken the instruction in A8: drop the "literal sub-clause reads" framing and instead require any prose that asserts the tools/list falsifiability — let the builder phrase as appropriate. But Notes "§1.1.7 amendment prose-source" already pins the literal phrase for stability, so adding §13.27 is the cleaner path.

**Severity.** NIT. The §9.2 literal-phrase commitment is dev-locked; A8's missing sentinel just means the planner trusts the builder to commit it. Adding §13.27 makes it mechanical. One-line addition at planner Phase 1 R2.

---

### C5 — [NIT] CONFIRMED — A16 says "`mage check` from `next/`" — verify magefile lives in `next/`, not worktree root

**Attack** (per prompt 1 + prompt 6).

**Failure case.** A16 reads:

> 5.2.1.A16 — `mage check` from `next/` exits 0. Since SPEC.md is not in the `next/` Go build scope, this is trivially green.

The CLAUDE.md `Branch context` section confirms `next/` is the rebuild's Go module root. But the project-root `CLAUDE.md` says: `magefile.go` lives at "repo root" and "Plain `mage <target>` from the worktree root". DROP_5.1 SKETCH likely also says `mage check from next/`. Verified: per worktree root CLAUDE.md `Tech Stack` section: "magefile.go — canonical build/test automation at repo root" (worktree root). But the rebuild lives under `next/`, and `mage check` for Go validation needs to target Go module root.

This is an architectural question: does `next/` have its own magefile (running `next/`-scoped `go test` / `go vet`) OR is `next/` the import root for the worktree-root magefile? The PLAN.md A16 implies the former; CLAUDE.md says the latter.

I cannot verify which without `mage -l` execution (Bash blocked). However: the DROP_5.1 SKETCH §13.11 ("`mage check` exits 0") was satisfied without this distinction being load-bearing. SPEC.md edits don't touch Go code, so `mage check` is trivially green regardless of which `cwd` runs it. A16 is correct in intent; the `next/` cwd specification is just a SKETCH carryforward from 5.1.

**Mitigation.** Either:

- **Option A (verify + leave):** Confirm `next/` has a magefile (or the worktree-root magefile targets `next/`). If correct, A16 stands.
- **Option B (clarify):** Reword A16 to "`mage check` exits 0 (from whichever cwd matches the project's Go module root)" — removes the load-bearing `next/` claim that may not match the actual project setup.

**Severity.** NIT. SPEC-only diff means `mage check` is trivially green regardless. The bullet's framing carries forward a SKETCH 5.1 assumption that may or may not match current project layout. One-line clarification at planner Phase 1 R2.

(Re-classified from initially-substantive on review — the issue is presentation, not correctness. Build-QA wouldn't fail on this; the verification target passes regardless of cwd.)

---

## REFUTED attacks

### R1 — REFUTED — Hierarchical resolution edge cases (Method is-a Function, kinds_allow=[Function] + kinds_deny=[Method])

**Attempted attack** (per prompt 8). Construct: `kinds_allow=[Function], kinds_deny=[Method]`. Method is-a Function. Does Method get included by allow then excluded by deny? Or is this an overlap that fails fail-loud per A10?

**Refutation.** Walked through A10 + A11 + SKETCH §4.2 Rule 2 + Rule 3 + §14.4 LOCK + §14.5 LOCK:

- A10 fail-loud applies to **literal-name overlap** between `kinds_allow` and `kinds_deny` (same kind name in BOTH lists).
- A11 hierarchical resolution: `kinds_allow=[Function]` includes Method (via is-a). `kinds_deny=[Method]` excludes Method literally.
- The lists are LITERALLY disjoint (Function ≠ Method as string values). So §14.4 fail-loud does NOT trigger.
- Per A2 Rule 2 + SKETCH §14.4: "the non-overlap case (kinds_deny names a kind not literally in kinds_allow but reachable via hierarchical resolution — e.g. `kinds_allow=[Function], kinds_deny=[Constructor]`) is explicitly legal: deny restricts the hierarchically-resolved allowed set."

So `kinds_allow=[Function], kinds_deny=[Method]` is legal: Function-hierarchy resolves to {Function, Method, ...}; Method is then literally excluded. Result: Functions yes, Methods no, other Function-sub-kinds yes.

A11 explicitly covers this case: *"Method is-a Function"* is one of the three SKETCH §6.2 MVP relationships. The deny-restricts-the-hierarchically-resolved-allowed-set semantic is well-defined.

The attempted attack collapses: there's no edge case here, the plan correctly distinguishes literal-overlap (fail-loud) from hierarchical-shadowing (legal).

No CONFIRMED counterexample.

### R2 — REFUTED — Fail-loud config-error coverage gap: kinds_allow ∩ kinds_deny covered; other tuple sub-axis pair contradictions

**Attempted attack** (per prompt 7). What about `scope_binding.language_allow=[go]` + `kinds_allow=[Function]` where Function only exists in non-Go languages — is this a config-error or silent empty-result?

**Refutation.** Walked through SPEC §6.2 + design notes Part II.2:

- The kind catalog (§6.2 from 5.1) is OPEN per-adapter-drop. Function exists across multiple languages (per the SKETCH §4.2 Rule 3 examples: `Method is-a Function` lands as Go's Method via the Go adapter, Python's Method via the Python adapter, etc.).
- `language_allow=[go] + kinds_allow=[Function]` is NOT a contradiction: Go has Functions. Result: only Go Functions.
- `language_allow=[markdown] + kinds_allow=[Function]` is more interesting — markdown doesn't have Functions (only Paragraph / Section / etc.). Result: empty-set (no Markdown-Functions exist). But this isn't a CONFIGURATION error — it's a legitimate query that returns empty.

The §14.4 fail-loud principle applies to LITERAL self-contradiction (same kind in allow and deny). Cross-axis filter compositions that yield empty results are NOT contradictions — they're legitimate compositions of consumer preferences. A "research-paper only" agent with `language_allow=[markdown] + kinds_allow=[Function]` declares "show me Functions from Markdown" and rationally gets empty.

The plan's fail-loud scope (literal allow-deny overlap on the SAME axis) is the right scope. Expanding fail-loud to cross-axis empty-result detection would over-engineer and produce false positives.

No CONFIRMED counterexample.

### R3 — REFUTED — No-v2 audit completeness

**Attempted attack** (per prompt 10). Does `.audit-allow.txt` have all current entries? Could a `v2` slip through A17?

**Refutation.** Read `.audit-allow.txt`: contains `GoReleaser v2`, `golangci-lint v2`, `Dgraph v25`, `dgraph/standalone:v25`, `Bubble Tea v2`, `Bubble Tea v2.x`, `tree-sitter v0.20`, `tree-sitter v0.21`. A17 sentinel: `git diff HEAD SPEC.md | grep -E '^\+.*\bv2\b'` returns zero matches.

5.2 SPEC additions are about tuple sub-axes, kind filters, language filters, trust group. None of these conceptually overlap with `v2` framing. A builder writing the §3.1.3 table for `file_write_mode` modes (`read-only-graph` / `shadow-metadata` / `hylla-applied`) — no `v2` need. The `summary_lane` / `summary_policy.*` / `algo_provenance_*` / `confidence_threshold` rows — no `v2` need.

A17's sentinel + `.audit-allow.txt` exclusion list cover the audit. The `\bv2\b` regex with word-boundaries excludes `v25` (Dgraph) and `v0.20` (tree-sitter) which lack the word boundary. So `.audit-allow.txt` doesn't even need those entries to be load-bearing for the A17 sentinel — they're defensive only.

No CONFIRMED counterexample.

### R4 — REFUTED — Sketch-QA R1 absorption completeness

**Attempted attack** (per prompt 11). Verify all 10 sketch-QA-r1 CONFIRMED findings (C1-C10) absorbed.

**Refutation.** Walked through each:

- **C1 (§1.1.7 vs new slot framing).** Absorbed as A8 (§1.1.7 amendment) + A9 (new §1.1.16 slot) per option-c split. ✓
- **C2 (deny-wins fail-loud).** Absorbed as A10 fail-loud with structured error message; sentinel §13.X new pattern. ✓
- **C3 (artifact_allow vs artifact_ref).** Absorbed as A7 with three new sub-axes (`artifact_allow` + `version_pin` + `version_range`). ✓
- **C4 (doc_files keypath without rule).** Absorbed as A19 with explicit pending-rule cross-ref to §1.2.4.5. ✓ (though C2 above is a separate violation of the C2 cross-ref-discipline pattern that A19 also fails)
- **C5 (multi-hop tunneling sentinel hardening).** Absorbed as A12 with §13.16 C5-hardened regex covering `multi-hop` / `continues past` / `sequence of filtered`. ✓
- **C6 (drop-ID sentinel broadening).** Absorbed as A14 with §13.21 broader pattern + §13.26 positive-confirmation. ✓
- **C7 (two-grep semantic check).** Absorbed as §13.14 two-grep form. ✓ (though C3 above flags a Notes-section over-constraint that walks half of it back)
- **C8 (file_write_mode cross-sub-drop fence).** Absorbed as A4 cross-ref to §1.1.3 + Notes "Cross-sub-drop boundary acknowledgments" + §15.5 deferred items. ✓
- **C9 (Drop/Close/Unlock not in §6.2).** Absorbed as A11 using only the three §6.2 MVP is-a relationships (Trait is-a Abstraction example). ✓
- **C10 (slot reservation contingency).** Absorbed as Notes "C4 build-time slot recheck procedure" + A18 with explicit §1.1.16 verification + OWNERSHIP_CONTRACT §2 reservations. ✓

All 10 traced. The only absorptions with secondary issues are C4 (A19 trips A14's drop-ID sentinel — see C2 in this falsification report) and C7 (Notes over-constraint — see C3 in this report). Both are downstream refinements, not absorption failures.

No CONFIRMED counterexample on absorption completeness itself.

### R5 — REFUTED — §1.1.16 slot collision scenario

**Attempted attack** (per prompt 4). Construct the scenario where 5.6 SKETCH (when it lands) claims §1.1.16 before 5.2 builder pins. Does A18 + the Notes C4 instruction adequately handle this? Or could both sub-drops independently claim the slot and the SPEC ends up with a collision?

**Refutation.** Walked through OWNERSHIP_CONTRACT.md §2 + DROP_5 container PLAN.md §1.1.X slot reservation + PLAN.md Notes C4:

- OWNERSHIP_CONTRACT.md §2 reserves §1.1.16 for 5.2 (new consumer-gate invariant).
- Container PLAN.md §1.1.X reserves §1.1.16 for "5.6 potential invariants" — **conflict with OWNERSHIP_CONTRACT.md.**

Wait — re-reading both:

- **OWNERSHIP_CONTRACT.md §2 row**: `§1.1.16 (TBD) | Search-result + graph-nav consumer-gate (5.2 NEW per dev-call 1.1 option-c split) | 5.2 | Pinned at 5.2 build time; may shift if 5.6 claims §1.1.16 first`
- **Container PLAN.md `### §1.1.X invariant slot reservation`**: `**§1.1.16+** — Reserved for 5.6's potential invariants (concept-canonical-ID + shadow impl + algo registry); pinned at 5.6 SKETCH time.`

The two documents DISAGREE on §1.1.16 ownership. OWNERSHIP_CONTRACT.md was authored 2026-05-12 AFTER container PLAN.md was authored; per OWNERSHIP_CONTRACT.md authoring time, it supersedes container PLAN.md on this slot.

BUT: container PLAN.md still says "§1.1.16+ reserved for 5.6". A reader of container PLAN.md alone (without OWNERSHIP_CONTRACT.md) sees the old reservation.

OWNERSHIP_CONTRACT.md §2 explicitly notes "may shift if 5.6 claims §1.1.16 first" + "5.2 builds before 5.6 (per the parallelization plan), so 5.2's new consumer-gate slot pins first."

So the C4 build-time recheck procedure DOES handle this:

1. Builder at Phase 4 runs `grep -nE '^- \*\*§1\.1\.[0-9]+' SPEC.md`.
2. Verifies §1.1.16 is still available.
3. Pins §1.1.16 in SPEC.md.

At Phase 4 start, 5.6 SKETCH won't have landed (5.6 is blocked by 5.5, which is blocked by 5.4, which is blocked by 5.3, which is blocked by 5.2 per the sequential `blocked_by` chain). So the build-phase ordering is naturally enforced — 5.2 builds before 5.6 builds.

The Notes section C4 procedure plus A18's literal language ("If §1.1.16 has been claimed by a concurrent build, builder halts and routes to orch for slot reassignment") handles this.

Attempted to construct a collision scenario:

- **Scenario A:** Parallel SKETCH-phase: 5.2 and 5.6 SKETCH authors both write "§1.1.16" in their SKETCH simultaneously. But per OWNERSHIP_CONTRACT.md §2 row, 5.6 SKETCH author has NOT yet authored — 5.6's slot reservation is "pinned at 5.6 SKETCH time" (future). 5.2's slot is pinned now.
- **Scenario B:** A non-DROP_5 drop adds a §1.1.16 in parallel. The DROP_5 container PLAN.md doesn't enumerate non-DROP_5 drops, so the C4 grep at build time catches this.
- **Scenario C:** 5.6 SKETCH lands DURING 5.2 build phase. The blocked_by chain prevents this (5.6 blocked by 5.5 → 5.4 → 5.3 → 5.2).

All three scenarios handled. The "may shift" language in OWNERSHIP_CONTRACT.md is defensive forward-compatibility, not a current risk.

The only remaining nit is the DROP_5 container PLAN.md / OWNERSHIP_CONTRACT.md inconsistency on §1.1.16 ownership — but that's an OWNERSHIP_CONTRACT.md fix, not a PLAN.md 5.2 fix. PLAN.md 5.2 correctly inherits OWNERSHIP_CONTRACT.md as the canonical source.

No CONFIRMED counterexample on slot collision risk.

---

## EXHAUSTED attacks (attempted, no counterexample constructed)

### E1 — EXHAUSTED — Single-droplet trap (multi-droplet split catches localized failures)

**Attempted attack** (per prompt 5). The plan locks single-droplet. Construct the case where a multi-droplet split would actually catch failures the single droplet misses (e.g. each new §1.1.X invariant authored as its own droplet would localize build-QA failures).

**Exhaustion.** SKETCH §14.1 + §12 LOCK single-droplet on rationale: SPEC.md is one file, multi-droplet on one file serializes via `blocked_by` with no parallelism gain. Build-QA falsification covers each §3.1.3 sub-axis and each §1.1.X amendment section-by-section regardless of droplet count — the 26 sentinels (§13.1-§13.26) explicitly target individual SPEC sections / sub-axes / cross-refs.

Tried to construct: a builder error pattern that single-droplet misses but multi-droplet catches. Possibilities:

1. **Cross-amendment regression:** Builder writes §3.1.3 expansion correctly but accidentally breaks §1.1.7 heading. Single-droplet: all amendments in one diff. Multi-droplet: §3.1.3 in droplet 1, §1.1.7 in droplet 2. Single-droplet sentinel §13.18 catches the §1.1.7 heading break regardless of whether it's bundled. Multi-droplet doesn't add detection.
2. **Section-by-section build-QA locality:** With single droplet, build-QA runs §13.1-§13.26 against one diff. With multi-droplet, build-QA runs sentinels per droplet. If droplet 1 fails, droplet 2 can still build — earlier feedback. But the SKETCH §12 escape hatch ("R2 builder can split if build-QA finds the trade-off was wrong") covers this.
3. **Coordination overhead:** Multi-droplet on one file requires `blocked_by` chain. Each droplet serializes. Single-droplet is one builder pass. Coordination overhead is strictly higher in multi-droplet for one-file work.

No CONCRETE counterexample where multi-droplet's locality benefits exceed its coordination cost.

The DROP_5.1 plan-QA R1 also EXHAUSTED this attack (E1) on the same rationale. Same outcome for 5.2.

Cannot promote to CONFIRMED without observing a build-QA failure pattern that multi-droplet would localize and single-droplet would miss. None constructible from the current plan.

### E2 — EXHAUSTED — Default-value contradiction (algo_provenance_allowlist=(all) vs confidence_threshold=0.0)

**Attempted attack** (per prompt 6). Construct a SPEC insertion where one sub-axis's default contradicts another sub-axis's default (e.g. `algo_provenance_allowlist = (all)` vs `confidence_threshold = 0.0` — does "trust all" + "accept all confidence" double-state the same default in two places?).

**Exhaustion.** Walked through A5 + §11.4 + SKETCH §6.2:

- `algo_provenance_allowlist = (all)` filters by algorithm registry membership (Hylla's internal algo registry, format defined in 5.6).
- `confidence_threshold = 0.0` filters by edge confidence score (a float per-edge attribute).

These are DIFFERENT axes: one filters by which algorithm produced the edge (provenance registry); the other filters by how confident the algorithm reported it was. An edge produced by algo X with confidence 0.5 passes `allowlist=[X]` regardless of confidence; the same edge passes `confidence_threshold=0.0` regardless of algorithm.

Both defaults landing as "accept all" via different axes is not a double-stated default — it's two independent unrestricted-state declarations. The composition rule (A5: "all three filters compose (allowlist AND NOT denylist AND confidence ≥ threshold)") makes the orthogonality explicit.

A normalization argument would say "trust accepts all + threshold accepts all → trust is fully open by default" → a single boolean `trust_open=true` would suffice. But that loses the ability to set non-default values for one axis while leaving the other at default — a consumer that only filters by allowlist needs both axes.

No CONFIRMED contradiction. Two independent defaults that happen to both express "unrestricted" are not redundant.

### E3 — EXHAUSTED — `artifact_allow` empty-list semantic ambiguity

**Attempted attack** (per prompt 9). A7 covers `artifact_allow` list-form. Empty list = "all-allowed" per §11.1. But is empty list distinguishable from unset? Construct the case where a consumer sets `artifact_allow=[]` intending "no artifacts allowed" (deny-all) vs the SPEC interpretation (all-allowed).

**Exhaustion.** SKETCH §11.1 LOCKs "Empty allow-list = unrestricted" as the open-world default. Sketch-QA-r1 R1 REFUTED the alternative ("empty-means-empty-set") on backward-compat + open-world-default philosophy + cross-domain (firewall/RBAC/SQL-grant) convention grounds.

For `artifact_allow=[]` specifically: a consumer that wants "no artifacts allowed" can't achieve this by setting `artifact_allow=[]` because that means unrestricted. The consumer would need a separate mechanism (e.g. `artifact_deny=[*]` or a higher-tier "deny all artifacts" knob). 5.2 doesn't introduce such a mechanism.

Tried to construct a use case where the consumer genuinely wants deny-all artifacts. Couldn't:

- An agent that needs zero artifacts is structurally weird — it can't run any artifact-scoped query.
- The default `capability_tier.level = scoped-read` requires `artifact_ref` (or `artifact_allow`) to constrain queries; an empty allow-list per the OPEN-world default means "no constraint on which artifact" — which is the actual default for unset-allow.
- A "no artifacts" consumer would set `capability_tier.level = full` (or similar) — but that's tier-elevation, not artifact-restriction.

The §14.16 LOCK + A7 form is consistent with the open-world default. No concrete consumer use-case for "empty means empty-set" on `artifact_allow`.

Cannot promote to CONFIRMED. The open-world default is consistent across all four allow-list axes (`kinds_allow`, `language_allow`, `artifact_allow`, `algo_provenance_allowlist`). Pulling one axis off the doctrine would break symmetry without a use case driving it.

---

## Verdict

- **Status:** pass-with-mitigations
- **Rationale:** PLAN.md R1 absorbs SKETCH R2 cleanly across 19 acceptance bullets; all 26 SKETCH §13 sentinels wired to A-bullets; all 10 sketch-QA-r1 CONFIRMED findings traced through absorption. Five CONFIRMED counterexamples are downstream refinements: (C1, medium) A15 omits §5.1 + §5.3 prose-coordination — substantive gap a builder following the PLAN mechanically would replicate; (C2, low) A19 + A4 land workflow drop-IDs ("5.3's", "per 5.3") in SPEC artifact text, internally contradicting A14's §13.21 sentinel; (C3, NIT) Notes "Builder prose-source preference" over-constrains the C7 absorption's two-grep flexibility; (C4, NIT) A8 lacks the §1.1.7 falsification-clause literal-phrase sentinel that A9 has for §1.1.16; (C5, NIT) A16 `next/` cwd specification carries forward a SKETCH 5.1 assumption that may not match current project layout. None blocks Phase 4 build start.
- **NITs (fix-in-drop default):** 3 (C3, C4, C5)
- **Substantive findings (dev discussion):** 2 (C1, C2)

Recommended path: planner Phase 1 R2 absorbs all five mitigations. C1 + C2 deserve brief dev surfacing because they affect SPEC-artifact-text quality (operative-prose coordination + drop-ID-cleanliness) — but both fixes are one-bullet rewrites. C3/C4/C5 are mechanical polish.

---

## Unknowns

- **U1:** Whether the dev considers the §5.1 "Five orthogonal" + §5.3 "5 capability classes... §5.1 axes parameterize the §5.3 classes" prose updates a 5.2 obligation or deferable to 5.7+. C1 mitigation assumes 5.2 obligation; dev could defer. The §5.3 disambiguation warning ("Same number — different concept") becomes confusing if not updated.
- **U2:** Whether A4 + A19's instructed SPEC text "per 5.3" / "5.3's §1.2.4 amendment" should be rewritten to drop the drop-ID (C2 mitigation Option A: "forthcoming in a subsequent SPEC-revision drop") or kept as-is (planner overrides A14's §13.21 sentinel scope, OR §13.21 sentinel is intentionally narrowed to exclude legitimate workflow context). The DROP_5.1 C2 precedent says drop-IDs in SPEC are a category leak; dev confirmation routes the choice.

---

## Hylla Feedback

N/A — this review touched non-Go files only (PLAN.md, SKETCH.md, SKETCH-QA falsification markdown, OWNERSHIP_CONTRACT.md, DROP_5 PLAN.md, current SPEC.md, `.audit-allow.txt`, DROP_5.1 PLAN_QA_FALSIFICATION.md). Hylla is Go-only today; the review needed no Hylla MCP queries. No fallback misses to record.

---

## TL;DR

- **T1** Verdict: pass-with-mitigations. 5 CONFIRMED (C1 substantive medium / C2 substantive low / C3 NIT / C4 NIT / C5 NIT), 5 REFUTED (R1-R5), 3 EXHAUSTED (E1-E3).
- **T2** C1 is the load-bearing finding — A15's "N-axis residual sweep" only catches dash-form "5-axis" via §14.17 grep; SPEC §5.1 "Five orthogonal" + §5.3 "5 capability classes... §5.1 axes parameterize the §5.3 classes; do not conflate" prose-form survives unscrubbed. The §5.3 "Same number" warning becomes confusing post-N-axis.
- **T3** C2 — A4 + A19 land workflow drop-IDs ("per 5.3", "5.3's §1.2.4 amendment") in SPEC artifact text, internally contradicting A14's §13.21 sentinel. Repeat of DROP_5.1 C2 pattern; one-line rewrite.
- **T4** Single-droplet decomposition, fail-loud config-error coverage, no-v2 audit, sketch-QA-r1 absorption completeness, §1.1.16 slot collision risk all REFUTED via SKETCH R2 + OWNERSHIP_CONTRACT.md + container PLAN.md chain.
- **T5** Hylla Feedback: N/A — markdown-only review.
