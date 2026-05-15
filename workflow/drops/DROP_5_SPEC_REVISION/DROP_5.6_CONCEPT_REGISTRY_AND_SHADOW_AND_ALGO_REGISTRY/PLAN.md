# DROP_5.6 — Concept canonical-ID + shadow implementation + algorithm registry deep detail

**State:** planning
**Blocked by:** 5.5 (closed 2026-05-15 — `models.<algo_id>` keypath family + tool-keyed cascade namespace are live in §3.1.X; 5.6 commits the algorithm-registry detail that the cascade stores values for)
**Paths (expected):** `SPEC.md` + `POLYGLOT_GDD_DESIGN_NOTES.md` (worktree root; markdown-only amendments)
**Packages (expected):** — (no Go code in DROP_5)
**PLAN.md ref:** `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` → 5.6 row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-15
**Closed:** —

## Scope

Amend `SPEC.md` to land the three remaining design-notes axes that have not yet absorbed into SPEC:

- **§4.10 hybrid concept canonical-ID** — Hylla-internal slug as primary key + alias table as searchable secondary index + optional `external_refs` field as forward-pointer to ontology grounding (Wikidata / DBPedia / Schema.org / domain-specific ontologies). Concept-node identity remains Hylla-owned; external grounding is consumer-opt-in metadata, not a join key.
- **§4.2 concept-node shape additions** — `slug`, `aliases`, `external_refs` predicate fields land on the concept node alongside existing fields. Schema diff captured against current SPEC concept-node shape.
- **§4.3 algorithm registry deep detail** — `internal/algoregistry/` package shape (interface boundary, registration mechanism, instantiation by `algo_id`), version lifecycle (`algo_id`, `algo_version`, retired-but-replayable invariant), replay semantics (deterministic re-application against stored `algo_metadata`), three concrete `relation_kind` algorithm examples grounded in `POLYGLOT_GDD_DESIGN_NOTES.md` Part X.
- **NEW §-slot for shadow-graph implementation** — DGraph predicate-prefix-per-shadow strategy (e.g. `shadow_alpha.field` vs `shadow_beta.field` discriminator). App-layer overlay fallback for whenever predicate-prefix isolation is impractical. "Validate-at-first-shadow-impl-drop" caveat carried forward as forward-pointer; this drop does NOT yet ship the implementation, only the contract.
- **§1.1.18+** — invariant(s) emerging from 5.6 scope, pinned by planner at SKETCH time per DROP_5 PLAN.md "§1.1.X invariant slot reservation" table.

Source-of-truth inputs:

- `POLYGLOT_GDD_DESIGN_NOTES.md` **Parts V, IX, X** — canonical design content (V = concept canonical-ID hybrid; IX = shadow-graph impl + predicate-prefix recommendation; X = algorithm registry pluggability + replay semantics).
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` — 5.6 owns §4.10 + §4.2 additions + §4.3 algo registry deep detail + shadow-graph §-slot. Cross-cuts to verify during planning: 5.5's `models.<algo_id>` cascade keypath family stores algo registry config; 5.3's §4.11 concept-extraction LLM-driven flow references concept canonical-ID; 5.4's `trust.algo_provenance_allowlist/denylist` tuple sub-axes reference algorithm provenance from this registry.
- `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` — container §1.1.X slot table (§1.1.18+ reserved for 5.6).
- Current `SPEC.md` state post-5.5 close — every cross-reference must be checked against the latest SPEC, not pre-5.X snapshots.

After 5.6 closes: DROP_5 has every design-notes axis absorbed except the 5b retroactive cleanup items tracked in OWNERSHIP_CONTRACT.md. Container-level QA pass follows.

## Planner

### Droplet 5.6.1 — SPEC.md §4.2 + §4.3 + §4.10 + §3.8 amendments (all four 5.6 scope axes)

| Field | Value |
|---|---|
| **State** | todo |
| **Paths** | `SPEC.md` (and `POLYGLOT_GDD_DESIGN_NOTES.md` if cross-drop update notes needed — see Notes §5) |
| **Packages** | — (markdown only; no Go code) |
| **Blocked by** | — (only droplet in 5.6) |

**Scope:**

Amend `SPEC.md` at four sites, in order:

1. **§1.1 — Add §1.1.18 invariant** (new clause after §1.1.17): Concept canonical-ID slug stability. The `slug` field on a `concept.Concept` node is Hylla-internal and STABLE — once assigned at first-concept-creation, a slug is never re-assigned or overwritten. `external_refs` (Wikidata / DBPedia / Schema.org / domain-specific ontology IDs) are auxiliary navigation metadata, NOT join keys. Cross-artifact concept joins use `slug` (the `concept_id` = slug) as the exclusive join key. Falsifiable: (a) any rebuild code path that changes a concept node's `slug` after first creation; (b) any rebuild code path that uses an external_refs value as a storage or join key; (c) any rebuild MCP response to a cross-artifact concept query that resolves the join via an external ID rather than the slug. Recommend adding optional §1.1.19 for algo registry replay (see Notes §2); builder decides at SPEC-authoring time.

2. **§4.2 — Add `slug` and `external_refs` to concept-node shape** (amend the existing bulleted list in §4.2):
   - `slug` — URL-safe, human-readable, Hylla-generated primary identifier. Derived deterministically from the canonical concept name at creation: lowercased, spaces → hyphens, non-alphanumeric stripped. Example: `"Convex Optimization"` → `convex-optimization`. Immutable post-creation (per §1.1.18). Slug-derivation algorithm is shared with §6.9 doc-section hierarchical-ID slug derivation (same normalization rule: lowercase + spaces→hyphens + non-alphanumeric stripped); §4.2 prose cross-refs §6.9 so both derivations stay in sync — if they ever diverge, planner-level coordination makes it explicit.
   - `external_refs` — optional map from ontology namespace to external ontology ID. Map keys and values are consumer-curated strings; Hylla does not validate, fetch, or join on values. Example: `{ "wikidata": "Q1234567", "mesh": "D123456", "acm_ccs": "10010147.10010178" }`. Populated via `graph_edit.update_metadata`; NULL/absent if no external mapping registered.
   - `aliases` field — upgrade framing: the existing `aliases` synonym list remains (backward compat for in-field query matching); additionally, formal alias relationships are represented as `kind=ConceptAlias` graph nodes pointing to the canonical concept via an `alias-of` edge. `graph_edit.add_edge(kind=alias-of, source=alias-slug, target=canonical-slug)` registers aliases. `hylla.search` matches on both `aliases` list values AND on `kind=ConceptAlias` graph walks. The `aliases` list field is NOT removed — it is complemented by the graph-node alias pattern for richer navigability.
   - Note: `§4.2.1 Type families` already carries `concept.Concept` — its type family entry carries all §4.2 predicates plus the `enrichment_*` family. No change to §4.2.1 required except confirming `slug` and `external_refs` appear in the concept type family's predicate set.

3. **§4.3 — Expand from current 9-line stub to full algorithm registry deep detail**:
   - Preserve existing stub text (open registry concept; consumers pick algorithms per edge-type). Expand with:
   - **§4.3.1 Three load-bearing reasons pluggability matters** (per-domain customization; replaceable-algorithm independent evaluation surface; trust-tier filtering by `algo_provenance`). Per `POLYGLOT_GDD_DESIGN_NOTES.md` Part IX.2.
   - **§4.3.2 Concrete examples per relation_kind** — three examples:
     - *concept-shared between codebases:* default `embedding-cosine@v0.x.y`; budget alternative `concept-tag-jaccard@v0.x.y`; high-precision `llm-pairwise-relevance@v0.x.y`. Coexist via `algo_provenance`.
     - *analogous-to between concepts:* default `cross-domain-analogy-via-embedding-distance@v0.x.y`; alternative `human-curated-analogy-table@v0.x.y`.
     - *documents-edge auto-extraction:* default `docstring-mention-extraction@v0.x.y`; alternative `llm-doc-code-link@v0.x.y`.
     - Note: specific algorithm defaults are rebuild-drop scope (NOT locked in SPEC). These examples are illustrative; each algorithm-shipping drop names its default in its own SKETCH.
   - **§4.3.3 Algorithm registry storage shape** (per Part IX.4):
     - **Edge-level fields** (on EVERY cross-artifact edge — distinct from node-level `enrichment_*` predicates per §4.1.1): `algo_provenance: string` (format `<algo-name>@<semver>`, e.g. `embedding-cosine@v0.4.0`), `algo_metadata: JSON object (optional)` (algorithm-specific structured params with algorithm-defined schema, e.g. `{"embedder_model": "starcoder-1.3b", "threshold": 0.78}`), `algo_confidence: float [0.0-1.0]`. **Coexistence with §4.1 `metadata`:** `algo_metadata` (§4.3.3) is the algorithm-params-specific field (structured JSON, algorithm-defined schema); the existing `metadata` field at §4.1 line 432 ("open key/value bag for algorithm-specific or human-curated annotation") remains as the generic free-form annotation bag. Both fields coexist on edges; neither replaces the other. §4.3.3 prose states this explicitly; §4.1 area gains a clarifying sentence cross-referencing §4.3.3 for algorithm-specific structured params.
     - **Registry internals:** algorithms register via `init()` side-effect in `internal/algoregistry/` package (name, semver, signature, default parameters). Rebuild drop DROP_8 ships the registry skeleton; algorithm-shipping drops (DROP_29+) register entries. **Per-artifact scoping (informational):** algorithm registrations may be per-artifact-scoped — a per-graph `[graphs.<key>]` section at L3 can override the default registry entry for that graph. Full per-artifact mechanism is deferred to DROP_8; §4.3 prose carries a one-sentence informational mention of this scoping capability.
     - **Version lifecycle:** an algorithm version bump = a new registry entry. Old entries stay (immutable history). Deprecation = registry flag (`deprecated_at: datetime`, `replacement_version: string`). Queries can filter out deprecated-algo edges via `trust.algo_provenance_denylist`.
     - **Replay semantics:** the stored `algo_provenance@<semver>` + `algo_metadata` on an edge provide sufficient information to re-run the algorithm (same inputs + same params) and reproduce or contest the edge. This is the auditability property §1.1.6 + §4.13 require. An algo-registry entry that lacks a replay path MUST declare `replayable: false` explicitly — no silent "unreplayable" entries. (Builder may optionally promote this to §1.1.19 if judged falsifiable-strength; see Notes §2.)
     - **`output_mode` field (5.6-owned per OWNERSHIP_CONTRACT §1):** algo-entry carries `output_mode: enum { object, tool, auto }`. Dispatcher behavior reading this field is §7.6-owned (cross-ref). An algo-entry that requires structured output from an LLM sets `output_mode`; non-LLM algos set `output_mode=N/A` (or omit; field is optional for non-LLM entries).
     - **`model_keypath` field (5.6-owned per OWNERSHIP_CONTRACT §1):** algo-entry carries `model_keypath: string` — the cascade keypath referencing where the model identifier for this algorithm lives in the config cascade (§3.1.15). Example: `model_keypath = "models.dm_llm"`. Non-LLM algos omit this field. Resolution semantics + fail-loud-if-unset behavior are §7.7-owned (cross-ref).
     - Algorithm registry invocation runs per §1.1.17 and §7.
   - **Trust sub-axis format resolution:** §4.3 text commits the `algo_provenance` entry format as `<algo-name>@<semver>` (e.g. `embedding-cosine@v0.4.0`) or the special sentinel `human-curated`. This resolves the "forthcoming algo-registry SPEC-revision drop" note in §3.1.3 trust sub-axis behavioral rules — builder must update that note to cross-ref §4.3.

4. **§3.8 — New section: Shadow-graph implementation strategy** (resolves the `§3.X` forward-pointer in §3.1.15 L5 cascade table row):
   - **Default strategy: DGraph predicate-prefix-per-shadow.** Each shadow is allocated a namespace prefix on DGraph predicates (e.g., `shadow_<id>.field` vs canonical `field`). `shadow.copy` = allocate new prefix + duplicate canonical predicates under new prefix. `shadow.merge` = re-prefix back to canonical, resolving write conflicts. `shadow.delete` = drop all predicates under the shadow prefix. DQL semantics work within shadow scope (queries against a shadow use its predicate prefix; canonical queries use unprefixed predicates). Shadow create, merge, and delete operations run per §1.1.17 and §7 (concurrent-safe; bulk-merge slowness acceptable — merges are infrequent relative to reads).
   - **Validation caveat:** validate at DROP_10 (first shadow-impl drop). Specifically check: namespace-isolation correctness, cross-namespace diff query performance, merge atomicity, namespace cleanup on `shadow.delete`, concurrent-shadow-read+write performance characteristics. If DGraph namespace predicate-prefix does not pass DROP_10 validation, fall back to app-layer overlay (see below).
   - **Fallback: application-layer overlay.** If DGraph predicate-prefix isolation fails validation: Hylla implements shadow state as an app-layer overlay — shadow writes tracked in-memory/on-disk (not as DGraph predicates); shadow reads merge overlay with canonical at query time; shadow merge applies stored deltas to canonical. DQL inside shadow scope falls back to canonical queries + overlay merge at application layer. NOT a separate-DGraph-instance-per-shadow (unacceptably heavy).
   - **Forward-pointer in §3.1.15 L5 row update:** builder replaces `§3.X shadow-graph implementation` with `§3.8 Shadow-graph implementation strategy` in the L5 cascade layer table.

**Acceptance criteria** (each is yes/no-verifiable by QA reading SPEC.md post-build):

1. `§1.1.18` invariant clause is present in §1.1 with: slug immutability rule + external_refs-not-join-key rule + three falsifiable forms. *(QA reads §1.1.18 in SPEC.md — currently absent, new addition.)*
2. §4.2 concept-node shape carries `slug` field with deterministic-derivation rule + immutability cross-ref to §1.1.18 + cross-ref to §6.9 noting that §4.2 concept-slug derivation applies the same normalization algorithm as §6.9 doc-section slug derivation (both: lowercase + spaces→hyphens + non-alphanumeric stripped). *(QA reads §4.2 — currently missing `slug` and §6.9 cross-ref; duplication-without-cross-ref is a drift risk.)*
3. §4.2 concept-node shape carries `external_refs` field with consumer-curated + no-Hylla-fetch semantics + `graph_edit.update_metadata` population note. *(QA reads §4.2 — currently absent.)*
4. §4.2 `aliases` field framing includes both the backward-compat synonym list AND the `kind=ConceptAlias` graph-node pattern for richer alias relationships. *(QA reads §4.2 — existing `aliases` field must NOT be removed, only extended.)*
5. §4.3 contains §4.3.1 (three load-bearing reasons: per-domain customization, replaceable-algorithm evaluation, trust-tier filtering), §4.3.2 (three concrete relation_kind examples), §4.3.3 (registry storage: edge-level fields, version lifecycle, replay semantics, `output_mode` field, `model_keypath` field). *(QA reads §4.3 — current 9-line stub must be substantially expanded.)* **Depth rubric:** each of §4.3.1, §4.3.2, §4.3.3 must include substantive coverage of ALL planner-named items — §4.3.1 covers all 3 load-bearing reasons (per-domain customization; replaceable-algorithm independent evaluation; trust-tier filtering by `algo_provenance`); §4.3.2 covers all 3 `relation_kind` examples (concept-shared, analogous-to, documents-edge); §4.3.3 covers ALL of: edge-level fields (`algo_provenance`, `algo_metadata` with coexistence rule, `algo_confidence`), registry internals (init() registration, DROP_8 skeleton), version lifecycle (immutable history, deprecation flag, `deprecated_at`, `replacement_version`), replay semantics (`replayable: false` requirement for entries without replay path), `output_mode` field (enum values + N/A for non-LLM), `model_keypath` field (string, omit for non-LLM), per-artifact scoping informational mention. A degenerate one-sentence-per-item treatment does NOT satisfy this criterion.
6. §4.3 explicitly distinguishes edge-level algo fields (`algo_provenance`, `algo_metadata` JSON, `algo_confidence`) from node-level `enrichment_*` predicates (per §4.1.1) — NO conflation. *(QA checks for the clear separation in §4.3.3 text.)*
7. §4.3 carries §1.1.17 / §7 cross-ref for algorithm registry invocation. *(QA checks for anchor.)*
8. §4.10 contains the full hybrid canonical-ID mechanism: slug-as-primary-ID, slug generation rule, alias-table graph-node pattern (`kind=ConceptAlias`), `external_refs` map (optional, consumer-curated, not join key), cross-artifact join semantics (`slug` = cross-graph join key), consumer-curatable pattern (`graph_edit.add_node` + `graph_edit.add_edge`). *(QA reads §4.10 — current sparse text must be replaced with full mechanism.)* **Synonym clarification required:** §4.10 text must contain an explicit synonym statement: "The term `concept_id` throughout this SPEC refers to a concept's `slug` — they are synonymous. `slug` is the URL-safe canonical form derived from the human-readable concept name; `concept_id` and `slug` carry identical semantics in cross-artifact join contexts." Existing `concept_id` references in §4.8 (`parent_concept_ids`, `children_concept_ids`), §4.12, and §4.13 are NOT renamed — they are valid field-name and prose uses of the same identity; the synonym statement makes their semantics coherent with `slug`. QA verifies the explicit synonym statement appears in §4.10 and that NO rename of `concept_id` was attempted in §4.8 / §4.12 / §4.13.
9. A new shadow-graph implementation strategy section exists in SPEC.md under §3, containing: predicate-prefix-per-shadow strategy, validate-at-DROP-10 caveat, app-layer overlay fallback. The heading MUST follow the §3.6/§3.7 sibling style (no leading `§` at the section level): `### 3.8 Shadow-graph implementation strategy`. *(QA confirms section existence with exact heading form — currently absent.)*
10. §3.8 carries §1.1.17 / §7 cross-refs for shadow create/merge/delete operations. *(QA checks for anchors per OWNERSHIP_CONTRACT §6 mandate.)*
11. §3.1.15 L5 cascade layer table row's `§3.X shadow-graph implementation` forward-pointer is updated to `§3.8 Shadow-graph implementation strategy`. *(QA reads the L5 table row in §3.1.15 — currently references `§3.X`.)*
12. ALL stale "forthcoming algo-registry SPEC-revision drop" (and equivalent "future algo-registry SPEC-revision drop") forward-pointer wording is replaced with context-appropriate cross-references to §4.3 / §4.3.3 / §4.10. 5.6 IS the drop these pointers waited on; cascade discipline closes every forward-pointer the landing drop owns. The builder must update ALL SEVEN sites (primary match signal is the wording pattern; line numbers are navigation aids as of 2026-05-15 SPEC state):

   | Line (nav) | Section | Stale wording pattern | Replacement cross-ref target |
   |---|---|---|---|
   | ~255 | §3.1.3 sub-axis registry table (`trust.algo_provenance_allowlist` row Notes) | "forthcoming algo-registry SPEC-revision drop" | §4.3 committed format (`<algo-name>@<semver>` or `human-curated`) |
   | ~273 | §3.1.3 trust sub-axis behavioral rules | "forthcoming algo-registry SPEC-revision drop" | §4.3 committed format (`<algo-name>@<semver>` or `human-curated`) |
   | ~1266 | §7.4 cross-artifact concept-edge resolution | "deep semantics in a future algo-registry SPEC-revision drop" | §4.3 / §4.10 deep semantics |
   | ~1289 | §7.6 algorithm registry entries clause | "deep detail in a future algo-registry SPEC-revision drop" | §4.3 deep detail |
   | ~1299 | §7.6 ownership statement (`output_mode` field) | "deep detail in a future algo-registry SPEC-revision drop" | §4.3 / §4.3.3 |
   | ~1303 | §7.7 `model_keypath` field shape clause | "deep detail in a future algo-registry SPEC-revision drop" | §4.3 / §4.3.3 |
   | ~1315 | §7.7 `model_keypath` ownership scope | "a future algo-registry SPEC-revision drop specifies it" | §4.3 / §4.3.3 |

   Builder picks the most-specific cross-ref per site context (§4.3 alone for §7.4; §4.3.3 for sites naming `output_mode` or `model_keypath` specifically). *(QA reads each of the 7 sites and confirms the stale wording is gone and a cross-ref to §4.3 family is present.)*

