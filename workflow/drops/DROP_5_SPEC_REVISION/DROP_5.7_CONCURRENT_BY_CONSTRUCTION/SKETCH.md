# DROP_5.7 — Concurrent-by-construction invariant + execution model + concurrency tuple sub-axes (SKETCH R3)

**Status:** R3 — normative DISPATCHER LOCK behavioral-abstraction fix (CE-R4.1) + fantasy-name sentinel §13.57 + §14.14 LOCK (SUS-R4.1) (2026-05-14).
**Audience:** dev (sign-off on §13 LOCKS) + builder for Phase 4 + plan-QA twins.
**Source contracts:** `POLYGLOT_GDD_DESIGN_NOTES.md` Part XVII (primary, canonical); `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` §1 + §6; `SPEC.md` post-5.3 close (§1.1.17 stub at line 31, §3.1.3 table, §7 "Quality bars"); `DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/SKETCH.md` R3 (structural + sentinel template).

This SKETCH is the DECISION + AMENDMENT-RECIPE document. Section 0 reasoning stays in the orchestrator-facing response only — not here.

---

## §1 Goal

5.7 amends `SPEC.md` to land:

- **§1.1.17 EXPANSION** — replace 5.3's stub with the full concurrent-by-construction invariant text: 6 falsification sub-clauses (a-f from Part XVII.1), explicit prohibition on level-by-level serial behavior, explicit prohibition on locks across LLM/DB/network calls.
- **NEW §7 "Execution Model"** — 5 sub-sections (§7.1 ready-queue scheduler, §7.2 goroutine pool + back-pressure, §7.3 decision-maker LLM for non-code corpora, §7.4 multi-tenant dispatch, §7.5 DB concurrency contract). **Builder must renumber current §7 "Quality bars" → §8, current §8 "Consumer contracts" → §9, and so on through all remaining sections.** See §13.5 LOCK.
- **§3.1.3 tuple sub-axis additions** — 3 new rows appended to the open registry per 5.2's §3.3 semantics: `capability_tier.concurrency_max`, `capability_tier.dispatch_priority`, `scope_binding.tenant_id`.
- **Multi-form version pinning compatibility note** — one paragraph in §7.4 (or as a named sub-section §7.4.1) cross-referencing 5.2's `scope_binding.artifact_allow` + `version_pin` shape and their concurrent-resolution semantics.
- **Back-ingest forward-pointer** — one bullet in §7.1 (or §7.5) — NOT MVP; tuple shape already supports it; ready-queue model covers it without rework.
- **Cross-ref discipline confirmation** — §7 opening sentence names OWNERSHIP_CONTRACT.md §6 discipline. No new operation paths to add to OWNERSHIP_CONTRACT.md §6 (11 existing paths cover all §7 content).

After 5.7, SPEC has a single canonical concurrent-by-construction invariant with falsifiable performance targets + a complete execution model section. Sub-drops 5.4/5.5/5.6 and all post-DROP_5 SPEC-amending drops anchor to §1.1.17 + §7 per OWNERSHIP_CONTRACT.md §6 cross-ref discipline.

---

## §2 Boundary invariants — what 5.7 does NOT do

- **§2.1 No Go code.** SPEC.md amendments only. `mage check` trivially green.
- **§2.2 No config cascade storage.** `[tuples.<id>]` TOML storage for `concurrency_max`, `dispatch_priority`, `tenant_id` → 5.5.
- **§2.3 No per-tenant algo registry scoping.** Algo visibility filtered by tenant → 5.6.
- **§2.4 No concept canonical-ID per-tenant scoping.** → 5.6.
- **§2.5 No read replicas.** DGraph cluster leader/follower model → POST-MVP.
- **§2.6 No back-ingest builder.** The forward-pointer is a commitment that the model supports back-ingest; the builder drop implementing back-ingest → POST-MVP.
- **§2.7 No §6.3 ORDER text change.** §6.3 stays 5.3-owned. 5.7 adds execution semantics for stub nodes that §6.3 left open (the "stub-node enrichment-state" resolution) — this lands in §7.1 as part of the ready-queue scheduler, NOT as an edit to §6.3. The §6.3 boundary sentence already cross-refs §1.1.17 and `[FUTURE §7]`; 5.7's §7 resolves that bracket-marker. DROP_5b absorbs the bracket-marker → concrete anchor retroactively.
- **§2.8 No 5.3 sentinel breakage.** §13.44 (from 5.3) verified that `scheduler / goroutine pool / back-pressure` content must NOT appear in 5.3's diff. After 5.7 lands, those words ARE present in SPEC.md — in §7. 5.3's sentinel was against its own `git diff HEAD`; 5.7 is a separate commit. No conflict.
- **§2.9 No DROP-IDs in SPEC text.** Same discipline as 5.1/5.2/5.3: no `DROP_5.7`, no `5.7`, no `workflow/drops/` in SPEC.md diff.

---

## §3 §1.1.17 expansion — full concurrent-by-construction invariant

### §3.1 Anchor point

The existing §1.1.17 stub text (SPEC.md line ~31):

> **§1.1.17 — Bottom-up cascade ORDER is structurally observed by the execution model.** A node N is eligible for enrichment dispatch IFF every member of N's dep-set (defined per §6.3) has reached status `enriched`. Level-by-level-serial dispatch (waiting for every Level-K node before any Level-(K+1) node) is FORBIDDEN — once N's specific dep-set is satisfied, N is dispatch-eligible regardless of other Level-K peers' state. Concrete falsification clauses, ready-queue scheduler, goroutine pool sizing, and back-pressure are owned by §7.

5.7 REPLACES this bullet entirely with the full invariant text below.

### §3.2 Required §1.1.17 replacement text (verbatim — builder must use)

