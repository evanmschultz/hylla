# DROP_5.6 — Plan QA Falsification (Round 2)

**Reviewer:** go-qa-falsification-agent
**Round:** 2
**Date:** 2026-05-15
**Target:** R2-edited `PLAN.md` (in-place revision); attack absorption of R1 findings.
**Refuted-R1-attacks (out of scope):** single-droplet sizing, §3.8 numbering, §1.1.18/§1.1.19 independence, YAGNI ruling safety, stdlib RWMutex throughput, edge-vs-node provenance distinction, replay semantics rigor.

---

## Verdict

**Verdict:** fail
**Round:** 2
**Counterexample count:** 2 major (unmitigated), 1 moderate (unmitigated), 1 minor (unmitigated). 8 attack vectors REFUTED.

---

## Counterexamples

### 1. [MAJOR — UNMITIGATED] AC 12 8-site enumeration is incomplete; 8th site at SPEC.md:1229 (§7.2 Per-algo cap)

**Attack vector:** AC 12 7-site-completeness systematic search.

**Claim under attack:** AC 12 table (PLAN.md lines 92–104) enumerates **7** sites carrying the "forthcoming/future algo-registry SPEC-revision drop" stale-pointer wording, claims "ALL SEVEN sites" must be replaced, and Notes §2 row (PLAN.md line 124) duplicates the same 7-line list.

**Evidence:** Full-text search of `SPEC.md` for the phrase `future algo-registry SPEC-revision drop` returns **6** hits (lines 1229, 1266, 1289, 1299, 1303, 1315); the parallel `forthcoming algo-registry SPEC-revision drop` phrase returns **2** additional hits (lines 255, 273). Total literal-phrase matches in current `SPEC.md`: **8 sites, not 7**. AC 12's table omits **line 1229**.

**SPEC.md:1229 verbatim:**

> "CPU-bound algorithms (embeddings, tree-walks) and LLM-call-bound algorithms (summarization, concept-extraction) may carry per-algo concurrency caps to prevent rate-limit saturation. Default values + per-algo overrides are defined in the algorithm registry per §4.3; exact defaults are registry-owned (**a future algo-registry SPEC-revision drop specifies them**). This sub-section declares that per-algo caps EXIST at the SPEC level."

This site is in **§7.2 Per-algo cap** sub-section — a section family AC 12 did not survey when enumerating §7.X stale pointers (the AC 12 table jumps from §3.1.3 directly to §7.4, §7.6, §7.7 — skipping §7.2 entirely).

**Why this matters:** AC 12 R2 absorption was triggered specifically by R1 falsification finding 2 (which named 4 sites) + R1 proof A1 (which added the :255 sibling) + orch verification (which added :1299). The R2 widening explicitly advertises the table as exhaustive via "ALL SEVEN sites" wording. A literal-phrase 8th match is exactly the failure mode the original R1 finding warned against: "stale-pointer sweep is under-bounded; planner found one phrase but missed siblings." R2 absorption reduced the gap from 4→7 but did not run an exhaustive search; line 1229 is a non-trivial deferral (per-algo concurrency cap defaults) that 5.6 must close cleanly.

**Subtle root-cause divergence (additional finding within the same counterexample):** the line 1229 deferral semantics differ from the other 7 sites. Notes §3 YAGNI ruling (PLAN.md line 139) explicitly states: *"Algorithm defaults per relation_kind: NOT SPEC-locked. §4.3.2 examples are illustrative; specific defaults (model versions, threshold values) land in algorithm-shipping drops (DROP_29+)."* The "defaults" deferral at line 1229 is therefore NOT to "a future algo-registry SPEC-revision drop" (which 5.6 is) but to algorithm-shipping drops (DROP_29+). The line 1229 wording is doubly wrong: (a) it advertises a deferral target that 5.6 IS, and (b) the actual deferral target is DROP_29+. The replacement for line 1229 is NOT a §4.3 cross-ref like the other 7 sites; it is a cross-ref to Notes §3 YAGNI ruling or to "algorithm-shipping drops (DROP_29+)" semantics. AC 12's one-size-fits-all replacement-cross-ref-target column does not accommodate this site.

**Required absorption:**
- Widen AC 12 table to **8 rows** (add line 1229 as a separate row).
- Widen `Notes §2` cross-cut audit row "trust.algo_provenance_allowlist/denylist entry format" to also list line 1229.
- Adjust the table's "Replacement cross-ref target" column for the 1229 row to indicate "Notes §3 YAGNI ruling / algorithm-shipping drops (DROP_29+) — per-algo concurrency defaults are registry-shipping-drop scope, NOT 5.6 scope" — distinguishing it from the §4.3 / §4.3.3 cross-refs the other 7 sites need.
- Update AC 12 prose ("ALL SEVEN sites" → "ALL EIGHT sites").
- Update Notes §2 line 124 site count.

