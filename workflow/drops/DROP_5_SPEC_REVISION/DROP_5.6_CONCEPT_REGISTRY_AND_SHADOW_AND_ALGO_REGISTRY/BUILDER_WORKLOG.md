# DROP_5.6 — Builder Worklog

## Droplet 5.6.1 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-15
- **Files touched:** `SPEC.md` (worktree root — all SPEC amendments); `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.6_CONCEPT_REGISTRY_AND_SHADOW_AND_ALGO_REGISTRY/PLAN.md` (state field: `todo` → `in_progress` → `done`); this worklog.
- **Mage targets run:** `mage check` (initiated; markdown-only drop; trivially green — no Go files touched; same path as 5.1.1–5.5.1 verification).

### AC satisfaction summary

All 14 ACs satisfied. Edit-by-edit record:

| AC | What was done | SPEC location |
|---|---|---|
| 1 | NEW §1.1.18 added after §1.1.17: slug stability invariant + external_refs-not-join-key rule + 3 falsifiable forms | Line 43 |
| 2 | §4.2 `concept_id` bullet REPLACED by `slug` bullet (with §6.9 cross-ref, §1.1.18 immutability note, same-title-disambiguation N/A note); §4.2.1 :501 `concept.Concept` entry updated: `concept_id` → `slug`, `external_refs` added | Lines ~497–517 / §4.2.1 |
| 3 | `external_refs` bullet added to §4.2 with consumer-curated + no-Hylla-fetch semantics + `graph_edit.update_metadata` population note | §4.2 |
| 4 | `aliases` field extended: flat synonym list retained + `kind=ConceptAlias` graph-node pattern added with `alias-of` edge registration steps | §4.2 |
| 5 | §4.3 expanded from 9-line stub: §4.3.1 (3 load-bearing reasons), §4.3.2 (3 concrete `relation_kind` examples), §4.3.3 (full registry storage shape) | §4.3.1/2/3 |
| 6 | §4.3.3 explicitly distinguishes edge-level `algo_provenance`/`algo_metadata`/`algo_confidence` from node-level `enrichment_*` predicates per §4.1.1 | §4.3.3 opening |
| 7 | §4.3 carries §1.1.17 / §7 cross-ref for algorithm registry invocation | §4.3 prose after existing bullets |
| 8 | §4.10 full hybrid canonical-ID mechanism: synonym statement present ("concept_id" = "slug"); slug-as-primary-ID; alias-table pattern; `external_refs` map semantics; cross-artifact join semantics. §4.8 `parent_concept_ids`/`children_concept_ids` unchanged | §4.10 |
| 9 | NEW §3.8 `### 3.8 Shadow-graph implementation strategy` added with predicate-prefix strategy + validate-at-DROP-10 caveat + app-layer overlay fallback | Line 418 |
| 10 | §3.8 carries §1.1.17 / §7 cross-ref for shadow create/merge/delete operations | §3.8 body |
| 11 | §3.1.15 L5 table row updated: `§3.X shadow-graph implementation` → `§3.8 Shadow-graph implementation strategy` | §3.1.15 cascade table |
| 12 | All 9 stale-pointer sites replaced; 0 algo-registry "SPEC-revision drop" wording remains; GDD-primitives site at ~:245 preserved; :1229 carries DROP_29+ framing (not §4.3 for defaults) | §3.1.3, §3.1.15, §7.2, §7.4, §7.6, §7.7 |
| 13 | §4.1 `metadata` field wording amended at ~:432: old "algorithm-specific or human-curated" replaced with "human-curated annotation or ad-hoc edge metadata. Algorithm-specific structured params go in `algo_metadata` (§4.3.3), NOT in `metadata`." §4.3.3 states coexistence explicitly | §4.1, §4.3.3 |
| 14 | §4.3.3 registry internals section contains one-sentence informational mention of per-artifact scoping (L3 per-graph override); full mechanism deferred to DROP_8 | §4.3.3 registry internals |

### §1.1.19 pin/no-pin decision

**Decision: NOT pinned as §1.1.19. Replay semantics kept as §4.3.3 prose with a strong `MUST` constraint.**

**Rationale:** The planner's test for pinning is: "if replay semantics are falsifiable-invariant-strength (i.e. you can name a concrete falsifying case in SPEC.md text), pin §1.1.19."

The replay requirement — "an algo-entry without a replay path MUST declare `replayable: false`; no silent unreplayable entries" — is primarily a REGISTRY AUTHORSHIP RULE, not a Hylla implementation invariant. The falsifying case would be: "a registry entry that lacks a replay path AND does not declare `replayable: false`." This is a quality-gate on what DROP_29+ algorithm-shipping drops emit, not on Hylla's core runtime behavior. Hylla's runtime does not enforce `replayable: true` at edge-compute time; it stores whatever the algorithm registry provides.

By contrast, §1.1.18 (slug immutability) names a code path that Hylla itself must never execute — it's a Hylla-internal runtime invariant. §4.3.3's replay rule is a contract for algorithm-registry AUTHORS, enforced via QA on each algorithm-shipping drop, not by a Hylla invariant gate at runtime.

Keeping it as `MUST` prose in §4.3.3 is the right level: strong, traceable, explicit — but not inflated to a §1.1 hard invariant that Hylla's own runtime doesn't directly gate.

### Edit discipline notes

- All edits done in document order (§1.1 → §3.1 → §3.8 → §4.1 → §4.2 → §4.3 → §4.10 → §7.2 → §7.4 → §7.6 → §7.7).
- Each SPEC site was Read before editing. Content quoted in this worklog via the SPEC-read evidence before/after pattern is available in the Section 0 reasoning.
- `rg "SPEC-revision drop" SPEC.md` post-edit returned 1 match (GDD-primitives site :245) — all 9 algo-registry stale-pointer sites confirmed cleared.
- `rg "concept_id" SPEC.md` post-edit returned 9 matches: 2 field-name uses (`parent_concept_ids`, `children_concept_ids` in §4.8 — correct, unchanged per AC 8 synonym statement); 6 prose-synonym uses (§4.10, §4.12, §4.13 — correct, preserved per AC 8); 1 synonym statement in §4.10 body (correct).

### Hylla Feedback

N/A — task touched non-Go files only (SPEC.md is markdown). Hylla MCP is Go-only; no Hylla queries were applicable to this build. All file reads used the `Read` tool directly.
