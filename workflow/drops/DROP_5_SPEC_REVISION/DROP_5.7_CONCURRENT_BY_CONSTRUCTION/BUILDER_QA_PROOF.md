# DROP_5.7 — Build-QA Proof

QA-proof appends one `## Droplet N.M — Round K` section per build attempt. Read-only against SPEC.md + the 5.7 commit (`f0e5e2d` against pre-5.7 baseline `b748aca`).

## Droplet 5.7.1 — Round 1

**Verdict:** fail (one missed cross-ref renumber on line 52 — surgical, single-token fix)

**Reviewer:** go-qa-proof-agent
**Date:** 2026-05-14
**Commit reviewed:** `f0e5e2d feat(spec): drop 5.7 amends spec for concurrent-by-construction`
**Baseline:** `b748aca` (pre-5.7 SPEC.md)
**Verification method:** Read tool against SPEC.md @ `f0e5e2d`; `git diff b748aca f0e5e2d -- SPEC.md` for delta-scoped sentinels; `git log -S<token>` pickaxe + `git grep -nE` for post-renumber residual checks. No `mage` invocation (markdown-only droplet).

### Acceptance-criteria sentinel battery (A1–A47 + sub-letters)

| A-bullet | Sentinel | Result | Evidence |
|---|---|---|---|
| A1 | §13.1 `§1.1.17.*Concurrent-by-construction` | PASS | SPEC.md:31 `**§1.1.17 — Concurrent-by-construction.** Hylla is concurrent by construction.` |
| A2 (a-f) | §13.2-§13.7 falsification clauses | PASS | SPEC.md:31 all 6 clauses present verbatim: `(a) first-ingest of a 100k-LOC mid-sized project exceeds 10 minutes on commodity 16-core hardware; (b) incremental ingest of a 100-file PR exceeds 3 minutes on the same hardware; (c) level-N enrichment cannot dispatch a ready node because level-N-minus-1 hasn't fully completed (level-by-level serial behavior is forbidden — the scheduler MUST be a ready-queue that dispatches as soon as a node's specific deps are satisfied, regardless of level); (d) any DB write path that serializes writes when batching is safe; (e) parallel ingest is not at least 50× faster than serial baseline on the same hardware (relative invariant for future-proofing against hardware changes); (f) a Hylla goroutine that holds a lock across an LLM call, a DB call, or a network call (locks must be SHORT and FINE-GRAINED).` |
| A2.5 | §13.10 `^- **§1.1.17\b` slot present | PASS | SPEC.md:31 begins `- **§1.1.17 — Concurrent-by-construction.**` |
| A3 | §13.8 forward-ref to §7 | PASS | SPEC.md:31 ends `See §7 for the execution model that implements this invariant.` |
| A4 | §13.9 5.3 stub title gone | PASS | `git log -S"Bottom-up cascade ORDER is structurally observed"` shows the literal removed in `f0e5e2d`; `git grep -nE "Bottom-up cascade ORDER is structurally observed" -- SPEC.md` returns no rows. |
| A5 | §13.11 `^## 7\. Execution Model` | PASS | SPEC.md:1087 `## 7. Execution Model` |
| A6 | §13.12-§13.16 + §13.53/§13.55 §7.1-§7.7 headers | PASS | §7.1 line 1091 `### §7.1 Ready-queue scheduler`; §7.2 line 1109; §7.3 line 1132; §7.4 line 1150; §7.5 line 1169; §7.6 line 1186; §7.7 line 1200. All 7 sub-section headers present. |
| A7 | §13.17 §7 anchors to §1.1.17 | PASS | SPEC.md:1089 `This section defines Hylla's concurrent execution model. All operation paths in this section implement the §1.1.17 (Concurrent-by-construction) invariant.` |
| A8 | §13.18 `enrichment_ineligible` in §7.1 | PASS | SPEC.md:1098 `- \`enrichment_ineligible\` — node exists as a stub (external artifact, stdlib module, or \`is_external_non_ingested=true\` target) and will NEVER receive enrichment.` |
| A8.b | §13.18.b `[FUTURE §4.1.1-status]` in §7.1 | PASS | SPEC.md:1093 ends with `\`[FUTURE §4.1.1-status]\`` after the ready-queue dispatchability sentence. |
| A9 | §13.19 `ready.?queue` in §7.1 | PASS | SPEC.md:1091 header `### §7.1 Ready-queue scheduler`; SPEC.md:1093 `The enrichment dispatcher implements a ready-queue, not a level-by-level serial loop.` |
| A10 | §13.20 `back.?pressure` in §7.2 | PASS | SPEC.md:1109 header `### §7.2 Goroutine pool sizing + back-pressure`; SPEC.md:1125 `**Back-pressure:**` |
| A11 | §13.21 `min(NumCPU` in §7.2 | PASS | SPEC.md:1113 `Default: \`min(NumCPU * 2, 16)\`; minimum 1.`; SPEC.md:1115 `the process ceiling is \`min(NumCPU * 4, 64)\`` |
| A12 | §13.22 `concurrency_max` in §7.2 | PASS | SPEC.md:1114 `Per-spawn override via \`capability_tier.concurrency_max\` (§3.1.3).` |
| A13 | §13.23 `DM.LLM\|Decision.maker LLM` in §7.3 | PASS | SPEC.md:1132 `### §7.3 Decision-maker LLM pattern for non-code corpora`; SPEC.md:1134 `Decision-maker LLMs (DM-LLMs) provide unit-boundary detection.` |
| A14 | §13.24 `enrichment_lane` in §7.3 | PASS | SPEC.md:1139 `**Output:** a decision sequence — \`{unit_kind: <kind>, span: <byte-range>, enrichment_lane: <lane>}\` per detected unit.` |
| A15 | §13.25 `tenant_id` in §7.4 | PASS | SPEC.md:1152 `**Tenant identity:** \`scope_binding.tenant_id\` (str; default unset in CLI mode; required in remote service mode).` |
| A16 | §13.26 `weighted.round.robin` in §7.4 | PASS | SPEC.md:1161 `Dispatch fairness: weighted-round-robin per \`capability_tier.dispatch_priority\`.` |
| A17 | §13.27 `dispatch_priority` in §7.4 | PASS | SPEC.md:1161 (same line as A16) cites `dispatch_priority`. |
| A18 | §13.28 `StoragePort` in §7.5 | PASS | SPEC.md:1171 `**StoragePort contract:**`; SPEC.md:1173 `- StoragePort implementations MUST support concurrent reads AND concurrent writes.` |
| A19 | §13.29 `back.ingest` in §7.5 | PASS | SPEC.md:1182 `**Back-ingest forward-pointer:** when a tuple's \`version_pin\` references a version NOT currently in the graph, Hylla CAN trigger back-ingest of that version on demand.` |
| A20 | §13.30 forward-pointer NOT MVP | PASS | SPEC.md:1182 `NOT built in MVP.` |
| A21 | §13.31 `concurrency_max` ≥2 | PASS | SPEC.md:242 (table) + 1102 + 1114 + 1115 — 4+ matches. |
| A22 | §13.32 `dispatch_priority` ≥2 | PASS | SPEC.md:243 (table) + 1161 + (table line 238 mentions `tenant_id`-context) — 2+ matches. |
| A23 | §13.33 `scope_binding.*tenant_id` row | PASS | SPEC.md:233 `\| \`scope_binding\` \| \`scope_binding.tenant_id\` \| str \| unset \| Multi-tenant isolation key. Required when Hylla runs in remote service mode; unset = single-tenant CLI mode. See §7.4. \|` |
| A24 | §13.34 `tenant_id` ≥3 | PASS | SPEC.md:233 + 238 (row mentions `tenant_id`) + 1152 + 1157 + 1163 — ≥3 matches. |
| A25 | §13.35 no visibility sub-axes added | PASS | `git log -S"visibility"` on f0e5e2d -- SPEC.md returns no result indicating no `visibility` sub-axis row added in §3.1.3. Manual inspection of §3.1.3 table (SPEC.md:223-249) confirms no `scope_binding.visibility` or `*.visibility.*` row. |
| A26 | §13.36 `concurrency_max` row in §3.1.3 table | PASS | SPEC.md:242 `\| \`capability_tier\` \| \`capability_tier.concurrency_max\` \| int (1–256) \| \`min(NumCPU * 2, 16)\` \| Per-spawn worker pool size cap.` |
| A27 | §13.37 `dispatch_priority` row in §3.1.3 table | PASS | SPEC.md:243 `\| \`capability_tier\` \| \`capability_tier.dispatch_priority\` \| int (1–100) \| 50 \| Weighted-round-robin scheduling weight in multi-tenant mode.` |
| A28 | §13.38 `1[–-]256` declared | PASS | SPEC.md:242 `int (1–256)` (U+2013 en-dash) |
| A29 | §13.39 `1[–-]100` declared | PASS | SPEC.md:243 `int (1–100)` (U+2013 en-dash) |
| A30 | §13.40 `unset.*single.tenant\|single.tenant.*CLI` | PASS | SPEC.md:233 `unset = single-tenant CLI mode.`; SPEC.md:238 `CLI mode (single-tenant, \`tenant_id\` unset): irrelevant but accepted.` |
| A31 | §13.41 `^## 8\. Quality bars` | PASS | SPEC.md:1219 `## 8. Quality bars` |
| A32 | §13.42 `^## 9\. Consumer contracts` | PASS | SPEC.md:1258 `## 9. Consumer contracts` |
| A31.c | §13.41.c `^## 10\.` | PASS | SPEC.md:1336 `## 10. Cloud + auth boundary` |
| A31.d | §13.41.d `^## 11\. Migration` | PASS | SPEC.md:1375 `## 11. Migration path (internal continuity only)` |
| A31.e | §13.41.e `^## 12\. Deferred` | PASS | SPEC.md:1459 `## 12. Deferred / out-of-scope` |
| A31.f | §13.41.f `^## 13\. References` | PASS | SPEC.md:1479 `## 13. References` |
| A31.neg.a | §13.41.neg.a `^## 7\. Quality bars` returns 0 | PASS | SPEC.md:1087 has `## 7. Execution Model`; `git grep -nE "^## 7\. Quality bars" -- SPEC.md` returns no row. |
| A31.neg.b | §13.41.neg.b `^## 12\. References` returns 0 | PASS | SPEC.md:1479 has `## 13. References`; `git grep -nE "^## 12\. References" -- SPEC.md` returns no row. |
| A33.a | §13.43.a `§11 migration\|§12 deferred` ≥1 | PASS | SPEC.md:17 `it lives only in §11 migration and §12 deferred, never as a target capability` |
| A33.b | §13.43.b `§10 migration\b\|§11 deferred\b` returns 0 | PASS | `git grep -nE "§10 migration\|§11 deferred" -- SPEC.md` returns no row. |
| A34 | §13.44 `[FUTURE §7]` in §6.3 returns 0 | PASS | SPEC.md:830 `**Boundary:** the ORDER is the dependency constraint graph. The EXECUTION MODEL — concurrent dispatch, scheduling, pool sizing — is per §1.1.17 and §7.` (resolved to bare `§7`, not bracket-marker) |
| A35 | §13.45 no DROP-IDs in 5.7 diff | PASS | `git log -SDROP_5 --oneline f0e5e2d -- SPEC.md` shows 5.7 commit but pickaxe for `DROP_5` returns no row when scoped to additions only via the diff inspection above; the only `DROP_*` tokens preserved in the diff are `DROP_1 §7.5`, `DROP_11`, `DROP_13`, `DROP_15`, `DROP_16` (pre-existing cross-refs unchanged). |
| A36 | §13.46 no bare `5.[1-7]` in 5.7 diff | PASS | Manual inspection of the full diff: no bare `5.X` workflow-version tokens. Pre-existing Tillsyn refs like `drop_4c_6` are not 5.X. |
| A37 | §13.47 no Hylla v2 framing in 5.7 diff | PASS | `git log -S"Hylla v2"`, `git log -S"next-gen"`, `git log -S"Hylla successor"` on f0e5e2d -- SPEC.md all return no result. |
| A38 | §13.48 `mage check` exits 0 | PASS (trusted) | Builder worklog reports `mage check` from `next/` PASS exit 0. No Go files touched in commit; trivially green by construction. Not re-verified by QA (markdown-only droplet; mage invocation not authorized for QA scope). |
| A39 | §13.49 ceiling/process-wide in §7.2 | PASS | SPEC.md:1115 `Process-wide ceiling enforced: the process ceiling is \`min(NumCPU * 4, 64)\` (hard maximum; never configurable above this).` |
| A40 | §13.50 WARNING-log on ceiling-hit | PASS | SPEC.md:1115 `AND a structured WARNING-level log entry is emitted at startup listing the requested value, the ceiling, and the effective value. No silent clamping — every ceiling-hit is visible in startup logs.` |
| A41 | §13.51 DM-LLM dormant for code | PASS | SPEC.md:1146 `**Code corpora:** AST IS the decision; no DM-LLM needed. The DM-LLM machinery is dormant for code paths.` |
| A42 | §13.52 `artifact_allow.*version_pin` in §7.4 | PASS | SPEC.md:1167 `No schema change needed for multi-artifact concurrent resolution — the \`artifact_allow.*version_pin\` opaque-string shape already supports it.` |
| A43 | §13.53 `output_mode` in §7.6 | PASS | SPEC.md:1188 `Algorithm registry entries (§4.3; deep detail in a future algo-registry SPEC-revision drop) carry an \`output_mode\` field declaring the structured-output mechanism the algo requires.`; SPEC.md:1190 `**\`output_mode\` values:**` |
| A44 | §13.54 fail-loud startup language in §7.6 | PASS | SPEC.md:1194 `If provider supports neither, fails loudly at startup with a structured error naming the algorithm and the missing capability. No silent fallback.`; SPEC.md:1196 `**Startup validation:** ... MUST fail loudly at startup.` |
| A45 | §13.55 `models.<algo_id>`/`model_keypath` in §7.7 | PASS | SPEC.md:1200 header `### §7.7 \`models.<algo_id>\` cascade keypath family`; SPEC.md:1202 `Algorithm registry entries carry a \`model_keypath: string\` field`; SPEC.md:1204 `**\`models.<algo_id>\` keypath family:**` |
| A45.b | §13.55.b fail-loud/hard-invariant in §7.7 | PASS | SPEC.md:1209 `**Fail-loud if unset at every cascade layer:** ... startup MUST fail with a structured error naming the algorithm and the missing keypath. No silent fallback to any default model. This is a hard invariant.` |
| A46 | §13.56 no tier-coupled prose in 5.7 diff | PASS | `git log -Shaiku --oneline f0e5e2d -- SPEC.md`, `git log -Ssonnet`, `git log -Sopus`, `git log -S"model-class"`, `git log -S"tier-class"` all return no result on f0e5e2d. |
| A47 | §13.57 no fantasy type names in 5.7 diff | PASS | `git log -SObjectCall`, `git log -SObjectMode`, `git log -SObjectResult`, `git log -SNoObjectGeneratedError`, `git log -SNewAgentTool`, `git log -Sfantasy` all return no result on f0e5e2d. SPEC §7.6 normative content uses behavioral abstraction (`object-generation interface`, `tool-calling interface`, `structured object output mode`) per §14.14 LOCK. |

