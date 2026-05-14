# DROP_5.7 — Plan-QA Proof, Round 1

**Verdict:** fail

**Round:** 1
**Reviewer:** go-qa-proof subagent
**Date:** 2026-05-14
**Scope:** SKETCH.md R1 (439 lines) + PLAN.md (38 A-bullets, A1-A38)
**Sources read:**
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/SKETCH.md` (full)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/PLAN.md` (full)
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` (full, 183 lines)
- `POLYGLOT_GDD_DESIGN_NOTES.md` Part XVII (lines 1209-1328)
- `SPEC.md` §1.1.17 stub (line 31), §3.1.3 table (lines 218-246), §4.1.1 (lines 365-388), §4.2.1 (lines 399-436), §6.3 (lines 810-827), §6.7 (lines 904-1014), §7-§11 (line 1084+)

Verdict is `fail` because (a) two demonstrated SKETCH internal cross-ref bugs (C1 and a related forward-ref) require correction, (b) one sentinel (§13.43 / A33) has provably-weak grammar that cannot distinguish updated from un-updated state, (c) one unmapped sentinel (§13.10) is missing from PLAN.md's A-bullet table. None are scope or boundary failures; all are mechanical SKETCH-text bugs the planner can fix in R2 without re-architecture.

---

## 1. Source-text fidelity

### 1.1 §1.1.17 invariant text — Part XVII.1 verbatim verification

**Verdict:** PASS with one explicit addition.

Compared SKETCH §3.2 (line 52) verbatim against POLYGLOT_GDD_DESIGN_NOTES.md Part XVII.1 (line 1223).

- All 6 falsification clauses (a) through (f) match verbatim. Clause-by-clause spot checks:
  - (a) "first-ingest of a 100k-LOC mid-sized project exceeds 10 minutes on commodity 16-core hardware" — identical in both.
  - (b) "incremental ingest of a 100-file PR exceeds 3 minutes on the same hardware" — identical.
  - (c) "level-N enrichment cannot dispatch a ready node because level-N-minus-1 hasn't fully completed (level-by-level serial behavior is forbidden — the scheduler MUST be a ready-queue that dispatches as soon as a node's specific deps are satisfied, regardless of level)" — identical.
  - (d) "any DB write path that serializes writes when batching is safe" — identical.
  - (e) "parallel ingest is not at least 50× faster than serial baseline on the same hardware (relative invariant for future-proofing against hardware changes)" — identical.
  - (f) "a Hylla goroutine that holds a lock across an LLM call, a DB call, or a network call (locks must be SHORT and FINE-GRAINED)" — identical.
- Pre-clause framing — identical.

**Explicit addition** (acceptable but should be flagged in R2 notes):
SKETCH §3.2 closes with "See §7 for the execution model that implements this invariant." — this sentence is NOT in Part XVII.1. This is a SKETCH-author addition to satisfy sentinel §13.8 (`See §7` forward-ref). Functionally correct; planner should add a one-line note acknowledging the addition vs verbatim source.

### 1.2 §7 sub-section content — Part XVII.2.1-2.5 fidelity

**Verdict:** PASS (paraphrased, not verbatim — explicitly intended per SKETCH framing).

Spot-checked SKETCH §4.2 (§7.1 ready-queue) against Part XVII.2.1 (lines 1229-1240):
- "Worker pool of size K ... default `min(NumCPU * 2, 16)`" — present in both.
- "When a worker completes a node, downstream nodes whose dep-set is newly-satisfied are added to the ready queue" — present in both.
- "One branch ... 15 levels deep while another is still at level 8 — concurrency does not respect tree-symmetry, only dep-satisfaction" — present in both.

SKETCH §4.2 adds the `enrichment_ineligible` state semantics (resolving OWNERSHIP_CONTRACT.md §1 row 74) — this is NEW relative to Part XVII.2.1, but explicitly per the routed-concern resolution (concerns to verify-or-clear, item below). Authorial extension is in scope.

SKETCH §4.3-§4.6 (§7.2-§7.5) similarly paraphrase Part XVII.2.2-2.5 — semantics preserved; no fabrication; evidence cites present per LOCK §14.

---

## 2. Inherited-input verification

### 2.1 SPEC.md §1.1.17 stub (line 31)

**Verdict:** PASS.

SPEC.md line 31 reads:

> **§1.1.17 — Bottom-up cascade ORDER is structurally observed by the execution model.** A node N is eligible for enrichment dispatch IFF every member of N's dep-set (defined per §6.3) has reached status `enriched`. Level-by-level-serial dispatch (waiting for every Level-K node before any Level-(K+1) node) is FORBIDDEN — once N's specific dep-set is satisfied, N is dispatch-eligible regardless of other Level-K peers' state. Concrete falsification clauses, ready-queue scheduler, goroutine pool sizing, and back-pressure are owned by §7.

Stub exists, anchored at §1.1.17 slot. The full-replacement strategy in SKETCH §3.1 is correctly framed: "5.7 REPLACES this bullet entirely with the full invariant text below."

### 2.2 SPEC.md §6.3 `[FUTURE §7]` bracket-marker

**Verdict:** PASS — bracket-marker present at exactly one location in §6.3 body.

SPEC.md line 827 reads:

> **Boundary:** the ORDER is the dependency constraint graph. The EXECUTION MODEL — concurrent dispatch, scheduling, pool sizing — is per §1.1.17 and `[FUTURE §7]`.

This is the marker SKETCH §14.8 LOCK + sentinel §13.44 commit to resolving in 5.7's diff. The other `[FUTURE §7]` / `[FUTURE §1.1.17]` markers (§4.11 line 505, §4.14 line 569, §6.7 line 987) are explicitly left for DROP_5b per SKETCH §14.8. Scope respected.

### 2.3 SPEC.md §6.7 dep tracking + §4.1.1 enrichment_* siblings + §4.2.1 type families

**Verdict:** PASS.

- §6.7 dep-tracking refined-hybrid (c') model present at SPEC.md lines 904-1014. Three layers (denormalized scalar lists + typed `[uid] @reverse` edges + `@facets`) declared.
- §4.1.1 (lines 365-388) declares the 5 sibling top-level scalar enrichment predicates: `enrichment_algo_provenance`, `enrichment_algo_version`, `enrichment_review_due`, `enrichment_last_reviewed_at`, `enrichment_review_pass`. Matches SKETCH's claim that "5.3 landed the enrichment_* siblings" (no SKETCH overreach into 5.3 territory).
- §4.2.1 (lines 399-436) declares `doc.*` / `concept.*` / `paper.*` type families and `node_language` predicate. Matches SKETCH's claim that "5.3 landed the type-family stubs" (no overreach).

### 2.4 SPEC.md current §7 "Quality bars" header (renumber target)

**Verdict:** PASS.

SPEC.md line 1084 reads `## 7. Quality bars` — confirmed renumber target for §8 per SKETCH §4.0. Renumber action correctly identifies the source line.

