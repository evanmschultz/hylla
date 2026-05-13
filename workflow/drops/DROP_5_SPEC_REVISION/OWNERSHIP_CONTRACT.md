# DROP_5 — Cross-sub-drop ownership contract

**Authored:** 2026-05-12 (after DROP_5.2 SKETCH-QA round 1 surfaced C8 — file_write_mode cross-sub-drop fence missing).
**Owner:** orchestrator. **Read by:** every DROP_5 sub-drop SKETCH author, planner, builder.
**Purpose:** when DROP_5.2–5.6 SKETCH+plan phases run in parallel (2-at-a-time per dev direction 2026-05-12), the cross-cutting concepts need explicit canonical-owner-and-cross-ref assignment to prevent dual-definition drift.

Every SKETCH author + planner subagent prompt for 5.2–5.6 carries the directive *"Read this contract before authoring. Any SPEC-affecting decision involving a cross-cutting concept must respect the ownership column. If you believe the contract is wrong, return to orchestrator BEFORE authoring — do NOT silently override."*

The contract is a **forward-looking living document**: rows can be added, refined, or split. Resolution-history lines (per memory `feedback_plan_docs_living_only`) do NOT belong here.

---

## §1. Cross-cutting concept ownership table

| Concept (SPEC section anchor) | Canonical owner sub-drop | Cross-referenced from |
|---|---|---|
| Kind taxonomy + 3-tier catalog (§6.2) | **5.1** (LANDED) | 5.2, 5.3, 5.4, 5.5, 5.6 |
| 12 MVP + 8 post-MVP languages (§6.5) | **5.1** (LANDED) | 5.2 (`language_allow/deny`), all |
| LSP shipping 3-tier (§6.8) | **5.1** (LANDED) | 5.4 (linter/formatter Tier A/B/C mirrors pattern) |
| hierarchical-ID generation (§6.9) | **5.1** (LANDED) | 5.3 (concept-extraction may reference) |
| token-count-aware splitting (§6.10) | **5.1** (LANDED) | None direct |
| Summary-policy rules §1.2.4.1-3 (`token_floor`, `in_code_prose`, `per_kind`) | **5.1** (LANDED) | 5.2 (keypath cross-ref in §3.1.3) |
| Summary-policy rule §1.2.4.4 (`doc_files`) | **5.3** (TBD) | 5.2 (keypath registered with pending-rule note) |
| Tuple sub-axis registry (§3.1.3 N-axis open registry) | **5.2** | 5.3 (`review_cadence` shape), 5.4 (`file_write_mode` semantics), 5.5 (`[tuples.<id>]` storage), 5.6 (algo_provenance format) |
| `§1.1.7` amendment — tools/list kind-filter sub-clause | **5.2** | None |
| New §1.1.X (slot TBD) — search-result + graph-nav consumer-gate invariant | **5.2** | None |
| `scope_binding.artifact_allow` (list) + `version_pin` (map) + `version_range` (map) | **5.2** | 5.6 (concept canonical-ID cross-artifact resolution) |
| `kinds_allow ∩ kinds_deny ≠ ∅ → config-error` (fail-loud) | **5.2** | All (standing principle per memory `feedback_fail_loud_always`) |
| Concept extraction LLM-driven (§4.11 reframe) | **5.3** | 5.6 (concept-node shape interop) |
| Bottom-up topological cascade ORDER (§6.3) | **5.3** | None direct |
| Concurrent enrichment execution within cascade (§N.M TBD) | **5.3 OR new 5.7** (UNDER REVIEW; see §3 below) | All |
| `algo_metadata` JSON field on nodes (§4.1) | **5.3** | 5.6 (POINTER to algo registry entry — 5.3 defines the pointer field; 5.6 defines what it points to) |
| Code-project docs as named scopes (§6.6 doc-format extension) | **5.3** | 5.4 (linter/formatter responsibility for docs) |
| Re-review cadence (§4.X new) | **5.3** | 5.2 (keypath registered with shape-deferred note in §3.1.3 `review_cadence`) |
| GDD primitives expansion + `file_write_mode` semantics (§1.1.3) | **5.4** | 5.2 (`file_write_mode` sub-axis name in tuple cross-refs §1.1.3 for semantics; 5.2 does NOT inline mode definitions) |
| Hylla never runs tests (§1.1.14) | **5.4** | None |
| Linter + formatter responsibility model (§6.X new) | **5.4** | None |
| Config cascade L0-L6 (§3.1.X new) + TOML-canonical + DGraph-mirror | **5.5** | 5.2 (`[tuples.<id>]` storage location ref), all (cascade is canonical layer-knob home) |
| MCP config surface (`hylla.config.show`, `hylla.config.reload`, `shadow.config.isolate` — §5.X new) | **5.5** | None |
| Config canonical TOML + git-trackable invariant (§1.1.15) | **5.5** | None |
| Algorithm registry deep detail (§4.3 — `internal/algoregistry/` shape + provenance lookup + version semantics + replay) | **5.6** | 5.2 (`algo_provenance_allowlist/denylist` format defined here, NOT in 5.2), 5.3 (`algo_metadata` field references registry entries) |
| Concept canonical-ID hybrid (§4.10 — slug + alias table + optional external grounding) + concept-node shape (§4.2 — `slug`, `aliases`, `external_refs`) | **5.6** | 5.3 (concept-extraction populates identity-lane fields from 5.6 contract) |
| Shadow-graph predicate-prefix-per-shadow (§3.X or §1.1.16) | **5.6** | 5.5 (MCP `shadow.config.isolate` tool defined in 5.5 references 5.6's shadow-graph implementation) |

---

## §2. §1.1.X invariant slot reservation table

Extends container `PLAN.md` slot reservations. Build-time slot recheck per C4 rule applies always.

| Slot | Concept | Owner sub-drop | Status |
|---|---|---|---|
| §1.1.7 | Token efficiency by construction (EXISTING; 5.2 amends with tools/list kind-filter sub-clause) | 5.2 (amend) | Pre-existing; sub-clause added by 5.2 |
| §1.1.11 | LSP-required-from-day-one | 5.1 | LANDED |
| §1.1.12 | Distribution-bundles-LSPs / Go-binary-single-static | 5.1 | LANDED |
| §1.1.13 | No SQLite anywhere in Hylla | 5.1 | LANDED |
| §1.1.14 | Hylla never runs tests | 5.4 | Reserved |
| §1.1.15 | Config canonical TOML + git-trackable | 5.5 | Reserved |
| §1.1.16 (TBD) | Search-result + graph-nav consumer-gate (5.2 NEW per dev-call 1.1 option-c split) | 5.2 | Pinned at 5.2 build time; may shift if 5.6 claims §1.1.16 first |
| §1.1.17+ | Reserved for 5.6 (concept canonical-ID + shadow impl + algo registry) | 5.6 | Reserved; pinned at 5.6 SKETCH time |

**Slot ordering note:** slots are claimed in build-phase order, NOT plan-phase order. 5.2 builds before 5.6 (per the parallelization plan), so 5.2's new consumer-gate slot pins first. If a parallel SKETCH-phase concurrent slot-claim conflict surfaces (unlikely given single-orchestrator), the contract is the tie-breaker.

---

## §3. Open coordination questions (route to orchestrator + dev)

These are pending dev decisions surfaced during DROP_5 plan-phase work. The contract carries them forward so subsequent SKETCH authors don't independently re-decide.

- **Concurrent enrichment execution placement** — dev-asked 2026-05-12: "are we planning properly to have structural ingestion to be FULLY parallelized? ... we mostly have that figured out in the current version, but could likely be improved as it was a patch ... each node enriched as soon as its deps/children are enriched ... similar thing happens for documents and research papers." Research-agent dispatched parallel to this contract authoring. Options: (a) expand 5.3 scope to cover concurrent enrichment execution; (b) new 5.7 sub-drop within DROP_5; (c) defer to DROP_5b SPEC-revision; (d) post-DROP_5. Dev call pending research-findings return.

---

## §4. Update protocol

- Any SKETCH author or planner subagent that needs to update this contract MUST return to orchestrator first. Orchestrator updates the contract + commits + re-disseminates.
- Mechanical row additions (e.g. landing a new sub-drop scope row) can happen orch-direct.
- Substantive ownership reassignment (e.g. moving `file_write_mode` semantics from 5.4 to 5.2) requires dev call.
- Slot reservation conflicts → orch resolves via build-phase ordering; if not resolvable mechanically, dev call.

## §5. Forward-pointer to future drops

- DROP_5b (SPEC-revision absorbing Wails + Logger + SPEC §10 mismatch) — does NOT add new cross-cutting concepts to DROP_5 scope. Contract does not extend.
- DROP_6+ (real Go code drops) — contract retires; the post-DROP_5 SPEC has a single coherent surface; cross-drop ownership concerns shift to package boundaries (CLAUDE.md / WORKFLOW.md), not concept boundaries.