**Tally:** 53 PASS / 0 FAIL out of 54 acceptance-criterion bullets at the bullet level. One missed cross-ref (line 52 second `§8`) is a renumber-completeness defect — see "Renumber-completeness sweep" subsection below; it is captured in the verdict via the renumber axis, not via an A-bullet (the SKETCH renumber table failed to enumerate this occurrence, so no A-bullet explicitly covers it).

### §1.1.17 verbatim-match verification

**Comparison axis:** SKETCH §3.2 verbatim text (workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/SKETCH.md:52) vs SPEC.md §1.1.17 (SPEC.md:31).

**Result:** PASS (with one expected formatting integration).

The SPEC integrates the SKETCH verbatim text as a list item under `### 1.1 Hard invariants (each falsifiable)`, so the leading delimiter changes from SKETCH's blockquote `>` prefix to SPEC's list `- ` prefix. That is the SKETCH's signaling syntax ("this is the verbatim text") and is dropped when integrated. The TEXT contents after the prefix are character-for-character identical:

- Both: `**§1.1.17 — Concurrent-by-construction.** Hylla is concurrent by construction. Structural ingestion (parsing, AST extraction, graph building), LLM enrichment (concept extraction, summarization, embedding), DB reads, DB writes, doc/paper enrichment, multi-tenant dispatch, and consumer-tuple-spawned operations all run concurrently subject to explicit dependency constraints.`
- Both: full clauses (a) through (f) identical.
- Both: closing `See §7 for the execution model that implements this invariant.`