---

## 3. OWNERSHIP_CONTRACT.md §6 audit — no new operation paths needed

**Verdict:** PASS.

OWNERSHIP_CONTRACT.md §6 (lines 122-138) enumerates 11 operation paths:

1. Reads from DGraph or any storage backend.
2. Writes to DGraph or any storage backend.
3. LLM dispatch.
4. Structural parsing (tree-sitter, AST walking).
5. LSP query.
6. Cascade walking.
7. Ingestion pipeline dispatch.
8. Doc / paper / non-code enrichment dispatch.
9. Algorithm registry invocation.
10. Shadow create / merge / delete operations.
11. Multi-tenant scoping.

Cross-checked SKETCH §4.1-§4.6 content against this list (SKETCH §6.1):

- §7.1 ready-queue → covered by paths 1+2+6+7.
- §7.2 goroutine pool + back-pressure → covered by paths 3+7+9.
- §7.3 DM-LLM → covered by paths 3+8.
- §7.4 multi-tenant → covered by path 11 + path 3 (per-tenant LLM quota).
- §7.5 DB concurrency → covered by paths 1+2.

No new operation path in SKETCH §4 falls outside the 11. Planner's claim "no new operation paths needed in §6" is accurate.

---

## 4. Cross-sub-drop boundary respect

