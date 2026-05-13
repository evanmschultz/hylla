# DROP_5.3 — Concept extraction LLM-driven + bottom-up cascade ORDER + code-project docs (SKETCH)

**Status:** draft 1, authored 2026-05-12 by go-planning-agent (Phase 0 SKETCH)
**Audience:** dev (sign-off on §14 locked decisions + §16 open questions) + planner subagent for Phase 1
**Source contracts:** `POLYGLOT_GDD_DESIGN_NOTES.md` Part IV (primary) + Part IX.2 (algorithm registry/re-review) + Part IX.4 (registry storage); current `SPEC.md` §3.1.3 + §4.11 + §6.3; DROP_5.2 SKETCH (shape-deferred items for 5.3); OWNERSHIP_CONTRACT.md §1 + §6.
**Branch context:** `polyglot-foundation/` worktree; SPEC.md at worktree root is the amendment target; markdown-only drop.

---

## §1. Goal

Amend `SPEC.md` to land concept-extraction LLM-driven semantics + bottom-up topological cascade ORDER + code-project docs as named scopes + re-review cadence shape + `doc_files` summary-policy rule. After 5.3:

- `SPEC §4.11` expresses the **LLM-driven concept extraction flow** (replacing the "auto-create" framing) with human-override semantics and periodic re-review cadence hook.
- `SPEC §4.1` carries a new **`algo_metadata` JSON field** on every node — a POINTER to the algorithm registry entry that produced the node's enrichment. The re-review version dimension is named here (when an algorithm version updates, nodes enriched by older versions become re-review candidates). The pointer field shape is defined in 5.3; the registry entry shape that the pointer addresses is 5.6's territory.
- `SPEC §6.3` expresses the **bottom-up topological cascade ORDER** as explicit invariants: enrichment walks the dep-graph from leaves to root; parents synthesize from their already-enriched children; merge-cascade walks ancestors only (children are never re-touched).
- `SPEC §6.6` names **code-project docs** (README.md, CHANGELOG.md, docs/*.md, CONTRIBUTING.md) as named enrichment scopes within a code project — ingested via the markdown adapter, producing doc-side passage-tier nodes with concept-edges that may cross into the code corpus.
- `SPEC §1.2.4.5` (NEW) declares the **`summary_policy.doc_files` behavioral rule** — the rule that 5.2 registered as keypath-pending-rule. Completes the §1.2.4 rule set.
- `SPEC NEW §4.X` defines the **re-review cadence** as a consumer-configurable lane with a concrete object shape — fills the shape that 5.2 registered as `capability_tier.review_cadence` (object, shape TBD).

5.3 is the third SPEC-revision sub-drop within DROP_5. It builds on 5.1's kind catalog (concept-edges reference kinds from §6.2) and 5.2's sub-axis registry (`review_cadence` keypath registered there, shape resolved here). 5.7 (concurrent-by-construction) builds on 5.3's §6.3 ORDER: 5.7's §7 Execution Model anchors to 5.3's order as the dep-constraint graph the ready-queue scheduler respects.

---

## §2. Boundary invariants — what 5.3 does NOT do

Each excluded item has a named owner. Naming fences here resolves scope-leakage attacks at sketch-QA.

- **§2.1 No concurrent execution model.** The cascade ORDER (5.3) is the dep-constraint graph: "node N's enrichment waits for N's specific dep-set to be enriched." The EXECUTION MODEL — how the scheduler dispatches ready nodes concurrently, goroutine pool sizing, back-pressure, level-by-level-serial-is-forbidden — is OWNED BY 5.7 (§1.1.17 invariant + §7 Execution Model). When 5.3 SPEC text describes the ORDER, it ANCHORS to forthcoming §1.1.17 / §7 for execution semantics. See §9 + §10.

- **§2.2 No decision-maker LLM pattern for non-code corpora.** For code, the AST IS the structural boundary; no decision-maker LLM is needed. For non-code corpora (markdown docs beyond simple section-heading structure, research papers, arbitrary doc formats), a decision-maker LLM detects unit boundaries before dispatching enrichment tasks. The decision-maker LLM pattern — DM-LLM input/output contract, DM-LLM concurrency semantics, cost model, falsifiability clause — is OWNED BY 5.7 (§7.3). 5.3 anchors to forthcoming §7.3 when describing doc/paper enrichment dispatch. The code-project docs (§6.6 scope in 5.3) use the markdown adapter's AST-derived structure; they do NOT require the decision-maker LLM pattern for MVP. See §6.

- **§2.3 No concept-node identity fields.** The identity lane fields on concept nodes — `slug`, `aliases`, `external_refs` — are OWNED BY 5.6. 5.3 owns the extraction-lane fields: `algo_metadata` (pointer to algorithm registry entry), `confidence` (algorithm-emitted or human-curated score), and the cadence reference on nodes. See §4.

- **§2.4 No algorithm registry entry shape.** 5.3 defines the `algo_metadata` JSON field as a POINTER to an algorithm registry entry (the field that lives on every enriched node). The entry itself — what keys it has, how provenance lookup works, version lifecycle, replay semantics, three concrete relation_kind examples — is OWNED BY 5.6 (`internal/algoregistry/` package shape). 5.3 defines the shape of the pointer field ON THE NODE; 5.6 defines the shape of the thing the pointer addresses.

- **§2.5 No `[concepts.<id>]` config storage.** How concept-related config (e.g. custom concept taxonomy entries) is stored in the L2-L6 config cascade is 5.5's scope. 5.3 defines cadence shape and behavioral rules; 5.5 defines where the values live at each config layer.

- **§2.6 No multi-tenant dispatch quotas.** The per-tenant goroutine quotas, tenant isolation in the ready-queue, and the `scope_binding.tenant_id` sub-axis are 5.7's scope. 5.3's cascade ORDER section does not name tenants.

- **§2.7 No Go code.** SPEC.md amendments only. `mage check` from `next/` remains trivially green throughout.

---

## §3. SPEC §4.11 — reframe from "auto-create" to LLM-driven concept extraction

### §3.1 Current §4.11 framing

The current SPEC §4.11 uses "auto-create" language for concept-edge production, implying a pattern-match or rule-based approach. Design notes Part IV.1 replaces this with an explicit LLM-driven flow.

### §3.2 LLM-driven concept extraction flow

The amended §4.11 declares the following production flow:

1. During enrichment, the LLM processes each tier-1 node's summary + content + docstring.
2. The LLM identifies concept references in the block's enrichment material.
3. The LLM emits candidate concept-edges with model-reported confidence scores.
4. Hylla persists those edges with `algo_provenance=llm-concept-extraction@<model-id>@<prompt-version>` and `confidence=<model-score>`.
5. Periodic re-review (per the consumer-configurable cadence in §4.X) re-runs the LLM on a sample of edges for drift detection, on changed nodes for cascade refresh, and on user-flagged edges.
6. Human-curated overrides land as separate edges with `algo_provenance=human-curated`, `confidence=1.0`. Conflict resolution between LLM and human-curated edges follows consumer-side policy (default: human-curated wins, as `confidence=1.0` is the ceiling and `trust.algo_provenance_allowlist` can enforce preference).

The amended §4.11 text replaces any "auto-create" prose with this explicit LLM-driven enumeration.

### §3.3 Cross-language docs↔code edges

A code-project README.md mentioning a concept produces concept-edges from its passage-tier nodes to code symbols across the code corpus — Python functions, Go types, Rust structs — that share the same concept (via shared `concept_id`, the canonical slug owned by 5.6). This cross-language, cross-corpus linkage is the load-bearing value of the docs↔code ingest path (§6.6 below).

### §3.4 Operation paths in §4.11 — cross-ref requirement

The §4.11 amended text describes LLM dispatch for concept extraction. Per OWNERSHIP_CONTRACT.md §6, this is an operation path that MUST anchor to forthcoming §1.1.17 / §7. 5.3 is exempt from enforcement at its own build time (DROP_5b absorbs retroactively); the SKETCH records the anchor requirement here so the builder knows to write the forward-pointing prose. See §9 + §10.

---

## §4. SPEC §4.1 — `algo_metadata` JSON field (extraction-lane pointer)

### §4.1 What 5.3 defines

Every enriched node carries an `algo_metadata` JSON field. This field is the **extraction-lane pointer** — it is ON THE NODE (not in the registry). The field shape 5.3 defines:

```
algo_metadata: {
  algo_provenance: "<name>@<version>",     // which algorithm produced this enrichment
  algo_version: "<semver-string>",          // for fast version-inequality checks without parsing provenance string
  review_due: <boolean>,                    // true if algorithm has a newer version than the one that produced this node
  last_reviewed_at: <ISO-8601 timestamp>,   // last time this node's enrichment was confirmed valid
  review_pass: <integer>,                   // monotonic counter: 0 = original enrichment, N = Nth re-review pass
}
```

### §4.2 What 5.3 does NOT define (deferred to 5.6)

The registry ENTRY the `algo_provenance` field points to — its shape, version lifecycle, deprecation flag, replay contract, the three concrete `relation_kind` algorithm examples — is 5.6's scope. The POINTER field (what lives on the node) is opaque toward the registry; it carries only the string key needed to look up the entry. 5.3 does not constrain how the registry stores or organizes entries.

### §4.3 Re-review version dimension

`review_due = true` is set by Hylla when the algorithm registry (5.6) records a newer version of the algorithm than the one captured in `algo_version`. This gives Hylla an efficient re-review query: `WHERE algo_metadata.review_due = true` returns all nodes whose enrichment algorithm has been updated. The periodic re-review cadence (§4.X defined in §7 below) samples from this set.

### §4.4 `confidence` field location

The `confidence` field (float 0.0–1.0, algorithm-emitted or human-curated) already exists in SPEC §4.X (existing concept-edge structure). 5.3 does not move or rename it. The `trust.confidence_threshold` sub-axis (5.2) filters on this field.

### §4.5 Operation paths in §4.1 — cross-ref requirement

The `algo_metadata` field is read and written during DB writes (node enrichment) and DB reads (re-review query). Per OWNERSHIP_CONTRACT.md §6, these are operation paths requiring §1.1.17 / §7 anchor. DROP_5b absorbs retroactively. See §9 + §10.

---

## §5. SPEC §6.3 — bottom-up topological cascade ORDER + merge-cascade-walks-ancestors-only

### §5.1 What §6.3 currently says

Current SPEC §6.3 covers DTO-neutrality of the enrichment pipeline. Design notes Part IV.2-IV.3 replace and extend this with explicit topological-order invariants.

### §5.2 Bottom-up topological ORDER definition

Amended §6.3 declares:

**Level assignment** (per dep-graph topology):
- Level 0: nodes with NO project-internal dependencies (only stdlib, external imports, or no deps). These are leaves.
- Level 1: nodes whose ONLY internal deps are Level-0 nodes.
- Level N: nodes whose dep-set includes Level-(N-1) nodes but no Level-N+ nodes.
- Project root aggregates last, after all deps are enriched.

**ORDER invariant**: parent enrichment MUST NOT begin until ALL of a parent's dep-set is in status `enriched`. This is the dep-constraint graph. Each parent's LLM context includes the already-enriched summaries of its children — bottom-up context is the point.

**Critical 5.3/5.7 boundary sentence**: the ORDER is the dependency constraint graph. The EXECUTION MODEL — how many nodes are dispatched concurrently, goroutine pool sizing, ready-queue semantics, the rule that level-by-level-serial dispatch is forbidden — is defined in forthcoming §1.1.17 and §7. The ORDER section does not define execution; it defines the constraint that execution must respect.

### §5.3 Merge-cascade walks ancestors only

When block X (at Level K) merges into live:
- **Ancestors regenerate enrichment**: Level K+1, K+2, ..., project root regenerate summaries because their children-summary inputs changed.
- **Children are NEVER re-touched**: X's children are at Level K-1 and below, independent of X's content. Re-touching children would be a wasted LLM call.
- **Concept-edges emit from the level they are stated**: when X's enrichment produces concept C, the C-edge originates at X. Ancestors do not re-emit X's concept-edges. This prevents the same concept from proliferating up the entire ancestor chain as duplicates.
- **Cost bound**: O(depth × LLM-call-cost) per changed node. Depth ≤ ~6 typically (block → file → package → module → project). Acceptable at the per-PR incremental ingest scale.

### §5.4 AST IS the decision for code corpora

For code corpora, the AST provides structural unit boundaries — no decision-maker LLM is needed to chunk the corpus before enrichment dispatch. The decision-maker LLM pattern (for non-code corpora that lack AST boundaries) is 5.7's §7.3. 5.3's cascade ORDER section applies to code corpora natively. Doc-corpus enrichment (README.md, CHANGELOG.md) uses the markdown adapter's AST-derived section boundaries and participates in the same cascade ORDER.

### §5.5 Operation paths in §6.3 — cross-ref requirement

Cascade walking is an operation path enumerated in OWNERSHIP_CONTRACT.md §6. All §6.3 text describing the cascade walk MUST anchor to forthcoming §1.1.17 / §7 for execution semantics. DROP_5b absorbs retroactively. See §9 + §10.

---

## §6. SPEC §6.6 — code-project docs as named enrichment scopes

### §6.1 Current §6.6 state

After 5.1, SPEC §6.6 names the doc-format table (Markdown, HTML, RST, plain text for MVP; AsciiDoc, LaTeX etc. post-MVP) and the research-spike drop as implementation gate. 5.3 extends §6.6 to name code-project doc files as a NAMED SCOPE alongside research-paper artifacts.

### §6.2 Named scope definition

The following files within a code project are declared as named enrichment scopes in §6.6:

- `README.md` (and `README`, `README.rst`, `README.txt` variants)
- `CHANGELOG.md` (and `CHANGELOG`, `HISTORY.md`)
- `docs/*.md` (recursive; any Markdown under a `docs/` directory)
- `CONTRIBUTING.md`

These scopes are **automatic in-scope** when a code project is ingested — they are not separate artifact registrations. They ride the markdown adapter (per §6.6's doc-format table) and produce passage-tier nodes (tier-1 `Section`, `Heading`, `Paragraph`) per §6.2's doc-side tier catalog.

### §6.3 Cross-linking behavior

Concept-edges produced from code-project doc files MAY cross into the code corpus. Example: README.md's "Authentication flow" section produces a concept-edge to `func AuthHandler()` in the Go code via the shared concept slug `authentication-flow`. The join key is the concept's canonical slug (5.6's territory); 5.3 names the BEHAVIOR (doc nodes participate in concept-edge production and may cross into code via shared concept_id).

### §6.4 Scope boundary: doc ingestion dispatch

Dispatching the markdown adapter to process these doc files is an operation path (doc/paper enrichment dispatch per OWNERSHIP_CONTRACT.md §6). 5.3 names the SCOPE; 5.7 anchors the DISPATCH semantics. See §9 + §10.

### §6.5 Relationship to IV.4b doc_files summary lane

The `summary_policy.doc_files` rule (§8 below) governs whether doc-file passage nodes get their own LLM summary call vs concept-extraction-only. The §6.6 scope definition is orthogonal to the summary rule — §6.6 defines what files are in scope; the summary rule defines what runs on them.

---

## §7. NEW §4.X — re-review cadence as consumer-configurable lane

### §7.1 What 5.2 deferred

5.2 registered `capability_tier.review_cadence` with type `object` and default `consumer-defined`, with shape explicitly deferred to 5.3. 5.3 now fills the shape.

### §7.2 Design evidence

Design notes Part IX.2 gives three load-bearing reasons the re-review cadence matters:
- Per-domain customization (different embedder versions suit different domains; cadence enables per-domain comparison).
- Replaceable algorithms: old edges keep their `algo_provenance`; new edges carry the new version. Querying "only edges from algorithm v0.4.0+" evaluates new versus old without big-bang re-ingest.
- Trust-tier filtering by `algo_provenance`: consumers can restrict to human-curated edges only.

Design notes Part XI.2 explicitly flags "Re-review cadence sub-axis API — exact shape of consumer config" as an open question. 5.3 is the owner; this SKETCH resolves it.

### §7.3 Concrete cadence shape recommendation

The `capability_tier.review_cadence` object has the following schema:

```
review_cadence: {
  mode: enum {
    continuous,            // re-review any node with review_due=true as soon as it surfaces
    on-write,              // re-review when the node's source content changes (merge-cascade trigger)
    scheduled,             // periodic sampling pass at configured interval
    disabled,              // no re-review; new algorithm versions only mark review_due=true, don't trigger
  },
  // mode=scheduled only:
  interval: string,         // ISO 8601 duration; e.g. "P7D" (weekly), "P1D" (daily)
  sample_rate: float,       // 0.0–1.0; fraction of review_due=true nodes sampled per scheduled pass
  // applies to all modes:
  min_confidence_delta: float,  // 0.0–1.0; skip re-review if algo_confidence delta vs old value < threshold
                                //   (avoids expensive re-review when new algorithm version produces similar confidence)
  algo_scope: list of string,   // empty=all algorithms; non-empty=only re-review nodes produced by listed algos
                                //   format: "<algo-name>" (matches any version) or "<algo-name>@<semver>" (exact version range)
                                //   entry format TBD at 5.6 algo-registry landing per §14.1
}
```

**Default value** (the built-in when `review_cadence={}` is unset or empty):
- `mode: disabled` — no automatic re-review. Consumer opt-in only.
- All other keys absent (not applicable when mode=disabled).

**Rationale for `disabled` as default**: automatic re-review triggers LLM calls. An opt-out default prevents surprise cost for consumers who have not considered their cadence policy. A consumer that wants re-review must explicitly configure `mode`.

### §7.4 Mode semantics

- **`continuous`**: the enrichment pipeline checks `review_due=true` as a filter on any node it processes. Effectively: re-review is a background pass that runs whenever capacity exists and `review_due=true` nodes are in the queue. Anchors to §1.1.17 / §7 for scheduling; see §9.
- **`on-write`**: the merge-cascade (§6.3) triggers re-review only on nodes whose source content changed. Re-review is folded into the merge walk. Cheaper than continuous; captures the most important cases.
- **`scheduled`**: a periodic sweep samples `sample_rate` fraction of `review_due=true` nodes at `interval` cadence. Designed for large corpora where full continuous re-review is too expensive but drift detection matters on a weekly/monthly basis.
- **`disabled`**: `review_due=true` is set on nodes by the registry version check, but no automatic enrichment re-run occurs. A consumer can query `WHERE algo_metadata.review_due = true` and trigger manual re-review via their own tooling.

### §7.5 New §4.X section placement

The new §4.X section lands immediately after §4.3 (algorithm registry). Its content: the cadence shape schema from §7.3, mode semantics from §7.4, and the cross-ref to §3.1.3's `capability_tier.review_cadence` keypath (which is how consumers configure this per-spawn).

---

## §8. NEW §1.2.4.5 — `summary_policy.doc_files` rule

### §8.1 What 5.2 deferred

5.2 registered `capability_tier.summary_policy.doc_files` in the §3.1.3 table with note "Rule definition pending §1.2.4.5 (forthcoming in a subsequent SPEC-revision drop)." 5.3 is that subsequent drop. This rule becomes §1.2.4.5, joining §1.2.4.1-§1.2.4.4 (all landed in 5.1).

### §8.2 Rule definition

**§1.2.4.5 `doc_files` summary lane** — For passage-tier nodes produced from doc-format enrichment scopes (code-project docs per §6.6, research papers, doc corpora per §6.6):

The default behavior is **`summary_long_only`**: LLM summary call runs on `kind=Section` nodes (chapter-level, long-form), skips on `kind=Paragraph` and below (terse units). Concept-tag extraction runs everywhere regardless of this rule. Embedding runs everywhere regardless of this rule.

Configurable per consumer via the `summary_policy.doc_files` tuple keypath (§3.1.3):
- **`summary_long_only` (DEFAULT)**: summary on `kind=Section`; skip on `kind=Paragraph` and more-granular kinds. For most code-project doc consumers, section-level summaries provide enough signal without bloating storage with paragraph summaries.
- **`summary_all`**: LLM summary on every passage-tier node regardless of kind. Research-paper consumers that want Theorem-level AND Paragraph-level summaries use this.
- **`concept_extraction_only`**: skip ALL LLM summary calls on doc-format nodes; run only concept-extraction pass. Reduces cost significantly; loses the semantic summary on Section nodes. Suitable when the doc corpus is large and concept-edge production is the only goal.
- **`disabled`**: no LLM activity on doc-format nodes at all. Not even concept-extraction. The doc-corpus nodes are structural-only in the graph.

### §8.3 Composition with other summary-policy rules

`summary_policy.doc_files` composes with the existing §1.2.4 rules:
- `summary_policy.per_kind` (§1.2.4.3) OVERRIDES the `doc_files` rule per kind. A consumer using `doc_files=summary_long_only` but setting `per_kind: { Paragraph: true }` gets paragraph-level summaries despite the long-only default.
- The token-count floor (§1.2.4.1) applies ON TOP of the `doc_files` rule: even if `doc_files=summary_all`, a `Paragraph` node below 50 tokens still skips the LLM call.
- Tier-2 always skip-summary (§1.2.4.4) overrides `doc_files=summary_all`: doc-side tier-2 nodes (Citation, Equation, Figure, Table, CodeBlock) skip LLM summary regardless.

### §8.4 SPEC text placement

The §1.2.4.5 rule joins the existing §1.2.4 block in SPEC §1.2.4. It follows §1.2.4.4 (Tier-2 always skip-summary). The "Scope fence" note at the end of §1.2.4 is updated to note that `summary_policy.doc_files` keypath is now live in §3.1.3 with the rule definition here in §1.2.4.5.

---

## §9. Cross-sub-drop fences — explicit §-anchor cross-references

This section catalogues every concept 5.3 SPEC text touches that is owned by another sub-drop, with the required cross-ref anchor form.

### §9.1 Concept-node identity fields → 5.6

5.3 SPEC text does not define `slug`, `aliases`, or `external_refs` on concept nodes. When 5.3 SPEC text says "the concept's canonical slug is the join key," it cross-references §4.10 (forthcoming 5.6 §4.10 amendment) for the identity mechanism. Acceptable anchor form: *"Cross-artifact concept linkage uses the canonical slug per §4.10."*

### §9.2 Algorithm registry entry shape → 5.6

5.3's `algo_metadata` field (§4) carries the pointer string `algo_provenance`. The entry shape — what `internal/algoregistry/` stores at that key — is §4.3's territory (forthcoming 5.6 §4.3 amendment). Acceptable anchor form: *"The `algo_provenance` string references an algorithm registry entry per §4.3."*

### §9.3 Concurrent enrichment execution → 5.7 (§1.1.17 + §7)

Every 5.3 SPEC section that describes an operation path requiring concurrent execution MUST include an anchor. The operation paths in 5.3 scope:

| 5.3 operation path | Required anchor |
|---|---|
| LLM dispatch for concept extraction (§4.11) | *"LLM concept-extraction dispatch is concurrent per §1.1.17 and §7."* |
| Cascade walking (§6.3 ORDER) | *"The cascade ORDER is the dep-constraint graph; concurrent execution of ready nodes is per §1.1.17 and §7."* |
| Doc-corpus enrichment dispatch (§6.6 + §4.X) | *"Doc-corpus enrichment dispatch is concurrent per §1.1.17 and §7."* |
| Re-review cadence dispatch (§4.X + new §4.X) | *"Re-review enrichment dispatch follows the execution model per §1.1.17 and §7."* |
| DB reads / writes in re-review pass (§4.1 `algo_metadata`) | *"DB reads and writes for re-review are concurrent-safe per §1.1.17 and §7."* |

**Timing of anchors**: 5.3 is exempt from enforcement at its own build time (5.7 has not landed; §1.1.17 and §7 are forthcoming). DROP_5b absorbs these anchors retroactively with mechanical orch-direct edits per OWNERSHIP_CONTRACT.md §5. The builder does NOT need to write the final §-anchor text; they write the forward-pointing prose ("per forthcoming §1.1.17 and §7") that DROP_5b will finalize.

### §9.4 Multi-tenant dispatch → 5.7

The `scope_binding.tenant_id` sub-axis and per-tenant goroutine quotas are 5.7's scope. 5.3 SPEC text does not reference tenant isolation; the cascade ORDER is tenant-agnostic (the ORDER is a property of the dep graph, not of tenant identity).

### §9.5 Config storage for `review_cadence` values → 5.5

The TOML-layer storage location for `review_cadence` object values (L2 project config, L3 per-graph config, etc.) is 5.5's config cascade. 5.3 declares the shape; 5.5 declares where it lives. Acceptable anchor form: *"Storage and config-layer resolution for `review_cadence` follows the config cascade per §3.1.X."*

### §9.6 Decision-maker LLM for non-code doc boundaries → 5.7

Code-project docs (README.md, CHANGELOG.md, docs/*.md) ingested in §6.6 use the markdown adapter's section-heading AST as structural boundaries — they do NOT require a decision-maker LLM. For non-code corpora that lack reliable section boundaries (raw-text doc dumps, PDFs, heterogeneous archives), the DM-LLM pattern is 5.7's §7.3. 5.3 SPEC text for §6.6 does NOT describe the DM-LLM pattern; it names the scope and notes that ad-hoc non-structured-doc corpora anchor to §7.3 for unit-boundary detection.

---

## §10. Cross-ref discipline application — operation-path enumeration

Per OWNERSHIP_CONTRACT.md §6, every 5.3 SPEC text section touching an operation path below must anchor to §1.1.17 / §7.

| Operation path (OWNERSHIP_CONTRACT.md §6) | Appears in 5.3 SPEC? | Required anchor | Status |
|---|---|---|---|
| LLM dispatch (concept extraction, summarization) | YES — §4.11 concept extraction | `§1.1.17` + `§7` | DROP_5b absorbs |
| Cascade walking (bottom-up topological walk) | YES — §6.3 | `§1.1.17` + `§7` | DROP_5b absorbs |
| Doc / paper enrichment dispatch | YES — §6.6 + §4.X | `§1.1.17` + `§7` | DROP_5b absorbs |
| Writes to DGraph (algo_metadata, re-review results) | YES — §4.1 | `§1.1.17` + `§7` | DROP_5b absorbs |
| Reads from DGraph (re-review query by review_due) | YES — §4.3 | `§1.1.17` + `§7` | DROP_5b absorbs |
| Structural parsing (tree-sitter invocation) | INDIRECT — §6.6 uses markdown adapter | `§1.1.17` + `§7` | DROP_5b absorbs |
| Algorithm registry invocation | YES — §4.1 algo_metadata pointer | `§1.1.17` + `§7` | DROP_5b absorbs |

**None of the above require 5.3 to block on 5.7**: the cross-refs are FORWARD POINTERS that DROP_5b adds mechanically. 5.3 SPEC text uses "per forthcoming §1.1.17 and §7" formulation as the forward pointer.

**5.4-onward enforcement note**: per OWNERSHIP_CONTRACT.md §6, plan-QA falsification on 5.4 / 5.5 / 5.6 / 5.7 and all post-DROP_5 SPEC-amending drops MUST attack missing cross-refs as substantive findings. 5.3 is the last sub-drop in the exempt window.

---

## §11. §1.1.X invariant slot check

5.3 does NOT claim a new §1.1.X invariant slot.

**Rationale**: The cascade ORDER (bottom-up topological traversal) is a §6.3 architectural property, not a falsifiable performance-or-safety invariant at the §1.1.X level. The falsifiable invariant for concurrent ORDER enforcement is §1.1.17 (owned by 5.7): "level-by-level serial dispatch is forbidden." 5.3's contribution is the ORDER itself (the dep-constraint graph); 5.7's §1.1.17 makes it falsifiable from a concurrency-enforcement standpoint.

Concept-extraction being LLM-driven is a behavioral design choice, not a falsifiable SPEC invariant at the §1.1.X level.

**Slot table check (per C4 build-time rule)**: builder MUST verify the §1.1.X slot list at build time. As of this SKETCH (2026-05-12):
- §1.1.11-§1.1.13: LANDED (5.1).
- §1.1.14: reserved (5.4).
- §1.1.15: reserved (5.5).
- §1.1.16: LANDED (5.2 build active 2026-05-12).
- §1.1.17: reserved (5.7).
- §1.1.18+: reserved (5.6).

5.3 adds NO new slot. Builder runs `grep -nE '^- \*\*§1\.1\.[0-9]+' SPEC.md` at build time to verify no collision.

---

## §12. Droplet sizing recommendation

**Single droplet 5.3.1.** The entire 5.3 scope is one SPEC.md diff in one builder pass.

**Rationale** (per DROP_5.1 §14.1 + DROP_5.2 §12 precedent):

- SPEC-amendment drops are markdown-only. The single file under change is `SPEC.md`.
- The change touches multiple §s (§4.11, §4.1, §6.3, §6.6, new §4.X, §1.2.4.5 addition) but they are all part of one coherent narrative: concept-extraction → cascade ORDER → docs-as-scopes → cadence shape → doc_files rule. Splitting these across droplets would require same-file `blocked_by` coordination with no quality gain.
- Build-QA falsification's section-by-section attack covers all §s regardless of droplet count. Regressions in §6.3 won't be missed just because §4.11 also changed.
- The scope is bounded: no new §1.1.X slots; no Go code; no new top-level SPEC sections beyond §4.X. The diff is larger than 5.2's (more §s touched) but still concentrated.

**Exception trigger**: if build-QA finds the single-droplet is producing ambiguous QA verdicts (QA fails §6.3 but passes §4.11, making the fix unclear), split into two droplets: 5.3.1a (§4.11 + §4.1 + §1.2.4.5 + new §4.X) and 5.3.1b (§6.3 + §6.6), with 5.3.1b blocked by 5.3.1a. Planner decides at Phase 1.

### §12.1 Droplet 5.3.1 — SPEC.md amendments

- **Paths:** `SPEC.md` (worktree root).
- **Packages:** — (markdown only).
- **Acceptance:** each of §3-§8 above lands in SPEC.md per its specification; sentinels in §13 below pass mechanically.
- **Blocked by:** — (5.2 must be done per sequential ordering; single droplet, no sibling blocker).

---

## §13. Acceptance sentinels

Mechanical verification of the SPEC.md diff. All sentinels use SPEC §-anchors only — no workflow drop-IDs (C1 rule).

### §4.11 reframe checks

- **§13.1** `grep -E 'algo_provenance=llm-concept-extraction' SPEC.md` returns ≥1 match in §4.11 prose. Builder commits the exact literal phrase `algo_provenance=llm-concept-extraction` as the provenance string value format for LLM-extracted concept-edges.

- **§13.2** `grep -E 'human-curated' SPEC.md` returns ≥2 matches (one in §4.11 for override semantics, one in §4.1 or §4.3 area where algo_provenance allowlist examples appear). Confirms human-curated override framing landed.

- **§13.3** `grep -E 'review_due' SPEC.md` returns ≥1 match in §4.1 prose. Confirms the review-due dimension on the algo_metadata field.

### §4.1 algo_metadata field checks

- **§13.4** `grep -E 'algo_metadata' SPEC.md` returns ≥3 matches (one in §4.1 field definition, one in §4.11 flow prose, one in §3.1.3 or §4.3 cross-ref area). Confirms the field is named consistently.

- **§13.5** `grep -E 'algo_version' SPEC.md` returns ≥1 match in §4.1. Confirms the pointer field shape includes the version dimension.

- **§13.6** `grep -E 'review_pass' SPEC.md` returns ≥1 match. Confirms the monotonic review counter field.

### §6.3 cascade ORDER checks

- **§13.7** `grep -E '(bottom-up|topological).{0,30}(order|ORDER|cascade)' SPEC.md` returns ≥1 match in §6.3 or its subsections.

- **§13.8** `grep -E 'merge.{0,20}(ancestor|ancestors).{0,30}(only|walk)' SPEC.md` OR `grep -E '(walks|walk).{0,20}(ancestor|ancestors).{0,30}(only|exclusively)' SPEC.md` returns ≥1 match. Confirms the ancestor-walk-only invariant of the merge cascade.

- **§13.9** `grep -E 'children.{0,30}never.{0,30}re-touch|NEVER re-touch.{0,30}children' SPEC.md` returns ≥1 match. Builder commits prose with "children are NEVER re-touched" or equivalent explicit wording.

- **§13.10** `grep -E '5.3.{0,20}7|forthcoming.{0,30}§1\.1\.17|per.{0,20}§1\.1\.17|per.{0,20}§7' SPEC.md` returns ≥2 matches in §6.3 proximity. Confirms the forward cross-ref anchors to §1.1.17 / §7 are present (per §9.3).

### §6.6 code-project docs scope checks

- **§13.11** `grep -E 'README\.md' SPEC.md` returns ≥1 match in §6.6 prose naming the code-project doc scope. (Not a sentinel for the old reference tree; specific to 5.3's §6.6 amendment content.)

- **§13.12** `grep -E 'CHANGELOG\.md' SPEC.md` returns ≥1 match in §6.6. Confirms CHANGELOG is named as an in-scope doc file.

- **§13.13** `grep -E 'CONTRIBUTING\.md' SPEC.md` returns ≥1 match in §6.6. Confirms CONTRIBUTING is named.

- **§13.14** `grep -E 'docs/\*\.md' SPEC.md` returns ≥1 match in §6.6. Confirms the glob pattern for the docs/ directory is named explicitly.

### §1.2.4.5 doc_files rule checks

- **§13.15** `grep -E '§1\.2\.4\.5' SPEC.md` returns ≥1 match. Confirms the new sub-rule is numbered.

- **§13.16** `grep -E 'summary_long_only' SPEC.md` returns ≥2 matches (one in §3.1.3 table as keypath default — from 5.2 build — and one in §1.2.4.5 rule definition). Confirms rule text landed.

- **§13.17** `grep -E 'concept_extraction_only' SPEC.md` returns ≥2 matches (one in §3.1.3 from 5.2 + one in §1.2.4.5). Confirms enum variant is in rule text.

- **§13.18** `grep -E 'summary_policy\.doc_files' SPEC.md` returns ≥2 matches (§3.1.3 keypath entry from 5.2 + §1.2.4.5 rule definition cross-ref). Confirms the keypath and rule are linked.

### §4.X re-review cadence shape checks

- **§13.19** `grep -E 'review_cadence' SPEC.md` returns ≥3 matches (§3.1.3 keypath entry from 5.2 + new §4.X shape definition + §4.1 algo_metadata connection prose).

- **§13.20** `grep -E 'continuous|on-write|scheduled|disabled' SPEC.md` returns ≥4 matches in §4.X vicinity (one match per mode enum value). Builder commits prose naming all four modes.

- **§13.21** `grep -E 'sample_rate' SPEC.md` returns ≥1 match in §4.X. Confirms the cadence object has the sampling field.

- **§13.22** `grep -E 'min_confidence_delta' SPEC.md` returns ≥1 match in §4.X. Confirms the skip-on-negligible-delta field.

### Cross-ref discipline checks (C2 / C1)

- **§13.23** No workflow drop-IDs in 5.3's SPEC additions: `git diff HEAD SPEC.md | grep -E '^\+.*(DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/)'` returns zero matches.

- **§13.24** No `v2` framing: `git diff HEAD SPEC.md | grep -E '^\+.*\bv2\b'` returns zero matches.

### Preservation checks

- **§13.25** Existing §1.1.1 through §1.1.16 still present: `grep -E '^- \*\*§1\.1\.(1[0-6]|[1-9])\b' SPEC.md` returns ≥16 matches.

- **§13.26** `mage check` from `next/` exits 0. SPEC.md edits don't touch Go code; trivially green.

- **§13.27** `git diff HEAD SPEC.md | grep -E '^\+.*§[0-9]+\.[0-9]+'` returns ≥4 matches. Confirms the 5.3 diff contains internal §-anchor cross-references (non-trivial, coherent additions).

---

## §14. Locked decisions

### §14.1 Single droplet

**LOCKED:** One SPEC.md diff in one builder pass. SPEC-amendment drops are markdown-only; same rationale as 5.1 §14.1 + 5.2 §12. Exception trigger described in §12.

### §14.2 `review_cadence` default is `mode: disabled`

**LOCKED:** The default re-review cadence mode is `disabled`. Automatic re-review triggers LLM calls; an opt-out default prevents surprise cost. This is the "primitives-not-policy" default (§1.1.4): Hylla provides the mechanism; consumers opt in to the cost.

### §14.3 `algo_metadata` field is on the node, not on the edge

**LOCKED:** `algo_metadata` lives as a field on enriched graph nodes (alongside `summary`, `embedding`, etc.), not as a separate edge type. The field is a pointer to an algorithm registry entry. This placement enables efficient `WHERE algo_metadata.review_due = true` queries over nodes. Concept-edges also carry `algo_provenance` (on the EDGE, not on the node) — these are distinct concepts: the NODE's algo_metadata records which algorithm produced the node's enrichment; each EDGE's algo_provenance records which algorithm produced that specific edge.

### §14.4 Merge-cascade children-never-re-touched is HARD

**LOCKED:** When node X merges into live, X's children (dep-set at Level K-1 and below) are NEVER re-enriched as part of the merge cascade. This is a cost-bound invariant: O(depth × cost). The only exception is if a child's OWN source content changed in the same commit (it would be its own changed node, triggering its own cascade walk). Two orthogonal triggers: content-changed → re-enrich from that node up; parent-changed → re-enrich ancestors (the existing path) but NOT the unchanged children.

### §14.5 Code-project docs use markdown adapter AST boundaries (no DM-LLM needed)

**LOCKED:** README.md, CHANGELOG.md, docs/*.md, CONTRIBUTING.md are ingested via the markdown adapter (5.1's §6.6 doc-format table). Their section headings create structural unit boundaries via AST; no decision-maker LLM is needed for these. The DM-LLM pattern (5.7's §7.3) applies to non-structured doc formats (PDFs, raw-text dumps) that lack AST-reliable boundaries. This boundary must hold in the §6.6 SPEC text.

### §14.6 `algo_scope` entry format in cadence object defers to 5.6

**LOCKED:** The `algo_scope` list inside the `review_cadence` object takes algo-reference strings in the same format as `trust.algo_provenance_allowlist`. That entry format is being defined by 5.6 (algo registry sub-drop). 5.3 names the field and its semantic (filter by algorithm) but commits the format as "per §4.3" — the same format-defers-to-5.6 pattern as 5.2's §14.15.

### §14.7 `summary_policy.doc_files` composes with `summary_policy.per_kind`

**LOCKED:** `per_kind` overrides `doc_files` at the kind level. A consumer using `doc_files=summary_long_only` but setting `per_kind: { Theorem: true }` gets Theorem-level summaries on academic-paper nodes. Composition rule: per_kind is a VETO-and-GRANT over the doc_files default — it can both grant summary for kinds the doc_files rule would skip AND deny summary for kinds the doc_files rule would include.

### §14.8 Concept-edges from doc nodes participate in the same concept canonical-ID

**LOCKED:** When a code-project doc file produces a concept-edge, it uses the same concept canonical-ID mechanism (5.6's §4.10 hybrid slug + alias table) as code-corpus concept-edges. There is no separate doc-corpus concept namespace. The join key is universal: code functions and doc sections that mention "Convex Optimization" BOTH link to `concept_id=convex-optimization`.

### §14.9 No §1.1.X slot for cascade ORDER

**LOCKED:** The bottom-up topological cascade ORDER does not warrant its own §1.1.X hard invariant in 5.3. The ORDER is an architectural property of §6.3. The falsifiable invariant for ORDER enforcement (level-by-level-serial-is-forbidden) belongs to §1.1.17 (5.7). 5.3 authors the ORDER; 5.7 makes it falsifiable.

### §14.10 No Go code in 5.3

**LOCKED:** SPEC.md amendments only.

---

## §15. Deferred items

- **§15.1 `algo_scope` entry format in `review_cadence`** — deferred to 5.6 (algo registry). 5.3 registers the field name + semantic; format is per §4.3. Same pattern as 5.2's `trust.algo_provenance_allowlist` format deferral.

- **§15.2 Concept canonical-ID mechanism** — deferred to 5.6 (§4.10 hybrid slug + alias table). 5.3 names the join-key concept but does not define the canonical-ID mechanism. Cross-refs from §3.3, §6.3, §6.6 in 5.3 SPEC text use "per §4.10" anchors.

- **§15.3 Algorithm registry entry shape** — deferred to 5.6 (§4.3). 5.3 defines the `algo_metadata` pointer field on the node; 5.6 defines the registry entry the pointer addresses.

- **§15.4 Config storage for `review_cadence` values** — deferred to 5.5. How `capability_tier.review_cadence` values live at L2-L6 config layers, and the DGraph mirror representation of cadence config, is 5.5's scope.

- **§15.5 Decision-maker LLM for non-structured docs** — deferred to 5.7 (§7.3). Code-project docs (§6.6) use markdown AST; the DM-LLM pattern for raw non-structured doc corpora is 5.7's scope.

- **§15.6 Per-tenant cadence isolation** — deferred to 5.7. The `review_cadence` shape is tenant-agnostic in 5.3. Per-tenant cadence configuration (different intervals per tenant) interacts with 5.7's multi-tenant dispatch model; 5.5 carries the config-layer storage.

- **§15.7 Re-review engine implementation** — deferred to DROP_30+ per design notes Part XII.2. 5.3 defines the SPEC contract (cadence shape + trigger semantics); DROP_30+ implements the Go code for the re-review engine.

- **§15.8 DROP_5b retroactive cross-ref absorption** — the §1.1.17 / §7 forward-pointer anchors in 5.3's SPEC text are finalized by DROP_5b with mechanical orch-direct edits, not by 5.3's builder. 5.3 builder writes "per forthcoming §1.1.17 and §7"; DROP_5b replaces the "forthcoming" qualifier with the landed §-anchor.

---

## §16. Open questions for dev discussion at sketch-QA

The following questions are unresolved at SKETCH authoring time. Dev sign-off needed before planner Phase 1.

**Q1 — `review_cadence` mode: `on-write` vs merge-cascade integration:**
The `on-write` mode folds re-review into the merge cascade. Does this mean: (a) re-review is triggered synchronously during the merge walk (adds latency to merge), or (b) the merge walk marks nodes as re-review candidates and a background job picks them up? Option (b) is the safer architecture (non-blocking merge) but requires separate machinery. Dev call needed on whether `on-write` is synchronous or background. Recommendation: (b) background, keeping merge-cascade fast.

**Q2 — `algo_metadata` as a field on the node vs as a separate "meta-node":**
Current proposal (§14.3): `algo_metadata` is a JSON field on the enriched node. An alternative: make it a separate `kind=NodeProvenanceMeta` node with edges to the enriched node, enabling richer querying. Trade-off: JSON field is simpler, DGraph-queryable by field; separate node enables graph-walk queries ("which nodes were enriched by algorithm X?") more naturally but adds node count. §14.3 locks the JSON-field approach; this lock can be revisited if 5.6 algo-registry design needs the graph-walk approach.

**Q3 — `summary_policy.doc_files` and tier-2 doc nodes:**
The §1.2.4.5 rule defines behavior for passage-tier doc nodes. But §6.6 doc files also produce tier-2 nodes (Citation, Equation, Figure, Table, CodeBlock per §6.2 doc-side tier-2). The §1.2.4.4 tier-2 always-skip-summary rule already covers these. Does `doc_files=summary_all` override tier-2 skip for doc-tier-2 nodes? Recommendation: NO — §1.2.4.4 is unconditional and takes precedence. `doc_files=summary_all` applies to TIER-1 doc nodes only. Dev confirm?

**Q4 — `review_cadence` as a top-level §4.X section vs a sub-clause of §4.3:**
Current proposal: new §4.X immediately after §4.3 (algorithm registry). Alternative: fold cadence as a sub-section of §4.3 (§4.3.5 or similar). The sub-section approach is tighter (cadence is inherently tied to algorithm versioning). The new §4.X approach is cleaner for cross-referencing from §3.1.3. Recommendation: new §4.X per OWNERSHIP_CONTRACT.md §1's row assignment. Dev confirm section placement?

**Q5 — What is the exact §4.X number?**
Design notes Part XII.3 names `§4.X (NEW) — Re-review cadence as consumer-configurable lane`. The builder must pick the next available §4.N slot in SPEC.md at build time. As of SKETCH authoring, §4 ends at §4.13 per current SPEC. If 5.2 build lands before 5.3 build, §4.X will be §4.14. Builder runs `grep -nE '^### §4\.[0-9]+' SPEC.md` at build time and claims the next slot. No dev call needed; builder-slot-claim per C4 rule.