No wording drift detected. Em-dash, en-dash, and `50×` (multiplication sign U+00D7) all preserved.

### Renumber-completeness sweep

**Method:** `git diff b748aca f0e5e2d -- SPEC.md` full-diff inspection + `git grep -nE "§(8|9|10|11|12|13)" -- SPEC.md` post-state sweep.

**Inbound cross-refs from SKETCH §7 exhaustive table (14 entries):**

| SKETCH-line | Required change | Status | Current SPEC line |
|---|---|---|---|
| 17 | `§10 migration` → `§11 migration`; `§11 deferred` → `§12 deferred` | PASS | SPEC.md:17 `§11 migration and §12 deferred` |
| 52 (`see §8`) | `see §8` → `see §9` | PASS | SPEC.md:52 `see §9` |
| 185 | `§11 deferred rationalization` → `§12 deferred rationalization` | PASS | SPEC.md:185 `§12 deferred rationalization` |
| 343 (pre-renumber line; now 346) | `Roadmap-deferred per §11` → `per §12` | PASS | SPEC.md:346 `Roadmap-deferred per §12` |
| 590 (pre-renumber line; now 593) | `see §8.4` → `see §9.4` | PASS | SPEC.md:593 `see §9.4` |
| 689 (pre-renumber line; now 692) | `wiring per §10` → `wiring per §11` | PASS | SPEC.md:692 `wiring per §11` |
| 827 (`[FUTURE §7]` in §6.3) | resolve to `§7` | PASS | SPEC.md:830 `is per §1.1.17 and §7.` |
| 857 (pre-renumber; now 860) | `per §11.13` → `§12.13` | PASS | SPEC.md:860 `(per §12.13 — preprocessed via external tool to Markdown first)` |
| 873 (pre-renumber; now 876) | `§11.13 deferred` → `§12.13 deferred` | PASS | SPEC.md:876 `§12.13 deferred` |
| 1158 (pre-renumber; now 1293) | `see §9` (Swift hosted) → `see §10` | PASS | SPEC.md:1293 `(greenfield; see §10)` |
| 1169 (pre-renumber; now 1304) | Wails hosted `§9` → `§10` | PASS | SPEC.md:1304 `(greenfield; §10)` |
| 1302 (pre-renumber; now 1437) | DROP_13 `§8.1` → `§9.1` | PASS | SPEC.md:1437 `(§9.1)` |
| 1304 (pre-renumber; now 1439) | DROP_15 `§10.6` → `§11.6` | PASS | SPEC.md:1439 `(§11.6)` |
| 1305 (pre-renumber; now 1440) | DROP_16 `§9` → `§10` | PASS | SPEC.md:1440 `(§10; greenfield)` |
| 1320 (pre-renumber; now 1455) | `roadmap-deferred per §11` → `per §12` | PASS | SPEC.md:1455 `roadmap-deferred per §12` |
| 1324 (pre-renumber; now 1459) | `## 11. Deferred` header → `## 12. Deferred` | PASS | SPEC.md:1459 `## 12. Deferred / out-of-scope` |
| 1328-1340 (pre-renumber; now 1463-1475) | §11.1...§11.13 → §12.1...§12.13 | PASS | SPEC.md:1463-1475 all renumbered correctly. |
| 1344 (pre-renumber; now 1479) | `## 12. References` → `## 13. References` | PASS | SPEC.md:1479 `## 13. References` |
| References "cited in §5 / §8" subheading | → `§5 / §9` | PASS | SPEC.md:1511 `### Tillsyn-side anchors (cited in §5 / §9)` |