**Verdict:** PASS.

Per OWNERSHIP_CONTRACT.md §1, 5.7 owns:
- "Concurrent-by-construction invariant (§1.1.17 NEW)" (row 31 of contract table).
- "Execution Model — ready-queue scheduler + goroutine pools + back-pressure + concurrency limits (§7 NEW)" (row 32).
- "Decision-maker LLM pattern for non-code corpora" (row 33).
- "Multi-tenant dispatch model + per-tenant isolation + per-tenant quotas" (row 34).
- "DB concurrency contract — StoragePort impls MUST support concurrent read + write" (row 35).
- "Tuple sub-axis additions: `capability_tier.concurrency_max`, `capability_tier.dispatch_priority`, `scope_binding.tenant_id`" (row 36).
- "Falsifiable throughput targets" (row 37).

SKETCH §2.2-§2.6 explicit boundary-outs (verified):
- §2.2 No config cascade storage → confirmed: §4.3 references "L_3 / L_4 config (5.5 territory)" without authoring.
- §2.3 No per-tenant algo registry scoping → confirmed: §4.5 references "`algo_provenance_allowlist` (§3.1.3 `trust` group)" without authoring algo registry semantics.
- §2.4 No concept canonical-ID per-tenant scoping → confirmed: not authored anywhere in §4.
- §2.5 No read replicas → confirmed: §4.6 says "future capability, NOT MVP. DGraph cluster leader/follower is post-MVP."
- §2.6 No back-ingest builder → confirmed: §4.6 / §14.6 forward-pointer only.
- §2.7 No §6.3 ORDER text change → confirmed: SKETCH explicitly says "§6.3 stays 5.3-owned" and resolves only the `[FUTURE §7]` bracket-marker.

No overreach into 5.4/5.5/5.6 territory. Boundary-out items respected.

---

## 5. Routed R2 concern — stub-node enrichment-state semantics

**Verdict:** PASS — `enrichment_ineligible` resolution coherent across SKETCH §4.2 / §14.2 / A8 / §13.18.

OWNERSHIP_CONTRACT.md §1 row 74 (added 2026-05-14): "§6.3 dep-set ORDER + stub-node enrichment-state semantics — §6.3 invariant requires all dep-set members be `enriched` before X enriches, but external/stdlib dep-set members may be stub nodes never ingested. ... | **5.7** (execution model owns dep-set semantics + stub-node enrichment behavior)".

Resolution alignment:

- **SKETCH §4.2** (line 91): "`enrichment_ineligible` — node exists as a stub (external artifact, stdlib module, or `is_external_non_ingested=true` target) and will NEVER receive enrichment. For ORDER purposes, `enrichment_ineligible` is treated identically to `enriched` — it satisfies the dep-set constraint without blocking downstream dispatch. This resolves the potential deadlock where a dep-set includes external/stdlib stub nodes that are never enriched."
- **SKETCH §14.2 LOCK** (line 391): "External/stdlib dep-set members that exist as stub nodes with `is_external_non_ingested=true` are treated as `enrichment_ineligible` — not as `enriched`. These are DISTINCT states. ... No silent state coercion."
- **PLAN.md A8** (line 94): "`enrichment_ineligible` state defined in §7.1. (SKETCH §13.18)"
- **Sentinel §13.18** (SKETCH line 339): `awk '/^### §7\.1/,/^### §7\.2/' SPEC.md | grep -cE 'enrichment_ineligible' returns ≥1`.

