# DROP_5 — SPEC revision absorbing POLYGLOT_GDD_DESIGN_NOTES.md (container drop)

**State:** building
**Blocked by:** DROP_4 (closed 2026-05-12)
**Paths (expected):** `SPEC.md` (markdown-only; no Go code)
**Packages (expected):** —
**PLAN.md ref:** `PLAN.md` → DROP_5 row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-12
**Closed:** —

## Scope

Container drop. Absorbs design decisions from `POLYGLOT_GDD_DESIGN_NOTES.md` (worktree root) into `SPEC.md` as amendments. Decomposed into 7 sequential sub-drops (5.1-5.7; 5.7 inserted between 5.3 and 5.4 per dev-confirmed 2026-05-12 hybrid concurrent-by-construction pattern) per the cascade's sub-drop recursion pattern (WORKFLOW.md § "Sub-Drops"), plus a final container-level QA pass per AGENT_CASCADE_DESIGN.md §7 ancestor-re-QA pattern to verify cross-drop coherence on the cumulative SPEC.md.

All sub-drops are markdown-only (SPEC.md amendments). No Go code in DROP_5. `mage check` from `next/` remains trivially green throughout.

## Planner

Seven sub-drops (5.1-5.7), sequential ordering enforced by `blocked_by` chain. Each closes via SKETCH → plan → build → QA cycle before next starts. Container can't close until all 7 sub-drops are done + container-level QA passes.

### Sub-drop 5.1 — Polyglot tree-sitter + 3-tier catalog + LSP requirements