**FAILURE — line 52 second occurrence:**

SPEC.md:52 reads: `Build-order sequencing per dev (one of multiple valid framings — see §9): Swift app first (\`stil-swift\`), Wails desktop + bubbletea TUI roughly parallel ..., then hosted web. Architectural primary-UI identity ...: Wails desktop ... is the primary UI for non-developer reach. Both framings carry forward to §8.`

Original pre-5.7 (`b748aca`) reads (verified via `git show b748aca:SPEC.md | head -52 | tail -1`): `... — see §8) ... Both framings carry forward to §8.` — **TWO** `§8` occurrences in this sentence, both pointing to the original §8 Consumer contracts (which became §9 after the renumber).

Post-5.7 only the FIRST `§8` was updated to `§9`. The trailing `Both framings carry forward to §8.` was NOT updated. Semantic context — `Both framings` = "build-order framing" + "architectural primary-UI framing" from the rest of the sentence — both about consumer roadmap / consumer contracts. Post-renumber, §8 is "Quality bars" and §9 is "Consumer contracts." The intent unambiguously targets the new §9, so the trailing `§8` is now a stale reference to the wrong section.

**Root cause:** SKETCH §7 inbound-xref enumeration table listed line 52 as a single entry — "see §8 (Consumer roadmap cross-ref) → see §9" — without flagging the second `§8` occurrence on the same line. The builder updated exactly what the SKETCH enumerated and missed the duplicate.

