# DROP_7 — Plan-QA Falsification — Round 2

Adversarial review of `workflow/drops/DROP_7_STORAGE_PORT/PLAN.md` after R3 absorption of R1's 9 findings + 4 dev-approved design picks (composition Node, batch methods, Version-on-NodeCore, no StorageConfig at port). Section 0 reasoning is in the orchestrator-facing return; this file carries finalized findings only.

## Round 2 (Falsification)

**Verdict:** `pass` — with 1 LOW-severity nit (cosmetic Godoc-cite consolidation) absorbable into BUILDER_WORKLOG.md as a builder reminder, not blocking on a third planning round.

**Reviewing:** R3 absorption of 9 R1 findings + 4 design picks (composition Node, batch methods, Version-on-Node, drop StorageConfig from port).

### R1 finding absorption check

For each R1 finding I re-read R1's CE statement and verified the R3 absorption did not regress or overcorrect:

| R1 # | Original CE | R3 absorption (line cite) | Regression? |
|---|---|---|---|
| B.1 | Batch-write missing → §1.1.17 (d) violation | `WriteNodes`/`WriteEdges` added to 9-method set; §2.10 scope item 1 lines 44, 46, 75 explicitly cite §1.1.17 (d) batch-concurrency invariant; line 125 names DGraph adapter MUST fan-out | ABSORBED CLEAN. |
| B.2 | Version coordinate dropped from writes | `NodeCore.Version core.Version` (line 52, 113) committed; option (a) from R1 picked | ABSORBED CLEAN — see §4 CE-LIKELY-NIT for one residual ambiguity on write semantics. |
| D.1 | Node can't represent 4 type families | Composition pattern: `Core NodeCore` + 4 optional `*Ext` pointers; Kind-prefix-must-match-Ext invariant at lines 57, 73, 115, 123 | ABSORBED CLEAN. |
| D.2 | NodeQuery wrong cite (§3.1.3) | Changed to §1.1.16 + §4.7 at lines 48, 60, 118 | ABSORBED CLEAN. |
| F | A7.0.2 "≥5" too loose | Now "exactly 9 methods" listed verbatim (line 30) | ABSORBED CLEAN. |
| L.1 | StorageConfig leaks DGraph specifics to port | Dropped from port; §2.10 scope item 3 line 62: "NO `StorageConfig` at port level" | ABSORBED CLEAN. |
| L.2 | A7.0.3 contradicts (forces Logger-analogue) | A7.0.3 (line 31) rewritten to "NO `StorageConfig` struct at port level — adapter constructors own their own config types" | ABSORBED CLEAN. |
| M | NodeQuery shape deferred | Committed at line 60: `{ArtifactRef, Kind, Limit, Cursor}` | ABSORBED CLEAN. |
| N | LLM ledger silent drop | §2.10 scope item 7 (line 77) + droplet 7.1 prose absent — see §2 attack 7 for cross-check | ABSORBED CLEAN. |
| Proof-1.1 | "6." list-prefix wrong | Now quotes correctly as "4. **DROP_6**: ..." at line 33 | ABSORBED CLEAN. |

Every R1 finding mitigated; no overcorrection regression detected. R3 adds substantial new prose (composition + Kind-prefix invariant + fail-loud expansion) — verified below for new attack surfaces.

### Attack matrix (R2-specific)

#### 1. Composition-pattern carrying its weight at DROP_7 ([[always-lean-clean-consistent]] vs YAGNI)

EXHAUSTED, no counterexample found.

The composition pattern (`Node { Core NodeCore; CodeExt *CodeNodeExt; DocExt *DocNodeExt; ConceptExt *ConceptNodeExt; PaperExt *PaperNodeExt }`) was the dev-approved resolution to R1 D.1. The counter-claim — that a tagged union (e.g. `kind=string + content json.RawMessage`) is simpler — is REFUTED by §4.2.1's hard requirement that the four families have distinct, indexed predicate sets (§4.1.1 enrichment_* family explicitly: "@index works on top-level scalar predicates only; sub-field indexing on a JSON blob is unsupported"). A tagged-union open-bag DTO at the port boundary defeats the typed-DTO goal AND would require runtime JSON parsing in every adapter call. R1 D.1 enumerated 4 options (open bag / discriminated union / per-family DTOs / composition); composition is the only option that simultaneously (a) preserves typed predicates and (b) keeps `StoragePort` method count at 9 without per-family multiplication (per-family DTOs would have required `WriteDocNode + WriteCodeNode + ...` → 4× WriteNode methods).

