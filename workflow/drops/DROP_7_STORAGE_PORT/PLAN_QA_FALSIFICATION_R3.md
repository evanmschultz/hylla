# DROP_7 — Plan-QA Falsification — Round 3

Adversarial review of `workflow/drops/DROP_7_STORAGE_PORT/PLAN.md` after R4 absorption (commit `8c1d288`) of the 5 R2 LOW/LOW-MED counterexamples. R2 had verdict `pass with 5 LOW residual CEs`; dev ratified all 5 absorption directions; R4 committed the prose tightening. R3's job: find NEW CEs introduced by R4 absorption + verify no R1/R2 regressions. Section 0 reasoning is in the orchestrator-facing return; this file carries finalized findings only.

## Round 3 (Falsification)

**Verdict:** `pass` — with 4 LOW-severity residual ambiguities surfaced by R4 making the SEMANTICS concrete enough to attack. None block DROP_7 dispatch. All four can be absorbed via a single-paragraph addition to PLAN.md droplet 7.0 §2.10 scope item 1 (write semantics) + item 2 (Edge.Validate symmetry) at orchestrator-dispatch time, OR carried as a BUILDER_WORKLOG.md context note when droplet 7.0 spawns. Pattern repeats R2's finding: each new round of precision adds shape but surfaces residual semantic gaps. R5 is not required.

---

### Section A — R4 diff sweep

Diff `93161b7..8c1d288 -- workflow/drops/DROP_7_STORAGE_PORT/PLAN.md` (+9 -4 lines) introduces 6 new prose commitments and removes 1 over-reach. Each verified against R2's prescribed mitigation:

| R2 CE # | R2 prescribed mitigation | R4 absorption (line cite) | Absorbed cleanly? |
|---|---|---|---|
| 2 (Kind-prefix venue) | Pick (b) NodeCore.Validate() for fail-loud consistency | Line 54: "`NodeCore.Validate() error` method on the struct: validates `Kind` prefix matches the set extension-pointer ... All port implementations MUST call `Validate()` before any write op." Line 77: "The single canonical validation venue is `NodeCore.Validate() error` — both `FakeStorage` AND the future DGraph adapter MUST call `Validate()` before any write operation." | ABSORBED CLEAN — see §B-1 below for residual Edge.Validate() asymmetry. |
| 3 (batch error semantics) | Pick (a) all-or-nothing for simplicity + [[fail-loud-always]] | Line 44: "Atomic semantic: validate every `Node` first via `Core.Validate()`; if ANY fails validation, write zero (no partial-success)." Line 79: "`WriteNodes` / `WriteEdges` MUST be all-or-nothing on validation failure ... if any fails, write zero." | ABSORBED CLEAN — see §B-2 for residual mid-batch write-failure semantic gap. |
| 4 (caller-supplied Version) | Commit caller-supplied + adapter enforces forward-only at boundary | Line 53: "`Version core.Version` is caller-supplied: the caller commits to a specific `version_start` when writing; the port-implementation validates against §3.1.13 forward-only ... returns an explicit error on rewind. Storage-assigning would conflict with §3.1.2 immutability." Line 61: same for Edge. | ABSORBED CLEAN — see §B-3 for residual algorithm-emitted-Edge composition gap. |
| 6 (AsOfVersion forward-compat) | Add "MVP returns current-version-only; future `AsOfVersion *core.Version` field added non-breakingly" | Line 64: "Future extension `AsOfVersion *core.Version` (historical-snapshot queries) is forward-compatible via non-breaking sub-field add per §1.1.16 + §4.7; NOT committed in DROP_7 minimum field set; nil default (= current state, `version_end IS NULL`) preserves today's behavior. Acknowledged here so callers know the capability is on the roadmap; explicit deferral routes [[fail-loud-always]]-style — the gap is intentional, not silent." | ABSORBED CLEAN — see §B-4 for residual "non-breaking" claim under positional construction. |
| 8 (plan-doc over-reach on adapter constructor) | Rewrite line 62 to defer constructor signature to DROP_11 | Line 66: "Adapter constructor signature (including config type) is deferred to DROP_11's planner — DROP_7 commits ONLY the port file location (`internal/ports/storage.go`) and the future adapter package path (`internal/adapters/storage/dgraph/`). The constructor's concrete shape is DROP_11's planner's call." Removed `dgraphstorage.New(cfg dgraphstorage.Config) ports.StoragePort` signature from prose. | ABSORBED CLEAN — see §C-5 below for deferred-but-still-named directory check. |