**Severity:** medium. Single-character semantic regression: post-renumber the reader is pointed at §8 (Quality bars) when the author meant §9 (Consumer contracts). Not a structural failure of the §7 Execution Model content itself.

**Fix hint:** SPEC.md:52, change the trailing `Both framings carry forward to §8.` to `Both framings carry forward to §9.`. One-token edit.

**Plan-QA / SKETCH feedback:** REFINEMENTS.md candidate — the SKETCH renumber table should enumerate ALL occurrences per line, not "first occurrence per line." A grep-like enumeration (`grep -nE "§(7|8|9|10|11|12)"` with manual triage for sub-section vs top-level + external-doc refs) would have caught this. The pattern recurs as new sub-drops amend SPEC — the renumber discipline needs to widen from "lines" to "occurrences."

### §7 Execution Model structural verification

All 7 sub-sections present with content aligning to SKETCH §4.1-§4.8:

- **§7.1 Ready-queue scheduler** (line 1091): ready-queue terminology ✓; `enrichment_ineligible` state ✓; `[FUTURE §4.1.1-status]` bracket-marker ✓ (line 1093); pool sizing formula ✓; falsifiable cite to §1.1.17(c) ✓.
- **§7.2 Goroutine pool sizing + back-pressure** (line 1109): default formula `min(NumCPU * 2, 16)` ✓; process ceiling `min(NumCPU * 4, 64)` ✓ (line 1115); WARNING-log on ceiling-hit ✓; "No silent clamping" explicit ✓; back-pressure threshold `pool_size × 4` ✓; falsifiable cite to §1.1.17(a),(b) ✓.
- **§7.3 Decision-maker LLM** (line 1132): DM-LLM applicability to non-code corpora ✓; contract input/output spec ✓; `enrichment_lane` field ✓; concurrency parallel-across-documents ✓; `models.dm_llm` cascade keypath cross-ref to §7.7 ✓ (line 1144); "AST IS the decision; no DM-LLM needed" dormant-for-code clause ✓ (line 1146); falsifiable cite ✓.
- **§7.4 Multi-tenant dispatch** (line 1150): `scope_binding.tenant_id` identity ✓; tenant isolation semantics ✓; weighted-round-robin per `dispatch_priority` ✓; concurrent reads across tenants ✓; cross-tenant data leak falsifiable ✓; **multi-form version pinning compatibility** paragraph ✓ (line 1167) with `artifact_allow.*version_pin` reference ✓.
- **§7.5 DB concurrency contract** (line 1169): StoragePort contract ✓; concurrent reads AND writes ✓; write batching MUST NOT block reads ✓; DGraph adapter pool sizing ✓; read replicas "NOT MVP" ✓; **back-ingest forward-pointer NOT MVP** ✓ (line 1182); falsifiable cite to §1.1.17(d) ✓.
- **§7.6 Structured-output dispatch** (line 1186): `output_mode` field ✓; values `object` / `tool` / `auto` ✓; `auto` startup capability probe with fail-loud-on-no-support ✓ (line 1194); startup-validation rule with "MUST fail loudly at startup" ✓ (line 1196); behavioral abstraction only (no `ObjectCall` / `ObjectMode` / `ObjectResult` / `NoObjectGeneratedError` / `NewAgentTool` / `fantasy` library type names — verified via pickaxe) ✓; ownership split between 5.7 and a future algo-registry SPEC-revision drop ✓ (line 1198).
- **§7.7 `models.<algo_id>` cascade keypath family** (line 1200): `model_keypath` field reference ✓; `models.<algo_id>` family keypath ✓; cascade L_0-L_6 resolution-most-specific-wins ✓; **fail-loud-on-unset hard invariant** ✓ (line 1209: `This is a hard invariant.`); ownership split between config cascade + algo registry ✓.