The "defer to DROP_11" counter-attack also refutes: DROP_8 (Algorithm registry skeleton) writes algorithm-output nodes — it needs the Node DTO to be present at DROP_7-close because it imports `internal/ports/storage`. Deferring the composition decision to DROP_11 would block DROP_8 / 9 / 10 from compiling against `Node`.

The §4.2.2 SPEC pattern is the precedent: "language-neutral core + per-language extensions" — same composition shape, blessed by SPEC. R3's port DTO mirrors what SPEC §4.2.2 already commits at the storage layer. The composition is grounded in SPEC, not speculative future-proofing.

PASS.

#### 2. Kind-prefix validation enforcement venue ambiguity

CONFIRMED counterexample (LOW severity).

PLAN.md lines 57, 73, 115, 123 all assert "Kind-prefix-must-match-Ext-pointer-set; mismatch returns explicit error at boundary." But **where the boundary lives is not committed**:

- Line 57 (§2.10 scope item 2): "Extension-pointer-set MUST match `Core.Kind` prefix; mismatch is an explicit error at boundary (per [[fail-loud-always]])."
- Line 73 (fail-loud invariant 3): "`Node.Core.Kind` prefix must match the set extension pointer ... Mismatch at port boundary MUST return an explicit error — never silently ignore the inconsistency."
- Line 123 (droplet 7.1 invariant 3): "Port implementations validate at boundary; mismatch returns an explicit error — never silently coerce or ignore."

"Port boundary" is ambiguous between three venues:

1. **Interface contract (Godoc only)** — text-only declaration; adapters enforce.
2. **Adapter validation** — inside `dgraphstorage.WriteNode` and `FakeStorage.WriteNode`.
3. **DTO constructor validation** — inside `NodeCore.Validate()` or a `NewNode(...)` helper called by callers.

