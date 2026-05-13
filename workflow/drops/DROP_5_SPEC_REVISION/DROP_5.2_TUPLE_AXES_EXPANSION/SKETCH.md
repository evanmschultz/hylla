# DROP_5.2 — Tuple sub-axes expansion (N-axis open registry) (SKETCH)

**Status:** draft 2, absorbed sketch-QA r1 mitigations 2026-05-12. Round: R2.
**Audience:** dev (sign-off on §14 locked decisions) + planner subagent for Phase 1
**Source contracts:** `POLYGLOT_GDD_DESIGN_NOTES.md` Part XIII (primary) + Parts I.2, II.3, IV.4, VII (secondary); current `SPEC.md` §3.1.3 + §1.1.7 + §1.2.4; DROP_5.1 SKETCH (structural model).
**R2 absorption log:** dev-confirmed 6 §14 locks (1.1 split, 1.2 fail-loud, 1.3-1.4 confirms, 1.5 list+map, 1.6 symmetric deny-hierarchical); orch-default fix-in-drops C4-C9 + F4-F8 + C7 + C10. See SKETCH_QA_PROOF.md and SKETCH_QA_FALSIFICATION.md for the originating QA findings.
**Closed sketch-QA:** r1 → R2 absorption
**Branch context:** `polyglot-foundation/` worktree; SPEC.md at worktree root is the amendment target; markdown-only drop.

---

## §1. Goal

Amend `SPEC.md` to graduate the 5-axis per-spawn config tuple into an **N-axis open registry** per `POLYGLOT_GDD_DESIGN_NOTES.md` Part XIII. After 5.2:

- `SPEC §3.1.3` is replaced with a comprehensive sub-axis registry table covering all 19+ named sub-axes across the `scope_binding`, `capability_tier`, `trust`, and `shadow` groups, plus the carry-forward `transport` and `tool_list` axes. Each sub-axis has a defined type, default value, and source reference.
- `SPEC §1.1.7` is amended to extend the "Token efficiency by construction" invariant with an explicit kind-filter clause: every MCP read response carries a tuple; the tuple's `kinds_allow / kinds_deny` and `language_allow / language_deny` sub-axes filter results server-side before return. No agent ever receives nodes outside its declared kind or language scope.
- Behavioral rules for scope_binding filters are codified in §3.1.3: empty allow + empty deny = unrestricted; allow + deny both populated = allow restricts, deny excludes from the restricted set; hierarchical kind resolution applies to `kinds_allow` and `kinds_deny` (a `kinds_allow=[Function]` filter includes all is-a-Function sub-kinds per §6.2's kind-registry contract).

5.2 is the second SPEC-revision sub-drop within DROP_5. It builds on 5.1's kind taxonomy (§6.2) — the `kinds_allow / kinds_deny` sub-axes filter over the catalog defined there. 5.3-5.5 build on 5.2: concept extraction (5.3), GDD file-write modes (5.4), and config cascade (5.5) all reference sub-axes registered here.

---

## §2. Boundary invariants — what 5.2 does NOT do

Each excluded item is its own sub-drop within DROP_5. Naming them resolves scope-leakage attacks at sketch-QA.

- **§2.1 No algorithm-registry deep detail.** `algo_provenance_allowlist / denylist` sub-axes are registered here as names + types + defaults. The DEEP semantics (provenance lookup mechanics, version semver comparison, replay semantics, three concrete relation_kind algorithm examples) go to 5.6.
- **§2.2 No `[tuples.<id>]` TOML config layer.** How tuple sub-axis values are STORED in L2-L6 config layers goes to 5.5 (config cascade). 5.2 declares the sub-axes; 5.5 declares where the values live.
- **§2.3 No per-tuple test-suite enumeration.** The algorithm-registry drop (5.6) and language-adapter drops (DROP_16-28) will exercise tuple paths end-to-end. 5.2 is SPEC text only; no Go code; no tests.
- **§2.4 No `review_cadence` object shape.** The exact shape of the `capability_tier.review_cadence` object (interval, sample_rate, etc.) is defined by 5.3 (concept-extraction and periodic re-review cadence). 5.2 registers the sub-axis name, type (object), and default (consumer-defined) and notes the shape is 5.3's responsibility.
- **§2.5 No shadow-graph implementation detail.** `shadow.access_mode` and `shadow.id` are carried forward as named sub-axes in the registry table. Shadow implementation semantics (DGraph predicate-prefix, merge/copy atomicity, shadow-config isolation) go to 5.6's scope per container PLAN allocation.
- **§2.6 No Go code.** SPEC.md amendments only. `mage check` from `next/` remains trivially green throughout.
- **§2.7 No DROP_5.1 scope re-do.** `summary_policy.*` sub-axes are registered in the §3.1.3 table as tuple KEYPATHS pointing at the rules already declared in §1.2.4 (5.1's work). 5.2 adds the keypath names; it does NOT re-define the rules. Cross-sub-drop scope fence: 5.1 has the rules; 5.2 has the tuple syntax.
- **§2.8 No `file_write_mode` mode semantics.** The `capability_tier.file_write_mode` sub-axis is registered in §3.1.3 with its NAME, TYPE (enum: `read-only-graph` / `shadow-metadata` / `hylla-applied`), and DEFAULT (`read-only-graph`). The SEMANTICS of each mode value (what the mode does, how Hylla behaves, when each is appropriate) live in §1.1.3 GDD primitives expansion, AUTHORED BY 5.4 per OWNERSHIP_CONTRACT.md §1. 5.2 cross-references §1.1.3 from the §3.1.3 table; 5.2 does NOT inline mode definitions. Cross-sub-drop scope fence.

---

## §3. N-axis open registry graduation — backward-compat strategy

### §3.1 Current state

`SPEC §3.1.3` today is one sentence: "The 5-axis dynamic-config tuple per spawn — transport / tool list / scope binding / capability tier / shadow. DROP_1 §5 + §8 LOCKED."

The 5-axis names are correct. The PROBLEM is that each axis lacks sub-axis decomposition. An agent receiving a per-spawn config tuple today has no SPEC-stable key names for finer-grain control — no `scope_binding.kinds_allow`, no `capability_tier.file_write_mode`, etc.

### §3.2 The graduation

Replace the single-sentence §3.1.3 with a full sub-axis registry table. The existing 5 axes are the top-level groups; sub-axes are dotted keys under each group. Existing per-spawn config consumers are NOT broken:

- **`transport`** and **`tool_list`** are carried forward as-is (top-level; no sub-axes under them). Existing consumers reading these are unaffected.
- **`scope_binding`** already had base fields (`artifact_ref`, `branch`, `path_prefix`, `node_id`, `subtree_only` per §5.1). 5.2 ADDS named sub-axes underneath (`scope_binding.kinds_allow`, `scope_binding.kinds_deny`, `scope_binding.language_allow`, `scope_binding.language_deny`). Existing consumers that only set `scope_binding.artifact_ref` are unaffected — unset sub-axes use defaults (empty = unrestricted).
- **`capability_tier`** already had the coarse `scoped-read / scoped-edit / full` enum. Sub-axes under `capability_tier.*` are ADDITIVE — unset sub-axes use defaults. Existing consumers using `capability_tier=scoped-read` continue to work.
- **`shadow`** sub-axes (`shadow.access_mode`, `shadow.id`) clarify the existing shadow axis into named fields. Backward-compat guaranteed because the existing shadow axis already existed; we are just giving its knobs STABLE KEY NAMES.
- **`trust`** is a NEW top-level group. No existing behavior changes; new sub-axes default to "unrestricted" (empty allowlist = trust all; empty denylist = deny none; confidence_threshold = 0.0 = accept all).

The result: the 5-axis stays 5 top-level groups; sub-axes enrich each group. Consumers get fine-grained control without breaking existing coarse-grained usage.

### §3.3 Open-registry semantics

The registry is OPEN: future sub-drops (5.3-5.6) or rebuild drops (DROP_16+) may register additional sub-axes under existing groups without changing the 5-group shape. The SPEC declares the registry as open-per-rebuild-drop in the same way the kind catalog (§6.2) is open-per-adapter-drop. Each new sub-axis registration names the sub-drop that introduces it.

---

## §4. scope_binding sub-axes — kind and language filter

### §4.1 New sub-axes

Four new sub-axes under `scope_binding`, per design notes Part II.2 + Part XIII:

| Sub-axis | Type | Default | Notes |
|---|---|---|---|
| `scope_binding.kinds_allow` | list of kind strings | (all) | Empty = no kind filter; allow includes is-a sub-kinds |
| `scope_binding.kinds_deny` | list of kind strings | (none) | Empty = deny none; deny excludes is-a sub-kinds |
| `scope_binding.language_allow` | list of language tags | (all) | Tags: `go`, `python`, `markdown`, etc.; empty = no filter |
| `scope_binding.language_deny` | list of language tags | (none) | Empty = deny none |

### §4.2 Behavioral rules (codified in §3.1.3 expansion)

These rules govern ALL MCP read operations (search, refs, nav, node, etc.):

- **Rule 1 — Empty allow + empty deny = unrestricted.** If both `kinds_allow` and `kinds_deny` are empty, no kind filtering applies. Same for language filters.
- **Rule 2 — Allow restricts the universe; deny excludes from the restricted set.** When `kinds_allow` AND `kinds_deny` BOTH non-empty: overlap between the two lists at the same kind name fails tuple-validate with a structured `config-error: overlapping kind in kinds_allow + kinds_deny: <kind>`. When the two lists are disjoint: `kinds_allow` restricts the universe to the declared set (plus hierarchically-resolved is-a sub-kinds); `kinds_deny` then excludes additional kinds from within that restricted set. Because the two lists are disjoint, the deny can only exclude kinds that are in the allow-set via hierarchical resolution — which is the intended use case (e.g. allow all Functions, deny Constructors). See §14.4 for the config-error semantic; see §14.5 for the hierarchical deny extension.
- **Rule 3 — Hierarchical kind resolution.** `kinds_allow=[Function]` includes `Method` (per §6.2 declared `Method is-a Function` relationship). `kinds_deny=[Abstraction]` excludes `Trait` (per §6.2 declared `Trait is-a Abstraction` relationship). Other is-a sub-kinds (additional Function sub-kinds, Pattern sub-kinds beyond MatchArm, etc.) become available as 5.6 + language-adapter drops expand the kind-registry.
- **Rule 4 — Search-result contract.** Disallowed kinds and disallowed languages never appear in MCP read results. Filtering is server-side, not consumer-side.
- **Rule 5 — graph-nav tunneling.** When `graph_nav` traversal reaches a node whose kind is filtered by `kinds_deny` or outside `kinds_allow`, that node is INVISIBLE to the traversal. Edges that pass THROUGH a filtered-kind node are "tunneled": traversal continues past the filtered intermediate to its next eligible neighbor. The consumer sees no gap in the traversal; filtered nodes are as if they do not exist.
- **Rule 6 — tools/list contract.** The dynamic-schema machinery (future DROP_21 per-spawn MCP service-layer) applies `kinds_allow / kinds_deny` when generating the advertised tool schemas. A doc-only agent (e.g. `kinds_allow=[Document, Section, Paragraph]`) never sees `kind=Class` as an advertised parameter option in `hylla.search`. This is a forward-contract in SPEC; the implementation lands at DROP_21.

### §4.3 Why the split: §1.1.7 covers tools/list filter; new §1.1.X covers search-result + graph-nav consumer-gate

The kind-filter rule SPLITS across two SPEC amendment targets (dev-confirmed 2026-05-12, option-c split per §14.2):

- **§1.1.7 amendment (tools/list filter only):** Rule 6 extends §1.1.7's token-efficiency invariant — disallowed kinds never appear in advertised tool schemas. This is genuinely token-efficiency by construction: the dynamic-schema machinery strips disallowed kind names from `tools/list` parameter docs. Amending §1.1.7 with this clause is appropriate because the token-efficiency framing is the correct motivation.
- **New §1.1.X slot (search-result + graph-nav consumer-gate invariant):** Rule 4 and Rule 5 (the graph-nav tunneling contract) describe what nodes the agent CAN OBSERVE in read responses. This is a scope-binding-invariant concern, closer to §1.1.6's "consumer-defined gating" family. Two of the three filter contracts (search-result contract and graph-nav tunneling contract) are NOT token-efficiency-shaped — they are server-side enforcement of the agent's declared kind scope. Placing this in a new §1.1.X slot gives it a clean, standalone falsification surface without bundling into §1.1.7's tools/list surface.

---

## §5. capability_tier sub-axes

### §5.1 New sub-axes

Five new sub-axes (plus the four summary_policy keypaths that are cross-references to §1.2.4 rules already in SPEC from 5.1):

| Sub-axis | Type | Default | Source |
|---|---|---|---|
| `capability_tier.file_write_mode` | enum: `read-only-graph` / `shadow-metadata` / `hylla-applied` (future) | `read-only-graph` | Part VII.3; mode semantics defined in §1.1.3 by 5.4 per OWNERSHIP_CONTRACT.md §1 |
| `capability_tier.summary_lane` | enum: `hybrid` / `pure-ingest` / `pure-agent` / `disabled` | `hybrid` | Part VII.4 |
| `capability_tier.summary_policy.token_floor` | int (0-200) | 50 | Part I.2.1 (rules in §1.2.4.1) |
| `capability_tier.summary_policy.in_code_prose` | enum: `skip` / `generate` / `generate_if_token_count > N` | `skip` | Part I.2.2 (rules in §1.2.4.2) |
| `capability_tier.summary_policy.doc_files` | enum: `summary_long_only` / `summary_all` / `concept_extraction_only` / `disabled` | `summary_long_only` | Part IV.4b; rule definition lands in 5.3 per OWNERSHIP_CONTRACT.md §1; 5.2 registers keypath only |
| `capability_tier.summary_policy.per_kind` | map of kind → boolean | (defaults per kind) | Part I.2.4 (rules in §1.2.4.3) |
| `capability_tier.review_cadence` | object | (consumer-defined) | Part IV.6 (shape defined in 5.3) |

### §5.2 file_write_mode — sub-axis registration only; semantics in §1.1.3 (owned by 5.4)

`capability_tier.file_write_mode` is registered as a sub-axis with three enum values (`read-only-graph` / `shadow-metadata` / `hylla-applied`). The behavioral SEMANTICS of each mode (what Hylla does, when each mode applies, MVP vs future) are defined in §1.1.3 GDD primitives expansion by 5.4. 5.2 only registers the sub-axis name + type + default + cross-reference to §1.1.3 for semantics. See OWNERSHIP_CONTRACT.md §1 for sub-drop boundary. See §2.8 for the boundary-invariant statement.

### §5.3 summary_lane semantics

- **`hybrid` (DEFAULT):** Agent writes `metadata.author_note` (short, ~200 char); ingest regenerates `metadata.summary` (canonical, used for embeddings). Best quality; reasonable cost.
- **`pure-ingest`:** Agent skips `author_note`; ingest is the sole summary source.
- **`pure-agent`:** Agent writes summary; ingest skips regen (cost savings; quality risk — agent summary is not regenerated on subsequent ingests).
- **`disabled`:** No summarization at all (structural-only ingest).

### §5.4 summary_policy sub-axes as tuple keypaths

IMPORTANT: the `summary_policy.*` sub-axes in the §3.1.3 table are KEYPATHS that surface the §1.2.4 RULES into the per-spawn tuple. The RULES live in §1.2.4 (authored in 5.1). 5.2 adds the NAMES by which those rules are tunable per-spawn. Do not duplicate the rule definitions in §3.1.3; instead, cross-reference §1.2.4 as the rule source.

**`summary_policy.doc_files` cross-sub-drop note:** The `doc_files` rule is NOT currently in §1.2.4 (5.1 absorbed §1.2.4.1-§1.2.4.4 from Part I.2; it did NOT absorb Part IV.4b's `doc_files` rule). The rule definition for `doc_files` lands in 5.3's §1.2.4 amendment (as a new §1.2.4.5 clause per OWNERSHIP_CONTRACT.md §1). 5.2 registers the tuple keypath only; build-QA on 5.3 verifies the rule lands. This mirrors the `review_cadence` precedent (§5.5 below): registered keypath in 5.2; shape/rule content in 5.3.

### §5.5 review_cadence as registered-but-shape-deferred sub-axis

`capability_tier.review_cadence` is registered as a sub-axis in the §3.1.3 table. Its TYPE is `object` and its default is `consumer-defined`. The SHAPE of that object (interval, sample_rate, mode, etc.) is defined by 5.3 (the concept-extraction and periodic re-review cadence sub-drop). 5.2 claims the NAME in the registry; 5.3 fills the shape detail. Build-QA on 5.3 will verify the SPEC has the shape.

---

## §6. trust sub-axes

### §6.1 New sub-axes

Three new sub-axes forming a new top-level trust group:

| Sub-axis | Type | Default | Source |
|---|---|---|---|
| `trust.algo_provenance_allowlist` | list of algo refs (format defined in 5.6 per OWNERSHIP_CONTRACT.md §1) | (all) | Part IX.2.3 |
| `trust.algo_provenance_denylist` | list of algo refs (format defined in 5.6) | (none) | Part IX.2.3 |
| `trust.confidence_threshold` | float 0.0–1.0 | 0.0 | Part IX.2.3 |

### §6.2 Behavioral rules

- **Empty allowlist + empty denylist = trust all.** No algo_provenance filtering. Default state.
- **Non-empty allowlist:** only edges whose `algo_provenance` matches an entry are returned. Each entry references an algorithm registered in `internal/algoregistry/`; the EXACT entry format (`<name>@<semver-constraint>`, wildcard syntax, etc.) is defined by 5.6's algo-registry contract per OWNERSHIP_CONTRACT.md §1. Consumers that only trust human-curated edges: `algo_provenance_allowlist=[human-curated]`.
- **Non-empty denylist:** edges whose `algo_provenance` matches an entry are excluded.
- **confidence_threshold:** edges with `confidence < threshold` are excluded. Default 0.0 = accept all. A consumer that only wants high-confidence edges: `confidence_threshold=0.8`.
- **Allowlist + denylist + threshold compose:** all three filters apply. An edge must satisfy allowlist (if non-empty) AND NOT match denylist AND have confidence ≥ threshold.

### §6.3 Scope limitation — deep algo-registry detail deferred to 5.6

The trust sub-axes reference an algorithm registry (`internal/algoregistry/`, per Part IX.4). The DEEP detail of that registry (provenance lookup mechanics, version lifecycle, replay semantics, three concrete relation_kind examples) goes to 5.6. 5.2 declares the tuple knobs; 5.6 declares the registry contract. Cross-sub-drop scope fence: 5.2 declares how agents filter by provenance; 5.6 declares how algorithms register provenance.

---

## §7. shadow sub-axes (carry-forward clarification)

### §7.1 Current state

`shadow` is one of the 5 existing axes in §3.1.3. It already has behavioral rules in §1.1.3 and §5.1. 5.2's job is to give its fields STABLE KEY NAMES in the sub-axis registry table, not to change shadow semantics.

### §7.2 Named sub-axes (carry-forward, renamed from existing text)

| Sub-axis | Type | Default | Notes |
|---|---|---|---|
| `shadow.access_mode` | enum: `none` / `read` / `write` | `none` | Per §1.1.3; existing behavior |
| `shadow.id` | str (specific shadow ID) | (newly-spawned if write mode) | Per §1.1.3 |

### §7.3 Scope boundary

Shadow IMPLEMENTATION details (DGraph predicate-prefix, merge/copy/delete atomicity, `shadow.config.isolate`, cross-namespace diff query) are 5.6's scope per container PLAN allocation. 5.2 only names these sub-axes in the registry table. No shadow behavioral changes in 5.2.

---

## §8. Carry-forward sub-axes (existing axes named in the registry)

The §3.1.3 expansion must be a COMPLETE table — existing sub-axes that already exist in §5.1's per-spawn config description need to appear in the unified table with stable key names. This gives consumers a single reference for all sub-axes.

| Sub-axis | Type | Default | Notes |
|---|---|---|---|
| `transport` | enum: `stdio` | `stdio` | Per §1.1.1; only stdio in rebuild |
| `tool_list` | list of tool names | (all registered) | Per §1.1.7 + §3.1.7; schema-rewriting strips bound params |
| `scope_binding.artifact_allow` | list of artifact_refs | (empty = all-allowed; open-world default per §11.1) | Per Part XIII + dev-call 1.5 |
| `scope_binding.version_pin` | map from artifact_ref → opaque version-string | @LATEST per listed artifact | Per Part XIII + dev-call 1.5 |
| `scope_binding.version_range` | optional map from artifact_ref → [start, end] version-string tuple | empty (point-version via `version_pin`) | Per Part XIII + dev-call 1.5 |
| `scope_binding.branch` | str | (current) | Per §5.1 |
| `scope_binding.path_prefix` | str | (none) | Per §5.1 |
| `scope_binding.node_id` | str | (none) | Per §5.1 |
| `scope_binding.subtree_only` | bool | false | Per §5.1 |
| `capability_tier.level` | enum: `scoped-read` / `scoped-edit` / `full` | `scoped-read` | Per §5.1 + §8.2 LOCKED; the coarse tier level |

Note: `capability_tier.level` is introduced here as the explicit sub-axis key for the existing coarse tier value (formerly just called "capability tier = scoped-read/scoped-edit/full"). This clarifies the distinction: `capability_tier.level` is the coarse gate; `capability_tier.file_write_mode` + `capability_tier.summary_lane` etc. are finer-grain sub-axes under the same group.

### §8.1 Opaque-typed version strings and back-ingest forward-compatibility

The version-string type for `scope_binding.version_pin` and `scope_binding.version_range` is **opaque per artifact backend**. Hylla resolves the string per-artifact-backend at query time. The SPEC does NOT constrain the version-string form — artifact backends choose their own encoding:

- Git artifacts: git hash | semver tag | branch HEAD | `@LATEST`
- Non-git artifacts (research papers, doc corpora): snapshot label | DOI+revision | ISBN+edition
- Special values: `@LATEST` (default when unset), `@<global-temporal-anchor>` (future cross-artifact time-travel)

**Distinction from graph-wide version fields:** The graph-wide `version_start` / `version_end` fields (§3.1.1 / §3.1.2) are the authoritative time-travel substrate — immutable per-edge metadata written at ingest time. The per-spawn `version_pin` overlays for query-time selection only; it is a FILTER applied on top of the graph, not a graph schema field. Both concepts are in SPEC; they are distinct and both necessary.

**Back-ingest forward-compatibility:** When a query's `version_pin` references a version NOT currently in the graph, Hylla CAN trigger back-ingest of that version. This capability is NOT built in MVP. The opaque version-string design means the tuple shape supports back-ingest without schema change when it ships.

---

## §9. §1.1.7 invariant amendment — explicit kind-filter rule

### §9.1 Current §1.1.7 text

Current SPEC §1.1.7 states: "Token efficiency by construction. The MCP must be (a) low-token to use, (b) clear / easy, (c) cover all necessary functionality without bloat, (d) dynamically generated per consumer config so agents are gate-kept by construction. Bound parameters strip from advertised schemas (DROP_1 §8.5 LOCKED schema-rewriting). Disallowed tools never appear in `tools/list`. Falsifiable: a rebuild MCP that advertises tools the agent cannot use, or accepts parameters the server already knows."

### §9.2 The amendment (option-c split)

The kind-filter rule SPLITS across TWO SPEC amendment targets (dev-confirmed 2026-05-12, per §14.2):

**§1.1.7 tools/list amendment:** Add a tools/list kind-filter sub-clause to §1.1.7 that extends the existing falsification surface. The addition says: the dynamic-schema machinery applies `kinds_allow / kinds_deny` when generating the advertised tool schemas. An agent with `kinds_allow=[Function]` never sees `kind=Class` as an advertised parameter option in `hylla.search`. This is genuinely token-efficiency by construction — disallowed kinds are stripped from the schema before it reaches the agent. The falsification sub-clause extension: *"Additionally falsifiable: a rebuild MCP `tools/list` response that advertises kind values outside the spawn's `scope_binding.kinds_allow` filter."*

**New §1.1.X slot (search-result + graph-nav consumer-gate invariant):** A new §1.1.X invariant (slot §1.1.16, TBD pinned at build time per OWNERSHIP_CONTRACT.md §2) covers the search-result contract and graph-nav tunneling contract. Every MCP read response carries a tuple; the tuple's `scope_binding.kinds_allow / kinds_deny` and `scope_binding.language_allow / language_deny` sub-axes (§3.1.3) filter nodes pre-return on the server side. An agent set to `kinds_allow=[Function]` NEVER receives `kind=Paragraph` nodes in any read response — not in search results, not in graph-nav results. Filtering is server-side by construction. The falsification clause: *"Falsifiable: a rebuild MCP read response that returns nodes of a kind outside the spawn's `scope_binding.kinds_allow` filter, OR returns nodes of a language outside `scope_binding.language_allow`, OR includes intermediate nodes of a filtered kind in a `graph_nav` traversal result (tunneling contract)."*

### §9.3 Why the split: §1.1.7 covers tools/list filter; new §1.1.X covers search-result + graph-nav consumer-gate

Design notes Part II.3 says "§1.1.7 — add explicit kind-filter rule to the token-efficiency invariant." The tools/list contract IS a token-efficiency mechanism — agents see only kinds they can act on in the advertised schema. This part of the kind-filter genuinely extends §1.1.7.

The search-result contract and graph-nav tunneling contract are DIFFERENT in character: they describe what nodes the agent CAN OBSERVE in read responses. This is a scope-binding-invariant concern, closer to §1.1.6's "consumer-defined gating" family. Placing these in a new §1.1.X slot gives the consumer-gate invariant a standalone falsification surface, preserves the separation of concerns between schema-level token-efficiency (§1.1.7) and server-side result filtering (§1.1.16), and avoids bundling three semantically distinct contracts under one §1.1.7 clause.

### §9.4 Build-time slot recheck (C4 rule)

The builder MUST re-verify §1.1.7 exists at its current location in SPEC.md before authoring the amendment. Slot collision check: `grep -nE '^- \*\*§1\.1\.[0-9]+' SPEC.md` returns the full list of existing §1.1.X clauses. As of SKETCH authoring (2026-05-12), §1.1.7 is confirmed at SPEC.md line 23 — "Token efficiency by construction." §1.1.8 through §1.1.13 also confirmed. The builder re-runs this check at build time to guard against any concurrent SPEC change.

For the new §1.1.X slot (§1.1.16, TBD): the builder verifies the slot number is still available at build time using the same `grep -nE` command above, then pins the slot in OWNERSHIP_CONTRACT.md §2 before authoring. If §1.1.16 has been claimed by a concurrent build, the builder uses the next available slot and updates the contract.

### §9.5 New §1.1.X slot content — search-result + graph-nav consumer-gate invariant

The new §1.1.X slot (slot §1.1.16, TBD pinned at build time) captures the server-side enforcement of the agent's declared kind and language scope for ALL read operations except tools/list schema:

- **Search-result contract:** Every `hylla.search`, `hylla.node`, `hylla.refs` response applies `scope_binding.kinds_allow / kinds_deny` and `scope_binding.language_allow / language_deny` server-side before returning results. The consumer never receives nodes outside their declared scope.
- **Graph-nav tunneling contract:** `hylla.graph_nav` traversal applies the same filters. When traversal encounters a node whose kind is filtered by `kinds_deny` or outside `kinds_allow`, that node is INVISIBLE to the traversal. Edges that pass THROUGH a filtered-kind node are tunneled: traversal continues past the filtered intermediate to its next eligible neighbor. The consumer sees no gap in the traversal; filtered nodes are as if they do not exist. For multi-hop chains (A → B_filtered → C_filtered → D_eligible), tunneling continues through the ENTIRE filtered chain until an eligible neighbor is reached.
- **Falsifiable:** a rebuild MCP read response that returns nodes of a kind outside the spawn's `scope_binding.kinds_allow` filter, OR returns nodes of a language outside `scope_binding.language_allow`, OR includes intermediate nodes of a filtered kind in a `graph_nav` traversal result (tunneling contract).

This invariant is distinct from §1.1.7 in that it does not reduce token count in the schema — it enforces the consumer's scope gate in real data responses.

---

## §10. Cross-ref discipline — C2 absorption (no workflow drop-IDs in SPEC)

The C2 rule from 5.1's plan-QA absorption applies here without modification:

**SPEC.md additions authored in 5.2 MUST NOT contain any workflow drop-IDs.** No `5.2`, no `DROP_5.2`, no `(per §10.10)` (that section doesn't exist in SPEC), no `(per DROP_5.2 tuple expansion)`. SPEC is a contract document; drop-IDs are workflow-internal. If a cross-reference to another SPEC section is needed, use a `§` anchor (e.g. `§6.2`, `§1.2.4`, `§3.1.7`). If a cross-reference to the design notes is needed (for internal SKETCH use only), use the Part designation — but NEVER carry Part-designations into the SPEC text itself.

**Sentinel for this discipline** (see §13): `grep -E 'DROP_5|drop-5|drop_5' SPEC.md` returns zero matches in 5.2's additions.

---

## §11. Default-value semantics across all new sub-axes

A consistent default-value doctrine governs "what does absent/unset mean" for each sub-axis category:

### §11.1 Allow-list defaults (scope_binding + trust)

- **Empty allow-list = unrestricted** (accept all). An unset `kinds_allow` does not restrict kinds. An unset `language_allow` does not restrict languages. An unset `algo_provenance_allowlist` does not restrict by provenance. This is the "open world" default: absence of an allow constraint means the constraint does not apply.

### §11.2 Deny-list defaults (scope_binding + trust)

- **Empty deny-list = deny nothing.** An unset `kinds_deny` blocks no kinds. Same for `language_deny` and `algo_provenance_denylist`. Absence of an explicit deny means nothing is denied by this axis.

### §11.3 Capability-tier defaults (capability_tier.*)

- `capability_tier.level = scoped-read` (existing default from §5.1).
- `capability_tier.file_write_mode = read-only-graph` (most conservative).
- `capability_tier.summary_lane = hybrid` (best quality default).
- `capability_tier.summary_policy.token_floor = 50` (existing default from §1.2.4.1).
- `capability_tier.summary_policy.in_code_prose = skip` (existing default from §1.2.4.2).
- `capability_tier.summary_policy.doc_files = summary_long_only` (existing default from §1.2.4).
- `capability_tier.summary_policy.per_kind = {}` (empty = use per-kind built-in defaults).
- `capability_tier.review_cadence = {}` (empty object = consumer-defined; use built-in defaults defined in 5.3).

### §11.4 Trust defaults

- `trust.confidence_threshold = 0.0` (accept all confidence levels).
- `trust.algo_provenance_allowlist = []` (unrestricted — trust all algorithms).
- `trust.algo_provenance_denylist = []` (deny nothing explicitly).

### §11.5 Shadow defaults

- `shadow.access_mode = none` (no shadow context by default, per §1.1.3 existing).
- `shadow.id = (newly-spawned)` (relevant only when `shadow.access_mode != none`).

### §11.6 Doctrine note for the builder

The defaults are part of SPEC text (§3.1.3 expansion). Each sub-axis row in the registry table must include its default column. Defaults encode the "no-op" semantics: a consumer that passes no sub-axis values for a group gets unrestricted access — the tuple does not restrict unless the consumer OPTS IN to restriction. This is the "primitives-not-policy" principle (§1.1.4) applied to the tuple: Hylla does not pre-restrict; consumers declare their gates.

---

## §12. Droplet sizing recommendation

**Single droplet 5.2.1.** The entire 5.2 scope is one SPEC.md diff in one builder pass.

Rationale (same logic as 5.1's §14.1 single-droplet decision):

- SPEC-amendment drops are markdown-only. The "file under change" is a single file (`SPEC.md`).
- The change is concentrated: one section replacement (§3.1.3 with the sub-axis table) plus one section amendment (§1.1.7 with the kind-filter sub-clause).
- Multi-droplet split would require one droplet to write the §3.1.3 table and another to write the §1.1.7 amendment — but both touch `SPEC.md`, requiring a `blocked_by` serialization. Single droplet avoids the coordination overhead with no quality loss.
- Build-QA falsification provides section-by-section attack coverage regardless of droplet count; a regression in the §3.1.3 table won't go undetected just because §1.1.7 also changed.

Trade-off acknowledged (per 5.1's §14.1 precedent): single droplet reduces QA-failure-locality. Mitigated by the sentinel suite in §13 below, which allows build-QA to verify each design decision independently.

### §12.1 Droplet 5.2.1 — SPEC.md amendments

- **Paths:** `SPEC.md` (worktree root).
- **Packages:** — (markdown only).
- **Acceptance:** each of §3-§11 above lands in SPEC.md per its specification; sentinels in §13 below pass mechanically.
- **Blocked by:** — (5.1 is done; no sibling blocker needed for a single droplet).

---

## §13. Acceptance sentinels

Mechanical verification of the SPEC.md diff. Each sentinel is a runnable grep command from the worktree root. These are SPEC §-anchor checks — no workflow drop-IDs.

### Structural checks

- **§13.1** `grep -E '^### §3\.1\.3' SPEC.md` matches (the sub-section heading is preserved or amended; it must exist at this anchor).
- **§13.2** `grep -E 'scope_binding\.kinds_allow' SPEC.md` returns ≥1 match inside §3.1.3.
- **§13.3** `grep -E 'scope_binding\.kinds_deny' SPEC.md` returns ≥1 match inside §3.1.3.
- **§13.4** `grep -E 'scope_binding\.language_allow' SPEC.md` returns ≥1 match inside §3.1.3.
- **§13.5** `grep -E 'scope_binding\.language_deny' SPEC.md` returns ≥1 match inside §3.1.3.
- **§13.6** `grep -E 'capability_tier\.file_write_mode' SPEC.md` returns ≥1 match.
- **§13.7** `grep -E 'capability_tier\.summary_lane' SPEC.md` returns ≥1 match.
- **§13.8** `grep -E 'capability_tier\.review_cadence' SPEC.md` returns ≥1 match (sub-axis registered; shape deferred to 5.3).
- **§13.9** `grep -E 'trust\.algo_provenance_allowlist' SPEC.md` returns ≥1 match.
- **§13.10** `grep -E 'trust\.algo_provenance_denylist' SPEC.md` returns ≥1 match.
- **§13.11** `grep -E 'trust\.confidence_threshold' SPEC.md` returns ≥1 match.
- **§13.12** `grep -E 'shadow\.access_mode' SPEC.md` returns ≥1 match (carry-forward sub-axis named in registry).
- **§13.13** `grep -E 'shadow\.id' SPEC.md` returns ≥1 match.

### Behavioral rule checks

- **§13.14** Empty-allow/deny default documented: Two-grep semantic-coverage check: (1) `grep -E '(empty (allow|deny)|unset (allow|deny))' SPEC.md` returns ≥2 matches in §3.1.3; (2) `grep -E '(unrestricted|no .* filter|no kind .* filter)' SPEC.md` returns ≥1 match in §3.1.3. Builder commits §3.1.3 prose using both the empty/unset phrasing and the unrestricted-outcome phrasing.
- **§13.15** Hierarchical kind resolution for filters: `grep -E '(kinds_allow|kinds_deny).{0,50}is-a|hierarchical' SPEC.md` returns ≥2 matches (covering both §4.2 behavioral prose and §11.1 doctrine prose about hierarchical resolution for allow AND deny). Builder commits both phrasings using "is-a" near `kinds_allow` in the §4.2 Rule 3 context and "hierarchical" in the §11.1 doctrine context.
- **§13.16** graph-nav tunneling contract (multi-hop coverage): `grep -E 'multi.{0,3}hop.{0,80}tunnel|tunnel.{0,80}chain|sequence of filtered|continues past.{0,50}filtered' SPEC.md` returns ≥1 match. Builder commits §3.1.3 / §1.1.16 prose that explicitly describes multi-hop tunneling behavior — the prose must address what happens when a chain of filtered intermediates is encountered (tunneling continues through the entire filtered chain until an eligible neighbor is reached).
- **§13.17** Server-side filtering invariant: `grep -E 'server-side' SPEC.md` returns ≥1 match in §3.1.3 proximity. Builder commits §3.1.3 prose to include "server-side" as a literal token describing where kind and language filters apply.

### §1.1.7 amendment checks

- **§13.18** `grep -E '^- \*\*§1\.1\.7' SPEC.md` matches (the §1.1.7 invariant heading still exists).
- **§13.19** Kind-filter addition in §1.1.7: `grep -E 'kinds_allow' SPEC.md` returns ≥2 matches (one in §3.1.3, one in §1.1.7's falsification sub-clause).
- **§13.20** Tunneling contract inside falsification clause body: two checks: (1) `grep -E 'tunneling contract' SPEC.md` returns ≥1 match; (2) the match must appear inside a falsification clause body — verify via: `grep -nE 'tunneling contract' SPEC.md` then confirm the line number falls within the §1.1.16 new-slot invariant body (not as a stray reference). Builder commits the exact literal phrase "tunneling contract" inside the §1.1.16 falsification clause, not just anywhere in SPEC.

### Cross-ref discipline check (C2)

- **§13.21** No workflow drop-IDs in 5.2's SPEC additions: `git diff HEAD SPEC.md | grep -E '^\+.*(DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/)'` returns zero matches. (Broader pattern than draft-1: catches bare numeric drop-IDs like `(per 5.2)`, lowercase forms, workflow-path references, and sub-drop prose that would leak internal structure into SPEC. This checks the DIFF not the full file — existing SPEC text from prior drops is exempt.)

### Preservation checks

- **§13.22** Existing §1.1.1 through §1.1.13 still present: `grep -E '^- \*\*§1\.1\.(1[0-3]|[1-9])\b' SPEC.md` returns ≥13 matches.
- **§13.23** `mage check` from `next/` exits 0 (trivially green; SPEC.md edits don't touch Go code).
- **§13.24** No `v2` or successor framing in 5.2's SPEC additions: `git diff HEAD SPEC.md | grep -E '^\+.*\bv2\b'` returns zero matches.

### Summary-policy cross-reference check

- **§13.25** summary_policy sub-axes cross-reference §1.2.4: `grep -E 'summary_policy\.token_floor' SPEC.md` returns ≥2 matches (one existing in §1.2.4.1, one new in §3.1.3 table). The §3.1.3 entry references §1.2.4 as the rule source — builder commits the cross-reference explicitly.

- **§13.26** Positive-confirmation that 5.2 SPEC additions contain proper §-anchors (not drop-ID-only or free-floating claims): `git diff HEAD SPEC.md | grep -E '^\+.*§[0-9]+\.[0-9]+'` returns ≥3 matches (the 5.2 additions cross-reference at least 3 existing SPEC §-anchors such as §6.2, §1.2.4, §1.1.7 to demonstrate proper internal coherence). This confirms the diff is non-trivial and uses SPEC-internal cross-references.

---

## §14. Locked decisions — Draft 1 (2026-05-12)

### §14.1 Single droplet

**LOCKED:** One SPEC.md diff in one builder pass. SPEC-amendment drops are markdown-only; the single-file constraint makes multi-droplet splits add friction without value. Same rationale as 5.1 §14.1.

### §14.2 §1.1.7 amendment + new §1.1.X slot (option-c split)

**LOCKED (dev-confirmed 2026-05-12, option-c split):** The kind-filter rule splits across §1.1.7 amendment (tools/list filter only) AND a new §1.1.X slot (search-result + graph-nav consumer-gate invariant, slot §1.1.16 TBD pinned at build time per OWNERSHIP_CONTRACT.md §2). The tools/list filter is genuinely token-efficiency by construction (dynamic-schema strips disallowed kinds from advertised tool schemas). The search-result + graph-nav consumer-gate invariant is a distinct semantic — it describes server-side enforcement of agent scope across all read operations, closer to §1.1.6's consumer-gate-enforcement family. See §9.3 for the split rationale; see §9.5 for the new §1.1.X slot content.

### §14.3 Empty allow-list = unrestricted ("open world" default)

**LOCKED:** An absent or empty `kinds_allow` imposes no kind filter. An absent `language_allow` imposes no language filter. This is the "primitives-not-policy" default: Hylla does not restrict by default; consumers opt in to restrictions via non-empty allow-lists. The alternative (empty allow-list = deny-all) would break every existing consumer that hasn't set these new sub-axes. The open-world default is the only backward-compatible choice.

### §14.4 kinds_allow ∩ kinds_deny overlap → CONFIG-ERROR (fail-loud)

**LOCKED (dev-confirmed 2026-05-12, fail-loud):** Overlapping `kinds_allow ∩ kinds_deny` is a tuple-validate CONFIG-ERROR. Hylla surfaces a structured error at tuple-load / validate / dispatch time with message `config-error: overlapping kind in kinds_allow + kinds_deny: <kind>`. No silent precedence. Matches §5.2 join-validation philosophy + standing fail-loud principle. The non-overlap case (deny names a kind NOT literally in allow but in the hierarchically-resolved allow set — e.g. `kinds_allow=[Function], kinds_deny=[Constructor]`) IS legal: `kinds_deny` restricts the hierarchically-resolved set. A kind in BOTH lists as a literal value fails-loud.

### §14.5 **LOCKED (dev-clarified 2026-05-12, REVERSAL): allow is HIERARCHICAL (per Rule 3); deny is LITERAL (does NOT propagate down is-a). User intent honored — kinds listed as distinct entities mean what they list.**

**REVERSED from draft-1 lock (2026-05-12):** The original lock said deny propagates symmetrically down the is-a hierarchy. Dev clarified: deny is LITERAL, not hierarchical. Allow stays hierarchical. The asymmetric reading matches user mental model — kinds are listed as distinct entities; users mean what they list.

**Asymmetric semantic:**
- **Allow side (UNCHANGED):** `kinds_allow=[Function]` includes `Method`, all is-a-Function sub-kinds per §6.2 Rule 3.
- **Deny side (FLIPPED):** `kinds_deny=[Function]` excludes ONLY the literal `Function` kind. Does NOT propagate to `Method` or other is-a-Function sub-kinds. To exclude a kind family, the consumer lists each member: `kinds_deny=[Function, Method, Constructor, …]`.

**Three consequence examples (§6.2 MVP is-a relationships):**
1. `kinds_allow=[Method], kinds_deny=[Function]` → LEGAL. Allow-set is `{Method}`; deny=`Function` is literal, does not reach `Method`. Returns Methods.
2. `kinds_allow=[Function], kinds_deny=[Method]` → LEGAL. Allow-set includes `Method` via hierarchy; deny literal `Method` removes it. Returns Functions except Methods.
3. `kinds_allow=[Function], kinds_deny=[Function]` → CONFIG-ERROR (literal overlap per Rule 2 — same kind string in both lists).

**Rationale for reversal:** "Principle-of-least-surprise" cuts both ways. A consumer who writes `kinds_deny=[Function]` to exclude the abstract `Function` kind — but not sub-kinds — is also expressing a coherent intent (deny the parent concept, keep the concrete sub-kinds). The literal-deny semantic is the only interpretation that makes explicit listing the authoritative source of truth. Users who want to deny a kind family must be explicit — and that explicitness is load-bearing when is-a hierarchies grow via language-adapter drops.

### §14.6 graph-nav tunneling (filtered kinds are invisible, not error; prose-only)

**LOCKED (dev-confirmed 2026-05-12):** When `graph_nav` traversal encounters a filtered node, it does NOT raise an error and does NOT stop traversal. The filtered node is invisible — edges through it are tunneled to the next eligible neighbor. This preserves the consumer's traversal flow while enforcing the kind gate. Behavior described in prose only (no named concept in SPEC for 5.2; elevate to a named concept if a later sub-drop needs to cross-reference it). The tunneling behavior is described in §9.5 (multi-hop chain semantics explicitly defined there).

### §14.7 summary_policy sub-axes are keypaths, not rule re-definitions

**LOCKED:** The §3.1.3 table rows for `capability_tier.summary_policy.*` are TUPLE KEYPATHS surfacing the §1.2.4 rules into the per-spawn config. They do NOT redefine the rules. The builder cross-references §1.2.4 from the §3.1.3 table entry; the rule text stays in §1.2.4 only. This prevents dual-maintenance of the same rule in two places.

### §14.8 trust group is NEW (no existing text changes)

**LOCKED:** `trust.*` sub-axes introduce a 6th logical group to the tuple. The existing 5 axes (transport, tool_list, scope_binding, capability_tier, shadow) are top-level groups; `trust` is a new peer. The §3.1.3 section restructuring must reflect this: the section header describes an "N-axis open registry" rather than a "5-axis tuple" and the table includes all 6 groups.

### §14.9 capability_tier.level named for the coarse gate

**LOCKED:** The existing coarse tier `scoped-read / scoped-edit / full` is renamed to `capability_tier.level` as its stable sub-axis key. Existing consumers using e.g. `--tier=scoped-read` continue to work (the coarse gate value is unchanged); 5.2 just gives it a STABLE KEY NAME in the registry table so it's clear `capability_tier.level` and `capability_tier.file_write_mode` are distinct knobs under the same group.

### §14.10 No shadow-graph semantics changes in 5.2

**LOCKED:** Shadow sub-axes (`shadow.access_mode`, `shadow.id`) are carry-forward naming only. The shadow behavioral model (auto-copy, auto-cleanup, DGraph predicate-prefix) is unchanged. DROP_10 validates the shadow-graph implementation; 5.6 adds shadow-graph implementation detail to SPEC. 5.2 names the sub-axes.

### §14.11 review_cadence shape deferred to 5.3

**LOCKED:** `capability_tier.review_cadence` is registered in the §3.1.3 table with type `object` and default `consumer-defined`. The actual shape specification (what keys the object has, what their semantics are) is authored in 5.3 alongside the concept-extraction and periodic re-review semantics. 5.2 only claims the name.

### §14.12 No Go code in 5.2

**LOCKED:** SPEC.md amendments only.

### §14.13 N-axis framing in §3.1.3 section header

**LOCKED:** The §3.1.3 section title must shift from "The 5-axis dynamic-config tuple per spawn" to "The N-axis per-spawn config tuple (open sub-axis registry)." This signals the graduation explicitly and prevents future readers from expecting exactly 5 axes. The 5 TOP-LEVEL GROUPS (transport, tool_list, scope_binding, capability_tier, shadow) plus the new trust group = 6 logical groups. Sub-axes within groups are the fine-grained registry.

### §14.14 tools/list forward-contract for kind-filter

**LOCKED:** The tools/list behavior described in §4.2 Rule 6 (dynamic schema excludes kinds outside `kinds_allow`) is declared as a FORWARD CONTRACT in §3.1.3. The implementation lands at a future per-spawn dynamic-schema MCP service-layer drop. SPEC commits the contract; the build drop commits the code. This is the same "declared-in-SPEC, implemented-in-drop" pattern as the kind-registry (§6.2) and the shadow-graph implementation (future 5.6 + DROP_10).

### §14.15 trust.algo_provenance entry format defers to 5.6

**LOCKED (dev-confirmed 2026-05-12):** `trust.algo_provenance_allowlist` and `trust.algo_provenance_denylist` entry FORMAT defers to 5.6 (algo registry sub-drop). 5.2 registers the sub-axis names + types only; entry-string format opaque until 5.6. The §3.1.3 table row notes "format defined in 5.6 per OWNERSHIP_CONTRACT.md §1" — builder does NOT commit a format spec (no `<name>@<semver-constraint>` syntax in SPEC text). See §6.1 table and §6.2 behavioral rules for the registered form.

### §14.16 scope_binding artifact selector adopts list+map form

**LOCKED (dev-confirmed 2026-05-12):** `scope_binding` artifact selector adopts Part XIII list-form `artifact_allow` (replacing single-string `artifact_ref` shape from §5.1). Per-artifact version pinning via `version_pin` map; optional `version_range` map for version-diff queries. Version-string opaque; back-ingest is forward-compatible without schema change. The §5.1 base fields `artifact_ref` (str, required) is superseded — single-artifact consumers use `artifact_allow=[<single-ref>]`. See §8 carry-forward table and §8.1 for full shape specification.

### §14.17 §3.1.3 expansion sweeps residual "5-axis" references

**LOCKED:** The §3.1.3 expansion must scrub residual `5-axis` references in SPEC.md outside historical/migration prose. After the diff, `grep -E '5-axis' SPEC.md` should return matches only in migration/historical prose contexts; the operative §3.1.3 description must use `N-axis` or `per-spawn config tuple`. Sentinel: `git diff HEAD SPEC.md | grep -E '^\+.*5-axis'` returns zero matches (new text added by 5.2 must not introduce new `5-axis` phrasing). Any existing `5-axis` references not in §3.1.3 itself that need updating (e.g. SPEC §5.1 or other sections referencing "5-axis") are part of the §3.1.3 coherence update the builder performs.

---

## §15. Deferred items

- **§15.1 `review_cadence` object shape** — registered in the §3.1.3 table as type `object` with shape TBD. Deferred to 5.3 (concept extraction + re-review cadence). Rationale: the shape depends on the cadence semantics (interval, sample_rate, drift-detection threshold, etc.) which are 5.3's design responsibility.
- **§15.2 Algorithm-registry deep detail** — `algo_provenance_allowlist / denylist` sub-axes registered as named sub-axes with entry format TBD pending 5.6 (per §14.15). The DEEP semantics (exact entry-string format, semver comparison algorithm, `@*` wildcard syntax, what happens when the referenced algorithm doesn't exist in the registry) are deferred to 5.6. Rationale: 5.6 owns the algorithm registry; the constraint syntax is most naturally specified there.
- **§15.3 Config storage for sub-axis values** — how `[tuples.<id>]` TOML sections store these sub-axis values in L2-L6 config layers is deferred to 5.5 (config cascade). Rationale: the config cascade is 5.5's scope; 5.2 declares what CAN BE configured, not where it's stored.
- **§15.4 Shadow implementation detail** — shadow.access_mode / shadow.id are named; the full implementation model (DGraph predicate-prefix, merge atomicity, isolation semantics) is deferred to 5.6 + DROP_10. Rationale: DROP_10 is the shadow validation drop; SPEC validation text accompanies the implementation validation.
- **§15.5 Mode 3 (`hylla-applied` / `hylla-applied-with-tests`)** — named as future values in the `file_write_mode` enum. Implementation deferred post-dogfood per Part VIII rationale (6-12 months of editor-adapter work; measurement required first). The name is locked now to preserve API compatibility.
- **§15.6 Per-tuple test-suite enumeration** — out of 5.2 scope entirely. Algorithm-registry and language-adapter drops exercise tuple paths in end-to-end integration tests.

---

## §16. Open questions — all resolved at sketch-QA round 1

### §16.1 Should the kind-filter rule be §1.1.7 amendment or a new §1.1.X slot?

**RESOLVED 2026-05-12: option-c split per §14.2.** The kind-filter rule splits across §1.1.7 amendment (tools/list filter only, genuinely token-efficiency) and a new §1.1.X slot (search-result + graph-nav consumer-gate, closer to §1.1.6 enforcement family). See §14.2 + §9.3 + §9.5 for the split rationale and new slot content.

**Slot-contingency note (C10 absorption):** The new consumer-gate slot is reserved as §1.1.16 in OWNERSHIP_CONTRACT.md §2. If the planner's Phase 1 needs to use "new slot" path: verify §1.1.16 is still available at build time using `grep -nE '^- \*\*§1\.1\.[0-9]+' SPEC.md`. If §1.1.16 has been claimed by a concurrent build, the builder coordinates with the orchestrator to pick the next-available slot and update OWNERSHIP_CONTRACT.md §2 before authoring. C4 build-time slot recheck applies to BOTH the §1.1.7 amendment path AND the §1.1.16 new-slot path.

### §16.2 Should overlap between kinds_allow and kinds_deny be a config error or a silent deny-wins?

**RESOLVED 2026-05-12: fail-loud per §14.4.** Overlap is a CONFIG-ERROR. Hylla surfaces a structured error at tuple-validate time. No silent deny-wins. See §14.4 + §4.2 Rule 2 for the fail-loud semantic.

### §16.3 Does graph-nav tunneling need a named concept in SPEC or is the behavioral description sufficient?

**RESOLVED 2026-05-12: prose-only per §14.6.** Tunneling behavior is described in behavioral prose in §3.1.3 / §1.1.16; no named concept for 5.2.

### §16.4 Should `trust.algo_provenance_allowlist` format explicitly commit to semver constraints in 5.2?

**RESOLVED 2026-05-12: format TBD deferred to 5.6 per §14.15.** 5.2 registers sub-axis names + types only; entry-string format opaque until 5.6. See §14.15 + §6.1 table.

---

## §17. What sketch-QA should attack

When the sketch-QA pair fires (proof + falsification), useful attack vectors:

- **§17.1 Does the N-axis graduation break any existing §5.1 per-spawn-tuple consumer?** Check: does adding sub-axes under existing groups require any existing consumer to change their config files? The "open-world default" policy (§14.3) is designed to prevent this — verify it actually holds.
- **§17.2 Is the §1.1.7 amendment well-bounded?** Does adding kind-filter text to §1.1.7 cause any semantic conflict with the existing §1.1.7 falsification clause ("advertises tools the agent cannot use, or accepts parameters the server already knows")? Does the extended §1.1.7 still read coherently as a single invariant?
- **§17.3 Summary_policy cross-sub-drop coherence.** 5.1 declared §1.2.4 rules. 5.2 declares §3.1.3 keypaths that surface those rules. Do the keypath names in 5.2's §3.1.3 table exactly match the config key names used in 5.1's §1.2.4 prose (`summary_policy.token_floor`, `summary_policy.in_code_prose`, etc.)? Mismatch = documentation drift.
- **§17.4 Is graph-nav tunneling well-defined for multi-hop cases?** Specifically: if the traversal hits a chain of filtered intermediates (A → B_filtered → C_filtered → D_eligible), does tunneling continue through the entire chain or stop at the first filtered node? The SPEC should be unambiguous.
- **§17.5 trust group as 6th top-level group.** §3.1.3 currently describes "5-axis tuple" everywhere in SPEC. Does 5.2's §3.1.3 expansion update ALL references to "5-axis" to "N-axis" or does it leave some dangling? Check: `grep -E '5-axis' SPEC.md` after the 5.2 diff — the only match in §3.1.3 should be historical/migration prose; the operative description should be "N-axis" or "per-spawn config tuple."
- **§17.6 Does the §3.1.3 table include a "Source" column or equivalent so each sub-axis is traceable?** The sentinels verify presence; QA proof should verify each sub-axis entry has a cross-reference to its defining SPEC §-anchor (for carry-forward sub-axes) or its design source (for new sub-axes). The table should not be free-floating claims.
- **§17.7 Sentinel §13.21 (no drop-IDs in diff) — is the grep pattern correct?** The sentinel checks `git diff HEAD SPEC.md | grep -E '^\+.*DROP_5|^\+.*drop-5'`. Does this catch all drop-ID forms (`5.2`, `DROP-5-2`, etc.)? Consider whether a broader pattern is needed. Attack: an undetected drop-ID slips through if the pattern is too narrow.
- **§17.8 Review_cadence as object-with-no-defined-shape — is that acceptable in a SPEC?** A sub-axis with type `object` and default `consumer-defined` with no shape is technically correct per the 5.3-deferred rationale but could be read as "this SPEC is incomplete." Should 5.2 provide a PLACEHOLDER shape (e.g. minimum required field) and note it as "minimum viable; 5.3 expands"? QA falsification should attack whether this level of underspecification is acceptable.

---

## §18. Acceptance for sketch-QA close

Sketch is `done` when:

1. Dev signs off on §14 locked decisions. Key calls for dev: §14.2 (§1.1.7 vs new slot), §14.4 (deny-wins vs config error).
2. Sketch-QA proof + falsification rounds close with no unmitigated counterexamples.
3. Locked decisions in §14 absorb every blocking finding across QA rounds.
4. The planner agent can read `SKETCH.md` and produce a `PLAN.md` Planner section that fills droplet 5.2.1 with no ambiguity.

---

## Hylla Feedback

N/A — DROP_5.2 SKETCH authoring touched no Go code and made no Hylla MCP queries. Hylla is a Go-code indexer; non-Go planning files are accessed via `Read` directly. No Hylla tool calls were made or needed for this SKETCH.