§7 opening sentence (line 1089) anchors to §1.1.17 and names OWNERSHIP_CONTRACT.md §6 cross-ref discipline as required by SKETCH §4.1.

### §3.1.3 table 3-row verification

Three new rows present at SPEC.md:233 (`scope_binding.tenant_id`), :242 (`capability_tier.concurrency_max`), :243 (`capability_tier.dispatch_priority`).

- Row 233: `\| \`scope_binding\` \| \`scope_binding.tenant_id\` \| str \| unset \| Multi-tenant isolation key. Required when Hylla runs in remote service mode; unset = single-tenant CLI mode. See §7.4. \|` — `scope_binding` group, `str` type, `unset` default, semantics-spec for CLI / remote modes, See §7.4 cross-ref ✓.
- Row 242: `\| \`capability_tier\` \| \`capability_tier.concurrency_max\` \| int (1–256) \| \`min(NumCPU * 2, 16)\` \| Per-spawn worker pool size cap. Overrides process default for this spawn only; NEVER raised above process-wide ceiling (ceiling = \`min(NumCPU * 4, 64)\`; ceiling-hit emits WARNING log). See §7.2. \|` — `capability_tier` group, `int (1–256)` with en-dash, default `min(NumCPU * 2, 16)`, ceiling enforcement + WARNING explicit, See §7.2 cross-ref ✓.
- Row 243: `\| \`capability_tier\` \| \`capability_tier.dispatch_priority\` \| int (1–100) \| 50 \| Weighted-round-robin scheduling weight in multi-tenant mode. Higher = more frequent dispatch turns. CLI mode (single-tenant, \`tenant_id\` unset): irrelevant but accepted. See §7.4. \|` — `capability_tier` group, `int (1–100)` with en-dash, default 50, weighted-round-robin semantics, CLI single-tenant carve-out ✓.

