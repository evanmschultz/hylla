# DROP_5.3 SKETCH QA — Proof — Round 1

**Verdict:** pass-with-notes

**Reviewer:** sketch-qa-proof subagent, opus
**Reviewed file:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/SKETCH.md`
**Date:** 2026-05-12

The SKETCH delivers a coherent SPEC-amendment proposal covering all six 5.3-scope rows from OWNERSHIP_CONTRACT §1 plus the `summary_policy.doc_files` rule definition. The 5.3/5.6 boundary on `algo_metadata` is held cleanly at the pointer-vs-entry-shape line (§4.2 + §14.3 + §15.3); the 5.3/5.7 boundary on cascade ORDER vs execution MODEL is held at an explicit boundary sentence (§5.2 last paragraph). All 9 locked decisions trace to cited design-notes Parts or OWNERSHIP_CONTRACT rows.

Two substantive findings warrant Phase-1-revision attention before planning starts: (F1) the `algo_metadata` field-name collision with design notes Part IX.4's edge-level `algo_metadata`, and (F2) the structural-placement awkwardness of adding a node-level field into SPEC §4.1 (currently labeled "Edge contract"). Neither blocks the SKETCH's core proposal — both are framing fixes — but landing them in SPEC.md as-is without reconciliation risks downstream confusion. Verdict is `pass-with-notes` because the design content is sound; only the naming + section-placement framing needs the dev's call.

---

## 1. Findings

### 1.1 Substantive findings — dev discussion

- **F1 [Axis: 5.3/5.6 boundary + design-notes-trace-completeness] [severity: high] [SUBSTANTIVE] The `algo_metadata` field-name in SKETCH §4.1 collides with design notes Part IX.4's edge-level `algo_metadata` field (different schema, different graph element).**
  - Evidence:
    - SKETCH §4.1 (lines 78-88) defines `algo_metadata` as a JSON object on every enriched NODE with fields `{algo_provenance, algo_version, review_due, last_reviewed_at, review_pass}`.
    - Design notes Part IX.4 (`POLYGLOT_GDD_DESIGN_NOTES.md:602-604`) defines `algo_metadata` as a JSON object on every EDGE with fields like `{"embedder_model": "starcoder-1.3b", "threshold": 0.78, "context_window": 512}` — algorithm-specific parameters, not provenance pointer.
    - SKETCH §14.3 acknowledges that nodes AND edges both carry algo-related fields but says only "Concept-edges also carry `algo_provenance` (on the EDGE)" — does not address the design-notes-level `algo_metadata` on edges and the resulting same-name-different-schema collision.
    - Container PLAN.md row 5.3 line 43 lists "§4.1 `algo_metadata` JSON field; name re-review version dimension" — design notes XII.3 line 798 cites both IV.6 AND IX.4 as sources. Part IV.6 (`POLYGLOT_GDD_DESIGN_NOTES.md:293-299`) does NOT mention `algo_metadata` by name; only IX.4 does, and IX.4's definition is the edge-level parameter bag, not a node-level provenance pointer.
  - Three valid resolutions for the dev to pick:
    1. **Rename the node field** (e.g. `enrichment_meta`, `node_provenance_meta`, `enrichment_state`) — keeps `algo_metadata` reserved for IX.4's edge-level meaning. Lowest collision risk.
    2. **Keep `algo_metadata` on the node + rename or absorb the IX.4 edge-level field** — requires 5.6's algo-registry SKETCH to commit to a different edge-level field name (e.g. `algo_params`) and explicitly note the shift from IX.4.
    3. **Same name, different graph element** — accept the overload; both nodes and edges have `algo_metadata` with different schemas. Cheapest in SKETCH text but expensive in future reader-confusion; requires explicit disambiguation language in SPEC §4.1 every time the field is mentioned ("the node's `algo_metadata` ..." vs "the edge's `algo_metadata` ...").
  - Fix hint: dev picks 1, 2, or 3 at sketch-QA discussion. Recommendation: option 1 (rename the node field). The pointer-and-review-state semantics on the node are a distinct concept from algorithm-parameters-on-an-edge; one name for two unrelated schemas is needless overload. If option 1 lands, planner Phase 1 updates SKETCH §4.1 + §14.3 + §15.3 + every cross-ref accordingly and the §13.4-§13.6 sentinels reflect the new name.

- **F2 [Axis: SPEC-section-placement-coherence] [severity: medium] [SUBSTANTIVE] Adding a node-level field to SPEC §4.1 ("Edge contract") is structurally awkward; the SKETCH doesn't address the section-placement framing.**
  - Evidence:
    - Current SPEC §4.1 is labeled "Edge contract" (`SPEC.md:348`) and enumerates 8 fields ALL of which are EDGE-level (`source_node_id`, `target_node_id`, `relation_kind`, `algo_provenance`, `confidence`, `metadata`, `provenance.*`, `version_start/end`).
    - SKETCH §4 proposes adding `algo_metadata` as a NODE-level field at SPEC §4.1. This puts a node-shape field into an edge-contract section.
    - The "concept / category nodes" section is §4.2 (`SPEC.md:362-371`), the natural home for node-shape additions. Design notes Part V.2 explicitly assigns `slug`, `aliases`, `external_refs` (concept-node shape) to §4.2 — that's where node-shape fields go.
    - Design notes XII.3 line 798 cites §4.1 as the amend-target, but this appears to be a citation drift: IX.4's text reads as an edge-field discussion ("Each edge persists three algo fields") that XII.3 mechanically grouped under §4.1 because §4.1 IS the edge-contract section.
  - Three valid resolutions:
    1. **Move the field to a new node-shape sub-section** (§4.1.1 or new §4.2.1 "Enriched-node metadata") — keeps §4.1 edge-only.
    2. **Rename §4.1** to "Edge contract + enriched-node provenance" and add a clearly-demarcated "Node fields" sub-block.
    3. **Add the field to §4.2 (Concept / category nodes)** — risks confusion because the field is on EVERY enriched node, not just concept nodes.
  - Fix hint: dev picks. Recommendation: option 1 with new §4.1.1 sub-section to keep node-level fields visually distinct from edge-level fields while staying in the §4.1 neighborhood XII.3 cited. This finding compounds F1: if F1 chooses to rename the field, the section-placement decision also gets cleaner ("Enrichment-meta field" in §4.1.1 reads naturally).

### 1.2 Non-blocking findings — sentinel issues

- **F3 [Axis: sentinel-regex-soundness] [severity: medium] [NIT] §13.10 sentinel's first alternative `5.3.{0,20}7` is structurally loose — it will match unintended literal-text patterns and may also trigger false positives on drop-IDs that §13.23 explicitly forbids.**
  - Evidence:
    - SKETCH §13.10 regex: `'5.3.{0,20}7|forthcoming.{0,30}§1\.1\.17|per.{0,20}§1\.1\.17|per.{0,20}§7'`
    - The first alternative `5.3.{0,20}7` is the literal string "5.3" followed by 0-20 of any character followed by "7". This matches "§5.3 → §7", but also matches "drop 5.3 sub-issue 7", "section 5.3.7", "5.3-and-7-coordinate", etc. — none of which are §-anchor cross-references.
    - It also accidentally matches strings that §13.23 forbids: `'^\+.*(DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/)'` — a literal `5.3` inside a drop-ID is exactly what §13.23 should fire on.
    - The other three alternatives (`forthcoming.{0,30}§1\.1\.17`, `per.{0,20}§1\.1\.17`, `per.{0,20}§7`) are tight and correctly target the forward-pointer formulations from §9.3.
  - Fix hint: drop the first alternative. Replace `5.3.{0,20}7|forthcoming...` with just `forthcoming.{0,30}§1\.1\.17|per.{0,20}§1\.1\.17|per.{0,20}§7|per.{0,20}forthcoming.{0,30}§7`. The latter three already cover every legitimate cross-ref form; the first adds noise without adding signal.

- **F4 [Axis: sentinel-coverage-completeness] [severity: low] [NIT] §13.10 fires only ≥2 matches "in §6.3 proximity" but the cross-ref discipline (SKETCH §10 table) names FIVE 5.3 operation paths needing anchors, not just §6.3.**
  - Evidence:
    - SKETCH §10 table (lines 310-319) enumerates 7 operation paths in 5.3 scope (§4.11 LLM dispatch, §6.3 cascade walking, §6.6+§4.X doc dispatch, §4.1 DB writes, §4.3 DB reads, §6.6 markdown adapter, §4.1 algo registry invocation), each requiring `§1.1.17` + `§7` anchors.
    - SKETCH §13.10 sentinel only asserts ≥2 matches in §6.3 proximity. If the builder forgets the §4.11 / §6.6 / §4.X / §4.1 anchors, §13.10 still passes (because §6.3 alone may carry ≥2 matches).
    - Sentinel does not distinguish §6.3-proximity from other-section-proximity, so "in §6.3 proximity" is itself unenforced.
  - Fix hint: split the §13.10 sentinel into per-§ sentinels — one each for §4.11, §6.3, §6.6, §4.X carrying ≥1 anchor each. Or relax the count to ≥4 total (one per major operation-path section) and drop the "in §6.3 proximity" qualifier. Builder + falsification both benefit from the structured per-§ enforcement.

- **F5 [Axis: sentinel-vs-proposal-text-match] [severity: low] [NIT] §13.9 regex `children.{0,30}never.{0,30}re-touch|NEVER re-touch.{0,30}children` requires a specific phrasing that the proposed SPEC text in §5.3 doesn't commit to.**
  - Evidence:
    - SKETCH §5.3 proposed SPEC text says "Children are NEVER re-touched: X's children are at Level K-1 and below, independent of X's content. Re-touching children would be a wasted LLM call." — the literal phrase "Children are NEVER re-touched" matches the second alternative pattern `NEVER re-touch.{0,30}children` only if the SPEC text uses inverted word-order ("NEVER re-touch ... children"), but the proposal puts "Children" before "NEVER re-touched", which would need pattern `children.{0,30}(are|never).{0,30}re-touch`.
    - The first alternative `children.{0,30}never.{0,30}re-touch` matches because "Children are NEVER re-touched" has "children" + "are NEVER" (within 30 chars) + "re-touched". This works, but the case-insensitivity of the match isn't explicit (`never` lowercase in pattern vs `NEVER` uppercase in proposed text — works under `grep -i` but NOT `grep -E` default).
  - Fix hint: add the `-i` flag to the sentinel invocation or use a case-insensitive pattern like `(?i)`. Or commit the proposed §5.3 text to a consistent case ("children are never re-touched" all lowercase, or guarantee `grep -iE`). Adjustment is one character (`-iE` instead of `-E`).

- **F6 [Axis: sentinel-vs-proposal-text-match] [severity: low] [NIT] §13.20 sentinel matches all four mode enum values `continuous|on-write|scheduled|disabled` but the four values appear independently in SPEC vocabulary, so the match count may exceed the ≥4 floor through unrelated paragraph text.**
  - Evidence:
    - The word "disabled" already appears multiple times in current SPEC.md (e.g. line 233: `capability_tier.summary_lane` enum includes `disabled`; line 237: `capability_tier.summary_policy.doc_files` enum includes `disabled`). "scheduled" is plausibly used in unrelated future SPEC text.
    - §13.20 floor `≥4` will pass even if only 1 enum value appears in §4.X (because the same word appears 3+ times elsewhere). Mode-coverage isn't actually enforced.
  - Fix hint: scope the grep to §4.X line range, or require each value appear at least once in the §4.X new-section block specifically. Stronger formulation: `awk '/^### §[0-9]+\.[0-9]+ — re-review cadence/,/^### §[0-9]+\.[0-9]+ —/' SPEC.md | grep -cE 'continuous|on-write|scheduled|disabled'` returns ≥4. This anchors the count to §4.X proximity.

### 1.3 Non-blocking findings — minor

- **F7 [Axis: open-questions-already-locked] [severity: low] [NIT] §16 Q3 ("does `doc_files=summary_all` override §1.2.4.4 tier-2 always-skip-summary?") is already answered by §8.3's locked composition rule — Q3 is redundant.**
  - Evidence:
    - SKETCH §8.3 (line 258) locks "Tier-2 always skip-summary (§1.2.4.4) overrides `doc_files=summary_all`: doc-side tier-2 nodes (Citation, Equation, Figure, Table, CodeBlock) skip LLM summary regardless."
    - SKETCH §16 Q3 (line 519) asks the same question and recommends the same answer ("NO — §1.2.4.4 is unconditional and takes precedence").
    - Q3 effectively asks for dev re-confirmation of an already-locked decision. This pattern (lock-then-also-ask) bloats §16's dev-discussion list without adding signal.
  - Fix hint: drop Q3 from §16. The lock in §8.3 is sufficient. If the dev wants to revisit, they can flip the lock; surfacing it as an open question pre-emptively just adds discussion overhead. Alternatively: leave Q3 in §16 but mark it as "LOCKED in §8.3; surfacing here only as dev-confirmation checkpoint, default ACCEPT" — makes the redundancy explicit.

- **F8 [Axis: design-notes-trace-attribution] [severity: low] [NIT] SKETCH §7.2's citation "Design notes Part XI.2 explicitly flags 'Re-review cadence sub-axis API — exact shape of consumer config' as an open question" — verified by direct Read; trace is clean.**
  - Evidence:
    - `POLYGLOT_GDD_DESIGN_NOTES.md:688` reads "Re-review cadence sub-axis API — exact shape of consumer config (`review_cadence={interval: "weekly", sample_rate: 0.1, ...}`)" — exact match.
    - SKETCH §7.2 reference to Part XI.2 (NOT Part IX.2 — note section difference) is correct: XI.2 lists this as the open-question entry; Part IX.2 carries the load-bearing-reasons-it-matters content.
    - The SKETCH §7.2 line that cites IX.2 ("Design notes Part IX.2 gives three load-bearing reasons the re-review cadence matters") also verifies cleanly — IX.2.1 / IX.2.2 / IX.2.3 (`POLYGLOT_GDD_DESIGN_NOTES.md:561-571`) cover per-domain customization + replaceable algorithms + trust-tier filtering exactly as SKETCH summarizes.
  - This finding is listed for trace-confirmation symmetry — both citations are clean. No fix needed.

---

## 2. Missing Evidence

- **2.1 [Axis: planner-handoff-completeness] [severity: low] [NIT] §16 Q4 ("§4.X top-level vs §4.3 sub-clause") commits to "new §4.X per OWNERSHIP_CONTRACT.md §1's row assignment" but OWNERSHIP_CONTRACT.md §1 row "Re-review cadence (§4.X new)" doesn't strictly mandate top-level — only "(§4.X new)" — which could be a sub-clause.**
  - Evidence:
    - OWNERSHIP_CONTRACT.md §1 line 40: `Re-review cadence (§4.X new) | 5.3 | 5.2 (keypath registered with shape-deferred note in §3.1.3 review_cadence)` — the "(§4.X new)" naming is intentionally vague; doesn't force top-level vs nested.
    - SKETCH §7.5 says new §4.X lands "immediately after §4.3 (algorithm registry)" — that's a top-level positional claim, but doesn't explicitly justify "top-level" over "§4.3.5 sub-clause" beyond the cross-reference convenience claim.
    - SKETCH §16 Q4 surfaces both options for dev — appropriate. But the SKETCH §7.5 commitment to top-level §4.X reads like a foregone conclusion, and §14 has no §14.X locking it.
  - Fix hint: either add §14.X "LOCKED: re-review cadence lands as new top-level §4.X, not §4.3 sub-clause; rationale: §3.1.3 keypath cross-ref reads cleaner against a top-level section" — making the call locked alongside Q4 in §16 as a re-confirm — OR keep Q4 fully open and don't pre-commit in §7.5. As authored, §7.5 reads as a soft lock that §14 doesn't formalize.

- **2.2 [Axis: cross-ref-completeness] [severity: low] [NIT] SKETCH §7.4 mode `continuous` says "Anchors to §1.1.17 / §7 for scheduling; see §9" but §9.3's table doesn't enumerate the cadence-mode `continuous` operation path as a distinct row.**
  - Evidence:
    - SKETCH §9.3 table (lines 282-289) lists 5 operation paths: LLM concept-extraction dispatch / cascade walking / doc-corpus dispatch / re-review enrichment dispatch / DB reads-writes. "Re-review enrichment dispatch" (one row) covers all four cadence modes implicitly.
    - SKETCH §7.4 `continuous` calls out scheduling-anchor explicitly. The other three modes (`on-write`, `scheduled`, `disabled`) don't make the anchor call out per-mode.
    - This is mildly asymmetric — `continuous` is the only mode that "runs whenever capacity exists", so it's the most execution-model-relevant; the call-out is correct content, just inconsistent style.
  - Fix hint: either add per-mode anchor call-outs in §7.4 (for `on-write`, `scheduled`, `disabled` — though `disabled` has no dispatch path so it's a no-op anchor) for stylistic symmetry, OR drop the `continuous`-only anchor and rely on the §9.3 row "Re-review enrichment dispatch" + §7.5 placement note to carry the cross-ref. Either reads cleaner than the current asymmetric call-out.

---

## 3. Coverage matrix — scope item → SKETCH section

Each 5.3-scope item from container PLAN.md row 5.3 + OWNERSHIP_CONTRACT.md §1 was checked for SKETCH coverage:

| Scope item (OWNERSHIP_CONTRACT.md §1 row + container PLAN.md row) | SKETCH section | Coverage |
|---|---|---|
| Concept extraction LLM-driven (§4.11 reframe) | §3 (SPEC §4.11 reframe — §3.1 / §3.2 / §3.3 / §3.4) | ✓ Full |
| Bottom-up topological cascade ORDER (§6.3) | §5 (SPEC §6.3 amend — §5.1 / §5.2 / §5.3 / §5.4 / §5.5) | ✓ Full |
| `algo_metadata` JSON field on nodes (§4.1) | §4 (SPEC §4.1 amend — §4.1 / §4.2 / §4.3 / §4.4 / §4.5) | ✓ Full (F1 + F2 naming/placement notes) |
| Code-project docs as named scopes (§6.6 doc-format extension) | §6 (SPEC §6.6 amend — §6.1 / §6.2 / §6.3 / §6.4 / §6.5) | ✓ Full |
| Re-review cadence (§4.X new) | §7 (NEW §4.X — §7.1 / §7.2 / §7.3 / §7.4 / §7.5) | ✓ Full |
| Summary-policy rule §1.2.4.5 (`doc_files`) | §8 (NEW §1.2.4.5 — §8.1 / §8.2 / §8.3 / §8.4) | ✓ Full |
| Cross-ref discipline for operation paths (OWNERSHIP_CONTRACT §6) | §9 (cross-sub-drop fences §9.1-§9.6) + §10 (operation-path enumeration) | ✓ Full |
| §1.1.X invariant slot check (C4 rule) | §11 (no new slot; verifies LANDED §1.1.11-§1.1.13, §1.1.16; reserved §1.1.14/15/17/18+) | ✓ Full |
| Droplet sizing | §12 (single droplet 5.3.1 with exception trigger) | ✓ Full |
| Acceptance sentinels | §13 (27 sentinels mapped to SPEC §-anchors; no drop-IDs per C1) | ✓ Full (F3/F4/F5/F6 sentinel-quality notes) |
| Locked decisions | §14 (10 §14.X locks) | ✓ Full |
| Deferred items | §15 (8 §15.X deferrals to 5.5/5.6/5.7/DROP_5b/DROP_30+) | ✓ Full |
| Open questions for dev | §16 (5 Q's; F7 Q3 redundancy note) | ✓ Full |

**Coverage verdict**: every 5.3-scope item from OWNERSHIP_CONTRACT §1 + container PLAN.md row 5.3 lands somewhere in SKETCH §3-§16. No scope item missing.

---

## 4. Cross-ref discipline application (5.3 operation paths → §1.1.17 / §7)

Each 5.3 operation path identified in SKETCH §10 was cross-checked against OWNERSHIP_CONTRACT.md §6:

| Operation path | OWNERSHIP_CONTRACT.md §6 row | SKETCH §10 entry | Anchor required | DROP_5b absorbs? |
|---|---|---|---|---|
| LLM dispatch (concept extraction) | "LLM dispatch (concept extraction, summarization, embedding, decision-maker invocation)" | §4.11 concept extraction (row 1) | YES (§1.1.17 + §7) | YES |
| Cascade walking | "Cascade walking (bottom-up or top-down traversal of the dependency graph)" | §6.3 cascade walk (row 2) | YES | YES |
| Doc / paper enrichment dispatch | "Doc / paper / non-code enrichment dispatch" | §6.6 + §4.X dispatch (row 3) | YES | YES |
| DGraph writes (algo_metadata, re-review) | "Writes to DGraph or any storage backend" | §4.1 writes (row 4) | YES | YES |
| DGraph reads (re-review query) | "Reads from DGraph or any storage backend" | §4.3 reads (row 5) | YES | YES |
| Structural parsing (tree-sitter for markdown adapter) | "Structural parsing (tree-sitter invocation, AST walking, per-file or per-package parser invocation)" | §6.6 markdown adapter (row 6) | YES | YES |
| Algorithm registry invocation | "Algorithm registry invocation" | §4.1 algo registry pointer (row 7) | YES | YES |

**Cross-ref discipline verdict**: every 5.3 operation path is enumerated in OWNERSHIP_CONTRACT §6 and mapped in SKETCH §10. The 5.3 exempt-from-enforcement window is correctly documented (DROP_5b absorbs retroactively per OWNERSHIP_CONTRACT.md §6 lines 116-117). Builder writes "per forthcoming §1.1.17 and §7" formulation; DROP_5b mechanically finalizes.

**Per OWNERSHIP_CONTRACT §6 line 115**: "Sub-drops 5.1 / 5.2 / 5.3 are exempt at their own SKETCH/build time (5.7 hasn't landed yet)." This SKETCH correctly inherits the exempt window without requiring §1.1.17/§7 text to exist in SPEC at 5.3 build time.

---

## 5. 5.3/5.7 boundary discipline — execution-model leak check

Every SKETCH §3-§10 sentence was inspected for inadvertent definitions of concurrent execution (vs cross-references to forthcoming §1.1.17/§7):

| SKETCH location | Content | Boundary status |
|---|---|---|
| §2.1 boundary fence | Explicit "No concurrent execution model — owned by 5.7 (§1.1.17 + §7)" | OK |
| §3.2 LLM-driven flow (steps 1-6) | Describes WHAT happens (LLM emits edges, Hylla persists with provenance), not HOW (scheduler, pool, dispatch) | OK |
| §3.4 cross-ref requirement | Names operation paths anchoring to §1.1.17/§7 | OK |
| §4.3 re-review version dimension | "Hylla can run `WHERE algo_metadata.review_due = true`" — describes query semantics, not execution | OK |
| §5.2 ORDER definition + boundary sentence | Explicit "the ORDER is the dep-constraint graph. The EXECUTION MODEL — how many nodes are dispatched concurrently, goroutine pool sizing, ready-queue semantics ... — is defined in forthcoming §1.1.17 and §7. The ORDER section does not define execution; it defines the constraint that execution must respect." | OK — explicit, load-bearing boundary statement |
| §5.3 merge-cascade walks ancestors only | "Cost bound: O(depth × LLM-call-cost) per changed node" — cost analysis, not execution model | OK |
| §5.4 AST IS the decision | Disclaims DM-LLM owned by 5.7 §7.3 | OK |
| §6.4 doc dispatch scope boundary | "5.3 names the SCOPE; 5.7 anchors the DISPATCH semantics" | OK |
| §7.4 `continuous` mode | "Effectively: re-review is a background pass that runs whenever capacity exists and `review_due=true` nodes are in the queue. Anchors to §1.1.17 / §7 for scheduling; see §9" | OK — behavioral semantic + anchor; not a scheduler definition |
| §7.4 `on-write` mode | "the merge-cascade (§6.3) triggers re-review only on nodes whose source content changed. Re-review is folded into the merge walk." | OK — behavioral semantic (when re-review triggers), not execution-model definition |
| §7.4 `scheduled` mode | "a periodic sweep samples `sample_rate` fraction" | OK — sampling semantic, not concurrency semantic |
| §7.4 `disabled` mode | "no automatic enrichment re-run occurs" | OK — behavioral semantic |

**Boundary verdict**: no execution-model leaks detected. The 5.3/5.7 boundary holds at SKETCH §5.2's explicit boundary sentence, which is the load-bearing piece of text protecting the partition. §7.4 mode descriptions stay on the behavioral side of the line (when re-review happens, not how many goroutines dispatch it).

---

## 6. 5.3/5.6 boundary discipline — algorithm-registry-entry leak check

SKETCH §4.2 + §14.3 + §15.3 form a three-point fence on the `algo_metadata` 5.3/5.6 boundary:

- **§4.2** (lines 90-92): "The registry ENTRY the `algo_provenance` field points to — its shape, version lifecycle, deprecation flag, replay contract, the three concrete `relation_kind` algorithm examples — is 5.6's scope. The POINTER field (what lives on the node) is opaque toward the registry; it carries only the string key needed to look up the entry. 5.3 does not constrain how the registry stores or organizes entries."
- **§14.3** (line 456): locks the placement as on-the-node not on-the-edge; explicitly disambiguates from edge-level `algo_provenance`.
- **§15.3**: defers algorithm registry entry shape to 5.6 §4.3.

**Boundary verdict**: 5.3 stays on the pointer-field side (what's on the node); 5.6 owns the entry shape (what the pointer addresses). The boundary is held cleanly EXCEPT for the F1 naming-collision finding above — 5.3 uses the name `algo_metadata` which design notes IX.4 also uses for an unrelated edge-level concept. F1 is about naming, not boundary definition; the conceptual boundary (pointer vs entry) is clean.

---

## 7. §14 locked decisions — design-notes-trace verification

Each §14.X lock was cross-checked against the cited source:

| Lock | Cited source | Verification | Status |
|---|---|---|---|
| §14.1 Single droplet | DROP_5.1 §14.1 + DROP_5.2 §12 precedent + markdown-only argument | Reasonable per drop scope; matches 5.1/5.2 pattern. | OK |
| §14.2 `review_cadence` default `mode: disabled` | "primitives-not-policy" + opt-out for cost surprise | Aligns with SPEC §1.1.4 (primitives-not-policy) and design notes Part IX.2.3 trust-tier intent. | OK |
| §14.3 `algo_metadata` on node not edge | (no design-notes cite) | F1 finding: collides with IX.4's edge-level `algo_metadata`. Lock-content is internally consistent but naming overload is a substantive issue. | F1 SUBSTANTIVE |
| §14.4 Merge-cascade children-never-re-touched is HARD | Design notes Part IV.3 | `POLYGLOT_GDD_DESIGN_NOTES.md:267-274` confirms "Children NEVER re-touched". Two orthogonal triggers (content-changed + parent-changed) correctly captured. | OK |
| §14.5 Code-project docs use markdown adapter AST | Design notes Part VI.2 + 5.1's §6.6 doc-format table | Confirmed via current SPEC.md §6.6 doc-format table (`SPEC.md:719-723`) + Part VI.2 research-spike framing. DM-LLM defer-to-5.7 §7.3 matches OWNERSHIP_CONTRACT.md §1 row 33. | OK |
| §14.6 `algo_scope` entry format defers to 5.6 | Same-format-as-5.2's `algo_provenance_allowlist`; per §4.3 (forthcoming 5.6 §4.3) | Matches 5.2's `trust.algo_provenance_allowlist` format-deferral pattern (SPEC.md:241-242 `entry format defined in a forthcoming algo-registry SPEC-revision drop`). Clean cross-ref. | OK |
| §14.7 `summary_policy.doc_files` composes with `per_kind` | Design notes Part I.2 + IV.4b | Part IV.4b (`POLYGLOT_GDD_DESIGN_NOTES.md:282-287`) confirms hybrid default + per-kind override composability; Part I.2 confirms §1.2.4 rules compose. VETO-and-GRANT semantics consistent. | OK |
| §14.8 Concept-edges from doc nodes use same canonical-ID | Design notes Part V (concept canonical-ID hybrid) | Part V.1.4 (`POLYGLOT_GDD_DESIGN_NOTES.md:338-340`) confirms "The Hylla slug (`concept_id`) is THE JOIN KEY" — applies cross-corpus. Match. | OK |
| §14.9 No §1.1.X slot for cascade ORDER | OWNERSHIP_CONTRACT.md §2 row §1.1.17 reserves the falsifiable invariant for 5.7 | Matches OWNERSHIP_CONTRACT.md §2 line 66 (§1.1.17 reserved for 5.7's concurrent-by-construction falsifiability clauses). | OK |
| §14.10 No Go code in 5.3 | (no design-notes cite; drop-scope constraint) | Consistent with §1 "markdown-only" framing and DROP_5 container PLAN.md line 17. | OK |

**§14 verdict**: 9 of 10 locks trace cleanly to cited sources. §14.3 is internally consistent but F1 (naming collision with IX.4 edge-level `algo_metadata`) is the substantive concern.

---

## 8. C1 / C2 cross-ref + no-drop-IDs audit

- **C1 (no workflow drop-IDs in SPEC additions)**: SKETCH §13.23 sentinel `git diff HEAD SPEC.md | grep -E '^\+.*(DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/)'` returns zero. SKETCH §3-§10 SPEC-text proposals were inspected; no drop-ID strings appear in the proposed §-anchor text. OK.
- **C2 (sentinels use SPEC §-anchors only)**: All 27 §13.X sentinels use SPEC §-anchors (`§4.11`, `§4.1`, `§6.3`, `§6.6`, `§1.2.4.5`, `§4.X`, `§1.1.X`, `§3.1.3`). No sentinel references workflow drop-IDs. OK.
- **No-v2 audit**: SKETCH text reviewed for "v2", "version 2", "next-gen", "Hylla 2", "successor", "Mark II", "revision 2" — zero matches. OK.

---

## 9. Hylla Feedback

N/A — this review touched non-Go files only (SKETCH markdown, design-notes markdown, SPEC markdown, OWNERSHIP_CONTRACT markdown, container + sub-drop PLAN.md). Hylla is Go-only today.

---

## 10. Summary

**Verdict: pass-with-notes.** The SKETCH covers all six 5.3-scope items, holds the 5.3/5.7 boundary on cascade-ORDER-vs-execution-MODEL via an explicit boundary sentence in §5.2, holds the 5.3/5.6 boundary on `algo_metadata` pointer-vs-entry-shape via §4.2 + §14.3 + §15.3, locks 9 of 10 §14 decisions cleanly to cited sources, and lands 27 mechanical sentinels.

**Two SUBSTANTIVE findings warrant dev discussion** before planner Phase 1:

- **F1** — `algo_metadata` name collision with design notes Part IX.4's edge-level field. Three resolutions; recommendation is to rename the 5.3 node-level field to avoid the overload.
- **F2** — SPEC §4.1 is currently "Edge contract"; adding a node-level field is structurally awkward. Three resolutions; recommendation is to add §4.1.1 sub-section for enriched-node provenance metadata.

**Six NIT findings** (F3-F8 + 2.1, 2.2) target sentinel quality (F3 loose regex, F4 coverage gap, F5 case-sensitivity, F6 unscoped count, F7 redundant Q3, F8 trace symmetry note, 2.1 §4.X-placement framing, 2.2 cross-ref asymmetry). All fixable in planner Phase 1 with mechanical revision.

**No blocking findings.** F1 + F2 are reframing concerns, not structural redesigns. The SKETCH's core design content (LLM-driven concept-extraction flow, bottom-up cascade ORDER, merge-cascade-walks-ancestors-only, code-project doc scopes, re-review cadence shape, `summary_policy.doc_files` rule) is sound and faithful to design notes Part IV / IX.2 / IX.4.

---

## Verdict

- **Status:** pass-with-notes
- **Rationale:** Coverage complete; boundaries (5.3/5.6, 5.3/5.7) held; locks well-traced. Two substantive framing issues (F1 naming collision, F2 section placement) need dev sign-off; six sentinel-quality NITs absorbable in Phase 1.
- **NITs (fix-in-drop default):** 8 (F3, F4, F5, F6, F7, F8, 2.1, 2.2)
- **Substantive findings (dev discussion):** 2 (F1, F2)

---

## TL;DR

- **T1** F1 (algo_metadata name collides with design-notes IX.4 edge-level field — substantive, dev call: rename node field vs accept overload), F2 (SPEC §4.1 is Edge contract; node-level field placement awkward — substantive, dev call: new §4.1.1 sub-section vs rename §4.1), F3-F8 + 2.1, 2.2 NITs (loose sentinel regex, sentinel coverage gap, case-sensitivity, unscoped count, redundant Q3, trace symmetry, Q4 §4.X-placement framing, cross-ref asymmetry).
- **T2** No missing-evidence findings rising above NIT severity. §16 Q4 §4.X-placement framing and §7.4 cross-ref asymmetry are low-severity polish.
- **T3** Coverage matrix — every 5.3-scope item from OWNERSHIP_CONTRACT.md §1 + container PLAN.md row 5.3 lands in SKETCH §3-§16; no scope item missing.
- **T4** Cross-ref discipline — all 7 5.3 operation paths enumerated in SKETCH §10 map cleanly to OWNERSHIP_CONTRACT.md §6 rows; DROP_5b retroactive absorption discipline correctly captured.
- **T5** 5.3/5.7 boundary held at §5.2's explicit boundary sentence; no execution-model leaks in §7.4 cadence-mode descriptions.
- **T6** 5.3/5.6 boundary held at §4.2 + §14.3 + §15.3 three-point fence on pointer-vs-entry-shape — except for the F1 naming overload note.
- **T7** 9 of 10 §14 locks trace cleanly to design notes Part IV / V / VI / IX. §14.3 internally consistent but F1 naming overload is the substantive concern.
- **T8** C1 (no drop-IDs in SPEC additions) + C2 (sentinels SPEC-§-anchor only) + no-v2 all pass mechanically.
- **T9** Hylla Feedback: N/A — markdown-only review.
- **T10** Verdict pass-with-notes; F1 + F2 dev-discussion items; F3-F8 + 2.1, 2.2 mechanical Phase-1 fixes; no blocking redesign required.