13. §4.1 area (near line 432 in pre-build SPEC state) carries a clarifying sentence that distinguishes `metadata` (the generic open key/value annotation bag) from `algo_metadata` (algorithm-specific structured params per §4.3.3); AND §4.3.3 prose explicitly states both fields coexist on cross-artifact edges. Neither field replaces or renames the other. *(QA reads both §4.1 and §4.3.3 — confirms coexistence rule is stated in BOTH locations; confirms §4.1's `metadata` field entry is NOT removed; confirms §4.3.3's `algo_metadata` entry is present with the coexistence note.)*
14. §4.3 prose contains a one-sentence informational mention that algorithm registrations may be per-artifact-scoped (a per-graph `[graphs.<key>]` section at L3 can override the default registry entry for that graph). Full per-artifact mechanism is deferred to DROP_8. *(QA reads §4.3 — confirms the informational mention is present; confirms it does NOT attempt to specify the full per-artifact mechanism.)*

**Verification mage target:** `mage check` from `next/` (markdown-only; trivially green; same as 5.1.1-5.5.1 verification path).

## Notes

### §1. §1.1.X invariant slot pins

| Slot | Concept | Planner decision |
|---|---|---|
| `§1.1.18` | Concept canonical-ID slug stability — slug is Hylla-internal, immutable post-creation, and the exclusive cross-artifact join key; `external_refs` are auxiliary, never join keys | **Pinned here by planner** |
| `§1.1.19` | Algorithm registry replay invariant — every edge's `algo_provenance@<semver>` + `algo_metadata` is sufficient to reproduce the algorithm's result (replay semantics). Specifically: algo-entry without replay path MUST declare `replayable: false`; no silent unreplayable entries. | **Planner recommends; builder decides at SPEC-authoring time** whether replay semantics are falsifiable-invariant-strength or stay as §4.3 non-invariant prose. If builder judges yes, pin §1.1.19 and add the falsifiable form. If no, §4.3 carries it as plain text. |

