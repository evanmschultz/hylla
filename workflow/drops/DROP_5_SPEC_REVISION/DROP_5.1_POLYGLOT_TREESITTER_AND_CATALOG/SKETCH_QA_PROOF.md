# DROP_5.1 SKETCH QA — Proof — Round 1

**Verdict:** pass-with-notes

**Reviewer:** sketch-qa-proof subagent, opus
**Reviewed file:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.1_POLYGLOT_TREESITTER_AND_CATALOG/SKETCH.md`
**Date:** 2026-05-12

The SKETCH lands a coherent SPEC-amendment proposal; nine of ten §14 locked decisions trace cleanly to the cited design-notes Parts. One scope-leak (SQLite invariant belongs in 5.5 per the container plan, not 5.1) is the only blocking finding. Several sentinel-vs-proposal-text mismatches and a buggy git-diff regex are non-blocking but should land in planner Phase 1 cleanup. Verdict is `pass-with-notes` rather than `fail` because the scope-leak is a single SPEC clause excision, not a structural redesign.

---

## 1. Findings

### 1.1 Blocking findings

- **F1 [Axis: cross-sub-drop-scope-partition] [severity: high] §11's second §1.1.X invariant bundles "SQLite explicitly NOT used" with the LSP-distribution / GO-BINARY-single-static clauses, but the SQLite-NOT-used assertion belongs to 5.5's scope per the DROP_5 container plan.**
  - Evidence: `DROP_5_SPEC_REVISION/PLAN.md:59` (sub-drop 5.5 scope row) names "NEW §1.1.X invariant (config git-trackable; canonical source TOML; DGraph mirror read-only-queryable; SQLite explicitly NOT used)" as 5.5 scope. The design-notes provenance for the SQLite-NOT-used assertion is Part XIV.3 (`POLYGLOT_GDD_DESIGN_NOTES.md:857` "SQLite explicitly rejected") and Part XIV.9 (`POLYGLOT_GDD_DESIGN_NOTES.md:947` "SQLite is explicitly NOT used for config") — both inside Part XIV (5.5's source-of-truth per DROP_5 container PLAN row 5.5 line 59 "Source: ... Part XIV"). Parts I/II/III (5.1's source-of-truth) contain no SQLite mention — Parts I-III lines 12-235 cover granularity model, doc-tier nodes, LSP shipping; SQLite never appears.
  - The SKETCH itself acknowledges this partition: §14.6 cites the second §1.1.X invariant as "Per design notes Part III.3", but Part III.3 (`POLYGLOT_GDD_DESIGN_NOTES.md:186-235`) names only LSP-distribution-bundling + single-static-binary tenets — NO SQLite.
  - Cross-check: SKETCH §2.11 says "5.5 owns config cascade (Part XIV)" — admitting Part XIV is out-of-scope for 5.1 — but §11 then drops a Part-XIV-derived assertion into a 5.1 invariant anyway.
  - Fix hint: split §11's second invariant into two halves. Keep the LSP-distribution-bundled / GO-BINARY-single-static half in 5.1 (Part III.3 trace is clean). Move the SQLite-NOT-used half to 5.5 (where Part XIV.3 + XIV.9 are the source). Update §13.8 sentinel to drop the SQLite check (or move it to 5.5's sentinel set). Update §14.6 to remove the SQLite clause. This is the minimum-surgery fix — the LSP-bundling clause stays a clean Part-III.3-traced single invariant in 5.1.

### 1.2 Non-blocking findings — sentinel mismatches

- **F2 [Axis: sentinel-vs-proposal-text-match] [severity: medium] §13.9 sentinel regex `parent.*content.*INCLUDES` does not match the proposed §3 prose.**
  - Evidence: SKETCH §3 line 49 says "the child's text **also remains in the parent's content field**" — no instance of the literal token "INCLUDES". §14.3 (line 170) uses "parent content INCLUDES child text" in lock prose. The §13.9 sentinel checks SPEC.md (which will receive §3's prose, not §14.3's lock prose), so the regex will not fire on the SPEC delta.
  - Fix hint: either (a) reshape §3's proposed SPEC clause to include the literal word "INCLUDES" (e.g. "parent content INCLUDES the text of each child node"), or (b) rewrite §13.9's regex to match §3's actual phrasing (e.g. `'parent.*content.*also remains'` or `'parent.*content field'`). Option (a) is more durable because the locking word becomes part of the SPEC text and survives later edits.

- **F3 [Axis: sentinel-vs-proposal-text-match] [severity: medium] §13.3 sentinel regex requires the literal `'ta-inspired NOT ta-using'` token, but §8's proposed §6.9 clause text does not commit to that phrasing.**
  - Evidence: SKETCH §8 lines 99-106 outline §6.9 contents — "ta-inspired hierarchical-ID pattern", "NEVER USE ta DIRECTLY discipline recorded inline (cross-reference to §6.6)". Design-notes Part VI.3 title (line 380) is literally "Hierarchical-ID generation — ta-inspired, NOT ta-using", but §8's proposed §6.9 body doesn't include that title-token verbatim.
  - Fix hint: have §8 explicitly require the §6.9 section header or first body sentence to include the phrase "ta-inspired NOT ta-using" so the §13.3 sentinel has a stable target. Cheap to fix at planner Phase 1.

- **F4 [Axis: sentinel-buggy-regex] [severity: medium] §13.13 sentinel regex `^- ## ` will never match a removed heading line in `git diff` output.**
  - Evidence: git's default unified diff format prefixes removed lines with a single `-` character immediately followed by the line content — no separating space. A line that was `## Foo` becomes `-## Foo` in the diff (dash-pound-pound-space-Foo). The regex `^- ## ` requires `dash-space-pound-pound-space` (a literal space between the `-` and the `##`). It will not match `-## Foo`. The sentinel will pass trivially regardless of what headings the diff removes.
  - Cross-check: SKETCH §3 says SPEC §6.2 is "Replaced" — that implies sub-headings or list items inside the existing §6.2 block will be removed. The sentinel as written gives a false-green on any such removal.
  - Fix hint: use `^-## ` (dash directly followed by pounds — matches a removed `## ` line) or `^-### ` for sub-headings; better still, list out the §6.2 / §6.5 / §6.6 / §1.2.4 / §1.1 entries that MUST survive by name and assert their presence post-amendment rather than relying on diff-line shape.