- **State:** done (closed 2026-05-12)
- **Directory:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.1_POLYGLOT_TREESITTER_AND_CATALOG/`
- **Scope:** SPEC §6 expansion (3-tier kind catalog code + doc; LSP-required-from-day-one; Hylla-distribution-bundled LSPs Tier A/B/C; hierarchical-ID + token-count-aware splitting; 12 MVP + 8 post-MVP language set; doc-adapter research-spike + never-use-ta-directly discipline). SPEC §1.2.4 expansion (token-count summary floor + skip-for-in-code-prose by default + per-kind override). New §1.1.X invariants (LSP-required, distribution-bundles-LSPs).
- **Source:** `POLYGLOT_GDD_DESIGN_NOTES.md` Parts I, II, III + related XII.3 entries.
- **Blocked by:** —

### Sub-drop 5.2 — Tuple sub-axes expansion

- **State:** done (closed 2026-05-12)
- **Directory:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.2_TUPLE_AXES_EXPANSION/`
- **Scope:** SPEC §3.1.3 expansion from 5-axis fixed to N-axis open registry. Sub-axes: `scope_binding.kinds_allow/deny`, `scope_binding.language_allow/deny`, `capability_tier.file_write_mode`, `capability_tier.summary_lane`, `capability_tier.summary_policy.{token_floor, in_code_prose, doc_files, per_kind}`, `capability_tier.review_cadence`, `trust.algo_provenance_allowlist/denylist`, `trust.confidence_threshold`. SPEC §1.1.7 explicit kind-filter rule.
- **Source:** `POLYGLOT_GDD_DESIGN_NOTES.md` Part XIII + tuple references in Parts I, II, IV, VII.
- **Blocked by:** 5.1 (tuple's kind/lang filters reference the kind taxonomy defined in 5.1).

### Sub-drop 5.3 — Concept extraction LLM-driven + bottom-up cascade + code-project docs ingest

- **State:** done (closed 2026-05-14)
- **Directory:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/`
- **Scope:** SPEC §4.11 reframe from "auto-create" to LLM-driven + periodic re-review. §4.1 `algo_metadata` JSON field + re-review version dimension. §6.3 explicit bottom-up topological cascade order + merge-cascade-walks-ancestors-only invariant. §6.6 code-project docs (README/CHANGELOG/docs/*.md/CONTRIBUTING) as named scopes. New §4.X re-review cadence as consumer-configurable lane.
- **Source:** `POLYGLOT_GDD_DESIGN_NOTES.md` Part IV.
- **Blocked by:** 5.2 (sequential per dev direction).

### Sub-drop 5.7 — Concurrent-by-construction invariant + execution model + concurrency tuple sub-axes

- **State:** done (closed 2026-05-14)
- **Directory:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/`
- **Scope:** NEW §1.1.17 invariant "Concurrent-by-construction" (Hylla concurrent by construction subject to dep-graph constraints; falsifiable throughput targets — first-ingest 100k-LOC ≤ 10min on 16-core hardware, incremental 100-file PR ≤ 3min, parallel ≥ 50× serial baseline). NEW §7 "Execution Model" section (ready-queue scheduler; goroutine pool sizing; back-pressure; concurrency limits per-spawn/per-tenant/per-algo; decision-maker LLM pattern for non-code corpora; multi-tenant dispatch model with per-tenant isolation + per-tenant quota; DB concurrency contract — StoragePort impls MUST support concurrent read + write). NEW §3.1.3 tuple sub-axis additions (`capability_tier.concurrency_max`, `capability_tier.dispatch_priority`, `scope_binding.tenant_id`). Extension of OWNERSHIP_CONTRACT.md §6 with any additional operation paths discovered during authoring.
- **Source:** Section to author in `POLYGLOT_GDD_DESIGN_NOTES.md` (Part XVII — concurrent-by-construction / execution model / multi-tenant; authored 2026-05-12 by orchestrator as canonical SPEC-revision input). Also incorporates `RESEARCH_PARALLELIZATION.md` findings (current Hylla is sequential structural / serial enrichment / no doc-path).
- **Blocked by:** 5.3 (5.7's §7 Execution Model anchors to 5.3's §6.3 cascade ORDER; sequential per dev direction).

### Sub-drop 5.4 — GDD primitives + file-write modes + linter/formatter + never-run-tests

- **State:** done (closed 2026-05-14)
- **Directory:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.4_GDD_PRIMITIVES_AND_LINTER_RESPONSIBILITY/`
- **Scope:** SPEC §1.1.3 GDD primitives expansion (`file_write_mode` sub-axis; modes 1+2 in MVP; mode 3 named as planned future). NEW §1.1.X "Hylla never runs tests" hard invariant. NEW §6.X linter + formatter responsibility model (Hylla-owned parse-error always; style-lint optional consumer-configurable; formatter Tier A pure-Go bundled / Tier B fetcher / Tier C system). Part VIII mode-3 deferred-plan captured for post-dogfood refinement.
- **Source:** `POLYGLOT_GDD_DESIGN_NOTES.md` Parts VII, VIII.
- **Blocked by:** 5.7 (5.4's `file_write_mode` semantics must reference 5.7's execution model for dispatch behavior; sequential per dev direction).

### Sub-drop 5.5 — Config cascade + MCP config surface

- **State:** done (closed 2026-05-15)
- **Directory:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.5_CONFIG_CASCADE/`
- **Scope:** NEW §3.1.X "Configuration cascade" (7-layer L0 compile-time → L6 per-spawn-ephemeral; most-specific wins; TOML-canonical + DGraph-mirror with `version_start/version_end`). NEW §1.1.X invariant (config git-trackable; canonical source TOML; DGraph mirror read-only-queryable; SQLite explicitly NOT used). NEW §5.X MCP config surface (`hylla.config.show` + `hylla.config.reload` + `shadow.config.isolate`; NO `hylla.config.set` in MVP; future L4.5 runtime-overrides + validation surface). §3.1.6 graph-registry confirm `[graphs.<key>]` sections are L3 home.
- **Source:** `POLYGLOT_GDD_DESIGN_NOTES.md` Part XIV.
- **Blocked by:** 5.4 (sequential per dev direction).

### Sub-drop 5.6 — Concept canonical-ID + shadow implementation + algorithm registry deep detail

- **State:** done (closed 2026-05-15)
- **Directory:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.6_CONCEPT_REGISTRY_AND_SHADOW_AND_ALGO_REGISTRY/`
- **Scope:** §4.10 hybrid canonical-ID mechanism (Hylla-internal slug + alias table + optional external-ontology grounding). §4.2 concept-node shape additions (`slug`, `aliases`, `external_refs`). §4.3 algorithm registry deep detail (`internal/algoregistry/` package shape, version lifecycle, replay semantics, three concrete relation_kind algorithm examples). NEW §3.X or §1.1.X shadow-graph implementation (DGraph predicate-prefix-per-shadow with app-layer overlay fallback; validate-at-first-shadow-impl-drop caveat).
- **Source:** `POLYGLOT_GDD_DESIGN_NOTES.md` Parts V, IX, X.
- **Blocked by:** 5.5 (sequential per dev direction; picks up cross-cutting naming from 5.1-5.5).

### Sub-drop 5b — DROP_5 retroactive cleanup sweep (markdown-only)

- **State:** done (closed 2026-05-16)
- **Directory:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/`
- **Scope:** Audit + absorb the `DROP_5b retroactive` rows in `OWNERSHIP_CONTRACT.md` §1 that accumulated during 5.1-5.7 sub-drops (12 markdown rows: 51, 52, 57, 58, 67, 71, 72, 73, 75, 78, 79, 80; row 70 routed to 5c). Planner Phase 1 audits each row for stale-vs-still-needed status (e.g., row 51 `node_language` landed at SPEC.md:513 via 5.3 — verify §4.2.1 inheritance satisfies the §4.2 obligation + check §6.5 catalog amendment; strike row if fully landed) + scopes still-needed items into droplets respecting SPEC.md single-file serialization (sequential builders + re-anchor pass per builder per `PARALLELIZATION_QA_FALSIFICATION.md` CE-5). Markdown-only. Per Option K (dev decision 2026-05-15), `node_language` predicate name is RETAINED; future planner-authoring may sharpen SPEC.md:513 prose to disambiguate code-vs-human language values inline.
- **Source:** `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` §1 + `REFINEMENTS.md` DROP_5.1/5.3/5.7 entries flagging retroactive obligations.
- **Blocked by:** 5.6 (sequential per dev direction).

### Sub-drop 5c — Hexagonal violation fix in `next/internal/` (Go-code retroactive)

- **State:** done (closed 2026-05-16)
- **Directory:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5c_HEXAGONAL_VIOLATION_FIX/`
- **Scope:** Fix the hexagonal port-boundary violations flagged in `OWNERSHIP_CONTRACT.md` §1 row 70: `next/internal/ports/parser.go:5-13` imports `golang "internal/lang/go"` (port depends on adapter); `next/internal/ports/lsp.go:5-19` same pattern; `next/internal/ingest/structural/service.go:7-9` imports `go/ast`, `go/token`, `go/types` directly. The "polyglot foundation" claim is structurally false at the port boundary until fixed. Refactor: introduce language-agnostic port types in `next/internal/ports/`; move Go-specific types into `next/internal/lang/go/` (or appropriate adapter package). Go-code retroactive — DISTINCT from 5b (markdown-only). Routed here per dev decision 2026-05-15 (option a — separate sub-drop preserves scope discipline).
- **Source:** `REFINEMENTS.md` (Stream C §3 finding) + `OWNERSHIP_CONTRACT.md` §1 row 70.
- **Blocked by:** 5b (sequential per dev direction; could potentially run parallel to 5b since they touch different files — markdown vs Go — but cascade default is sequential. Revisit at 5c planner Phase 1 if parallelism becomes attractive).

## Container-level QA pass (final)

After all sub-drops (5.1-5.7 + 5b + 5c) close:

- Orch spawns container-level QA twins (`CONTAINER_QA_PROOF.md` + `CONTAINER_QA_FALSIFICATION.md`) per AGENT_CASCADE_DESIGN.md §7 ancestor-re-QA pattern. Opus, parallel, background.
- Twins read the FULL post-amended SPEC.md and verify cross-sub-drop coherence:
  - No orphaned cross-references.
  - No numbering conflicts across new §X.Y clauses.
  - No definition drift (kind taxonomy from 5.1 still referenced correctly downstream).
  - All tuple sub-axes from Part XIII appear in §3.1.3 expansion.
  - Every Part XII.3 / XIV.9 entry in `POLYGLOT_GDD_DESIGN_NOTES.md` landed somewhere in SPEC.md.
  - No decision lands in TWO places with conflicting framings.
- Falsification twin actively attacks: can you construct a tuple where 5.2's axes are valid but 5.5's config cascade can't store them? Does any sub-drop's "future axis" placeholder conflict with another sub-drop's actual definition?
- Fail → route findings to owning sub-drop OR open remediation sub-drop 5.7+.
- Pass → container closes; root `PLAN.md` flips DROP_5 to done.

## §1.1.X invariant slot reservation (cross-sub-drop coordination)

Pre-reserved to prevent numbering collision across sequentially-landing sub-drops. Sub-drops' Phase 1 planners use these slots; only deviate if SPEC has grown additional §1.1.X clauses in unrelated drops landing in parallel.

- **§1.1.11** — LSP-required-from-day-one (5.1, landed in §11 of 5.1 SKETCH).
- **§1.1.12** — Distribution-bundles-LSPs / Go-binary-single-static (5.1, landed in §11 of 5.1 SKETCH).
- **§1.1.13** — No SQLite anywhere in Hylla (5.1, landed in §11 of 5.1 SKETCH).
- **§1.1.14** — Hylla never runs tests (5.4).
- **§1.1.15** — Config canonical TOML + git-trackable (5.5).
- **§1.1.16** — Search-result + graph-nav consumer-gate (5.2 NEW per dev-call 1.1 option-c split; 5.2 build phase active 2026-05-12).
- **§1.1.17** — Concurrent-by-construction (5.7 NEW per dev-confirmed 2026-05-12 hybrid pattern; falsifiable throughput targets in invariant text).
- **§1.1.18+** — Reserved for 5.6's potential invariants (concept-canonical-ID + shadow impl + algo registry); pinned at 5.6 SKETCH time.

Planners pick from this list at Phase 1 per sub-drop; container-level QA pass verifies no collisions or skips.

## Notes

- Source-of-truth input across all sub-drops: `POLYGLOT_GDD_DESIGN_NOTES.md` at worktree root.
- Per project rule (memory `feedback_plan_docs_living_only.md`): this PLAN.md is forward-looking only. No historical resolution lists.
- All sub-drops are markdown-only. No Go code in any sub-drop within DROP_5.
- Sequential ordering enforced via `_BLOCKERS.toml` chain (each sub-drop blocks the next) per dev direction 2026-05-12.