### §2. Cross-drop reference audit

| Cross-cut | Originating drop | 5.6 obligation | Notes |
|---|---|---|---|
| `trust.algo_provenance_allowlist/denylist` entry format | 5.2 (deferred via "forthcoming" note) | §4.3 commits format: `<algo-name>@<semver>` or `human-curated` sentinel; builder updates ALL 7 stale-pointer sites (§3.1.3 table line ~255; §3.1.3 behavioral rules line ~273; §7.4 line ~1266; §7.6 line ~1289; §7.6 line ~1299; §7.7 line ~1303; §7.7 line ~1315) | Acceptance criterion 12 (all 7 sites enumerated) |
| `enrichment_algo_provenance` (node-level) = string pointer to algo registry | 5.3 | §4.3.3 must clarify the string format (`<algo-name>@<semver>`) that the enrichment predicate points to; no schema change to the predicate itself | Edge-level vs node-level distinction (AC 6) |
| `output_mode` field in algo-entry | 5.7 §7.6 (dispatcher behavior) + 5.6 (field shape) | §4.3.3 defines the field shape; §7.6 cross-referenced for dispatcher semantics | Acceptance criterion 5 |
| `model_keypath` field in algo-entry | 5.5 (cascade) + 5.6 (field shape) + 5.7 (resolution semantics) | §4.3.3 defines field shape; §7.7 cross-referenced for fail-loud resolution | Acceptance criterion 5 |
| Shadow-graph §3.X forward-pointer | 5.5 `shadow.config.isolate` (§5.11 line 787) + §3.1.15 L5 table (line 304) | §3.8 resolves both references | Acceptance criteria 9 + 11 |
| Concept extraction populates slug/aliases | 5.3 §4.11 | 5.3 is already closed (done 2026-05-14). The concept-extraction flow in §4.11 references §4.10 cross-graph join. After 5.6 lands, §4.11 may benefit from a mention of "concept node receives `slug` per §4.10 mechanism" — but 5.3 is closed, so any §4.11 prose update is a 5b retroactive item | Route to 5b if desired |
| Concurrent-by-construction anchors | OWNERSHIP_CONTRACT §6 (from 5.4 onward) | §4.3 (algorithm registry invocation) + §3.8 (shadow operations) both require §1.1.17/§7 cross-refs | Acceptance criteria 7 + 10 |
| §7.4 multi-artifact algo registry scoping | 5.7 §7.4 | OWNERSHIP_CONTRACT line 34 references 5.6 "algo registry per-artifact scoping." §4.3 expansion mentions per-artifact-scoped algorithm registrations as informational (full mechanics deferred to DROP_8) | Acceptance criterion 14 (informational mention AC) |
| `algo_metadata` vs §4.1 `metadata` coexistence | 5.6 new — R2 absorption of falsification 5a | §4.3.3 introduces `algo_metadata` (algorithm-specific structured params); §4.1 `metadata` (generic annotation bag) remains; both coexist; §4.1 area gains clarifying cross-ref sentence | Acceptance criterion 13 |
| `concept_id` / `slug` synonym clarification | 5.6 new — R2 absorption of falsification 5c | §4.10 carries explicit synonym statement; §4.8/§4.12/§4.13 `concept_id` field names unchanged (SYNONYM, not rename) | Acceptance criterion 8 (widened) |
| §4.2 slug-derivation / §6.9 cross-ref | 5.6 new — R2 absorption of falsification 5d | §4.2 slug derivation prose cross-refs §6.9 (shared normalization algorithm) | Acceptance criterion 2 (widened) |