---

### 2. [MAJOR — UNMITIGATED] AC 2 §6.9 cross-ref is semantically incomplete; the slug-derivation algorithms diverge in three rules, not "the same normalization rule"

**Attack vector:** Vector 6 — §4.2 vs §6.9 slug-derivation divergence.

**Claim under attack:** AC 2 widened in R2 to include "cross-ref to §6.9 noting that §4.2 concept-slug derivation applies the same normalization algorithm as §6.9 doc-section slug derivation (both: lowercase + spaces→hyphens + non-alphanumeric stripped); §4.2 prose cross-refs §6.9 so both derivations stay in sync." Notes §2 line 134 frames this as "5.6 new — R2 absorption of falsification 5d." The droplet body line 50 similarly says "same normalization rule: lowercase + spaces→hyphens + non-alphanumeric stripped."

**Evidence:** Direct read of `SPEC.md:1139` (§6.9 Hierarchical-ID generation):

> "**Slug derivation**: deterministic from heading title. `## Quick Start` → `quick-start` (**lowercase, spaces → hyphens, non-alphanumeric stripped, leading/trailing hyphens removed**)."

§6.9 also carries two additional invariants the AC 2 cross-ref claim glosses over:
- `SPEC.md:1141` **stable-slug-on-first-encounter**: cache slug at first ingest; subsequent rename emits a `kind=section-rename` alias edge but does NOT change the canonical ID.
- `SPEC.md:1143` **same-title disambiguation (intra-file)**: positional-index suffix on duplicates within the same parent in the same file.

**Divergence breakdown:**

| Rule | §6.9 doc-section | §4.2 concept (per droplet body + AC 2) |
|---|---|---|
| Lowercase | yes | yes |
| Spaces → hyphens | yes | yes |
| Non-alphanumeric stripped | yes | yes |
| **Leading/trailing hyphens removed** | **yes** | **NOT STATED** |
| Stable-slug-on-first-encounter | yes (cache + rename → alias edge) | Mapped via §1.1.18 immutability invariant — different mechanism, equivalent outcome |
| Same-title intra-file disambiguation | yes (`overview-2`, `overview-3`) | Not addressed; presumably moot if concept canonical names are unique-by-design, but SPEC does not say so |

**Why this matters:** AC 2's prose claims the rules are "the same normalization rule" but the rule the AC literally enumerates (`lowercase + spaces→hyphens + non-alphanumeric stripped`) is a **proper subset** of §6.9's actual algorithm. Without the "leading/trailing hyphens removed" trim, concept names ending in punctuation (e.g., `"What is Convex Optimization?"`) would produce a slug ending in a hyphen (`what-is-convex-optimization-`). A future drift would not even register as drift to QA — both AC 2 and the droplet body match each other, but neither matches §6.9.

The "cross-ref so both derivations stay in sync" mechanism is itself the absorption — but the mechanism is broken at the moment of declaration because the planner's statement of the rule is incomplete. The "if they ever diverge, planner-level coordination makes it explicit" safeguard depends on planners noticing divergence; declaring them aligned when they are not is the worst configuration of the safeguard.

**Required absorption:** widen AC 2 + droplet body line 50 to:
- (a) State the full §6.9 algorithm explicitly: "lowercase + spaces→hyphens + non-alphanumeric stripped + leading/trailing hyphens removed."
- (b) Either inherit the stable-slug-on-first-encounter mechanism explicitly OR state §1.1.18 immutability is the §4.2 equivalent (cite the inheritance).
- (c) State whether same-title intra-file disambiguation applies to concept canonical names (likely "N/A — concept canonical names are unique-by-design via the registry's canonical-name discipline" — but the SPEC needs to say so or the builder is left to choose).

---

### 3. [MODERATE — UNMITIGATED] AC 8 synonym statement does not resolve the §4.2 schema-shape ambiguity introduced by adding `slug` alongside existing `concept_id`

**Attack vector:** Vector 5 — AC 8 synonym statement scope leak.

**Claim under attack:** AC 8 (R2-widened, PLAN.md line 88) says the §4.10 synonym statement makes `concept_id` semantically identical to `slug` and that "Existing `concept_id` references in §4.8 (`parent_concept_ids`, `children_concept_ids`), §4.12, and §4.13 are NOT renamed — they are valid field-name and prose uses of the same identity."

**Evidence:** AC 8 enumerates §4.8 + §4.12 + §4.13 as not-renamed but is silent on §4.2 itself. Current `SPEC.md:466` is in §4.2's "Concept nodes themselves carry:" bulleted predicate list:

> "- `concept_id` — stable identifier."

Droplet body line 50 adds `slug` to the same predicate list:

> "`slug` — URL-safe, human-readable, Hylla-generated primary identifier."

After the build, §4.2 will list BOTH `concept_id` AND `slug` as discrete bulleted predicates of the concept node. The synonym statement at §4.10 resolves the cross-section semantics but the §4.2 **schema-shape question** — does the concept node carry ONE physical predicate under two names (and if so, which is the canonical DGraph predicate name?), or TWO physical predicates that are required to stay synchronized? — is left to the builder.

**Why this matters:**
- A two-physical-predicate interpretation introduces a sync-invariant the SPEC does not enforce (which write path updates which predicate first?).
- A one-physical-predicate-two-names interpretation forces a builder pick on DGraph schema (predicate name = `slug` or `concept_id`?).
- DROP_9 (concept-registry rebuild drop, deferred per Notes §3) will inherit whatever the builder picks; if 5.6 leaves it ambiguous, DROP_9 has no SPEC anchor.

**Why this is moderate (not major):** the builder can resolve it with reasonable interpretation (most likely: `slug` is the DGraph predicate name; `concept_id` is the prose synonym used in §4.8/§4.12/§4.13 + MCP responses + cross-artifact join discussion). But the SPEC is supposed to be the binding contract — leaving the interpretation to the builder is a category of finding R1 already flagged in finding 5c.

**Required absorption:** add a clarifying sentence to either AC 8 or AC 2 stating which of `slug` / `concept_id` is the canonical DGraph predicate name on the concept node and whether `concept_id` continues to exist as a separate predicate (typical answer: `slug` is the predicate name; `concept_id` is a prose synonym used to keep §4.8 `parent_concept_ids` / `children_concept_ids` field names readable and to keep cross-artifact-join discussion language intuitive — but the predicate-list bullet at §4.2 line 466 either folds into `slug` or notes "synonym for `slug`, retained as alternate field-name in cross-section prose").

---

### 4. [MINOR — UNMITIGATED] §4.1 line 432 existing prose says `metadata` is "open key/value bag for algorithm-specific or human-curated annotation" — overlapping with `algo_metadata`'s "algorithm-specific structured params" claim; AC 13's "clarifying sentence" is additive and does not amend the existing overlap-creating wording

**Attack vector:** Vector 3 — AC 13 coexistence under-specification (degenerate-coexistence scenario).

**Claim under attack:** AC 13 (PLAN.md line 106) says "§4.1 area (near line 432 in pre-build SPEC state) carries a clarifying sentence that distinguishes `metadata` (the generic open key/value annotation bag) from `algo_metadata` (algorithm-specific structured params per §4.3.3)... Neither field replaces or renames the other." The droplet body line 64 frames the §4.1 amendment as "§4.1 area gains a clarifying sentence cross-referencing §4.3.3 for algorithm-specific structured params."

**Evidence:** Current `SPEC.md:432`:

> "`metadata` — open key/value bag for **algorithm-specific** or human-curated annotation."

The existing prose claims `metadata` is for "algorithm-specific OR human-curated" annotation. After build:
- `metadata` (§4.1) = "open key/value bag for algorithm-specific or human-curated annotation" — UNCHANGED text per AC 13 (clarifying sentence is ADDED, not in place of).
- `algo_metadata` (§4.3.3) = "algorithm-specific structured params with algorithm-defined schema."

Both fields now claim "algorithm-specific" coverage. The clarifying sentence resolves the overlap at the AC-text level ("Both fields coexist on edges; neither replaces the other") but the §4.1 line-432 sentence still tells a SPEC reader that `metadata` covers algorithm-specific annotation.

**Degenerate-coexistence scenario the attack vector named:** a SPEC reader sees both fields claim "algorithm-specific" coverage and infers either (a) `algo_metadata` is a STRUCTURED subset of `metadata`'s "algorithm-specific" use case (so populating one implies the other), or (b) `metadata` field is now reserved for human-curated only and the "algorithm-specific" wording is stale. AC 13 says coexist; it does not preclude either misinterpretation.

**Why this is minor (not moderate):** the builder following AC 13 has reasonable latitude to tighten the line 432 wording (e.g., "open key/value bag for human-curated annotation (algorithm-specific structured params go in `algo_metadata` per §4.3.3)"). The risk is that the clarifying-sentence framing in AC 13 is permissive of additive-only prose, leaving the overlap.

**Required absorption (low-priority):** strengthen AC 13's "clarifying sentence" framing to require the EXISTING line-432 prose to be amended to disambiguate `metadata`'s use case (or explicitly grant the builder permission to amend, noting which wording is stale). One-sentence ADDITIONS plus stale existing prose is a recurring documentation-debt pattern; the AC could close the door cleanly.