### 1.3 Non-blocking findings — minor

- **F5 [Axis: planner-deferred-ambiguity] [severity: low] §11 says "Exact §1.1.X numbers (11, 12) chosen by planner during Phase 1" but the current SPEC.md has §1.1.1-§1.1.10 already populated (`SPEC.md:17-26`), so the literal next-available numbers ARE 11 and 12.**
  - Evidence: `SPEC.md:17-26` shows §1.1.1 through §1.1.10 in order. Whether 5.4's "Hylla never runs tests" invariant + 5.5's "config TOML-canonical / SQLite-NOT-used" invariant will land BEFORE 5.1 closes depends on sub-drop sequencing; per DROP_5 container PLAN.md the sub-drops are sequential (5.1 → 5.2 → 5.3 → 5.4 → 5.5 → 5.6 per `_BLOCKERS.toml` chain per DROP_5 PLAN line 92). So at the moment 5.1's SPEC delta lands, only §1.1.1-§1.1.10 exist — §11 and §12 are correctly the next-available numbers FOR 5.1.
  - The §14.11 DEFERRED-TO-PLANNER framing is mildly over-cautious; the answer is determined by SPEC.md's current state AND 5.1's sequencing position (first sub-drop, no prior new invariants). Planner can lock §1.1.11 + §1.1.12 immediately in Phase 1 with no genuine ambiguity.
  - Fix hint: tighten §14.11 to "LOCKED to §1.1.11 and §1.1.12 unless current SPEC.md state on the planner-run date proves stale (re-verify via grep at Phase 1 start)". Or accept the deferral as a planner-trivial step and leave §14.11 alone — both are acceptable. Mark as `low` because no semantic change is needed.

- **F6 [Axis: source-trace-attribution] [severity: low] §14.6's "Per hylla-project.md:122" citation is mildly imprecise about content but correct on the file:line target.**
  - Evidence: `hylla-planning/hylla-project.md:122` reads "hylla binary (Go, single static binary, no CGO)" — verified by direct Read. The SKETCH cites this as the "Go binary tenet"; the literal text says "single static binary, no CGO". This is a correct trace.
  - The §14.6 phrasing "the Go binary tenet from hylla-project.md:122 holds" is accurate. No fix needed.
  - This finding is listed for documentation symmetry — confirming the trace was verified, not flagging anything broken.

---

## 2. Missing Evidence