### §3. YAGNI rulings

- **External ontology integration at ingest**: DEFERRED past MVP. Hylla does NOT fetch from Wikidata / DBPedia / Schema.org / MeSH / ACM CCS at ingest time. `external_refs` values are consumer-curated metadata populated via `graph_edit.update_metadata`. No Wikidata API client, no HTTP ontology fetch, no pre-populated mapping tables ship in MVP. Named in §4.10 and §4.2 text as consumer opt-in.
- **Algorithm defaults per relation_kind**: NOT SPEC-locked. §4.3.2 examples are illustrative; specific defaults (model versions, threshold values) land in algorithm-shipping drops (DROP_29+). SPEC does not name a default model or threshold.
- **`kind=ConceptAlias` concrete predicate enumeration**: defer to the concept-registry rebuild drop (DROP_9). §4.2 names the kind and the `alias-of` edge semantics; DROP_9 commits the DGraph schema for `ConceptAlias` predicates.
- **DGraph namespace implementation details of predicate-prefix**: deferred to DROP_10 (first shadow-impl drop). §3.8 commits the STRATEGY; DROP_10 validates it. If validation fails, app-layer overlay fallback activates (§3.8 names both).

### §4. 5b retroactive deferrals from 5.6 scope

- **§4.11 cross-ref to §4.10 slug semantics**: after 5.6 closes, §4.11 LLM-driven concept extraction text (currently in SPEC.md around lines 571-582) references §4.10 for the JOIN KEY concept. It may benefit from a forward-pointer to the new slug mechanism — but §4.11 is 5.3-owned text and 5.3 is closed. This is a 5b retroactive mechanical cross-ref addition into 5.3-owned text. Flag for 5b.
- **`enrichment_status` §4.1.1 predicate registration**: OWNERSHIP_CONTRACT line 75 already assigns this to DROP_5b retroactive. Not changed by 5.6.