Resolution coherent. Distinct-state framing honors `feedback_fail_loud_always` (no silent coercion of stub to `enriched`).

---

## 6. Concerns C1 / C2 / C3 verdicts

### 6.1 C1 — SKETCH §4.0 line 74 cross-ref bug

**Verdict:** CONFIRMED BUG.

SKETCH line 74 reads: "Sentinel §13.5 LOCK and §14.1 verification sentence both enforce this." This sentence appears under SKETCH §4.0 "Section number action" (the renumber instructions).

Verify what §13.5 actually is — SKETCH line 323:

> **§13.5** `awk '/^- \*\*§1\.1\.17\b/,/^- \*\*§1\.1\.18\b|^### §/' SPEC.md | grep -cE '\(d\).*DB write.*serial'` returns ≥1 (clause (d) present).

§13.5 is the §1.1.17 falsification clause (d) sentinel — DB-write-serial detection. It does NOT enforce the renumber action.

Verify what §14.1 actually is — SKETCH line 387:

> ### §14.1 Section renumber: §7→§8 through §11→§12 (CRITICAL)

§14.1 IS the renumber LOCK — correct citation.

The actual renumber sentinels are §13.41 (line 371: `^## 8\. Quality bars`), §13.42 (line 372: `^## 9\. Consumer contracts`), §13.43 (line 373: cross-ref update), and §13.44 (line 374: `[FUTURE §7]` resolution in §6.3).

**Fix in R2:** replace "Sentinel §13.5 LOCK" with "Sentinels §13.41, §13.42, §13.44 LOCK" (or "§13.41-§13.44").

### 6.2 C1-related — additional cross-ref slip in SKETCH §7

SKETCH §7 (line 260) reads:

> Sentinel §13.8.a verifies the old §7 title "Quality bars" now appears under §8. Sentinel §13.8.b verifies `[FUTURE §7]` no longer appears in §6.3.

There is NO §13.8.a or §13.8.b in the sentinel list — §13.8 (line 326) is the `See §7` forward-ref sentinel for §1.1.17. The actual sentinels intended are §13.41 (Quality bars under §8) and §13.44 (`[FUTURE §7]` in §6.3 = 0).

**Fix in R2:** replace `§13.8.a / §13.8.b` with `§13.41 / §13.44`.

### 6.3 C2 — A-bullet count vs sentinel count

**Verdict:** UNMAPPED SENTINEL — §13.10.

Counted sentinels in SKETCH §13: §13.1 through §13.48 = **48 sentinels** total.

PLAN.md A1-A38 = 38 acceptance criteria.

Most A-bullets map 1:1 to sentinels; two A-bullets map 1:many:
- A2 → §13.2-§13.7 (1→6).
- A6 → §13.12-§13.16 (1→5).

That accounts for 38 + 5 + 4 = 47 mapped sentinels.

**Unmapped sentinel:** §13.10 (SKETCH line 328):

> **§13.10** `grep -E '^- \*\*§1\.1\.17\b' SPEC.md` returns ≥1 match (slot still present; not accidentally deleted).

§13.10 verifies that the §1.1.17 slot is not accidentally deleted during the replacement edit. This is a load-bearing sentinel (defends against builder mis-edit). No A-bullet in PLAN.md mentions it.

**Fix in R2:** add A2.5 (or renumber-shift) mapping to §13.10 ("§1.1.17 slot still present after replacement edit; bullet exists, not just deleted"). Alternatively, fold into A1 as a compound criterion.

Note: this is the ONLY unmapped sentinel I could locate. §13.10 fits the dev-flagged "10 sentinels unmapped" framing as a single demonstrated miss; the actual count is 1, not 10. The PLAN.md mapping is otherwise complete.

### 6.4 C3 — A33 / §13.43 sentinel weakness