- **2.1 [Axis: design-notes-trace-completeness] [severity: low] §14 has no locked decision corresponding to §10's tier-2-always-skip-summary rule (design-notes Part I.2.3).**
  - Evidence: SKETCH §10 last bullet ("**Tier-2 always skip-summary** regardless of token count. Concept-tag inheritance from parent tier-1 node.") proposes new SPEC text. §14 (10 numbered locks + §14.11/12) names §14.4 for in-code-prose skip (Part I.2.2) and §14.2 for the 3-tier persistence boundary (Part I.1) but no lock for tier-2's summary-skip rule (Part I.2.3 at `POLYGLOT_GDD_DESIGN_NOTES.md:56-58`).
  - Part I.2.3 is small but distinct from I.1's persistence boundary and I.2.2's in-code-prose skip. Worth a §14.X lock for symmetry.
  - Fix hint: add §14.X "Tier-2 always skip-LLM-summary — LOCKED. Per design notes Part I.2.3. Concept-tag inheritance from parent tier-1 node; no per-tier-2-node LLM cost." Two sentences.

- **2.2 [Axis: planner-handoff-completeness] [severity: low] §16 acceptance bullet #4 says "planner can produce a `PLAN.md` Planner section that fills droplet 5.1.1 with no ambiguity" but the SKETCH does not state where the §1.1.X numbering re-verification fits in planner Phase 1.**
  - Evidence: §14.11 defers §1.1.X numbering to planner; §11 says "(11, 12) chosen by planner". §16 doesn't reference this deferral. A planner reading just §16 might miss the obligation.
  - Fix hint: add a §16 bullet (or amend §16 bullet 4) noting "planner re-verifies §1.1.X next-available numbers at Phase 1 start via grep on current SPEC.md". One line.

---

## 3. Per-§14 Decision Trace Verification

Each §14 locked decision was cross-checked against the cited design-notes Part. Results:

| Lock | Citation | Verification | Status |
|---|---|---|---|
| §14.1 Single droplet | (no design-notes cite needed; markdown-only argument) | Reasonable per drop scope; one file under change. | OK |
| §14.2 3-tier persistence boundary | Part I.1 | `POLYGLOT_GDD_DESIGN_NOTES.md:14-20` confirms tier 1 + tier 2 persist; tier 3 lives inside parent. Match. | OK |
| §14.3 Content-duplication invariant | Part I.1.4 | `POLYGLOT_GDD_DESIGN_NOTES.md:22-37` confirms parent contains child text + loop-in-function analogy. Match. | OK (sentinel-text-match issue in F2) |
| §14.4 In-code-prose default skip-summary | Part I.2.2 | `POLYGLOT_GDD_DESIGN_NOTES.md:48-54` confirms `DocstringBlock` + `CommentBlock` + `LicenseHeader` + Pydoc/Rustdoc/Javadoc skip by default; concept-tag + embedding still run. Match. | OK |
| §14.5 LSP-required-from-day-one | Part III.2 | `POLYGLOT_GDD_DESIGN_NOTES.md:176-184` confirms LSP required from first language adapter; cross-file refs + cross-package dep edges + import-target resolution require LSP. Match. | OK |
| §14.6 Hylla-distribution-bundles-LSPs + Go-binary-single-static + SQLite-NOT-used | Part III.3 + hylla-project.md:122 | LSP-bundling + single-static: `POLYGLOT_GDD_DESIGN_NOTES.md:186-205` confirms (Tier A/B/C tables + "Hylla GO BINARY stays single + static per hylla-project.md:122"). `hylla-planning/hylla-project.md:122` literally reads "hylla binary (Go, single static binary, no CGO)" — confirmed. **SQLite half is NOT traced to Part III.3** — traces to Part XIV.3 + XIV.9 → 5.5 scope. | **F1 blocking** |
| §14.7 Never-use-ta-directly | Part VI.5 | `POLYGLOT_GDD_DESIGN_NOTES.md:416-418` confirms ta one-way design study; no import/dependency/call. Match. | OK |
| §14.8 12 MVP + 8 post-MVP language set | Part III.1 | `POLYGLOT_GDD_DESIGN_NOTES.md:168-170` confirms: MVP (Go, TypeScript, JavaScript, Python, Rust, Java, C, C++, C#, Swift, Kotlin, Ruby) — exactly 12; post-MVP (PHP, Scala, Elixir, Bash, Lua, Dart, Zig, Haskell) — exactly 8. SKETCH §5 enumerates the same lists in the same order. Match. | OK |
| §14.9 Doc-adapter implementation strategy deferred to research-spike | Part VI.2 | `POLYGLOT_GDD_DESIGN_NOTES.md:369-378` confirms research-spike recommendation + named alternatives (tree-sitter-markdown, langchain-go, goldmark, ta-as-inspiration). Match. | OK |
| §14.10 Tokenizer choice deferred | Part VI.4 (implied; not cited) | `POLYGLOT_GDD_DESIGN_NOTES.md:414` confirms "Token-count via the project's chosen tokenizer (likely `tiktoken-go` or similar; rebuild-drop decision)". Match. | OK |
| §14.11 §1.1.X numbering deferred to planner | (no design-notes cite; planner mechanic) | Planner-mechanic correct; F5 notes the deferral is mildly over-cautious given current SPEC state. | OK (F5 low-sev note) |
| §14.12 No Go code in 5.1 | (no design-notes cite; drop-scope constraint) | Consistent with §1's "markdown-only drop" framing and §12.1's empty `Packages:` row. Match. | OK |

---

## 4. Per-§3-§11 SPEC-amendment well-shapedness

Each proposed SPEC amendment was cross-checked against current SPEC text:

- **§3 (SPEC §6.2 3-tier catalog)** — Current SPEC §6.2 (`SPEC.md:547-558`) declares 6 monolithic structural-node kinds (Function/Type/Method/Import/Reference/Block). SKETCH §3 proposes replacing this with the 3-tier catalog. Well-shaped — the proposed replacement is a strict superset including all 6 current kinds (Function, Type/Class/Interface/Trait/etc., Method, Import, Reference, Block-as-DocstringBlock/CommentBlock/LicenseHeader). No information loss; structural expansion.
- **§4 (SPEC §6.1 per-language adapter contract)** — Current SPEC §6.1 (`SPEC.md:536-545`) declares Grammar + StructuralMapper + EnrichmentHooks + RefResolver. SKETCH §4 amends to add LSP-required-from-day-one + tier-2 emission contract. Well-shaped — preserves all 4 existing fields, adds an explicit invariant on RefResolver.
- **§5 (SPEC §6.5 language set)** — Current SPEC §6.5 (`SPEC.md:568-570`) names a 4-language MVP (Go, Python, TS/JS, Rust). SKETCH §5 expands to 12+8. Well-shaped — expansion strictly supersets the current 4 (Go, Python, TypeScript, JavaScript, Rust all in the 12 MVP set).
- **§6 (SPEC §6.6 doc adapters)** — Current SPEC §6.6 (`SPEC.md:572-580`) names markdown only + ta-as-inspiration. SKETCH §6 expands to doc-format table + research-spike + reaffirms ta-as-inspiration. Well-shaped — strict expansion; preserves the ta-as-inspiration discipline already in §6.6 + §6.7.
- **§7-§9 (NEW §6.8 / §6.9 / §6.10)** — New SPEC sections; no existing-text conflict. Well-shaped relative to surrounding §6 numbering (next-available after current §6.7).
- **§10 (SPEC §1.2.4)** — Current SPEC §1.2.4 (`SPEC.md:33`) names "Token-cost-per-useful-result" as a single soft-invariant bullet. SKETCH §10 expands to three composable rules. The proposed expansion changes §1.2.4 from a one-line target metric into a sub-numbered rule set (§1.2.4.1 / .2 / .3). Well-shaped, but worth noting in planner Phase 1: the current §1.2.4 "token-cost vs Grep" metric needs to either survive as §1.2.4.0 (or get its own §1.2.X bullet) OR get explicitly merged into the new rule set. SKETCH §10 doesn't address this. **Soft note** (not a blocking finding because planner Phase 1 will surface the question naturally when reading current §1.2.4).
- **§11 (NEW §1.1.X invariants)** — First invariant (LSP-required-from-day-one) is well-shaped: follows existing §1.1.1-§1.1.10 pattern (`SPEC.md:17-26`) with bold-§ + title + body + *Falsifiable* clause. Second invariant has F1 (SQLite scope-leak) as blocking issue but the LSP-distribution-bundling + GO-BINARY-single-static halves are well-shaped invariants individually.

---

## 5. §2 Boundary partition cross-check vs DROP_5 container plan

Each §2 boundary item was checked against the DROP_5 container PLAN.md (`workflow/drops/DROP_5_SPEC_REVISION/PLAN.md`):

| §2.N | Item | Container plan row | Verification |
|---|---|---|---|
| §2.1 | No §3.1.3 tuple-sub-axes | 5.2 row line 35 | Match — 5.2 owns "SPEC §3.1.3 expansion from 5-axis fixed to N-axis open registry". |
| §2.2 | No §1.1.7 kind-filter rule | 5.2 row line 35 | Match — 5.2 owns "SPEC §1.1.7 explicit kind-filter rule". |
| §2.3 | No §4.11 docs↔code-edges reframe | 5.3 row line 43 | Match — 5.3 owns "SPEC §4.11 reframe from `auto-create` to LLM-driven". |
| §2.4 | No §4.1 algo_metadata addition | 5.3 row line 43 | Match — 5.3 owns "§4.1 `algo_metadata` JSON field". |
| §2.5 | No §6.3 bottom-up cascade | 5.3 row line 43 | Match — 5.3 owns "§6.3 explicit bottom-up topological cascade order". |
| §2.6 | No §1.1.3 GDD primitives | 5.4 row line 51 | Match — 5.4 owns "SPEC §1.1.3 GDD primitives expansion". |
| §2.7 | No file-write-mode / linter / formatter / test-never-Hylla | 5.4 row line 51 | Match — 5.4 owns all four (file_write_mode, linter+formatter, "Hylla never runs tests"). |
| §2.8 | No config cascade (Part XIV) | 5.5 row line 59 | Match — 5.5 owns Part XIV. |
| §2.9 | No §3.1.6 graph-registry confirm | 5.5 row line 59 | Match — 5.5 owns "§3.1.6 graph-registry confirm `[graphs.<key>]` sections are L3 home". |
| §2.10 | No concept canonical-ID + shadow + algo registry | 5.6 row line 67 | Match — 5.6 owns "§4.10 hybrid canonical-ID mechanism", shadow impl, algorithm registry deep detail. |
| §2.11 | No Go code | (all rows imply markdown-only per container PLAN line 17) | Match. |

Partition is complete and disjoint between §2 (what 5.1 excludes) and 5.2-5.6 (what those sub-drops cover). **However**, the SKETCH §11 second invariant smuggles a Part-XIV-derived assertion (SQLite-NOT-used) into 5.1 despite §2.8 saying "No config cascade (Part XIV). Goes to 5.5." — this is F1.

---

## 6. Hylla Feedback

N/A — this review touched non-Go files only (SKETCH markdown, design-notes markdown, SPEC markdown, project root markdown). Hylla is Go-only today.

---

## 7. Summary

**Verdict: pass-with-notes.** The SKETCH is well-aligned with design-notes Parts I/II/III and current SPEC structure. The 10 falsification-attack vectors in §15 + the 10 locked decisions in §14 give the planner a clean handoff target. One blocking finding (F1 SQLite scope-leak) and three medium-severity sentinel issues (F2/F3/F4) should be fixed before Phase 1 starts; the planner can absorb F5/F6/2.1/2.2 as low-effort polish during Phase 1.

The largest single change in 5.1 — replacing SPEC §6.2's 6-kind monolith with the 3-tier hierarchical catalog — is well-traced to Part I and shaped as a strict expansion. The LSP-required-from-day-one invariant is the right structural lock to land in 5.1 before language adapters ship. The §1.2.4 expansion to three composable summary-policy rules sets up 5.2's tuple-sub-axes work cleanly.

---

## TL;DR

- **T1** F1 (SQLite scope-leak into 5.1's §11 second invariant — belongs in 5.5 per container plan + Part XIV citation), F2 (§13.9 regex doesn't match §3's proposed prose), F3 (§13.3 regex needs proposal-text commitment to phrase), F4 (§13.13 git-diff regex has wrong space-after-dash and never matches), F5+F6 low-sev notes.
- **T2** §14.X for tier-2-skip-summary missing; §16 should reference §14.11's planner-phase-1 §1.1.X re-verification.
- **T3** All 10 §14 locks except §14.6's SQLite half trace cleanly to cited design-notes Parts; verified by direct Read.
- **T4** §3-§11 SPEC amendments are well-shaped relative to current SPEC §6.1/§6.2/§6.5/§6.6/§1.2.4/§1.1; §10 needs planner-phase clarification on current §1.2.4 token-cost-vs-Grep metric survival.
- **T5** §2 boundary partition matches DROP_5 container PLAN.md rows 5.2-5.6 exactly; the SKETCH itself violates its own §2.8 partition via F1.
- **T6** Hylla Feedback: N/A — markdown-only review.
- **T7** Verdict pass-with-notes; F1 is single-clause excision, not structural redesign; Phase 1 planner can absorb in one revision.