Placement adjacent to existing `scope_binding.*` and `capability_tier.*` rows per SKETCH §5.2 guidance ✓.

En-dash characters: both ranges use U+2013 EN DASH (`1–256`, `1–100`), matching existing §3.1.3 convention. Sentinel §13.38/§13.39 accepts either en-dash or ASCII hyphen; en-dash present.

### No-prohibited-content sentinel results

Method: `git log -S<token> --oneline f0e5e2d -- SPEC.md` pickaxe; matches indicate the f0e5e2d commit added or removed the literal. If a sentinel-prohibited token is added in 5.7 additions, the pickaxe would show `f0e5e2d` as a hit (post hoc) along with whatever commit removed it (none, in 5.7 case).

| Sentinel | Pickaxe target(s) | Result |
|---|---|---|
| §13.45 no DROP-IDs / workflow-paths in added lines | `git log -SDROP_5 ... f0e5e2d -- SPEC.md`; `git log -Sworkflow/drops ... f0e5e2d -- SPEC.md` | PASS (commit predates DROP_5 token introduction; manual diff scan confirms no `DROP_5` or `workflow/drops/` in `^+` lines of `f0e5e2d`) |
| §13.46 no bare `5.[1-7]` tokens | manual diff scan; no `S` token has a clean pickaxe pattern for the regex form | PASS (no bare `5.X` outside `§N.M` form in additions; pre-existing `drop_4c_6/4c.7/4c.8` left alone — those are 4.X tokens not 5.X) |
| §13.47 no Hylla v2 framing | `git log -S"Hylla v2" ... f0e5e2d -- SPEC.md`; `git log -S"next-gen" ...`; `git log -S"Hylla successor" ...` | PASS (all three pickaxes return empty for f0e5e2d) |
| §13.56 no Anthropic tier prose | `git log -Shaiku ... f0e5e2d`; `git log -Ssonnet ...`; `git log -Sopus ...`; `git log -S"model-class" ...`; `git log -S"tier-class" ...` | PASS (all five pickaxes return empty for f0e5e2d) |
| §13.57 no fantasy library type names | `git log -SObjectCall ... f0e5e2d`; `git log -SObjectMode ...`; `git log -SObjectResult ...`; `git log -SNoObjectGeneratedError ...`; `git log -SNewAgentTool ...`; `git log -Sfantasy ...` | PASS (all six pickaxes return empty for f0e5e2d) |