**Verdict:** CONFIRMED WEAK GRAMMAR.

§13.43 (SKETCH line 373):

> **§13.43** `grep -E '§10 migration|§11 deferred|§12 deferred' SPEC.md` returns ≥1 (cross-refs updated — specifically §1.1.1 or similar that cites migration + deferred sections).

SPEC.md §1.1.1 (line 17) currently reads: "lives only in §10 migration and §11 deferred, never as a target capability."

- **Pre-renumber state**: regex matches `§10 migration` (yes) AND `§11 deferred` (yes) → returns ≥1.
- **Post-renumber state (target)**: text becomes "§11 migration and §12 deferred". Regex matches `§12 deferred` (yes) → returns ≥1.

The sentinel returns ≥1 in BOTH the un-updated AND updated states. It cannot distinguish. A builder who FORGOT to update §1.1.1's cross-ref would still pass §13.43 because `§10 migration` still matches.

**Severity:** medium. The sentinel exists but does not enforce its intended invariant. A real audit would require either:

- Inverse sentinel: `grep -cE '§10 migration|§11 deferred' SPEC.md` returns 0 AFTER renumber (the OLD references must be gone).
- Plus positive sentinel: `grep -cE '§11 migration|§12 deferred' SPEC.md` returns ≥1 (the NEW references must be present).

Both forms needed; current §13.43 alone is insufficient.

**Fix in R2:** split §13.43 into §13.43.a (positive: new refs present, e.g. `grep -E '§11 migration|§12 deferred' SPEC.md` returns ≥1) and §13.43.b (inverse: old refs gone, e.g. `grep -cE '§10 migration\b|§11 deferred\b' SPEC.md` returns 0). Update A33 to reference both.

---

## 7. Per-A-bullet verification table

Per spawn prompt requirement: A1-A38 with evidence quote.