> **§1.1.17 — Concurrent-by-construction.** Hylla is concurrent by construction. Structural ingestion (parsing, AST extraction, graph building), LLM enrichment (concept extraction, summarization, embedding), DB reads, DB writes, doc/paper enrichment, multi-tenant dispatch, and consumer-tuple-spawned operations all run concurrently subject to explicit dependency constraints. Sequential execution is permitted ONLY where the dep-graph REQUIRES it (e.g., a node's enrichment waits for its specific deps to be enriched first), and NEVER as the implementation default. Falsifiable: (a) first-ingest of a 100k-LOC mid-sized project exceeds 10 minutes on commodity 16-core hardware; (b) incremental ingest of a 100-file PR exceeds 3 minutes on the same hardware; (c) level-N enrichment cannot dispatch a ready node because level-N-minus-1 hasn't fully completed (level-by-level serial behavior is forbidden — the scheduler MUST be a ready-queue that dispatches as soon as a node's specific deps are satisfied, regardless of level); (d) any DB write path that serializes writes when batching is safe; (e) parallel ingest is not at least 50× faster than serial baseline on the same hardware (relative invariant for future-proofing against hardware changes); (f) a Hylla goroutine that holds a lock across an LLM call, a DB call, or a network call (locks must be SHORT and FINE-GRAINED). See §7 for the execution model that implements this invariant.

**Evidence cite:** Part XVII.1 verbatim (quoted directly from `POLYGLOT_GDD_DESIGN_NOTES.md`).

### §3.3 Distinction from 5.3 stub

The 5.3 stub was focused on ORDER (dep-set semantics) as the bridge from §6.3 to §7. The 5.7 expansion is the full concurrent-by-construction invariant: it subsumes the ORDER constraint (dep-set must be `enriched`) within a broader concurrent execution mandate. The ORDER constraint language from the stub is preserved implicitly in (c) — "scheduler MUST be a ready-queue that dispatches as soon as a node's specific deps are satisfied." No semantic regression.

---

## §4 NEW §7 "Execution Model" — section structure and content

### §4.0 Section number action

**Builder action (CRITICAL):** before authoring §7 "Execution Model," rename all existing numbered sections:

- Current §7 "Quality bars" → §8 "Quality bars"
- Current §8 "Consumer contracts" → §9 "Consumer contracts"
- Current §9 "Hosted mode auth" → §10 "Hosted mode auth"
- Current §10 "Migration path" → §11 "Migration path"
- Current §11 "Deferred features" → §12 "Deferred features"

All internal SPEC.md cross-references to §7.* / §8.* / §9.* / §10.* / §11.* / §12.* must be updated to reflect the new numbers. Sentinels §13.41-§13.44 + §14.1 verification sentence both enforce this.

**ALSO: §12 "References" → §13 "References" (CRITICAL — planner-QA confirmed SPEC has 12 sections, not 11).** The renumber table above is exhaustive; §12 References MUST shift to §13 References. Add sentinel §13.41.f (see §13 sentinels).

### §4.1 §7 "Execution Model" — opening

The new §7 section opens with:

> This section defines Hylla's concurrent execution model. All operation paths in this section implement the §1.1.17 (Concurrent-by-construction) invariant. Per OWNERSHIP_CONTRACT.md §6, any subsequent SPEC text describing reads, writes, LLM dispatch, structural parsing, LSP queries, cascade walking, ingestion pipeline dispatch, doc/paper/non-code enrichment dispatch, algorithm registry invocations, shadow create/merge/delete, or multi-tenant scoping MUST include a `§-anchor` cross-reference to §1.1.17 or §7.

### §4.2 §7.1 — Ready-queue scheduler

**Content:**

The enrichment dispatcher implements a ready-queue, not a level-by-level serial loop. A node N is dispatchable when ALL members of N's dep-set (per §6.3) are in enrichment status `enriched` or status `enrichment_ineligible`.

**Enrichment status values (for §7.1 scheduler purposes):**

- `enriched` — node has completed enrichment; its output is available for downstream enrichment.
- `enrichment_ineligible` — node exists as a stub (external artifact, stdlib module, or `is_external_non_ingested=true` target) and will NEVER receive enrichment. For ORDER purposes, `enrichment_ineligible` is treated identically to `enriched` — it satisfies the dep-set constraint without blocking downstream dispatch. This resolves the potential deadlock where a dep-set includes external/stdlib stub nodes that are never enriched.

**Scheduler behavior:**

- A worker pool of size K (default `min(NumCPU * 2, 16)`; configurable via `capability_tier.concurrency_max`) pulls ready nodes from the queue.
- When a worker completes a node, downstream nodes whose dep-set is newly-fully-satisfied are added to the ready queue immediately.
- One branch of the dep-graph may be 15 levels deep while another is still at level 8 — concurrency does not respect tree-level symmetry, only dep-satisfaction.
- The ORDER is the dependency constraint graph (§6.3). The EXECUTION MODEL is concurrent ready-queue dispatch over that graph.

**Falsifiable:** per §1.1.17 (c).

**Evidence cite:** Part XVII.2.1.

### §4.3 §7.2 — Goroutine pool sizing + back-pressure

**Pool size:**

- Default: `min(NumCPU * 2, 16)`; minimum 1.
- Per-spawn override via `capability_tier.concurrency_max` (§3.1.3).
- Process-wide ceiling enforced: the process ceiling is `min(NumCPU * 4, 64)` (hard maximum; never configurable above this). A per-spawn `concurrency_max` NEVER raises the pool above the process ceiling. If `concurrency_max > process_ceiling`, the effective value is `min(concurrency_max, process_ceiling)` AND a structured WARNING-level log entry is emitted at startup listing the requested value, the ceiling, and the effective value. No silent clamping — every ceiling-hit is visible in startup logs.

**Per-tenant cap (multi-tenant mode):**

- Per-tenant goroutine slot count is set via the config cascade (§3.1.X); one tenant cannot starve the pool. Default 4 workers per tenant; config-cascade-owned (exact storage in 5.5).

**Per-algo cap:**

- CPU-bound algorithms (embeddings, tree-walks) and LLM-call-bound algorithms (summarization, concept-extraction) may carry per-algo concurrency caps to prevent rate-limit saturation. Default values + per-algo overrides are defined in the algorithm registry per §4.3; exact defaults are registry-owned (5.6 specifies them). This sub-section declares that per-algo caps EXIST at the SPEC level.

**Back-pressure:**

- When ready queue size exceeds `pool_size × 4`, new node additions block until queue drains below threshold.
- Falsifiable: an implementation with no back-pressure (unbounded memory growth on large cascades with large ready queues).

**Evidence cite:** Part XVII.2.2.

### §4.4 §7.3 — Decision-maker LLM pattern for non-code corpora

**Applicability:** non-code corpora (markdown docs, research papers, doc-format extensions per §6.5) lack AST-derived structural unit-boundaries. Decision-maker LLMs (DM-LLMs) provide unit-boundary detection.

**DM-LLM contract:**

- **Input:** raw doc text + corpus-level hints (document type, section-heading regex if any, target unit-size hint).
- **Output:** a decision sequence — `{unit_kind: <kind>, span: <byte-range>, enrichment_lane: <lane>}` per detected unit.
- **Possible outputs:** per-section enrichment, per-paragraph enrichment, per-figure-caption enrichment, `skip` (unit is non-enrichment-worthy).

**Concurrency:** DM-LLMs run IN PARALLEL across documents (one DM-LLM per top-level doc; fanout per top-level section if structure permits). DM-LLM output feeds the ready-queue scheduler with unit-tagged enrichment tasks — same scheduler as §7.1.

**Cost model:** DM-LLM dispatch counts against the per-tenant LLM-call quota. DM-LLM uses the model bound to algorithm-registry entry `dm-llm` per §4.3; configuration cascade per §3.1.X resolves the model identifier. No provider-coupled tier names in SPEC — model binding lives in the cascade.

**Code corpora:** AST IS the decision; no DM-LLM needed. The DM-LLM machinery is dormant for code paths.

**Falsifiable:** a non-code corpus ingest that proceeds without invoking a DM-LLM AND falls back to whole-document-as-one-unit chunking (i.e. neither Layer 1 ta-shapes nor Layer 2 LLM-shape-classification nor §7.3 DM-LLM was invoked).

**Evidence cite:** Part XVII.2.3.

### §4.5 §7.4 — Multi-tenant dispatch model

**Tenant identity:** `scope_binding.tenant_id` (str; default unset in CLI mode; required in remote service mode). Per §3.1.3.

**Tenant isolation:**

- Each tenant has its own goroutine quota (default 4 workers per tenant; config-cascade-owned per §3.1.X; §7.4 declares the semantics).
- Tenant-A's ingestion does NOT starve Tenant-B's queries: separate ready queues per tenant; shared worker pool with per-tenant quota.
- Tenant config isolation: config cascade layers are per-tenant (§3.1.X; §7.4 references — exact storage in 5.5).
- Algo registry MAY be shared but per-tenant `algo_provenance_allowlist` (§3.1.3 `trust` group) controls visible algos (scoping detail in 5.6).

**Concurrent ingestion across tenants:** multiple tenants ingesting different artifacts concurrently proceed without cross-tenant interference. Dispatch fairness: weighted-round-robin per `capability_tier.dispatch_priority`.

**Concurrent reads across tenants:** per-tenant query goroutines pull from a shared DB connection pool (sized `N × tenants` by default; tenant quota caps per-tenant connection use). The DGraph adapter (per §1.1.17 (d) + §7.5) MUST support concurrent read AND write.

**Falsifiable:** any cross-tenant data leak — Tenant-A's tuple reads Tenant-B's nodes without an explicit shared-corpus declaration in both tenants' `scope_binding.artifact_allow`.

**Multi-form version pinning compatibility:** A single tenant's query can span multiple artifacts (`artifact_allow=[hylla@HEAD, tillsyn@v2.1, paper-corpus@2026-01]` per §3.1.3 `scope_binding.artifact_allow`). The concurrent-ingestion model means each artifact's `version_pin` is resolved independently and concurrently against the storage backend. Cross-artifact concept-edge resolution (§4.10; deep semantics in 5.6) traverses concurrently across listed artifacts. No schema change needed for multi-artifact concurrent resolution — the `version_pin` opaque-string shape already supports it.

**Evidence cite:** Part XVII.2.4 + XVII.4.

### §4.6 §7.5 — DB concurrency contract

**StoragePort contract:**

- StoragePort implementations MUST support concurrent reads AND concurrent writes.
- Write batching is permitted for throughput optimization BUT MUST NOT block reads during write batches.
- Write batching strategy is implementation choice (e.g. per-cascade-level batched mutation, or per-second time-windowed batches) — the falsifiable case is write batching that BLOCKS concurrent reads.

**DGraph adapter specifics:**

- The DGraph adapter (DROP_11) is the canonical StoragePort impl. Its connection pool is sized configurable per environment: CLI mode (small pool, ~10); remote service mode (large pool per tenant).
- Read replicas: future capability, NOT MVP. DGraph cluster leader/follower is post-MVP.

**Back-ingest forward-pointer:** when a tuple's `version_pin` references a version NOT currently in the graph, Hylla CAN trigger back-ingest of that version on demand. NOT built in MVP. The tuple shape supports it without schema change (`version_pin` is opaque; no schema migration needed). When back-ingest ships, it is a ready-queue producer — the scheduler model from §7.1 covers it without rework.

**Falsifiable:** per §1.1.17 (d) — any DB write path that serializes writes when batching is safe.

**Evidence cite:** Part XVII.2.5 + XVII.5.

### §4.7 §7.6 — Structured-output dispatch (NEW — B2 dev decision)

**Context:** algorithm registry entries (§4.3; deep detail in 5.6) carry an `output_mode` field declaring the structured-output mechanism the algo requires. The DISPATCHER behavior — reading `output_mode` and switching modes — is 5.7-owned (execution model). The algo-entry field shape lands in 5.6.

**`output_mode` values:**

- `object` — dispatcher invokes the language model's object-generation interface; requires provider support for structured object output mode; returns a typed result.
- `tool` — dispatcher invokes the language model's tool-calling interface; returns the structured result via the model's tool-call payload; requires provider tool-calling support.
- `auto` — dispatcher probes provider capability at startup. If provider supports object-mode output, uses `object`. If provider supports only tool-calling, uses `tool`. If provider supports neither, fails loudly at startup with a structured error naming the algorithm and the missing capability. No silent fallback.

**Builder implementation note (non-normative; not for inclusion in SPEC §7.6):** today's canonical LLM library per CLAUDE.md tech stack is `charm.land/fantasy`. Fantasy types matching the §7.6 dispatcher behavior: `ObjectCall` (non-generic) + `ObjectResult[T any]` + `NoObjectGeneratedError` for object mode; `Agent` + `NewAgentTool[TInput any]` for tool mode; `ObjectMode` enum for capability probe. SPEC text describes BEHAVIOR; library type names live in this builder note for Phase 4 convenience only — builder Phase 4 verifies the current fantasy API surface via Context7. SPEC §7.6 normative content does NOT name fantasy primitives.

**DISPATCHER LOCK:** a provider–algo mismatch (`output_mode=object` + provider lacking structured object-mode output support) MUST fail loudly at startup. Never at enrichment dispatch time (too late). Mismatch discovery at request-time is a correctness bug.

**Ownership split:**
- 5.7 owns: SPEC §7.6 declaring the dispatcher behavior (reads `output_mode`, switches modes per above rules; validates at startup; fail-loud on mismatch).
- 5.6 owns: `output_mode` field shape in algo-entry records; per-algo declarations.

**Evidence cite:** dev decision (B2) 2026-05-14; fantasy types from `charm.land/fantasy` API (new, not yet in tree — builder verifies current fantasy API surface at Phase 4 time via Context7).

### §4.8 §7.7 — `models.<algo_id>` cascade keypath family (NEW — B3 dev decision)

**Context:** algorithm registry entries carry a `model_keypath: string` field (5.6 owns the field shape per §4.3). `model_keypath` references the cascade location of the model identifier for that algorithm — it is NOT the model identifier itself.

**`models.<algo_id>` keypath family:**

- Each algorithm `<algo_id>` in the registry (e.g. `dm_llm`, `concept_extraction`, `summarization`) MAY have a corresponding `models.<algo_id>` key in the config cascade (§3.1.X).
- The value at `models.<algo_id>` is the provider-prefixed model identifier string (per §2.1 capability axis config — exact format is provider-specific, e.g. `<provider>/<model-id>`). SPEC names no specific model identifiers.
- Resolution follows the full cascade L_0-L_6; the most-specific non-empty layer wins.
- **Fail-loud if unset at every cascade layer:** if `models.<algo_id>` is unresolved (absent at all cascade layers for an algo that requires a model), startup MUST fail with a structured error naming the algorithm and the missing keypath. No silent fallback to any default model. This is a hard invariant per `feedback_fail_loud_always`.

**Ownership split:**
- The `models.<algo_id>` cascade keypath FAMILY is 5.5-territory (config cascade owns keypath family declaration; 5.5 specifies storage).
- The `model_keypath` algo-entry field shape is 5.6 territory (§4.3 algo-entry shape extension).
- 5.7 REFERENCES both (DM-LLM in §7.3 uses `models.dm_llm`; the DISPATCHER in §7.6 reads `model_keypath` to resolve the correct cascade key). §7 is the canonical cross-ref for the resolution-and-fail-loud behavior.

**Evidence cite:** dev decision (B3) 2026-05-14.

---

## §5 §3.1.3 tuple sub-axis additions

### §5.1 Three new rows (append to existing §3.1.3 table)

Per §3.3 open-registry semantics (5.2): additions do not break existing consumers; unset = default (open-world backward-compat).

| Group | Sub-axis | Type | Default | Notes |
|---|---|---|---|---|
| `capability_tier` | `capability_tier.concurrency_max` | int (1–256) | `min(NumCPU * 2, 16)` | Per-spawn worker pool size cap. Overrides process default for this spawn only; NEVER raised above process-wide ceiling (ceiling = `min(NumCPU * 4, 64)`; ceiling-hit emits WARNING log). See §7.2. |
| `capability_tier` | `capability_tier.dispatch_priority` | int (1–100) | 50 | Weighted-round-robin scheduling weight in multi-tenant mode. Higher = more frequent dispatch turns. CLI mode (single-tenant, `tenant_id` unset): irrelevant but accepted. See §7.4. |
| `scope_binding` | `scope_binding.tenant_id` | str | unset | Multi-tenant isolation key. Required when Hylla runs in remote service mode; unset = single-tenant CLI mode. See §7.4. |

**Visibility sub-axes NOT added.** Per dev simplification 2026-05-12: no `visibility` tuple sub-axis in MVP. Read-time filtering via existing `kinds_allow/deny` + `language_allow/deny` sub-axes (5.2-owned). OWNERSHIP_CONTRACT.md §1 + design notes Part XVIII.6 confirm this.

**Evidence cite:** Part XVII.3.

### §5.2 Placement in §3.1.3 table

Builder appends the 3 rows to the existing §3.1.3 sub-axis registry table. Suggested placement: `capability_tier.concurrency_max` and `capability_tier.dispatch_priority` rows adjacent to the existing `capability_tier.*` rows; `scope_binding.tenant_id` row adjacent to the existing `scope_binding.*` rows. Exact adjacent row is builder's call — maintain logical grouping.

---

## §6 Cross-ref discipline and OWNERSHIP_CONTRACT.md §6 audit

### §6.1 New operation paths discovered during SKETCH authoring

Reviewing the 11 operation paths in OWNERSHIP_CONTRACT.md §6 against §4 (new §7 content):

1. Reads from DGraph or any storage backend — covered.
2. Writes to DGraph or any storage backend — covered.
3. LLM dispatch — covered (§7.3 + §7.4 tenant quota).
4. Structural parsing (tree-sitter invocation, AST walking) — covered (§1.1.17 + §7 preamble).
5. LSP query — covered (§1.1.17 + §7 preamble).
6. Cascade walking — covered (§7.1).
7. Ingestion pipeline dispatch — covered (§7.1 + §7.2).
8. Doc / paper / non-code enrichment dispatch — covered (§7.3).
9. Algorithm registry invocation — covered (§7.2 per-algo cap reference).
10. Shadow create / merge / delete operations — covered (§1.1.17 preamble reference).
11. Multi-tenant scoping — covered (§7.4).

**No new operation paths discovered.** OWNERSHIP_CONTRACT.md §6 does NOT need extension from this SKETCH.

### §6.2 §7 opening sentence cross-ref mandate

The §7 opening sentence (§4.1) explicitly names OWNERSHIP_CONTRACT.md §6 cross-ref discipline. This is the confirmation the spawn-prompt's cross-ref discipline mandate requires.

---

## §7 Section renumbering impact analysis

**Sections being renumbered:**

| Current | New | Title |
|---|---|---|
| §7 | §8 | Quality bars |
| §8 | §9 | Consumer contracts |
| §9 | §10 | Hosted mode auth (Cloud + auth boundary) |
| §10 | §11 | Migration path |
| §11 | §12 | Deferred / out-of-scope |
| §12 | §13 | References |

**CRITICAL: §12 References shifts to §13 References.** SPEC.md has 12 top-level sections before 5.7, NOT 11 (confirmed by plan-QA-falsification). All 6 sections renumber; inserting §7 Execution Model makes SPEC have 13 top-level sections after 5.7.

**Internal cross-references in SPEC.md that must be updated (exhaustive enumeration from plan-QA-falsification sweep):**

The builder must search SPEC.md for all occurrences of `§7`, `§8`, `§9`, `§10`, `§11`, `§12` (as SPEC section references — NOT sub-section refs within the new §7 itself, such as `§7.1`, `§7.2`) and update to new numbers. Confirmed inbound references from SPEC read:

| SPEC line (approx) | Current text (extract) | Required change |
|---|---|---|
| 17 | "§10 migration and §11 deferred" | "§11 migration and §12 deferred" |
| 52 | "see §8" (Consumer roadmap cross-ref) | "see §9" |
| 185 | "§11 deferred rationalization" | "§12 deferred rationalization" |
| 343 | "Roadmap-deferred per §11" | "per §12" |
| 590 | "see §8.4" (Tillsyn consumer) | "see §9.4" |
| 689 | "wiring per §10" (Tillsyn dogfood) | "per §11" |
| 827 | `[FUTURE §7]` in §6.3 boundary sentence | `§7` (resolved by 5.7; sentinel §13.44) |
| 857 | "per §11.13 — preprocessed" (PDF) | "§12.13" |
| 873 | "§11.13 deferred" (PDF-to-markdown) | "§12.13" |
| 1158 | "see §9" (hosted HTTP API) | "see §10" |
| 1169 | "§9" (Wails hosted mode) | "§10" |
| 1302 | "§8.1" (TUI rebuild roadmap) | "§9.1" |
| 1304 | "§10.6" (Tillsyn dogfood roadmap) | "§11.6" |
| 1305 | "§9" (hosted API roadmap) | "§10" |
| 1320 | "roadmap-deferred per §11" | "per §12" |
| 1324 | `## 11. Deferred / out-of-scope` header | `## 12. Deferred / out-of-scope` |
| 1328-1340 | §11.1 ... §11.13 (13 sub-section anchors in Deferred body) | §12.1 ... §12.13 |
| 1344 | `## 12. References` header | `## 13. References` |

Sub-section headers that shift: every `### 8.X` (Quality bars), `### 9.X` (Consumer contracts), `### 10.X` (Cloud/auth), `### 11.X` (Migration) header text must be updated. The builder audits ALL sub-section headers under renumbered sections, not just `##` top-level headers.

Sentinel §13.41 verifies the old §7 title "Quality bars" now appears under §8. Sentinel §13.44 verifies `[FUTURE §7]` no longer appears in §6.3. Additional per-ref sentinels §13.41.a-§13.41.f cover all 6 top-level header renumbers (see §13 sentinels).

---

## §8 Single-droplet rationale

5.7 is a markdown-only SPEC-amendment sub-drop. Same single-droplet rationale as DROP_5.1 + DROP_5.2 + DROP_5.3: one SPEC.md diff in one builder pass.

The SPEC additions are substantial (§1.1.17 expansion + §7 section with 7 sub-sections + 3 tuple sub-axis rows + section renumbering + 18+ internal cross-ref line updates + B2 structured-output sub-section + B3 model-keypath sub-section) but they are logically coherent: one insertion point (§1.1.17), one new section (§7), one table append (§3.1.3). A single build-QA pass can cover all acceptance criteria. Multi-droplet split is NOT warranted.

Exception trigger: if build-QA determines QA-failure-locality is compromised (e.g. §1.1.17 expansion passes but §7 has issues), a 5.7.1a / 5.7.1b split may be warranted. QA agents' call.

---

## §9 Deferred items (NOT in 5.7 scope)

- **§9.1** `[tuples.<id>]` config storage for `concurrency_max`, `dispatch_priority`, `tenant_id` → 5.5.
- **§9.2** Per-tenant algo registry scoping (algorithm visibility filtered by tenant) → 5.6.
- **§9.3** Concept canonical-ID per-tenant scoping → 5.6.
- **§9.4** Read replicas (DGraph cluster leader/follower) → POST-MVP.
- **§9.5** Back-ingest builder drop → POST-MVP (5.7 writes the forward-pointer only).
- **§9.6** DROP_5b retroactive cross-ref absorption: `[FUTURE §1.1.17]` + `[FUTURE §7]` markers in §4.11, §4.14, §6.7 → resolved by DROP_5b; 5.7 does NOT touch those. The only `[FUTURE §7]` that resolves in 5.7's diff is the one in §6.3 (see §7 above).
- **§9.7** Per-algo cap default values → 5.5 (config layer) + 5.6 (algo registry entry shape).
- **§9.8** Tenant config isolation implementation (config cascade layers per-tenant) → 5.5.
- **§9.9** `output_mode` field shape in algo-entry records → 5.6 (algorithm registry deep detail). 5.7 owns the dispatcher behavior only.
- **§9.10** `models.<algo_id>` cascade keypath family declaration + storage → 5.5 (config cascade). 5.7 owns the reference + fail-loud semantics. `model_keypath` algo-entry field → 5.6.
- **§9.11** `enrichment_status` / `enrichment_ineligible` predicate home in DGraph schema → DROP_5b retroactive (§4.1.1 predicate registration). 5.7 authors the LOGICAL STATE in §7.1; the schema-slot is DROP_5b-owned. See OWNERSHIP_CONTRACT.md §1 new row.

---

## §10 YAGNI rulings

- **Per-spawn `concurrency_max` validation (max-value enforcement):** the SPEC says "NEVER raised above process-wide ceiling." The validation logic (at what layer?) is builder/impl scope — SPEC declares the invariant. The 5.7 SPEC text is minimal and correct.
- **`dispatch_priority` in single-tenant mode:** irrelevant but accepted. The SPEC explicitly calls this out ("CLI mode (single-tenant): irrelevant"). No special-casing needed in MVP.
- **DM-LLM provider configuration:** DM-LLM uses the same provider config as enrichment-LLM (already in §2.1 capability axis config). No new provider sub-axis needed in 5.7.

---

## §11 SPEC section count impact

Before 5.7: SPEC.md has 12 numbered top-level sections (§1-§12, with §12 References at the tail — confirmed by plan-QA-falsification review). After 5.7: 13 numbered top-level sections. The new §7 is inserted between §6 (Polyglot tree-sitter ingestion) and §8 (Quality bars, formerly §7). §12 References shifts to §13 References. This is the natural placement for an execution-model section — it logically follows the ingestion contract (§6) that defines what runs concurrently.

---

## §12 Single-droplet row (PLAN reference)

**Droplet 5.7.1**

- **File:** `SPEC.md` (worktree root; markdown-only amendments)
- **Paths:** `SPEC.md`
- **Packages:** — (no Go code)
- **What:** Replace §1.1.17 stub with full 6-clause invariant text. Renumber §7→§8 through §12→§13. Insert new §7 "Execution Model" (7 sub-sections: §7.1-§7.7). Append 3 rows to §3.1.3 table. Update all 18+ inbound cross-refs (see §7 table). Replace `[FUTURE §7]` in §6.3 with `§7`. No tier-coupled model names in SPEC text.
- **Acceptance:** sentinel battery §13.1-§13.X passes (enumerated below; R2 extends to §13.55+ with new sentinels).

---

## §13 Sentinels (build-QA verification grep list)

Build-QA proof + falsification agents run these sentinels against SPEC.md (and/or `git diff HEAD SPEC.md`) at build time. PLAN 5.7.1 A-bullets cross-reference them.

### §13.1-§13.10 — §1.1.17 full invariant + 6 falsification clauses

- **§13.1** `grep -E '§1\.1\.17.*Concurrent-by-construction' SPEC.md` returns ≥1 match (title updated from stub).
- **§13.2** `awk '/^- \*\*§1\.1\.17\b/,/^- \*\*§1\.1\.18\b|^### §/' SPEC.md | grep -cE '\(a\).*10 minutes.*16.core'` returns ≥1 (clause (a) present).
- **§13.3** `awk '/^- \*\*§1\.1\.17\b/,/^- \*\*§1\.1\.18\b|^### §/' SPEC.md | grep -cE '\(b\).*3 minutes'` returns ≥1 (clause (b) present).
- **§13.4** `awk '/^- \*\*§1\.1\.17\b/,/^- \*\*§1\.1\.18\b|^### §/' SPEC.md | grep -cE '\(c\).*level-by-level serial'` returns ≥1 (clause (c) present).
- **§13.5** `awk '/^- \*\*§1\.1\.17\b/,/^- \*\*§1\.1\.18\b|^### §/' SPEC.md | grep -cE '\(d\).*DB write.*serial'` returns ≥1 (clause (d) present).
- **§13.6** `awk '/^- \*\*§1\.1\.17\b/,/^- \*\*§1\.1\.18\b|^### §/' SPEC.md | grep -cE '\(e\).*50.{1,5}faster'` returns ≥1 (clause (e) present).
- **§13.7** `awk '/^- \*\*§1\.1\.17\b/,/^- \*\*§1\.1\.18\b|^### §/' SPEC.md | grep -cE '\(f\).*lock.{0,30}(LLM|DB|network)'` returns ≥1 (clause (f) present).
- **§13.8** `awk '/^- \*\*§1\.1\.17\b/,/^- \*\*§1\.1\.18\b|^### §/' SPEC.md | grep -cE 'See §7'` returns ≥1 (forward-ref to §7 present in §1.1.17).
- **§13.9** The 5.3 §1.1.17 stub title "Bottom-up cascade ORDER is structurally observed" must NOT appear: `grep -cE 'Bottom-up cascade ORDER is structurally observed' SPEC.md` returns 0 (stub replaced, not supplemented).
- **§13.10** `grep -E '^- \*\*§1\.1\.17\b' SPEC.md` returns ≥1 match (slot still present; not accidentally deleted).

### §13.11-§13.20 — NEW §7 "Execution Model" section structure

- **§13.11** `grep -E '^## 7\. Execution Model' SPEC.md` returns ≥1 match (new §7 section header).
- **§13.12** `grep -E '^### §7\.1' SPEC.md` returns ≥1 match (ready-queue scheduler sub-section).
- **§13.13** `grep -E '^### §7\.2' SPEC.md` returns ≥1 match (goroutine pool + back-pressure sub-section).
- **§13.14** `grep -E '^### §7\.3' SPEC.md` returns ≥1 match (decision-maker LLM sub-section).
- **§13.15** `grep -E '^### §7\.4' SPEC.md` returns ≥1 match (multi-tenant dispatch sub-section).
- **§13.16** `grep -E '^### §7\.5' SPEC.md` returns ≥1 match (DB concurrency contract sub-section).
- **§13.17** `awk '/^## 7\. Execution Model/,/^## [89]\./' SPEC.md | grep -cE '§1\.1\.17'` returns ≥1 (§7 anchors back to §1.1.17 in its opening text).
- **§13.18** `awk '/^### §7\.1/,/^### §7\.2/' SPEC.md | grep -cE 'enrichment_ineligible'` returns ≥1 (stub-node state defined in §7.1).
- **§13.18.b** `awk '/^### §7\.1/,/^### §7\.2/' SPEC.md | grep -cE '\[FUTURE §4\.1\.1.status\]'` returns ≥1 (§14.2 LOCK — schema-slot dependency bracket-marker present in §7.1).
- **§13.19** `awk '/^### §7\.1/,/^### §7\.2/' SPEC.md | grep -cE 'ready.?queue'` returns ≥1.
- **§13.20** `awk '/^### §7\.2/,/^### §7\.3/' SPEC.md | grep -cE 'back.?pressure'` returns ≥1.

### §13.21-§13.30 — §7 execution model content verification

- **§13.21** `awk '/^### §7\.2/,/^### §7\.3/' SPEC.md | grep -cE 'min\(NumCPU'` returns ≥1 (pool sizing formula).
- **§13.22** `awk '/^### §7\.2/,/^### §7\.3/' SPEC.md | grep -cE 'concurrency_max'` returns ≥1 (tuple override reference).
- **§13.23** `awk '/^### §7\.3/,/^### §7\.4/' SPEC.md | grep -cE 'DM.LLM|Decision.maker LLM'` returns ≥1.
- **§13.24** `awk '/^### §7\.3/,/^### §7\.4/' SPEC.md | grep -cE 'enrichment_lane'` returns ≥1 (DM-LLM output field).
- **§13.25** `awk '/^### §7\.4/,/^### §7\.5/' SPEC.md | grep -cE 'tenant_id'` returns ≥1 (tenant isolation key).
- **§13.26** `awk '/^### §7\.4/,/^### §7\.5/' SPEC.md | grep -cE 'weighted.round.robin'` returns ≥1 (dispatch fairness algorithm).
- **§13.27** `awk '/^### §7\.4/,/^### §7\.5/' SPEC.md | grep -cE 'dispatch_priority'` returns ≥1 (tuple sub-axis reference).
- **§13.28** `awk '/^### §7\.5/,/^## [89]\./' SPEC.md | grep -cE 'StoragePort'` returns ≥1 (DB concurrency contract names the port).
- **§13.29** `awk '/^### §7\.5/,/^## [89]\./' SPEC.md | grep -cE 'back.ingest'` returns ≥1 (forward-pointer present).
- **§13.30** `awk '/^### §7\.5/,/^## [89]\./' SPEC.md | grep -cE 'NOT MVP|not.*MVP|future.*back.ingest'` returns ≥1 (forward-pointer explicitly NOT MVP).

### §13.31-§13.40 — §3.1.3 tuple sub-axis additions

- **§13.31** `grep -E 'concurrency_max' SPEC.md` returns ≥2 matches (§3.1.3 table row + §7.1 and/or §7.2 reference).
- **§13.32** `grep -E 'dispatch_priority' SPEC.md` returns ≥2 matches (§3.1.3 table row + §7.4 reference).
- **§13.33** `grep -E 'scope_binding.*tenant_id|tenant_id.*scope_binding' SPEC.md` returns ≥1 match (§3.1.3 table row with group label).
- **§13.34** `grep -E 'tenant_id' SPEC.md` returns ≥3 matches (§3.1.3 row + §7.4 definition + §7.4 isolation semantics).
- **§13.35** The §3.1.3 table must NOT contain visibility sub-axes: `grep -iE 'visibility.*sub.axis|scope_binding\.visibility' SPEC.md` returns 0.
- **§13.36** `awk '/^#### Sub-axis registry table/,/^#### scope_binding/' SPEC.md | grep -cE 'concurrency_max'` returns ≥1 (row in the table, not just in prose).
- **§13.37** `awk '/^#### Sub-axis registry table/,/^#### scope_binding/' SPEC.md | grep -cE 'dispatch_priority'` returns ≥1.
- **§13.38** `grep -cE '1[–-]256' SPEC.md` returns ≥1 (`concurrency_max` range declared; accepts en-dash or ASCII hyphen — existing §3.1.3 convention uses en-dash).
- **§13.39** `grep -cE '1[–-]100' SPEC.md` returns ≥1 (`dispatch_priority` range declared; accepts en-dash or ASCII hyphen).
- **§13.40** `grep -cE 'unset.*single.tenant|single.tenant.*CLI' SPEC.md` returns ≥1 (`tenant_id` default semantics).

### §13.41-§13.56 — Section renumbering + internal cross-ref updates + new sentinels (R3 expanded; ~63 individual sentinels counting sub-letter variants)

**Top-level header renumbers (all 6 required — plan-QA confirmed 12 sections before 5.7):**

- **§13.41** `grep -E '^## 8\. Quality bars' SPEC.md` returns ≥1 (old §7 now §8).
- **§13.42** `grep -E '^## 9\. Consumer contracts' SPEC.md` returns ≥1 (old §8 now §9).
- **§13.41.c** `grep -E '^## 10\.' SPEC.md` returns ≥1 (old §9 Cloud/auth now §10).
- **§13.41.d** `grep -E '^## 11\. Migration' SPEC.md` returns ≥1 (old §10 Migration now §11).
- **§13.41.e** `grep -E '^## 12\. Deferred' SPEC.md` returns ≥1 (old §11 Deferred now §12).
- **§13.41.f** `grep -E '^## 13\. References' SPEC.md` returns ≥1 (old §12 References now §13 — CRITICAL).

**Negative sentinels (old headers must be GONE):**

- **§13.41.neg.a** `grep -cE '^## 7\. Quality bars' SPEC.md` returns 0 (old §7 header must not remain at §7).
- **§13.41.neg.b** `grep -cE '^## 12\. References' SPEC.md` returns 0 (old §12 References must not remain at §12).

**Cross-ref renumber sentinels (positive + inverse for distinguishability — C3 fix applied to all):**

- **§13.43.a** (positive): `grep -cE '§11 migration|§12 deferred' SPEC.md` returns ≥1 (new refs present post-renumber).
- **§13.43.b** (inverse): `grep -cE '§10 migration\b|§11 deferred\b' SPEC.md` returns 0 (old refs gone post-renumber — "§11 deferred" in original §1.1.1 must not survive; note "§11 migration" is the NEW form so invert only the OLD forms `§10 migration` + `§11 deferred`).
- **§13.44** `awk '/^### §6\.3/,/^### §6\.[0-9]/' SPEC.md | grep -cE '\[FUTURE §7\]'` returns 0 (bracket-marker resolved to concrete §7 anchor in §6.3 boundary sentence).

**Additional LOCK coverage sentinels (F1/F2/F3):**

- **§13.49** `awk '/^### §7\.2/,/^### §7\.3/' SPEC.md | grep -cE 'ceiling|process.wide'` returns ≥1 (§14.3 LOCK — ceiling enforcement text present in §7.2).
- **§13.50** `awk '/^### §7\.2/,/^### §7\.3/' SPEC.md | grep -cE 'WARNING|warn.*ceiling|ceiling.*warn'` returns ≥1 (§14.3 LOCK — fail-loud ceiling-hit WARNING present; no silent clamping).
- **§13.51** `awk '/^### §7\.3/,/^### §7\.4/' SPEC.md | grep -cE 'dormant|AST IS the decision|no DM.LLM needed'` returns ≥1 (§14.5 LOCK — DM-LLM dormant for code corpora stated in §7.3).
- **§13.52** `awk '/^### §7\.4/,/^### §7\.5/' SPEC.md | grep -cE 'artifact_allow.*version_pin|version_pin.*artifact_allow'` returns ≥1 (§14.10 LOCK — multi-form pinning compatibility note present in §7.4).

**B2 structured-output dispatch sentinels:**

- **§13.53** `grep -cE 'output_mode' SPEC.md` returns ≥1 (§7.6 declares dispatcher behavior).
- **§13.54** `awk '/^### §7\.6/,/^### §7\.7|^## [89]\./' SPEC.md | grep -cE 'fail.{0,10}loud|startup.*fail|fail.*startup'` returns ≥1 (§7.6 — mismatch fails loudly at startup).

**B3 model-keypath sentinels:**

- **§13.55** `awk '/^### §7\.7/,/^## [89]\./' SPEC.md | grep -cE 'model_keypath|models\.<algo_id>'` returns ≥1 (§7.7 — model keypath family present).
- **§13.55.b** `awk '/^### §7\.7/,/^## [89]\./' SPEC.md | grep -cE 'fail.{0,10}loud|unset.*fail|hard invariant'` returns ≥1 (§14.13 LOCK — fail-loud-on-unset clause present in §7.7).

**No-tier-coupling sentinel (B1):**

- **§13.56** `git diff HEAD SPEC.md POLYGLOT_GDD_DESIGN_NOTES.md | grep -ciE '^\+.*(haiku|sonnet|opus|cheap.{0,10}model|expensive.{0,10}model|model.class|tier.class)'` returns 0 (no Anthropic-tier-coupled prose in additions).
- **§13.57** `git diff HEAD SPEC.md | grep -cE '^\+.*\b(ObjectCall|ObjectMode|ObjectResult|NoObjectGeneratedError|NewAgentTool|fantasy)\b'` returns 0 (no fantasy library type names in SPEC additions; library binding lives in CLAUDE.md tech stack and SKETCH builder notes only — WHAT-vs-HOW spec-driven-development principle per SUS-R3.1 dev decision; §14.14 LOCK).

### §13.45-§13.48 — No-workflow-ID + no-v2 discipline (unchanged from R1)

- **§13.45** `git diff HEAD SPEC.md | grep -cE '^\+.*(DROP[_-]?5|drop[_-]?5|workflow/drops/)'` returns 0.
- **§13.46** `git diff HEAD SPEC.md | grep -cE '^\+.*[^§\d]\b5\.[1-7]\b'` returns 0 (no bare `5.7` workflow-version tokens).
- **§13.47** `git diff HEAD SPEC.md | grep -cE '^\+.*(\bHylla v2\b|\bHylla 2\b|next-gen Hylla|Hylla successor)'` returns 0.
- **§13.48** `mage check` from `next/` exits 0 (SPEC.md edits don't touch Go code; trivially green).

---

## §14 LOCKS

### §14.1 Section renumber: §7→§8 through §12→§13 (CRITICAL)

5.7 INSERTS new §7 "Execution Model" between current §6 and current §7. All sections currently numbered §7 through §12 shift up by one (SPEC has 12 sections before 5.7; §12 References → §13 References). Builder must update ALL internal SPEC.md cross-references to the renumbered sections before finalizing the diff. See §7 exhaustive inbound-ref table. Failing to update ANY cross-ref is a substantive build-QA finding.

### §14.2 `enrichment_ineligible` state for stub nodes (EXPLICIT, no silent coercion) + schema-slot dependency

External/stdlib dep-set members that exist as stub nodes with `is_external_non_ingested=true` are treated as `enrichment_ineligible` — not as `enriched`. These are DISTINCT states. `enrichment_ineligible` satisfies the dep-set constraint for ORDER purposes (downstream nodes proceed). This resolution of the §6.3 dep-set deadlock risk (OWNERSHIP_CONTRACT.md §1 row 74) is EXPLICIT: the state is named, queryable, and surfaced. No silent state coercion.

**Schema-slot dependency (acknowledged):** `enrichment_ineligible` is a LOGICAL STATE defined in §7.1 for scheduler semantics. The per-node DGraph predicate that STORES this state (`enrichment_status: string @index(hash)` or equivalent) is NOT authored by 5.7 — it is owned by DROP_5b retroactive (§4.1.1 predicate registration). Until DROP_5b lands, `enrichment_ineligible` is a SPEC-declared state without a DGraph schema slot. This is intentional deferred-schema: the SPEC commits the state machine; the schema-slot lands in DROP_5b. A `[FUTURE §4.1.1-status]` bracket-marker in §7.1 MUST mark this dependency explicitly — DROP_5b resolves it. See OWNERSHIP_CONTRACT.md §1 new row for `enrichment_status` routing.

### §14.3 `concurrency_max` ceiling enforcement (FAIL-LOUD — no silent clamping)

The process ceiling is `min(NumCPU * 4, 64)`. A per-spawn `capability_tier.concurrency_max` NEVER raises the worker pool above this ceiling. If `concurrency_max > process_ceiling`, the effective value is `min(concurrency_max, process_ceiling)` AND a structured WARNING-level log entry MUST be emitted at startup listing: (a) the algorithm or spawn requesting the override, (b) the requested `concurrency_max` value, (c) the process ceiling, (d) the effective value applied. No silent clamping. The SPEC text in §7.2 MUST include this fail-loud rule explicitly. Sentinels §13.49 + §13.50 verify the ceiling-enforcement text and WARNING-log requirement are both present.

### §14.4 `tenant_id` in CLI single-tenant mode (accepted behavior)

`scope_binding.tenant_id` unset = single-tenant CLI mode. `dispatch_priority` is irrelevant in single-tenant mode (no weighted-round-robin among tenants), but is accepted without error. No silent error. No special-casing.

### §14.5 DM-LLM is dormant for code corpora (no special invoke path needed)

The decision-maker LLM machinery (§7.3) is present in the runtime but inactive for code-corpus ingest paths. This is architectural fact, not a configuration flag. AST provides unit boundaries; DM-LLM is not consulted. Attempting to configure DM-LLM activation for a code path is a config-error fail-loud. Sentinel §13.51 verifies the "dormant" / "AST IS the decision" language is present in §7.3.

### §14.6 Back-ingest forward-pointer is NOT MVP (no design commitment)

§7.5 mentions back-ingest as a future capability. This is a FORWARD-POINTER only — it commits that the tuple shape supports it and the scheduler model covers it. It does NOT commit any MVP behavior. No implementation is implied. The forward-pointer word is explicit: "NOT built in MVP."

### §14.7 No visibility sub-axes in 5.7

Visibility tuple sub-axes (`scope_binding.visibility`, any `visibility.*` sub-axis) are DROPPED from MVP per dev simplification 2026-05-12 (design notes Part XVIII.6 + OWNERSHIP_CONTRACT.md §1). 5.7 does NOT introduce visibility sub-axes. Sentinel §13.35 verifies.

### §14.8 §6.3 `[FUTURE §7]` bracket-marker resolves in 5.7's diff

The one `[FUTURE §7]` bracket-marker in §6.3 (boundary sentence: "The ORDER is the dependency constraint graph. The EXECUTION MODEL — concurrent dispatch, scheduling, pool sizing — is per §1.1.17 and `[FUTURE §7]`.") resolves in 5.7 to the concrete `§7` anchor. Other `[FUTURE §7]` or `[FUTURE §1.1.17]` markers in §4.11, §4.14, §6.7 remain as bracket-markers — DROP_5b absorbs them retroactively. This is a deliberate scoping decision: 5.7 resolves ONLY §6.3's bracket-marker (the one directly adjacent to 5.3/5.7 boundary). Sentinel §13.44 verifies §6.3 is clean. Builder must NOT touch other bracket-markers.

### §14.9 No ta imports, no Go code

5.7 is SPEC.md amendments only. Zero Go code. `mage check` green trivially.

### §14.10 §7.4 multi-form version pinning compatibility note placement

The multi-form version pinning compatibility note (Part XVII.4) belongs in §7.4 (multi-tenant dispatch), as it describes how multi-tenant concurrent ingestion interacts with `artifact_allow + version_pin`. It may be a named sub-paragraph (§7.4.1) or a prose paragraph within §7.4. Builder's call on exact formatting — SPEC.md style is consistent across sections. Sentinel §13.52 verifies the note is present.

### §14.11 No provider-coupled tier names in SPEC (B1 — kill tier abstraction)

SPEC.md and POLYGLOT_GDD_DESIGN_NOTES.md Part XVII MUST NOT contain Anthropic-model-class names (`haiku`, `sonnet`, `opus`) or cost-tier framing (`cheap-model role`, `expensive-model role`, `model-class`, `tier-class`). DM-LLM model binding references `models.dm_llm` cascade keypath per §7.7; no inline provider names. Sentinel §13.56 verifies additions are clean.

### §14.12 Structured-output dispatch startup validation (B2)

Provider–algo mismatch for `output_mode` MUST fail at startup, not at first enrichment dispatch. `auto` mode validates capability at startup. `object` / `tool` modes verify provider support at startup. Deferred validation = correctness bug. No fallback mode. Sentinel §13.54 verifies fail-loud startup language in §7.6.

### §14.13 `models.<algo_id>` fail-loud if unset (B3)

If `models.<algo_id>` is absent at ALL cascade layers for an algorithm that requires a model, startup MUST fail with a structured error. No silent fallback to any default model identifier. The fail-loud rule applies at startup, not at first invocation. Sentinel §13.55 verifies the keypath-family reference in §7.7.

### §14.14 No fantasy library type names in SPEC §7.6 additions (WHAT-vs-HOW boundary)

SPEC §7.6 normative content MUST NOT name fantasy library types (`ObjectCall`, `ObjectMode`, `ObjectResult`, `NoObjectGeneratedError`, `NewAgentTool`, or any `charm.land/fantasy` type). This rule implements the dev-decided WHAT-vs-HOW separation (SUS-R3.1): SPEC describes BEHAVIOR; library type names live in SKETCH builder notes (non-normative) and CLAUDE.md tech stack only. Builder authoring SPEC §7.6 text must use behavioral abstraction (e.g. "object-generation interface," "tool-calling interface," "structured object-mode output support") exclusively. Sentinel §13.57 enforces this as a pre-commit gate on the SPEC.md diff.

---

## §15 Deferred items summary

See §9 for the full list. Short form:
- Config storage for 3 new tuple sub-axes → 5.5.
- Per-tenant algo scoping → 5.6.
- Concept canonical-ID per-tenant → 5.6.
- Read replicas → POST-MVP.
- Back-ingest builder → POST-MVP.
- `[FUTURE §7]` / `[FUTURE §1.1.17]` markers in §4.11, §4.14, §6.7 → DROP_5b retroactive.
- Per-algo cap default values → 5.5 + 5.6.
- Config cascade layers per-tenant isolation implementation → 5.5.
- `output_mode` algo-entry field shape → 5.6.
- `models.<algo_id>` cascade keypath family declaration + storage → 5.5; `model_keypath` field → 5.6.
- `enrichment_status` DGraph predicate home → DROP_5b retroactive (§4.1.1). `[FUTURE §4.1.1-status]` bracket-marker in §7.1 marks the dependency.