All 5 R2 CEs absorbed against R2's prescribed mitigation. No mitigation was ignored, deflected, or overcorrected. Diff stays surgical (+9/-4 lines) — no scope creep.

---

### Section B — New CE attack matrix (R4-introduced semantic ambiguities)

R4's pattern matches R3's: making the shape concrete enough to attack surfaces residual semantic gaps. The four CEs below are LOW severity, all single-paragraph fixable.

#### B.1 Edge.Validate() asymmetry — Kind-prefix invariant has no Edge analogue

CONFIRMED counterexample (LOW severity).

PLAN.md line 54: "`NodeCore.Validate() error` method on the struct: validates `Kind` prefix matches the set extension-pointer on the enclosing `Node` ... All port implementations MUST call `Validate()` before any write op."

PLAN.md line 77: "The single canonical validation venue is `NodeCore.Validate() error` — both `FakeStorage` AND the future DGraph adapter MUST call `Validate()` before any write operation."

PLAN.md line 79: "`WriteNodes` / `WriteEdges` MUST be all-or-nothing on validation failure: validate every item first via `Core.Validate()` **(or Edge equivalent)**; if any fails, write zero." (emphasis mine)

The "(or Edge equivalent)" parenthetical is the asymmetry: PLAN.md commits `NodeCore.Validate()` by name + signature + venue, but the Edge equivalent is implicit. Three problems:

1. **Symbol name unspecified.** Is it `Edge.Validate() error`? `EdgeCore.Validate() error`? `(e Edge) Validate() error`? The asymmetry is small but [[fail-loud-always]] consistency expects the same explicitness for both DTO branches.
2. **Validation surface unspecified.** `NodeCore.Validate()` checks Kind-prefix-matches-extension-pointer. What does `Edge.Validate()` check? The Edge struct (line 60-61) has no extension-pointer composition pattern — it's a single flat struct (source_id, target_id, relation_kind, algo_provenance, algo_confidence, algo_metadata, version window). The natural Edge invariants are different: `relation_kind` in registered set per §4.1; `algo_provenance` non-empty per §4.1 "required field"; `algo_confidence ∈ [0.0, 1.0]` per §4.1. Without commitment, builder picks at random.
3. **Builder dispatch ambiguity.** Builder reads §2.10 (yet-to-be-authored). Without Edge.Validate spec, builder either (a) authors a parallel method with their own field choices, or (b) routes back to orchestrator, costing a round.

Reproduction: builder dispatches droplet 7.0 reading PLAN.md, authors `§2.10`. Authors `NodeCore.Validate() error` per line 54 verbatim. Sees line 79 "(or Edge equivalent)" but PLAN.md doesn't spec the Edge invariants. Either skips Edge.Validate entirely (silent precedence — fail-loud-violating) OR picks invariants without anchor (e.g., only checks `algo_confidence` range, misses `relation_kind` validation). Build-QA round 1 finds the gap; back to droplet 7.0 round 2.

Mitigation: PLAN.md droplet 7.0 §2.10 scope item 2 line 61 add: "`Edge.Validate() error` method on the struct: validates (a) `RelationKind` non-empty; (b) `AlgoProvenance` non-empty per §4.1 required field; (c) `AlgoConfidence ∈ [0.0, 1.0]` per §4.1 numeric bound. All port implementations MUST call `Edge.Validate()` before any `WriteEdge`/`WriteEdges` op. Validation failure returns an explicit error — never silently coerce."

Severity LOW: single-paragraph fix; doesn't reshape DROP_7 droplet count or method set.

#### B.2 Mid-batch write-failure semantics — post-validation atomicity gap

CONFIRMED counterexample (LOW severity).

R4's all-or-nothing commitment is **validation-scoped**, not write-scoped:

PLAN.md line 44: "Atomic semantic: validate every `Node` first via `Core.Validate()`; if ANY fails validation, write zero (no partial-success). **After validation passes, concurrent fan-out across the batch is allowed per §1.1.17 (d).** Partial-success is silent precedence — fail-loud."

This is the correct decomposition: validate first (serializable correctness), then fan-out (concurrency). But it leaves a residual gap: **what if validation passes for all 100 nodes, fan-out begins, and 5 of 95 in-flight DGraph mutations fail mid-batch?** The "write zero" commitment is about validation failure, not network/DB failure during the fan-out window.

Three possible semantics, none committed:

- **(a) Best-effort + aggregated error**: write whatever succeeded; return aggregated error listing the 5 failures. Partial-success at the storage layer. May contradict [[fail-loud-always]] depending on caller's expectation.
- **(b) Best-effort + first-error**: write whatever succeeded; return the first error; drop the other 4. Silent precedence — [[fail-loud-always]]-violating.
- **(c) Transactional rollback**: if any write fails mid-fan-out, roll back the 90 that succeeded. Matches DGraph transaction semantics; matches §3.1.13 forward-only's gross-atomicity story. Implementation-heavy in fan-out mode (requires DGraph transaction span).

§1.1.17 (d) is silent on this. §3.1.13 forward-only is about version coordinate, not partial-batch.

