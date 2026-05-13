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
| Concurrent-by-construction invariant (§1.1.17 NEW) | **5.7** (dev-confirmed 2026-05-12) | All (mandatory cross-ref where operation paths described — see §6 cross-ref discipline addendum) |
| Execution Model — ready-queue scheduler + goroutine pools + back-pressure + concurrency limits (§7 NEW) | **5.7** | 5.3 (cascade ORDER stays in 5.3; execution MODEL stays in 5.7), all downstream drops |
| Decision-maker LLM pattern for non-code corpora (§7 sub-section NEW) | **5.7** | 5.3 (concept extraction for docs), 5.4 (linter responsibility model for doc lanes) |
| Multi-tenant dispatch model + per-tenant isolation + per-tenant quotas (§7 sub-section NEW) | **5.7** | 5.5 (config cascade per-tenant L_n), 5.6 (algo registry per-tenant scoping) |
| DB concurrency contract — StoragePort impls MUST support concurrent read + write (§1.1.17 falsification clause) | **5.7** | DROP_7+ StoragePort, DROP_11 DGraph adapter, all post-DROP_5 drops touching DB |
| Tuple sub-axis additions: `capability_tier.concurrency_max`, `capability_tier.dispatch_priority`, `scope_binding.tenant_id` (per-spawn concurrency + multi-tenant knobs) | **5.7** | 5.5 (config layer storage for these knobs), 5.6 (algo dispatch consults per-spawn limits) |
| Falsifiable throughput targets: first-ingest 100k-LOC ≤ 10min on 16-core hardware; incremental 100-file PR ≤ 3min; parallel ≥ 50× serial baseline (§1.1.17 falsification) | **5.7** | None direct; this is the FALSIFICATION SURFACE for §1.1.17 |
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
| §1.1.16 | Search-result + graph-nav consumer-gate (5.2 NEW per dev-call 1.1 option-c split) | 5.2 | Pinned at 5.2 build time; 5.2 build phase active |
| §1.1.17 | Concurrent-by-construction invariant (5.7 NEW per dev-call 2026-05-12 hybrid recommendation) | 5.7 | Reserved; pinned at 5.7 build time |
| §1.1.18+ | Reserved for 5.6 (concept canonical-ID + shadow impl + algo registry) | 5.6 | Reserved; pinned at 5.6 SKETCH time |

**Slot ordering note:** slots are claimed in build-phase order, NOT plan-phase order. Sequence is 5.2 (build active) → 5.3 → 5.7 → 5.4 → 5.5 → 5.6 per dev-confirmed 2026-05-12 sequencing. If a parallel SKETCH-phase concurrent slot-claim conflict surfaces (unlikely given single-orchestrator), the contract is the tie-breaker.

---

## §3. Open coordination questions (route to orchestrator + dev)

These are pending dev decisions surfaced during DROP_5 plan-phase work. The contract carries them forward so subsequent SKETCH authors don't independently re-decide.

- (none currently open — concurrent enrichment placement resolved 2026-05-12 to Option (b) hybrid new 5.7 sub-drop + cross-ref discipline; see §1 ownership rows for 5.7 deliverables + §6 cross-ref discipline addendum below)

---

## §4. Update protocol

- Any SKETCH author or planner subagent that needs to update this contract MUST return to orchestrator first. Orchestrator updates the contract + commits + re-disseminates.
- Mechanical row additions (e.g. landing a new sub-drop scope row) can happen orch-direct.
- Substantive ownership reassignment (e.g. moving `file_write_mode` semantics from 5.4 to 5.2) requires dev call.
- Slot reservation conflicts → orch resolves via build-phase ordering; if not resolvable mechanically, dev call.

## §5. Forward-pointer to future drops

- DROP_5b (SPEC-revision absorbing Wails + Logger + SPEC §10 mismatch + **retroactive concurrency cross-refs into 5.1 / 5.2 / 5.3 prior SPEC text**) — adds §1.1.17 cross-refs to 5.1's §6.1 per-language-adapter contract (goroutine-safe), 5.1's §6.5 12-MVP-language set (per-language parser concurrency), 5.2's §3.1.3 tuple table (cross-ref to 5.7's concurrency sub-axes), 5.3's §6.3 cascade ORDER (cross-ref to 5.7's §7 execution model). Mechanical orch-direct edits per the cross-ref discipline addendum in §6 below.
- DROP_6+ (real Go code drops) — contract retires; the post-DROP_5 + DROP_5b SPEC has a single coherent surface with §1.1.17 invariant + §7 execution model + cross-refs everywhere needed; cross-drop ownership concerns shift to package boundaries (CLAUDE.md / WORKFLOW.md), not concept boundaries.

---

## §6. Cross-ref discipline addendum — mandatory anchors for concurrency-relevant SPEC text

**Authored 2026-05-12 after dev confirmation of hybrid 5.7 pattern.**

Every SPEC.md text authored after 5.7 lands (and retroactively absorbed into 5.1/5.2/5.3 by DROP_5b) that describes ANY of the following operation paths MUST include a `§-anchor` cross-reference to **§1.1.17 (Concurrent-by-construction invariant)** OR **§7 (Execution Model)**:

- Reads from DGraph or any storage backend.
- Writes to DGraph or any storage backend.
- LLM dispatch (concept extraction, summarization, embedding, decision-maker invocation).
- Structural parsing (tree-sitter invocation, AST walking, per-file or per-package parser invocation).
- LSP query (cross-file dep resolution, definition lookup, references).
- Cascade walking (bottom-up or top-down traversal of the dependency graph).
- Ingestion pipeline dispatch (any path from source-corpus to graph state).
- Doc / paper / non-code enrichment dispatch.
- Algorithm registry invocation.
- Shadow create / merge / delete operations.
- Multi-tenant scoping (per-tenant config resolution, per-tenant goroutine pool, per-tenant quota).

**Cross-refs do NOT duplicate the invariant text. They ANCHOR to it.** Example acceptable form: *"All graph_nav queries are concurrent-safe per §1.1.17 and dispatched per §7 execution model."* Example unacceptable form: re-stating the falsifiable throughput targets or re-defining the ready-queue scheduler in a different section.

**Plan-QA falsification on every sub-drop FROM 5.4 ONWARD (and every post-DROP_5 SPEC-amending drop)** MUST attack the "missing cross-ref to §1.1.17 / §7" case as a SUBSTANTIVE finding when any of the above operation paths appear without anchor. This is non-negotiable in the hybrid pattern.

**Sub-drops 5.1 / 5.2 / 5.3 are exempt at their own SKETCH/build time** (5.7 hasn't landed yet) — DROP_5b absorbs their cross-refs retroactively, mechanically, orch-direct.

**The 5.7 SKETCH author's prompt** carries the directive: "*Your job is to author the §1.1.17 invariant + §7 execution model + 3 tuple sub-axis additions, AND to extend this OWNERSHIP_CONTRACT.md §6 with any additional operation paths discovered during authoring. Future sub-drops anchor to your SPEC additions; you cannot retroactively change the invariant text without dev approval.*"