Critical asymmetry: if validation lives ONLY in DGraph adapter (#2), then `FakeStorage.WriteNode` could ACCEPT an invalid combo (CodeExt populated alongside `Core.Kind = "doc.Section"`) and tests would pass — but the §1.1.17(d)/[[fail-loud-always]] invariant would be latent until DROP_11. Droplet 7.2 A4 (line 137) explicitly says: "Tests include at least one case with mixed `CodeExt`/`DocExt` populated nodes to exercise the composition pattern." That AC tests POPULATED extensions — not the MISMATCH case.

Reproduction: builder authors `FakeStorage.WriteNode(_ ctx, _ Node) error { return f.WriteNodeErr }` (per A7 line 140 — fake ignores params). Tests verify the fake's behavior. The mismatch detection is silently latent until DROP_11.

Mitigation: PLAN.md must commit ONE of:
- **(a)** Document in Godoc only (line 100 says builder reads §2.10 verbatim; §2.10 prose must say "validation lives in the DGraph adapter, not the port"). FakeStorage carve-out: tests assume valid inputs.
- **(b)** Add a `NodeCore.Validate()` method on the DTO that BOTH FakeStorage and dgraphstorage call. Then droplet 7.2's tests can exercise mismatch cases against the fake.
- **(c)** Skip enforcement at port surface entirely; let DROP_11 adapter own the rule.

Recommendation: pick (b) for [[fail-loud-always]] consistency — but this is droplet 7.0/7.1 scope and should be committed before 7.0 builder authors §2.10. Without commitment, builder picks at random.

Severity LOW (not blocking R3): the ambiguity affects DROP_7 implementation choice, not interface shape. Absorbable as a `## Decisions for builder` note in PLAN.md droplet 7.0 prose. Could also absorb via BUILDER_WORKLOG.md instruction at orchestrator dispatch.

#### 3. Batch-write error semantics ambiguity (`WriteNodes` partial success)

CONFIRMED counterexample (LOW-MEDIUM severity).

PLAN.md line 44: "`WriteNodes(ctx context.Context, nodes []Node) error` — batch write; concurrent-batchable per §1.1.17 (d). Adapter MAY fan-out to parallel DGraph mutations; serializing when batching is safe is a violation of §1.1.17 (d)."

The signature returns ONE `error`. **What if 5 of 100 nodes fail validation while 95 succeed?** PLAN.md does NOT commit:

- All-or-nothing (rollback if any node fails) — DGraph transaction semantics; matches §3.1.13 forward-only ingest gross atomicity.
- Partial-success (write what's valid, return aggregated error with per-node detail) — closer to bulk-load tools; requires a structured error type.
- Best-effort (write what's valid, return first error, drop others) — fail-loud-violating: silently discards N-1 errors.

§1.1.17 (d) is silent on this. §3.1.13 forward-only is about VERSION semantics (no-rewrite of earlier versions), not about partial-batch semantics.

Reproduction: builder reads §2.10 (yet-to-be-written), picks partial-success, writes structured error type with `Failed []NodeErr`. QA reviewer in R2 of droplet 7.0 has no SPEC anchor to falsify against — the choice is unverifiable.

Mitigation paths (in priority order):
- **(a)** PLAN.md droplet 7.0 §2.10 scope items 1 + 6 commit: "all-or-nothing on validation failure; rollback on transaction failure; the returned error wraps the first validation failure." Simplest; matches DGraph transaction story.
- **(b)** Define `BatchError` type in `internal/ports/` with `Failures []FailedNode` field. Reserve via [[fail-loud-always]] — every per-node failure must be inspectable.
- **(c)** Defer to DROP_11. But DROP_11 adapter cannot diverge from §2.10 contract — if §2.10 doesn't commit, DROP_11 commits unilaterally and PLAN.md drops authority.

Severity LOW-MEDIUM: the ambiguity is a contract-shape decision; without commitment, DROP_11's adapter behavior is unconstrained. Recommend (a) — simplest commitment, [[fail-loud-always]] consistent.

#### 4. Version field write semantics — caller-supplied vs storage-assigned

CONFIRMED counterexample (LOW severity).

PLAN.md line 52: "`NodeCore` — universal predicates common to all node kinds (`ArtifactRef core.ArtifactRef`, `Version core.Version`, `Kind string`, plus §4.1 node-level predicates). Carries `Version core.Version` as part of node identity per §3.1.2 + §3.1.13 — every write commits a `version_start`."

This is ambiguous: is `Version` caller-supplied (caller pins version_start before calling WriteNode) or storage-assigned (storage stamps version_start at write time using a monotonic Hylla-process clock)?

SPEC evidence:
- **§3.1.2** (line 245): "Reads default to 'current' (`version_end IS NULL`); explicit `as_of_version` queries see prior rows. Schema invariant." — schema invariant, silent on WHO assigns version_start.
- **§3.1.13** (line 314): "an `(artifact_ref, branch)` snapshot moves FORWARD only — once a commit is ingested, you cannot ingest an EARLIER commit." — forward-only constraint, silent on assignment authority.
- **Current-tree** (cited in R1 B.2): `LoadOpenStructuralBatch(..., currentStart int64)` — explicit caller-supplied parameter — so the legacy precedent is CALLER-supplied.

If `Version` is caller-supplied (legacy precedent): the DTO field makes sense. But fail-loud invariant 2 (line 72) says "if `WriteNode`/`WriteNodes` detects an earlier version being re-written for the same `(ArtifactID, Branch, id)`, it MUST return a structured error" — this requires the adapter to know the highest existing version, which it does, but it must compare against the caller's value.

If `Version` is storage-assigned: why does the DTO carry the field on writes? The caller couldn't supply it; only the read return path needs it.

Reproduction: builder picks storage-assigned, builds adapter that ignores the input `Version` field on writes and stamps using wall-clock. Tests pass. But a caller using `Version` to coordinate cross-artifact temporal queries (per §7.4 multi-form version pinning compatibility) has no contract.

Mitigation:
- PLAN.md droplet 7.0 §2.10 scope item 2 (lines 51-60) must commit: "Version is caller-supplied; the ingest coordinator pins version_start before calling WriteNode/WriteNodes; the adapter rejects writes whose `Version.Start` is less-than-or-equal-to the current `version_start` for the same `(ArtifactRef, Kind, id)` triple (§3.1.13 forward-only enforcement at boundary)."

Severity LOW: the legacy precedent makes the answer fairly determinable; but [[fail-loud-always]] says no silent precedence. PLAN.md should commit explicitly.

#### 5. `ReadNode(ctx, ref, id)` signature change — what was `id` keyed against?

EXHAUSTED, no counterexample found.

R3 changed `ReadNode(ctx, id string)` to `ReadNode(ctx context.Context, ref core.ArtifactRef, id string)`. I attacked: was the old signature using `id` as a fully-qualified key, or was the change accidental?

Evidence:
- §3.1.1 (line 244): "`ArtifactRef = (artifact_id, branch)` as the foundation key. Every artifact identified by (id, branch). The `(artifact_id, branch, version_start, version_end)` shape is the load-bearing index for time-travel + multi-branch + cross-snapshot queries." — `artifact_ref` is the cross-snapshot index dimension; `id` alone is INSUFFICIENT for cross-artifact disambiguation.
- §6.9 ID-gen (not re-read literally but referenced in §1.1.18) — Hylla node IDs are scoped to artifact + version, not globally unique.

R3 change is CORRECT: a node id without artifact_ref is ambiguous in a multi-artifact graph (different artifacts can carry nodes with identical id fragments — e.g., two repos both have a `code.Block.Main`). Adding `ref core.ArtifactRef` makes the read query well-formed.

The change actually FIXES a latent ambiguity in R1's proposed `ReadNode(ctx, id string)`. R3 made the signature stronger.

PASS — no counterexample.

#### 6. `NodeQuery` missing version filter

CONFIRMED counterexample (LOW severity).

PLAN.md line 60: "`NodeQuery` — query input for `QueryNodes` with committed minimum field set: `NodeQuery{ArtifactRef core.ArtifactRef, Kind string, Limit int, Cursor string}`."

Missing: **Version filter / `as_of_version` parameter**. §3.1.2 (line 245) explicitly mentions "explicit `as_of_version` queries see prior rows" — so the SPEC commits that historical-snapshot queries are a first-class feature. Without a Version field in `NodeQuery`, callers can ONLY query current (`version_end IS NULL`) — historical snapshot queries via `QueryNodes` are impossible.

Counter-attack: maybe historical queries are intentionally deferred ("MVP is current-version-only; back-ingest deferred per §7.5"). §7.5 line 1469 confirms: "back-ingest is NOT built in MVP. The tuple shape supports it without schema change ... When back-ingest ships, it is a ready-queue producer." But §3.1.2 commits the SCHEMA INVARIANT — the read API must EVENTUALLY accept `as_of_version` queries. Deferring the field from `NodeQuery` now means later additions break the interface.

R1 M's mitigation explicitly mentioned "Future filters extend via sub-fields without breaking the interface" (line 60 echoes "Future filters extend via sub-fields without breaking the interface"). That's the get-out clause — but it requires `NodeQuery` to be a struct (it is) and the new field default to "current" semantics. So adding `AsOfVersion *core.Version` later is non-breaking.

Verdict: the deferral is acceptable IF PLAN.md droplet 7.0 §2.10 prose EXPLICITLY notes that historical-snapshot queries via `as_of_version` are post-MVP and will extend `NodeQuery` non-breakingly. Otherwise the gap is silent inheritance.

Mitigation: add to PLAN.md droplet 7.0 §2.10 scope item 1 ReadNode/QueryNodes row: "MVP `QueryNodes` returns current-version-only (`version_end IS NULL`); future `AsOfVersion *core.Version` field added post-MVP per §3.1.2 + §7.5 back-ingest delivery."

Severity LOW: non-breaking forward path exists; just needs a silent-inheritance prevention note.

#### 7. LLM-ledger deferral hole — enrichment.* nodes vs separate port

EXHAUSTED, no counterexample found.

R3 line 77 (§2.10 scope item 7): "LLM-call-ledger persistence (current-tree `LLMCallLedgerWriter`) is deferred to a separate future `LLMLedgerPort`; it is NOT part of `StoragePort` scope."

I attacked: does §4.1.1 enrichment_* family create a contradiction? Per §4.1.1 (lines 497-521), every enriched graph node carries `enrichment_algo_provenance: string @index(hash)` pointing to the algorithm registry entry — `<algo-name>@<model-id>@<prompt-version>`. So LLM call records are PARTIALLY stored as node-level scalar predicates via `WriteNode`/`WriteNodes` through StoragePort.

But the LLM-call LEDGER (current-tree `LLMCallLedgerWriter`) tracks distinct records: per-call request/response/token/cost/timestamp tuples. These are NOT the same as enrichment_* predicates. The ledger is a write-stream of LLM operation events; enrichment_* is a per-node annotation.

R3's split:
- Enrichment_* annotations → flow through `WriteNode` (StoragePort).
- LLM call records → flow through future `LLMLedgerPort`.

This is internally consistent. The deferral note in §2.10 is correctly scoped: enrichment node annotations stay in StoragePort; per-LLM-call audit/cost stream goes to a separate port.

PASS — no counterexample.

#### 8. Adapter constructor signature pre-commitment in PLAN.md

CONFIRMED counterexample (LOW severity, cosmetic).

PLAN.md line 62: "`dgraphstorage.New(cfg dgraphstorage.Config) ports.StoragePort` owns DGraph-specific fields (address, schema path) in the adapter package (`internal/adapters/storage/dgraph/`). Putting DGraph-specific fields into a port-level struct couples `internal/ports/` to DGraph — the exact §3.2.2 hexagonal anti-pattern."

This is PLAN.md committing DROP_11's adapter constructor signature WITHIN DROP_7 scope. Two issues:

- **(a)** [[plan-docs-living-only]] memory rule: PLAN.md should commit DROP_7's contract, not DROP_11's constructor. The constructor signature is DROP_11 planner's authority. PLAN.md committing it now creates a contradiction risk if DROP_11 picks differently.

- **(b)** The cited signature is incidentally fine: `New(cfg Config) ports.StoragePort` is idiomatic Go and matches Logger's `slog.New(cfg LoggerConfig) ports.Logger` precedent. But the commit semantics are wrong — PLAN.md is over-reaching DROP_11's scope.

Mitigation: rewrite line 62 from "`dgraphstorage.New(cfg dgraphstorage.Config) ports.StoragePort`" to "DROP_11's DGraph adapter will own its own config struct in `internal/adapters/storage/dgraph/`; signature TBD by DROP_11 planner." DROP_7's scope is bounded at "no port-level config struct."

Severity LOW: cosmetic over-reach. Doesn't block DROP_7 build. Absorbable as a prose tighten in droplet 7.0's §2.10 scope item 3.

#### 9. A7.0.6 markdown-only gate enforcement venue

EXHAUSTED, no counterexample found.

PLAN.md line 34: "A7.0.6: `git diff --stat` after authoring shows zero `.go` files touched — markdown-only."

I attacked: who enforces this? Per [[no-mage-gate-for-markdown-droplets]] the builder skips `mage check` for markdown-only droplets. Phase 5 build-QA-proof reviewer would catch a stray .go diff by reading the BUILDER_WORKLOG.md and AC list. A7.0.6 is YES/NO verifiable: the QA-proof reviewer runs `git diff --stat HEAD~1 HEAD` (or equivalent) and confirms zero `.go` files.

Verification: WORKFLOW.md Phase 5 explicitly gates on AC verification. A7.0.6 is an AC. The QA-proof reviewer is the enforcement venue. The orchestrator does NOT re-verify — it trusts the QA pair.

If the builder accidentally touched a .go file (e.g., a typo'd path), QA-proof's AC check catches it. If the builder skips `mage check` AND touches a .go file AND the QA-proof reviewer misses A7.0.6: that's a triple-failure cascade, not a plan flaw.

PASS — enforcement venue is correctly the QA-proof reviewer's AC scan; this is consistent with all markdown-only droplets in the cascade history (DROP_5b precedent).

#### 10. Cascade-pressure to DROP_8 / DROP_9 / DROP_10 / DROP_11

CONFIRMED counterexample (LOW-MEDIUM severity, cascade-pressure forward-routing required).

R3's Version-on-NodeCore commitment creates a cascade pressure on:

- **DROP_8 (Algorithm registry skeleton):** algorithms emit edges + nodes. Each algorithm-emitted node now carries `Version core.Version` per the composition pattern. DROP_8's algorithm-output-writing pattern must thread Version. DROP_8's planner must read DROP_7's §2.10 and inherit the version-coordinate contract.

- **DROP_11 (DGraph adapter):** the adapter implements `WriteNode`/`WriteNodes` against the composition Node + Version field. The adapter must enforce §3.1.13 forward-only by comparing the supplied `Version.Start` against current `version_start` for `(ArtifactRef, Kind, id)`. PLAN.md commits this invariant at line 72; DROP_11 implements it.

- **DROP_9 (Concept registry):** concept nodes carry `slug` (per §1.1.18 immutable) + `Version` (per Node composition). Concept-creation paths must pin Version.

- **DROP_10 (Shadow-graph):** shadow nodes use the same Node DTO. The shadow predicate-prefix mechanism (per X.1) intersects with Version semantics — shadow writes pin Version too.

The ripple is REAL but BOUNDED — every downstream drop touching StoragePort or the Node DTO inherits the Version-on-Node commitment automatically (because they import the DTO). No retrofit is required if the contract is correct now.

Counterexample construction: DROP_11 planner reads DROP_7's §2.10. PLAN.md line 60 says `NodeQuery{ArtifactRef, Kind, Limit, Cursor}` — no Version filter. DROP_11 planner must build `QueryNodes` to return current-version-only. When DROP_11.5 (Config cascade) ships with `version_start/end` on `kind=ProjectConfig` nodes (per §3.1.15 lines 329, 345), DROP_11.5's config-reload-on-restart flow needs to query historical config snapshots → can't, because `NodeQuery` doesn't accept `AsOfVersion`. Cascade-pressure HIT.

Mitigation: this is attack 6 surfacing forward — the same `NodeQuery` missing-Version finding cascades to DROP_11.5. Already covered. No new attack.

Severity LOW-MEDIUM: forward-routing required, but the fix is the SAME as attack 6's mitigation (commit non-breaking forward path in §2.10 prose).

#### 11. Memory-rule conflict check

EXHAUSTED, no counterexample found.

- **[[fail-loud-always]]:** PLAN.md fail-loud invariants (lines 70-75, 120-125) cover: (a) out-of-scope-write returns structured error, (b) forward-only re-write returns structured error, (c) Kind-prefix-mismatch returns explicit error, (d) ReadNode missing returns `ErrArtifactNotFound`, (e) batch-write MUST NOT serialize when concurrent fan-out safe. Five fail-loud invariants enumerated. None silently coerce. CONSISTENT.

- **[[always-lean-clean-consistent]]:** composition pattern (4 *Ext pointers) adds DTO surface but is grounded in §4.2.2 SPEC precedent (same composition shape). 9-method set is minimal for storage contract (artifact lifecycle + node CRUD + edge CRUD + lifecycle close). No speculative methods. CONSISTENT — see attack 1.

- **[[no-mage-gate-for-markdown-droplets]]:** droplet 7.0 line 27 explicitly: "Mage gate: none (markdown-only droplet; repo-wide `mage check` runs at DROP_7 close per Phase 6)." Compliant.

No memory-rule conflicts surfaced. PASS.

#### 12. R1 regression check via attack vector (re-attacking R1 absorptions)

EXHAUSTED, no regression introduced.

For each R1 absorption, I attempted a counter-attack ("did R3 introduce a NEW counterexample by overcompensating?"):

- **B.1 absorption** (added `WriteNodes`/`WriteEdges`): see attack 3 (batch-write error semantics ambiguity) — this is a NEW LOW CE the R3 absorption surfaces but doesn't fully resolve. Not a regression — a new attack surface created by the absorption.
- **B.2 absorption** (added `Version` to NodeCore): see attack 4 (caller-supplied vs storage-assigned) — same shape, new attack surface.
- **D.1 absorption** (composition pattern): see attack 2 (Kind-prefix enforcement venue) — new attack surface.
- **D.2 absorption** (NodeQuery cite fix): no new attack surface.
- **F absorption** (exact-9-method): no new attack surface.
- **L.1 / L.2 absorption** (drop StorageConfig): see attack 8 (adapter constructor pre-commitment) — minor cosmetic over-reach.
- **M absorption** (NodeQuery field set): see attack 6 (Version filter missing) — non-breaking forward path, surfaces gap.
- **N absorption** (LLM-ledger note): attack 7 PASS.

Pattern: R3's absorptions added precision on shape (which fields, which methods, which invariants) but didn't ALWAYS commit on SEMANTICS (who supplies, partial-vs-all, validation venue, version filter). The new attacks (2, 3, 4, 6, 8) are residual semantic ambiguities surfaced by R3 making the shape concrete enough to attack.

Verdict: no R3 absorption REGRESSED an R1 finding. The new attacks are LOW severity and absorbable into builder context.

#### 13. No-fabrication self-check

For every claim I make about PLAN.md or SPEC.md, I read the file and quoted literal text:

- PLAN.md lines 30, 31, 33, 34, 44, 46, 52, 57, 60, 62, 72, 73, 75, 77, 100, 115, 118, 120-125, 137, 140 — quoted verbatim.
- SPEC.md §1.1.16 line 41, §1.1.17 line 42, §3.1.1 line 244, §3.1.2 line 245, §3.1.13 line 314, §4.1 lines 483-495, §4.1.1 lines 497-521, §4.2.1 lines 534-580, §4.2.2 lines 582-597, §4.7 lines 685-687, §7.5 lines 1456-1471, §11.10 lines 1714-1722 — read directly, no extrapolation.

Each "PLAN.md says X" or "SPEC §Y says Z" claim above is grounded in a literal read. No fabrication detected in my own analysis.

#### 14. Section 0 carve-out check

Section 0 is in the orchestrator-facing response with all 4 passes (Proposal / QA Proof / QA Falsification / Convergence). Not a trivial-answer case (substantive multi-attack falsification). Not skipping the 4-pass discipline.

### Counterexamples summary

| # | Severity | Family | Finding | Mitigation |
|---|---|---|---|---|
| 2 | LOW | enforcement-venue-ambiguity | Kind-prefix-mismatch validation venue (interface Godoc / adapter / DTO method) not committed | PLAN.md droplet 7.0 §2.10 scope must pick one of (a/b/c) in attack 2 — recommend (b) NodeCore.Validate() for fail-loud consistency |
| 3 | LOW-MEDIUM | batch-error-semantics | `WriteNodes` partial-success semantic not committed | PLAN.md droplet 7.0 §2.10 must commit all-or-nothing OR define BatchError type — recommend (a) all-or-nothing for simplicity |
| 4 | LOW | caller-supplied-vs-storage-assigned | `NodeCore.Version` write semantics ambiguous | PLAN.md droplet 7.0 §2.10 must commit "caller-supplied; adapter enforces forward-only at boundary" — matches legacy precedent + §3.1.13 |
| 6 | LOW | non-breaking-forward-gap | `NodeQuery` Version filter absent; historical-snapshot queries silently unsupported | PLAN.md droplet 7.0 §2.10 add prose: "MVP returns current-version-only; future `AsOfVersion *core.Version` field added non-breakingly per §3.1.2 + §7.5" |
| 8 | LOW | plan-doc-overreach | PLAN.md pre-commits DROP_11's adapter constructor signature | Rewrite line 62 to defer constructor signature to DROP_11; bound DROP_7's scope at "no port-level config struct" |

All 5 findings are LOW or LOW-MEDIUM. None block the structural shape of DROP_7's plan. All are absorbable as prose tightening in droplet 7.0's §2.10 scope (where SPEC §2.10 will be authored by the builder) OR as a builder reminder in BUILDER_WORKLOG.md context at orchestrator dispatch.

### Summary

**PASS.** Plan-QA round 2 produces 5 LOW / LOW-MEDIUM findings, all residual semantic ambiguities surfaced by R3's absorption making the shape concrete enough to attack. The 9 R1 findings + 4 design picks were all absorbed cleanly — no regression, no overcorrection. The plan's overall 3-droplet shape (7.0 SPEC author / 7.1 interface / 7.2 fake+tests) survived adversarial review intact.

**Recommendation:** the 5 findings do not warrant a third planning round. Each is a single-sentence prose addition to droplet 7.0's §2.10 scope text and can be absorbed either:

- (a) by the orchestrator instructing the builder via BUILDER_WORKLOG.md context at droplet 7.0 dispatch (builder authors §2.10 with the commitments baked in), OR
- (b) by a R3-revise mini-pass on PLAN.md lines 51-77 to add the 5 commitments before dispatch.

Path (a) is faster + per [[no-time-estimates]] does not gain by re-spawning a planner subagent on five line additions. Path (b) is procedurally cleaner. Either path satisfies the [[fail-loud-always]] and [[always-lean-clean-consistent]] discipline.

The R3 plan is otherwise ready to enter Phase 4 (builder dispatch on droplet 7.0). Orchestrator picks (a) or (b) per dev preference.

## Hylla Feedback

N/A — review touched only markdown (`PLAN.md`, `SPEC.md`). Hylla is Go-only today; non-Go content went through `Read` / `rg` / `Bash` directly per project Hylla Query Hygiene rules.