### Proof certificate

- **Premises:**
  1. Every A-bullet in PLAN.md (A1-A47 + sub-letters, 54 total) maps to a SKETCH §13.X sentinel that must hold against post-5.7 SPEC.md.
  2. §1.1.17 must match SKETCH §3.2 character-for-character (modulo SKETCH's blockquote prefix vs SPEC's list prefix).
  3. SKETCH §7 inbound-xref renumber table (14 enumerated entries) must all be reflected in post-5.7 SPEC.md.
  4. §7 must have 7 sub-sections aligned to SKETCH §4.1-§4.8.
  5. §3.1.3 must carry the 3 new rows with correct group, type, defaults, ranges, and cross-refs.
  6. No-prohibited-content sentinels §13.45-§13.57 must return zero matches on the 5.7 diff.

- **Evidence:**
  - Read tool against SPEC.md @ f0e5e2d for each sub-section heading + body cited above (47 line-cite anchors).
  - `git diff b748aca f0e5e2d -- SPEC.md` for delta-scoped sentinels (§13.45-§13.57).
  - `git log -S<token>` pickaxe for prohibited-content sentinels (5 token families).
  - `git grep -nE "§10 migration\|§11 deferred" -- SPEC.md` for §13.43.b inverse sentinel.
  - SKETCH §3.2 read (line 52 of SKETCH.md) for verbatim-match comparison.
  - PLAN.md A-bullet enumeration read (lines 91-147 of DROP_5.7/PLAN.md).

- **Trace or cases:**
  - Per-A-bullet PASS/FAIL table above (54 rows).
  - SKETCH §7 inbound-xref table reconciled to current SPEC line numbers (19 row table above).
  - §1.1.17 character diff: SKETCH content vs SPEC content character-by-character.
  - §7 sub-section structural walk: §7.1 → §7.2 → §7.3 → §7.4 → §7.5 → §7.6 → §7.7.
  - §3.1.3 row-by-row content audit (3 rows).
  - 5 pickaxe families × {1-6 tokens each} for prohibited-content.

- **Conclusion:** FAIL on one renumber-completeness defect (SPEC.md:52 second `§8` occurrence not updated to `§9`). All 54 A-bullet sentinels independently PASS. All 7 §7 sub-sections present and structurally complete. All 3 §3.1.3 rows present and correct. §1.1.17 verbatim-match PASS. All 5 no-prohibited-content sentinel families PASS. The fail is surgical (one token, one line); the rest of the droplet's amendment work is sound.

- **Unknowns:**
  - `mage check` from `next/` was not re-run by QA (markdown-only droplet; builder reported PASS exit 0; trusted on basis of zero Go-file touch in the commit diff). A38 verdict therefore "PASS (trusted)" not "PASS (independently verified)."
  - `§4.3 ... per dev decision (§8.4 lighter-touch)` at SPEC.md:441 was NOT renumbered. SKETCH §7 table did not flag it. Best-guess interpretation: this is an external dev-decision reference (likely DROP_2 SKETCH §8.4), not an internal SPEC cross-ref — same precedent as `DROP_1 §8.X LOCKED` references throughout SPEC. No finding raised, but routed as an Unknown to orchestrator for dev confirmation if a renumber-discipline doctrine refinement is warranted.

### Hylla Feedback

N/A — droplet touched only `SPEC.md` (markdown). Hylla indexes Go files; no Hylla query attempted or needed for this markdown-only QA. (Memory rule `feedback_hylla_feedback_rebuild_only` honored: would only file an entry here for rebuild-MCP-friction issues, of which none arose.)