### §5. POLYGLOT_GDD_DESIGN_NOTES.md update policy

5.6 is an absorbing drop (design notes → SPEC). The builder does NOT need to edit `POLYGLOT_GDD_DESIGN_NOTES.md` unless there is a cross-drop update note required. No such update is identified for 5.6. Builder modifies only `SPEC.md` unless an explicit cross-drop note surfaces during the build. If a note is needed, builder appends a cross-drop marker in the relevant Part V/IX/X section of `POLYGLOT_GDD_DESIGN_NOTES.md` (e.g., "Absorbed into SPEC §4.10 by DROP_5.6.1 — 2026-05-15") and reports in builder worklog.

### §6. Library choices for algo-registry package shape (interface boundary only)

The `internal/algoregistry/` package (registered in DROP_8 skeleton; 5.6 commits the SPEC interface boundary). SPEC-level commitments:
- Registration via `init()` side-effect (no explicit registration call in main; Go's init() guarantee ensures registration before any service-layer call).
- Registry lookup by `(name string, semver string)` → returns entry or `ErrAlgoNotFound` sentinel.
- No third-party registry library; registry is plain Go maps + sync.RWMutex (simplest; no YAGNI).
- Interface defined in SPEC §4.3.3; DROP_8 implements the Go interface from this contract.

These are informational for the builder; implementation details live in DROP_8. §4.3.3 names the BEHAVIOR CONTRACT (registration, lookup, version lifecycle, replay flag); DROP_8 names the Go interface shape.