| A | Sentinel(s) | Claim | Evidence quote (≤2 lines) | Verdict |
|---|---|---|---|---|
| A1 | §13.1 | §1.1.17 renamed to Concurrent-by-construction | SKETCH §3.2 line 52: "§1.1.17 — Concurrent-by-construction. Hylla is concurrent by construction." | PASS |
| A2 | §13.2-§13.7 | All 6 falsification clauses (a)-(f) present | SKETCH §3.2 contains all 6 clauses verbatim per §1 above | PASS |
| A3 | §13.8 | §1.1.17 contains "See §7" forward-ref | SKETCH §3.2 final sentence: "See §7 for the execution model that implements this invariant." | PASS |
| A4 | §13.9 | Old stub title text removed | SKETCH §3 entry: "5.7 REPLACES this bullet entirely with the full invariant text below" | PASS |
| A5 | §13.11 | §7 "Execution Model" header present | SKETCH §4.1 line 78: "The new §7 section opens with..." | PASS |
| A6 | §13.12-§13.16 | All 5 §7.X sub-sections present | SKETCH §4.2-§4.6 author §7.1-§7.5 each with content | PASS |
| A7 | §13.17 | §7 opening anchors to §1.1.17 | SKETCH §4.1 line 80: "implement the §1.1.17 (Concurrent-by-construction) invariant" | PASS |
| A8 | §13.18 | `enrichment_ineligible` in §7.1 | SKETCH §4.2 line 91: "`enrichment_ineligible` — node exists as a stub..." | PASS |
| A9 | §13.19 | `ready-queue` in §7.1 | SKETCH §4.2 line 86: "implements a ready-queue, not a level-by-level serial loop" | PASS |
| A10 | §13.20 | `back-pressure` in §7.2 | SKETCH §4.3 line 121: "Back-pressure: When ready queue size exceeds `pool_size × 4`" | PASS |
| A11 | §13.21 | `min(NumCPU` in §7.2 | SKETCH §4.3 line 108: "Default: `min(NumCPU * 2, 16)`; minimum 1" | PASS |
| A12 | §13.22 | `concurrency_max` in §7.2 | SKETCH §4.3 line 109: "Per-spawn override via `capability_tier.concurrency_max`" | PASS |
| A13 | §13.23 | DM-LLM terminology in §7.3 | SKETCH §4.4 line 129: "Decision-maker LLMs (DM-LLMs) provide unit-boundary detection" | PASS |
| A14 | §13.24 | `enrichment_lane` in §7.3 | SKETCH §4.4 line 134: "`{unit_kind: <kind>, span: <byte-range>, enrichment_lane: <lane>}`" | PASS |
| A15 | §13.25 | `tenant_id` in §7.4 | SKETCH §4.5 line 149: "Tenant identity: `scope_binding.tenant_id`" | PASS |
| A16 | §13.26 | `weighted-round-robin` in §7.4 | SKETCH §4.5 line 158: "Dispatch fairness: weighted-round-robin per `capability_tier.dispatch_priority`" | PASS |
| A17 | §13.27 | `dispatch_priority` in §7.4 | Same as A16 quote | PASS |
| A18 | §13.28 | `StoragePort` in §7.5 | SKETCH §4.6 line 172: "StoragePort implementations MUST support concurrent reads AND concurrent writes" | PASS |
| A19 | §13.29 | `back-ingest` in §7.5 | SKETCH §4.6 line 181: "Back-ingest forward-pointer: when a tuple's `version_pin` references a version NOT currently in the graph" | PASS |
| A20 | §13.30 | Forward-pointer explicitly NOT MVP | SKETCH §4.6 line 181: "NOT built in MVP. The tuple shape supports it without schema change" | PASS |
| A21 | §13.31 | `concurrency_max` appears ≥2x in SPEC | SKETCH §5.1 table row + §4.3 §7.2 reference satisfy ≥2 | PASS |
| A22 | §13.32 | `dispatch_priority` appears ≥2x | SKETCH §5.1 table row + §4.5 §7.4 reference satisfy ≥2 | PASS |
| A23 | §13.33 | `scope_binding.*tenant_id` row present | SKETCH §5.1 table row: "`scope_binding` | `scope_binding.tenant_id` | str | unset" | PASS |
| A24 | §13.34 | `tenant_id` appears ≥3x | §5.1 table + §4.5 line 149 + §4.5 line 162 + §14.4 LOCK = ≥4 instances | PASS |
| A25 | §13.35 | No visibility sub-axes | SKETCH §5.1 line 201: "Visibility sub-axes NOT added. Per dev simplification 2026-05-12" + §14.7 LOCK | PASS |
| A26 | §13.36 | `concurrency_max` row in §3.1.3 table | SKETCH §5.1 table row authored | PASS |
| A27 | §13.37 | `dispatch_priority` row in §3.1.3 table | SKETCH §5.1 table row authored | PASS |
| A28 | §13.38 | Range `1-256` declared | SKETCH §5.1 table cell: "int (1–256)" — NOTE: uses en-dash (1–256), sentinel uses ASCII hyphen `1-256`. SEE §8 finding F4. | CONDITIONAL |
| A29 | §13.39 | Range `1-100` declared | SKETCH §5.1 table cell: "int (1–100)" — same en-dash vs hyphen issue. SEE §8 finding F4. | CONDITIONAL |
| A30 | §13.40 | `unset` / "single-tenant CLI" semantics | SKETCH §5.1 table cell: "unset = single-tenant CLI mode" | PASS |
| A31 | §13.41 | `## 8. Quality bars` header | SKETCH §4.0 line 67: "Current §7 'Quality bars' → §8 'Quality bars'" | PASS |
| A32 | §13.42 | `## 9. Consumer contracts` header | SKETCH §4.0 line 68: "Current §8 'Consumer contracts' → §9 'Consumer contracts'" | PASS |
| A33 | §13.43 | At least one renumber cross-ref updated | Sentinel grammar weak — see §6.4 C3 finding | CONDITIONAL FAIL (grammar fix needed) |
| A34 | §13.44 | `[FUTURE §7]` no longer in §6.3 | SKETCH §14.8 LOCK + sentinel pattern | PASS |
| A35 | §13.45 | No workflow drop-IDs in diff | Sentinel grammar correct: `grep -cE '^\+.*(DROP[_-]?5...)' returns 0` | PASS |
| A36 | §13.46 | No bare `5.7` tokens | Sentinel grammar correct | PASS |
| A37 | §13.47 | No Hylla-v2 framing | Sentinel uses tightened pattern per OWNERSHIP_CONTRACT §8 (correct) | PASS |
| A38 | §13.48 | `mage check` from `next/` exits 0 | Markdown-only diff; trivially green | PASS |