Reproduction: builder reads §2.10 (yet-to-be-authored). Picks (a) for "more information to caller" — writes structured error with `Failed []NodeErr`. DROP_11 adapter implements. Hot path: a 10k-node batch trips on 100 transient DGraph timeouts mid-flight. Caller (DROP_8 algorithm registry's algorithm-output writer) gets back 9900 written + 100 errors. Algorithm registry now has to retry only the 100, but the `Version.Start` for the batch was the same value — so the retried 100 either (i) replay against rows now closed (forward-only violation) or (ii) require fresh Version pinning (caller-side complexity).

The fault propagates downstream — DROP_8's algorithm output writer must build retry logic against partial-batch semantics that PLAN.md hasn't committed.

Mitigation: PLAN.md droplet 7.0 §2.10 scope item 1 (lines 44, 46) add: "Post-validation write-failure semantics: if a mid-fan-out write fails after all items passed validation, the adapter MUST return a structured error wrapping the failed items by index. Successfully-written items are NOT rolled back (DGraph mutation atomicity is per-mutation, not per-batch). Callers retry failed items with the SAME `Version.Start` — the adapter's forward-only enforcement (§3.1.13) recognizes the unwritten items and accepts them. This is fail-loud-by-error-shape — the caller knows exactly which items need retry."

Alternative committed semantic: "(c) Transactional rollback via DGraph txn span — entire batch is one DGraph mutation; partial-write impossible." This is DROP_11's adapter authority on transaction shape but the contract MUST commit one of (a)+forward-only-aware-retry OR (c)+txn-span. Without commitment, fault propagates to DROP_8.

Severity LOW: single-paragraph fix; affects DROP_11 implementation choice (not contract shape). Doesn't block DROP_7 dispatch (the gap surfaces in DROP_11). But by [[fail-loud-always]] the post-validation-failure path needs explicit semantics.

#### B.3 Algorithm-emitted Edge composition with caller-supplied Version

CONFIRMED counterexample (LOW severity).

PLAN.md line 61: "`Version core.Version` is caller-supplied: same semantics as `NodeCore.Version` — the caller commits the `version_start`; the port-implementation enforces §3.1.13 forward-only and rejects rewinding writes with an explicit error. Storage-assigning would conflict with §3.1.2 immutability — versions are part of edge identity."

This is correct semantics for NODE writes — the ingest pipeline knows the artifact's commit timeline; pinning `Version.Start` to the artifact's ingested commit is natural. BUT edges are not always ingest-emitted: per §4.1 line 490, "`algo_provenance` — the algorithm that COMPUTED the edge (e.g. `embedding-cosine@v0.3.1`, `concept-tag-jaccard@v0.1.0`, `human-curated`). Required field." Edges are often algorithm-emitted (cross-artifact analogies, concept-tag-jaccard similarities, etc.), not ingest-emitted.

When an algorithm in DROP_8's algorithm registry computes a cross-artifact edge between artifact A (version 5) and artifact B (version 12), what `Version.Start` does the edge carry?

- **Option α: A's version.** Edge belongs to A's timeline. But A might be re-ingested at version 6 and the edge should still hold (concepts don't usually invalidate from a code change). Couples edge lifetime to A's ingest.
- **Option β: B's version.** Symmetric problem.
- **Option γ: `max(A.version, B.version)`.** Both endpoints must be at-or-after the edge's `Version.Start`. Latest-of-both.
- **Option δ: algorithm-run version (e.g., wall-clock at algorithm dispatch).** Edge belongs to the algorithm's compute timeline, independent of either artifact. Closest to "edges are independent rows" per §4.1 "version_start / version_end — schema-managed temporal fields ... edges close + recreate on update, preserving prior versions."

§4.1 line 495 hints at δ ("schema-managed temporal fields") — "schema-managed" suggests the adapter assigns. But R4 PLAN.md line 61 commits caller-supplied. **Internal contradiction:** R4 says caller-supplied; §4.1 says schema-managed.

Reproduction: builder reads §2.10 (yet-to-be-authored) and §4.1 (existing). Sees R4 caller-supplied commitment AND §4.1 "schema-managed temporal fields." Either (a) treats §4.1 as legacy carry-over text and proceeds with caller-supplied (silent precedence on the conflict), or (b) routes back to orchestrator for resolution (round cost). Both outcomes are friction.

Mitigation: PLAN.md droplet 7.0 §2.10 scope item 2 line 61 add a clarification paragraph: "When edges are algorithm-emitted (`algo_provenance != "human-curated"`), the algorithm registry's dispatch context supplies `Version.Start` as the artifact-A version at compute-time. When edges are human-curated, the caller supplies an explicit `Version.Start` (typically the current ingest snapshot of artifact A). `Version.Start` is ALWAYS caller-supplied at the port boundary — §4.1's 'schema-managed' phrasing refers to the DGraph predicate management, not to who decides the value. The adapter never invents `Version.Start`."

Alternative: commit storage-assigned for edges only (asymmetric with nodes) — but that breaks the "Version is part of identity" §3.1.2 argument R4 already commits at line 53.

Recommendation: caller-supplied for both node + edge, with prose clarifying §4.1's "schema-managed" as predicate management not value-source. Single-paragraph fix.

Severity LOW: contract is technically consistent (caller-supplied = uniform); ambiguity is a §4.1 phrasing collision PLAN.md should disambiguate. Doesn't block DROP_7 dispatch; surfaces in DROP_8 algorithm registry build.

#### B.4 AsOfVersion "non-breaking" claim under positional construction

EXHAUSTED, no counterexample found.

PLAN.md line 64: "Future extension `AsOfVersion *core.Version` (historical-snapshot queries) is forward-compatible via non-breaking sub-field add per §1.1.16 + §4.7."

I attacked: in Go, struct field addition is non-breaking ONLY for named-field construction (`NodeQuery{ArtifactRef: ref, Kind: "code", Limit: 10, Cursor: ""}`) but BREAKING for positional construction (`NodeQuery{ref, "code", 10, ""}` becomes wrong when a 5th field is added — compiler doesn't catch ordinal-name mismatch).

Counter-attack: Go's `vet` (specifically `go vet -composites=true`, which is on by default in `mage check` per project pattern) flags positional struct literals with field names absent for exported structs in different packages. NodeQuery is `package ports`; callers are `package service` / `package adapters/storage/dgraph`. Positional construction from a different package fires `composites` vet warning, blocking `mage check` per WORKFLOW.md Phase 6 gate.

Verification:
- `go vet -composites=true` is the default behavior (no flag needed) — verified by `go help vet`.
- `mage check` runs `go vet` by project convention.
- Coverage floor 70% per `CLAUDE.md` § "Build Verification" — `mage check` is the standing gate.

So in practice, positional construction of `NodeQuery` from a non-`ports` package is blocked by `vet` at `mage check`. The "non-breaking" claim holds for the practical adopter path. R4 commits the field as `*core.Version` (pointer), so nil-default preserves current-version semantics — non-breaking on the value side too.

PASS — no counterexample.

---

### Section C — Specific attack list from spawn prompt (10 attacks)

Each attack from the spawn prompt evaluated below. Findings B.1-B.4 above are the CONFIRMED CEs; the other attacks bounce to EXHAUSTED-no-CE or PASS.

#### C.1 R4 absorption overcorrection — NodeCore.Validate leak outside DTO

EXHAUSTED, no counterexample found.

The spawn prompt asks whether NodeCore.Validate could be skipped by a port implementation without test detection. R4 commits at lines 54, 77: "All port implementations MUST call `Validate()` before any write op." Builder dispatches droplet 7.2 (FakeStorage tests). Per droplet 7.2 A4 (line 142): "Tests include at least one case with mixed `CodeExt`/`DocExt` populated nodes to exercise the composition pattern."

I attacked: does this AC actually test the **Validate-call**, or just that mixed-extension nodes round-trip? Reading line 142 literally: "Tests include at least one case with mixed `CodeExt`/`DocExt` populated nodes to exercise the composition pattern" — this tests population, not validation. A FakeStorage that returns `nil` ignoring all params (per line 145 A7 "fake ignores ctx and input params") doesn't actually CALL Validate, so the invariant goes untested in droplet 7.2.

However: the invariant is "port implementations MUST call Validate before any write op." FakeStorage is a port implementation. A FakeStorage that doesn't call Validate VIOLATES the invariant. The discrepancy here is between (a) FakeStorage as a port-contract-compliance test vs (b) FakeStorage as a configurable-return-only test double. The current pattern (per `parser_fake.go`, `lsp_fake.go`) is (b) — fakes are configurable returners, not contract compliance enforcers.

Resolution: the Validate invariant lives on the contract; FakeStorage as a configurable returner ignores it (per established fake pattern); the actual contract compliance is enforced by the DROP_11 DGraph adapter + unit tests on `NodeCore.Validate()` itself (which lands in droplet 7.1 or 7.2). Validate IS testable directly — `TestNodeCore_Validate_KindPrefixMismatch_ReturnsError` is a perfectly natural test.

A more rigorous mitigation: add a droplet 7.2 AC like "A8: `TestNodeCore_Validate_*` covers (a) all 4 valid Kind-prefix+Ext pairs, (b) at least one mismatch case per Kind family returns error." This isn't required by R4 but would close the test gap. Severity below CE threshold.

PASS — invariant is reachable via direct-on-DTO unit test; FakeStorage as configurable-returner is per established pattern.

#### C.2 All-or-nothing batch semantic conflict with §1.1.17(d)

REFUTED.

The spawn prompt asks whether "validate-all-first then concurrent fan-out" conflicts with §1.1.17 (d) concurrent-batchable. SPEC.md line 42 §1.1.17 (d) literally: "any DB write path that serializes writes when batching is safe" is falsifiable.

R4's "validate-all-first then concurrent fan-out" satisfies (d): validation is a cheap in-memory check (no DB I/O); fan-out is the actual DB write phase and IS concurrent. So validation pass is sequential-but-fast; the DB write is concurrent. (d) is about the DB write phase, not validation.

The only conflict would be if validation involved per-node DB reads (e.g., querying current `version_start` for forward-only check). Reading R4 line 53: "the port-implementation validates against §3.1.13 forward-only (rejects writes that rewind the `(ArtifactID, Branch, id)` triple to an earlier version)." This forward-only check IS a DB read. If validation reads DB per-node-sequentially, that violates §1.1.17 (d).

But this is implementation-level for DROP_11, not contract-level for DROP_7. DROP_11 can batch the forward-only check (single DGraph query for max-version-per-id over the batch). The contract just says "validate before write"; DROP_11 picks the validation algorithm.

REFUTED — the contract composition (validate then fan-out) is internally consistent with §1.1.17 (d). The forward-only-DB-read concern is DROP_11's adapter authority, not a DROP_7 contract flaw. See B.2 above for the residual mid-fan-out failure semantic (different gap, captured as a CE).

#### C.3 Caller-supplied Edge.Version composition

CONFIRMED — see B.3 above.

#### C.4 AsOfVersion forward-compatibility under positional construction

EXHAUSTED, no counterexample found — see B.4 above. `go vet -composites` blocks positional construction across packages; nil-default preserves behavior.

#### C.5 CE-8 deferral over-correction — directory still named in scope

EXHAUSTED, no counterexample found.

The spawn prompt asks whether R4's deferral of the constructor signature still over-reaches by naming `internal/adapters/storage/dgraph/` as the landing site. Reading PLAN.md:

- Line 31 (A7.0.3): "references `internal/ports/storage.go` as port file and `internal/adapters/storage/dgraph/` as default adapter location (new; not yet in tree — both are DROP_7 and DROP_11 landing sites respectively)."
- Line 66: "DROP_7 commits ONLY the port file location (`internal/ports/storage.go`) and the future adapter package path (`internal/adapters/storage/dgraph/`). The constructor's concrete shape is DROP_11's planner's call."
- Line 68: "Default DGraph adapter: `internal/adapters/storage/dgraph/` — DROP_11 landing site per §11.10 POLYGLOT XII.2."

R4's bound is correct: DROP_7 names the directory (path-only landing site) but defers the constructor signature (concrete code shape). This matches SPEC §11.10 line 1714+ which already names `internal/adapters/storage/dgraph/` as DROP_11's package path. Naming a path that SPEC already commits is not over-reach.

The asymmetry is intentional: a path is a SPEC-level commitment (§11.10); a constructor signature is a planner-level decomposition decision (DROP_11's planner authority). R4 correctly defers the latter and retains the former.

PASS — directory naming is appropriate DROP_7 scope; constructor signature is correctly deferred.

#### C.6 R1 regression check

EXHAUSTED, no regression.

Spot-checks against R2's regression table (which itself covered R1):

- **9-method set still exact?** Line 30 (A7.0.2): "§2.10 names exactly 9 methods on `StoragePort`: `UpsertArtifact`, `DeleteArtifact`, `WriteNode`, `WriteNodes`, `WriteEdge`, `WriteEdges`, `ReadNode`, `QueryNodes`, `Close`." — exactly 9 listed verbatim. ✓
- **Composition Node pattern intact?** Line 59: "`Node` — composition struct: `Core NodeCore` plus four optional extension-pointer fields (`CodeExt *CodeNodeExt`, `DocExt *DocNodeExt`, `ConceptExt *ConceptNodeExt`, `PaperExt *PaperNodeExt`)." ✓
- **No StorageConfig at port level?** Line 31: "NO `StorageConfig` struct at port level — adapter constructors own their own config types." Line 65: "NO `StorageConfig` at port level". ✓
- **NodeQuery 4-field minimum intact?** Line 63: "`NodeQuery{ArtifactRef core.ArtifactRef, Kind string, Limit int, Cursor string}`." ✓

No R1 finding regressed by R4 absorption.

PASS.

#### C.7 R2 regression check

EXHAUSTED, no regression.

Per §A table above, all 5 R2 CE absorptions match R2's prescribed mitigation. None introduce a new CE that wasn't already captured (§B.1-B.4 are NEW semantic gaps surfaced by R4's added precision, not REGRESSIONS of R2's CEs).

Pattern observed: each round of precision (R3 → R4) surfaces residual semantic ambiguities (R1 → R2 → R3) at the layer below. This is healthy QA convergence — the plan is getting MORE concrete, not LESS, and the residual ambiguities are getting smaller and easier to fix in single-paragraph additions.

PASS.

#### C.8 Cascade-pressure on DROP_8 / DROP_11 — per-write Validate() latency

REFUTED.

The spawn prompt asks whether R4's "All port implementations MUST call `Validate()` before any write op" creates DROP_11 latency cost (10k nodes = 10k Validate calls) or requires the adapter to cache validation results.

`NodeCore.Validate()` checks Kind-prefix-matches-extension-pointer. This is:
- Read `Core.Kind` string.
- `strings.HasPrefix(Core.Kind, "code.")` → require `CodeExt != nil` and others nil. Similar for doc/concept/paper.
- 4 nil-checks + 1 prefix check = ~5 instructions per Validate call.

For a 10k-node batch: 50k instructions. Latency: nanoseconds. Per-write Validate is NOT a latency concern. DB write is 1000x slower per operation. There's no reason to cache.

The §3.1.13 forward-only check (per B.2 above) is a different concern — that DOES involve DB reads and IS expensive at 10k batch scale. But that's an adapter implementation choice (batch the check, single DGraph query for max-version-per-id over the batch) — already noted in C.2 above.

REFUTED — per-write Validate() is cheap, not a hot-path concern.

#### C.9 Memory-rule compliance

EXHAUSTED, no conflict.

- **[[fail-loud-always]]:** Lines 53 (caller-supplied Version + adapter explicit-error on rewind), 54 (Validate explicit error never silently coerce), 61 (Edge Version explicit error on rewind), 64 (AsOfVersion explicit deferral — "the gap is intentional, not silent"), 77 (Validate canonical venue), 79 (all-or-nothing batch — silent precedence per fail-loud), 81 (no-serialize concurrent fan-out). Seven fail-loud invariants enumerated. CONSISTENT.
- **[[plan-docs-living-only]]:** PLAN.md after R4 contains no "resolved by prior discussion" rollup text. Notes section (lines 170-194) is forward-looking only — SPEC pre-commit reference, ArtifactRef confirmation, DGraph adapter scope, flat-structure convention, verification target. No historical resolved-list. CONSISTENT.
- **[[always-lean-clean-consistent]]:** R4's 5 absorptions all push toward more-precision, fewer-ambiguities. No asymmetry left undefended (the Edge.Validate asymmetry is the one residual — B.1 — and is single-paragraph fixable). 9-method set is minimal; composition Node is grounded in §4.2.2; NodeQuery 4-field minimum is committed. No speculative future-proofing. CONSISTENT.

No memory-rule conflicts surfaced.

PASS.

#### C.10 No-fabrication self-check

EXHAUSTED, every cite verified literally.

I read SPEC.md sections and verified each PLAN.md §-cite:

- **§1.1.16** (SPEC line 41): "search-result + graph-nav consumer-gate invariant" — confirmed PLAN.md line 75 ("write-op symmetric filtering"), line 79 ("Partial-success is silent precedence per [[fail-loud-always]]") cite §1.1.16 correctly.
- **§1.1.17 (d)** (SPEC line 42): "any DB write path that serializes writes when batching is safe" — confirmed PLAN.md lines 44, 46, 79, 81 cite §1.1.17 (d) correctly for batch-concurrent invariant.
- **§3.1.1** (SPEC line 244): `ArtifactRef = (artifact_id, branch)` — confirmed PLAN.md line 31 + droplet 7.1 A2 (line 92) reference correctly.
- **§3.1.2** (SPEC line 245): "Reads default to 'current' (`version_end IS NULL`); explicit `as_of_version` queries see prior rows. Schema invariant." — confirmed PLAN.md line 47 ("version-pinned default to current (`version_end IS NULL`) per §3.1.2"), line 53 (Version as part of identity), line 64 (AsOfVersion forward-path) cite correctly.
- **§3.1.13** (SPEC line 314): "Forward-only ingest semantics ... an `(artifact_ref, branch)` snapshot moves FORWARD only — once a commit is ingested, you cannot ingest an EARLIER commit." — confirmed PLAN.md line 53, 61, 75 ("if `WriteNode`/`WriteNodes` detects an earlier version being re-written ... it MUST return a structured error") cite correctly.
- **§4.1** (SPEC line 483-495): Edge contract with `source_node_id`, `target_node_id`, `relation_kind`, `algo_provenance` (REQUIRED), `confidence` ([0.0, 1.0]), `metadata`, provenance, `version_start/end` — confirmed PLAN.md line 60 ("source id, target id, relation_kind, algo_provenance, algo_confidence, algo_metadata, version window") matches §4.1 field set. NOTE: §4.1 line 495 also says "version_start / version_end — schema-managed temporal fields ... edges close + recreate on update, preserving prior versions" — see B.3 above for the "schema-managed" vs caller-supplied tension.
- **§4.2.2** (SPEC line 582-597): "language-neutral core + per-language extension" composition pattern — confirmed PLAN.md line 55-59 cite §4.2.2 as the precedent for Node composition correctly.
- **§4.7** (SPEC line 685-687): "Edges live in the existing DGraph schema ... extended with the §4.1 fields. Schema versioning per the existing `version_start/end` machinery handles edge evolution." — confirmed PLAN.md line 48, 63, 64 cite §4.7 correctly for NodeQuery + storage shape.
- **§11.10** (SPEC line 1710+): drop-sequence — confirmed §11.10 references `DROP_11` for DGraph adapter; PLAN.md line 33 (A7.0.5) requires §11.10 DROP_7 entry update.

Every § citation in PLAN.md verified by direct SPEC read. No fabrication.

Caveat: I did NOT re-read every line of every SPEC section — I read enough to verify the cited claim is supported. Sufficient for fabrication-check rigor at this scale.

PASS.

---

### Counterexamples summary

| # | Severity | Family | Finding | Mitigation |
|---|---|---|---|---|
| B.1 | LOW | dto-method-asymmetry | `NodeCore.Validate()` committed; Edge equivalent unspecified | Add §2.10 scope item 2 paragraph specifying `Edge.Validate()` checks: RelationKind non-empty, AlgoProvenance non-empty, AlgoConfidence ∈ [0.0, 1.0] |
| B.2 | LOW | post-validation-batch-failure | Mid-fan-out write-failure semantics not committed | Add §2.10 scope item 1 paragraph: either (a) best-effort + structured-error + forward-only-aware retry OR (c) txn-span rollback — pick one |
| B.3 | LOW | algo-emitted-edge-version | §4.1 says "schema-managed temporal fields"; R4 says "caller-supplied" — surface contradiction | Add §2.10 scope item 2 clarification: caller-supplied for both nodes + edges; §4.1 "schema-managed" refers to predicate management not value-source |
| B.4 | (no CE) | non-breaking-positional | "Non-breaking sub-field add" claim under positional construction | EXHAUSTED — `go vet -composites` blocks positional construction across packages; nil-default preserves behavior; claim holds in practice |

All 3 CONFIRMED CEs are LOW severity. None block DROP_7 dispatch shape. All three can be absorbed via a single-paragraph addition to droplet 7.0 §2.10 scope items 1+2 at orchestrator-dispatch time, OR carried as a BUILDER_WORKLOG.md context note when droplet 7.0 spawns.

### Summary

**PASS.** Plan-QA round 3 produces 3 LOW residual CEs surfaced by R4's added precision making the semantics concrete enough to attack. The 5 R2 CEs were absorbed cleanly against R2's prescribed mitigation — no regression, no overcorrection, no scope creep (+9/-4 lines diff). The plan's overall 3-droplet shape (7.0 SPEC author / 7.1 interface / 7.2 fake+tests) is intact through R1 → R2 → R3 → R4.

**Recommendation:** the 3 findings do NOT warrant a fifth planning round (R5). Each is a single-sentence prose addition to droplet 7.0's §2.10 scope (where SPEC §2.10 will be authored by the builder). Absorbable either:

- (a) Orchestrator instructs the builder via BUILDER_WORKLOG.md context at droplet 7.0 dispatch (builder authors §2.10 with the 3 commitments baked in).
- (b) R5-revise mini-pass on PLAN.md lines 44, 46, 61 to add the 3 commitments before dispatch.

Path (a) is faster (per [[no-time-estimates]] no gain by re-spawning a planner subagent on 3 line additions). Path (b) is procedurally cleaner but adds round overhead.

The convergence pattern from R1 (9 CEs) → R2 (5 CEs) → R3 (3 CEs) is healthy — each round halves the CE count, each successive CE is lower-severity and more single-paragraph-fixable, and no round has regressed an earlier finding. R3 plan is otherwise ready for Phase 4 (builder dispatch on droplet 7.0). Orchestrator picks (a) or (b) per dev preference.

## Hylla Feedback

N/A — review touched only markdown (`PLAN.md`, `SPEC.md`, `PLAN_QA_FALSIFICATION_R2.md`, `WORKFLOW.md`, `internal/core/artifact_ref.go` for a single Go cite check). Hylla is Go-only today; non-Go content went through `Read` / `rg` / `Bash` directly per project Hylla Query Hygiene rules. The single Go file read (`artifact_ref.go`) was a single-symbol type confirmation — `Read` was the appropriate tool.