---

## Refuted attack vectors

The following attacks were attempted and found NO unmitigated counterexample:

- **Vector 2 — paraphrased stale forward-pointer variants ("TBD" / "to be specified later" / "deferred to a later SPEC revision"):** REFUTED. Full-text search of `SPEC.md` returned no matches for these paraphrases related to algo-registry deferral. The only stale-pointer phrasing family in current SPEC is the literal "forthcoming/future algo-registry SPEC-revision drop" pattern (8 sites, per Counterexample 1).
- **Vector 4 — AC 14 over-specification boundary:** REFUTED. The droplet body §4.3.3 prose at PLAN.md:65 names: TOML keypath `[graphs.<key>]`, cascade layer L3, override semantics ("override the default registry entry for that graph"). This NAMES the entry-point hook but does not specify mechanism (override priority, field-level granularity, conflict resolution, recursion). DROP_8 owns the full mechanism. The one-sentence-mention boundary is acceptable; the L3 + keypath hook is the minimum coupling 5.6 must declare to anchor DROP_8's work, and is consistent with the rebuild's "name the cross-ref, defer the mechanism" pattern elsewhere in DROP_5.
- **Vector 7 — AC 5 depth rubric loopholes:** REFUTED. AC 5 enumerates the planner-named items per sub-section. §4.3.3's named items (edge-level fields with coexistence rule, registry internals incl. init() + DROP_8 skeleton, version lifecycle incl. `deprecated_at` + `replacement_version`, replay semantics with `replayable: false` requirement, `output_mode`, `model_keypath`, per-artifact scoping informational mention) cover the full droplet-body scope. Notes §6 (Library choices for algo-registry package shape) names additional implementation details (`ErrAlgoNotFound` sentinel, registry lookup signature) but explicitly defers them to DROP_8 ("informational for the builder; implementation details live in DROP_8"). Depth rubric is sufficient.
- **Vector 8 — AC 9 heading style brittleness:** REFUTED. Read of `SPEC.md` heading inventory confirms §3.X **top-level** siblings (§3.1, §3.2, §3.3, §3.4, §3.6, §3.7) all use `### N.M Title` form WITHOUT leading §. (Sub-headings like §3.1.3 and §3.1.15 use leading § — a separate convention for sub-headings.) AC 9's pin to `### 3.8 Shadow-graph implementation strategy` matches the §3.6/§3.7 sibling convention exactly. The convention IS uniform at the top-level §3.X tier the AC targets.
- **Vector 9 — AC additions break sibling cross-refs:** REFUTED. Notes §2 cross-cut audit (PLAN.md lines 131, 132, 134) correctly references AC 13, AC 14, and AC 2 (widened) respectively. No DROP_5 parent PLAN.md update required (ACs are drop-local).
- **Vector 10 — R2 in-place edit regression:** REFUTED. R1-passed ACs (1, 3, 4, 6, 7, 10, 11) read identically post-R2. The §1.1.18 / §1.1.19 framing in Notes §1 is unchanged. Scope text §4.2 / §4.3 / §4.10 / §3.8 droplet-body framing is unchanged. Notes §3 YAGNI rulings (5 items) are unchanged. Notes §6 library choices are unchanged. No regression detected.
- **Vector 11 — `algo_metadata` rename pressure (carry-over from R1 5a):** REFUTED at the rename level. AC 13's COEXIST decision is honored throughout. The §4.1 line-432 wording overlap is a separate finding (see Counterexample 4) but is not a rename pressure — both fields keep their names, the overlap is in their advertised use-case prose.

---

## Convergence

- (a) QA Falsification produced **2 major + 1 moderate + 1 minor unmitigated counterexample**. Verdict is **fail**; loop back to planner R3 before declaring convergence.
- (b) QA Proof confirmed evidence completeness — every CONFIRMED counterexample is grounded in a direct `SPEC.md` line-quote or a direct `PLAN.md` AC quote.
- (c) Unknowns are routed back to the orchestrator via this file (see "Required absorption" sub-bullets per counterexample).

---

## Hylla Feedback

`rg` was rewritten to `grep` by the local shell wrapper, which dropped the `--no-heading` and `-n` options inconsistently — needed two attempts to get clean line numbers. Direct `grep -n` was blocked by the sandbox; only `rg` with no flags passed cleanly. Workaround: used `rg <pattern> <file>` minimal form and read SPEC.md offsets directly via the `Read` tool for verification.

This is a tooling-environment friction note, not a Hylla MCP issue; Hylla MCP was not exercised on this plan-QA pass (SPEC.md is non-Go and the artifact ref's hylla-next does not cover it).

`N/A — action item touched non-Go files only.`