**Summary:** 35 unconditional PASS + 2 CONDITIONAL (A28/A29 en-dash issue) + 1 CONDITIONAL FAIL (A33 grammar weakness). Unmapped: §13.10 (not in A1-A38).

---

## 8. LOCK alignment

Each LOCK §14.1-§14.10 verified for sentinel coverage:

| LOCK | Concern | Sentinel coverage | Verdict |
|---|---|---|---|
| §14.1 Section renumber | All cross-refs updated | §13.41 + §13.42 + (weak) §13.43 + §13.44 | PARTIAL (C3 weakness) |
| §14.2 `enrichment_ineligible` distinct state | State named explicitly in §7.1 | §13.18 | PASS |
| §14.3 `concurrency_max` ceiling enforcement | "NEVER raised above process-wide ceiling" present | SKETCH §4.3 line 110 declares; no dedicated sentinel for ceiling-text presence. F1 below. | PARTIAL |
| §14.4 `tenant_id` CLI mode accepted | "irrelevant but accepted" present | SKETCH §5.1 table notes; sentinel §13.40 covers single-tenant default semantics indirectly | PASS |
| §14.5 DM-LLM dormant for code | Architectural fact, not config flag | SKETCH §4.4 line 141 declares; no dedicated sentinel. F2 below. | PARTIAL |
| §14.6 Back-ingest NOT MVP | Forward-pointer only | §13.30 (`NOT MVP` text required) | PASS |
| §14.7 No visibility sub-axes | Dropped per dev simplification | §13.35 (regex confirms 0 matches) | PASS |
| §14.8 §6.3 `[FUTURE §7]` resolves | Only §6.3 marker; others stay | §13.44 (regex confirms 0 in §6.3) | PASS |
| §14.9 No Go code, no ta imports | SPEC.md-only diff | §13.48 (mage check green) | PASS |
| §14.10 §7.4 multi-form pinning note | Note placement in §7.4 | SKETCH §4.5 line 164 declares; no dedicated sentinel. F3 below. | PARTIAL |

### 8.1 Additional findings (F1-F4)

**F1 — `concurrency_max` ceiling-enforcement text has no sentinel.** §14.3 LOCK says the SPEC text MUST make ceiling-enforcement explicit. No sentinel in §13 verifies the words "NEVER raised above process-wide ceiling" (or equivalent) appear in §7.2 / §5.1 table notes. **Fix in R2:** add a sentinel like `awk '/^### §7\.2/,/^### §7\.3/' SPEC.md | grep -cE 'ceiling|process.wide' returns ≥1`. Severity: medium.

**F2 — DM-LLM-dormant-for-code text has no sentinel.** §14.5 LOCK says DM-LLM machinery is architecturally inactive for code paths. SKETCH §4.4 line 141 declares this. No sentinel in §13 verifies the language. **Fix in R2:** add sentinel `awk '/^### §7\.3/,/^### §7\.4/' SPEC.md | grep -cE 'dormant|AST IS the decision|no DM.LLM needed' returns ≥1`. Severity: low (the broader §7.3 sentinels indirectly cover the section's presence).

**F3 — Multi-form version-pinning compatibility note in §7.4 has no sentinel.** §14.10 LOCK + SKETCH §1 bullet name this compatibility note as a required §7.4 inclusion. No §13 sentinel checks `artifact_allow` / `version_pin` co-mention in §7.4 body. **Fix in R2:** add `awk '/^### §7\.4/,/^### §7\.5/' SPEC.md | grep -cE 'artifact_allow.*version_pin|version_pin.*artifact_allow' returns ≥1`. Severity: low.

**F4 — Range punctuation drift (A28 / A29).** SKETCH §5.1 table uses en-dash (`1–256`, `1–100`). Sentinels §13.38 / §13.39 search for ASCII hyphen pattern `1-256` / `1-100`. Builder copying SKETCH text verbatim will produce en-dashes that the sentinel will MISS. **Fix in R2:** either change SKETCH range text to ASCII hyphens (`1-256`, `1-100`) OR change sentinel patterns to match either form (e.g. `grep -cE '1[-–]256'`). Severity: high — this is a functional sentinel that will fail without the fix.

---

## 9. C-concern verdicts (consolidated)

- **C1** — CONFIRMED: SKETCH §4.0 line 74 mis-cites §13.5 (should be §13.41-§13.44). Plus related slip in §7 line 260 (§13.8.a/b nonexistent; should be §13.41 / §13.44).
- **C2** — CONFIRMED but narrower than orch-hypothesized: only ONE sentinel unmapped (§13.10), not 10. PLAN.md A1-A38 covers 47 of 48 sentinels.
- **C3** — CONFIRMED: §13.43 grammar cannot distinguish updated from un-updated state. Needs split into positive + inverse sentinels.

---

## 10. Hylla Feedback

N/A — action item touched only non-Go markdown files (SPEC.md, SKETCH.md, PLAN.md, OWNERSHIP_CONTRACT.md, POLYGLOT_GDD_DESIGN_NOTES.md). Hylla MCP not applicable for this review (per project CLAUDE.md "Non-Go code (markdown, TOML, YAML, magefile, SQL, etc.): use `Read`, `Grep`, `Glob`, `Bash` directly. Hylla doesn't cover non-Go files").

---

## 11. Summary of required fixes for R2

Mechanical SKETCH-text edits (no scope, design, or architecture change required):

1. **SKETCH §4.0 line 74** — replace `Sentinel §13.5 LOCK` with `Sentinels §13.41-§13.44 + §14.1 verification sentence`.
2. **SKETCH §7 line 260** — replace `Sentinel §13.8.a / §13.8.b` with `Sentinel §13.41 / §13.44`.
3. **PLAN.md** — add an A-bullet (e.g. A1.1 or A2.5) mapping to §13.10 (slot-still-present sentinel), OR fold §13.10 coverage into A1.
4. **SKETCH §13.43** — split into §13.43.a (positive: new refs `§11 migration|§12 deferred` present, count ≥1) + §13.43.b (inverse: old refs `§10 migration|§11 deferred` GONE, count 0). Update PLAN.md A33 accordingly.
5. **SKETCH §5.1 table OR §13.38/§13.39** — resolve en-dash vs hyphen drift. Recommend changing SKETCH text to ASCII hyphen `1-256` / `1-100` (matches existing SPEC.md table style at §3.1.3).
6. **SKETCH §13** — add sentinels for §14.3 ceiling-enforcement text (F1), §14.5 DM-LLM-dormant (F2), §14.10 multi-form pinning note (F3). Add PLAN.md A-bullets pointing to each.
7. **PLAN.md §3.2 source-fidelity note (optional)** — acknowledge that the closing sentence "See §7 for the execution model that implements this invariant." is a SKETCH-author addition (necessary to satisfy §13.8 forward-ref sentinel) not present in Part XVII.1.

After R2 absorbs these fixes, the plan should pass clean.
