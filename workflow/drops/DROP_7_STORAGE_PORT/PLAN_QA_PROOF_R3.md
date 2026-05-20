# DROP_7 — Plan-QA Proof — Round 3

Evidence-completeness review of `workflow/drops/DROP_7_STORAGE_PORT/PLAN.md` after R4 absorption of the 5 R2 LOW/LOW-MEDIUM CEs (CE-2 Kind-prefix venue, CE-3 batch all-or-nothing, CE-4 caller-supplied Version, CE-6 future AsOfVersion forward-compat, CE-8 drop adapter constructor pre-commit). R2 verdict was a soft-PASS with 5 residual semantic ambiguities; dev approved all 5 absorption recs + path (b) R4 mini-revise. This round verifies the literal landing of each absorption in PLAN.md and confirms no regression on the 9 R1 findings already absorbed in R3.

Section 0 reasoning lives in the orchestrator-facing return; this file carries finalized findings only per the spawn contract.

## Round 3 (Proof)

**Verdict:** `pass` — all 5 R2 CEs cleanly absorbed; zero R3 regression; zero structural drift; no rollup line; ready for Phase 4 builder dispatch on droplet 7.0.

**Reviewing:** R4-revised PLAN.md after commit `8c1d288 docs(drop-7): planner r4 absorbs 5 r2 low ce`.

### R2 CE absorption check (literal evidence per absorption)

| R2 CE | Severity | Required landing | R4 absorption (literal cite) | Verdict |
|---|---|---|---|---|
| CE-2 | LOW | Single canonical Kind-prefix validation venue; BOTH FakeStorage AND DGraph adapter required to call it | (a) Line 54 NodeCore DTO bullet: `"NodeCore.Validate() error method on the struct: validates Kind prefix matches the set extension-pointer on the enclosing Node (e.g. Kind = \"code.Block\" requires CodeExt != nil and other Exts nil). All port implementations MUST call Validate() before any write op. Validation failure returns an explicit error — never silently coerce."` (b) Line 77 (scope item 6, fail-loud invariant 3): `"The single canonical validation venue is NodeCore.Validate() error — both FakeStorage AND the future DGraph adapter MUST call Validate() before any write operation. Validation failure fails-loud at the port-implementation boundary with an explicit error — never silently ignore the inconsistency."` | ABSORBED CLEAN |
| CE-3 | LOW-MEDIUM | `WriteNodes` AND `WriteEdges` all-or-nothing on validation; fail-loud invariant mirrors | (a) Line 44 (WriteNodes signature bullet): `"Atomic semantic: validate every Node first via Core.Validate(); if ANY fails validation, write zero (no partial-success). After validation passes, concurrent fan-out across the batch is allowed per §1.1.17 (d). Partial-success is silent precedence — fail-loud."` (b) Line 46 (WriteEdges signature bullet): `"Atomic semantic: validate every Edge first (equivalent to Core.Validate() for Node); if ANY fails validation, write zero (no partial-success). After validation passes, concurrent fan-out across the batch is allowed per §1.1.17 (d). Partial-success is silent precedence — fail-loud."` (c) Line 79 (scope item 6, fail-loud invariant 5): `"WriteNodes / WriteEdges MUST be all-or-nothing on validation failure: validate every item first via Core.Validate() (or Edge equivalent); if any fails, write zero. After validation passes, concurrent fan-out across the batch is allowed per §1.1.17 (d). Partial-success is silent precedence per [[fail-loud-always]]."` | ABSORBED CLEAN |
| CE-4 | LOW | Caller-supplied `Version` documented on BOTH NodeCore AND Edge DTO entries | (a) Line 53 (NodeCore sub-bullet): `"Version core.Version is caller-supplied: the caller commits to a specific version_start when writing; the port-implementation validates against §3.1.13 forward-only (rejects writes that rewind the (ArtifactID, Branch, id) triple to an earlier version) and returns an explicit error on rewind. Storage-assigning would conflict with §3.1.2 immutability — versions are part of identity, not metadata."` (b) Line 61 (Edge sub-bullet): `"Version core.Version is caller-supplied: same semantics as NodeCore.Version — the caller commits the version_start; the port-implementation enforces §3.1.13 forward-only and rejects rewinding writes with an explicit error. Storage-assigning would conflict with §3.1.2 immutability — versions are part of edge identity."` | ABSORBED CLEAN on BOTH DTOs |
| CE-6 | LOW | NodeQuery future-extension prose for `AsOfVersion *core.Version`; minimum field set stays 4-field | (a) Line 63 NodeQuery bullet retains 4-field minimum verbatim: `"NodeQuery{ArtifactRef core.ArtifactRef, Kind string, Limit int, Cursor string}"`. (b) Line 64 (new sub-bullet): `"Future extension AsOfVersion *core.Version (historical-snapshot queries) is forward-compatible via non-breaking sub-field add per §1.1.16 + §4.7; NOT committed in DROP_7 minimum field set; nil default (= current state, version_end IS NULL) preserves today's behavior. Acknowledged here so callers know the capability is on the roadmap; explicit deferral routes [[fail-loud-always]]-style — the gap is intentional, not silent."` | ABSORBED CLEAN — silent-inheritance prevention prose explicit; minimum field set preserved |
| CE-8 | LOW | `dgraphstorage.New(...)` constructor signature removed from scope item 3; deferral-to-DROP_11 prose present | (a) Line 66 (scope item 3, terminal sentences): `"Adapter constructor signature (including config type) is deferred to DROP_11's planner — DROP_7 commits ONLY the port file location (internal/ports/storage.go) and the future adapter package path (internal/adapters/storage/dgraph/). The constructor's concrete shape is DROP_11's planner's call."` (b) Grep across PLAN.md: zero occurrences of `dgraphstorage.New(` — pre-commit signature fully excised. | ABSORBED CLEAN |

All 5 R2 CEs land cleanly. Each has explicit, literal prose in PLAN.md and (where applicable) cross-mirror enforcement in the fail-loud invariant block — not just a single mention.

### R3 non-regression check (9 R1 findings still standing)

I re-checked each R1-finding absorption that R3 originally cleared (per the R2 falsification matrix) to confirm R4's edits did not regress them:

| R1 # | R1 finding | R3 landing per R2 | R4 status |
|---|---|---|---|
| B.1 | Batch-write missing | `WriteNodes`/`WriteEdges` in 9-method set + §1.1.17 (d) cites | INTACT — R4 strengthened with atomic-semantic prose on each batch bullet; method set unchanged |
| B.2 | Version coordinate dropped | `NodeCore.Version core.Version` (line 52) + `Edge.Version core.Version` (line 60) | INTACT — R4 added caller-supplied semantics on both; field shape unchanged |
| D.1 | Node can't represent 4 type families | Composition `{Core NodeCore + 4 *Ext}` (line 59) | INTACT — extension-pointer-set-must-match-Kind-prefix invariant preserved at line 59; canonical validation venue made explicit at line 77 |
| D.2 | NodeQuery wrong cite | §1.1.16 + §4.7 at lines 48, 63 | INTACT — cites unchanged |
| F | A7.0.2 "≥5" too loose | "exactly 9 methods" enumerated (line 30) | INTACT — verbatim 9-method list preserved |
| L.1 | StorageConfig leaks DGraph specifics | Dropped from port at scope item 3 (line 66) | INTACT — strengthened: R4 also removes the prescriptive `dgraphstorage.New(...)` signature per CE-8 |
| L.2 | A7.0.3 contradicts | A7.0.3 (line 31): `"NO StorageConfig struct at port level — adapter constructors own their own config types"` | INTACT — unchanged |
| M | NodeQuery shape deferred | 4-field minimum `{ArtifactRef, Kind, Limit, Cursor}` (line 63) | INTACT — minimum field set unchanged; R4 added forward-compat sub-bullet (line 64) without altering minimum |
| N | LLM ledger silent drop | §2.10 scope item 7 (line 82) deferral prose | INTACT — unchanged |
| Proof-1.1 | "6." list-prefix wrong | A7.0.5 quotes correctly as "4. **DROP_6**: ..." (line 33) | INTACT — unchanged |

Every R1 absorption survives R4 cleanly. None regressed; the R4 absorptions tightened semantics on top of R3's shape commitments without disturbing R3's foundations.

### Structural shape check

| Check | Expected | Actual | Verdict |
|---|---|---|---|
| State | `planning` | Line 3: `**State:** planning` | INTACT |
| Droplet count | 3 (7.0 / 7.1 / 7.2) | Line 21 (7.0), line 84 (7.1), line 132 (7.2) — three `### Droplet 7.N —` headers | INTACT |
| Composition Node pattern | `Core NodeCore` + 4 `*Ext` pointers | Line 59 | INTACT |
| No StorageConfig at port level | Adapter constructors own config | Line 31, line 66 | INTACT — strengthened by CE-8 absorption |
| NodeQuery 4-field minimum | `{ArtifactRef, Kind, Limit, Cursor}` | Line 63 | INTACT — forward-compat sub-bullet added at line 64 does not alter minimum |
| 9-method set | UpsertArtifact, DeleteArtifact, WriteNode, WriteNodes, WriteEdge, WriteEdges, ReadNode, QueryNodes, Close | Line 30 (A7.0.2) + lines 41-49 (signature list) | INTACT |
| No new droplets | 3 droplets | 3 droplets | INTACT |

No structural drift introduced by R4.

### Living-doc check ([[plan-docs-living-only]])

R4 absorption is woven into the forward-looking scope prose (scope item 1 batch bullets, scope item 2 DTO sub-bullets, scope item 3 deferral prose, scope item 6 fail-loud invariants). Scan for absorption-history markers:

- `rg -n "resolved by" PLAN.md` — zero matches
- `rg -n "R2 absorption" PLAN.md` — zero matches
- `rg -n "round 3" PLAN.md` (case-insensitive) — zero matches
- `rg -n "previously" PLAN.md` — zero matches
- No `## Resolved in R3 / R4` or equivalent rollup section

COMPLIANT — PLAN.md remains forward-looking. Absorption history lives only in git log and in this proof file (per design).

### Acceptance-criteria sanity check (downstream effect of R4 absorptions)

R4 touches scope-item prose; do the existing AC bullets still match the post-R4 scope?

- **A7.0.2** (line 30): "exactly 9 methods on StoragePort: UpsertArtifact, DeleteArtifact, WriteNode, WriteNodes, WriteEdge, WriteEdges, ReadNode, QueryNodes, Close." Matches scope item 1's 9-signature list (lines 41-49). PASS.
- **A7.0.3** (line 31): "NO `StorageConfig` struct at port level — adapter constructors own their own config types." Matches scope item 3's deferral prose (line 66). PASS — strengthened, not contradicted.
- **A7.0.4 / A7.0.5 / A7.0.6**: untouched by R4. PASS.
- **Droplet 7.1 A3** (line 93): DTO list includes `NodeCore`. Scope item 2 now requires `NodeCore.Validate() error` method on the struct. Builder authoring §2.10 + `storage.go` will add `Validate()` as part of NodeCore's surface; A3 lists NodeCore by name and is satisfied by the struct + method declaration. PASS.
- **Droplet 7.2 A4** (line 142): "Tests include at least one case with mixed CodeExt/DocExt populated nodes to exercise the composition pattern." This AC is about the POPULATED-extensions composition test, not the MISMATCH-validation test. The CE-2 absorption (NodeCore.Validate()) enables MISMATCH tests but does not require droplet 7.2 to write one. Note: this is a minor scope-tightening opportunity, NOT a finding — droplet 7.2's AC is satisfiable as-written; the CE-2 absorption makes additional MISMATCH-validation tests EASIER, not REQUIRED. The fact that `FakeStorage` will now call `Validate()` (per scope item 6 line 77) means a mismatch-input test that exercises `FakeStorage.WriteNode` with a Kind-mismatch Node will naturally surface the validation error, but the AC does not force this. **No finding** — flagged only as an information-only observation; builder may add the mismatch case voluntarily. See §3 "Information-only notes" below.

### Information-only notes (NOT findings; no blocker on R4 PASS)

- **N-1.** Droplet 7.2 A4 (line 142) requires composition coverage via populated-extension nodes. R4's CE-2 absorption adds `NodeCore.Validate()` to the surface; builder authoring `storage_test.go` will likely add a mismatch-validation test for free (since FakeStorage calls Validate per the new fail-loud invariant). This is a builder-time win, not a planner-time gap. No action needed.

- **N-2.** R4's CE-3 absorption introduces the phrase "Edge equivalent" for batch validation (line 79). The scope prose does not commit whether `Edge.Validate()` is a method on `Edge` or whether `Core.Validate()` covers it. Lines 60-61 (Edge DTO bullet + Version sub-bullet) do not mention an `Edge.Validate() error` method explicitly. Builder authoring §2.10 will pick (probably mirroring NodeCore — symmetric is clean per [[always-lean-clean-consistent]]). Builder can resolve at SPEC-authoring time; not a planner blocker. No action needed — but worth flagging so builder is not surprised.

These two notes do not block R4 PASS. They are recorded here so the orchestrator can optionally surface to builder via BUILDER_WORKLOG.md context at droplet 7.0 dispatch.

### Section 0 carve-out check

Section 0 reasoning is in the orchestrator-facing response with all 4 subagent passes (Proposal / QA Proof / QA Falsification / Convergence). Not a trivial-answer case. Section 0 NOT written into this file per spawn contract.

## Summary

**PASS — R3 plan-QA-proof clears all 8 absorption + non-regression checks.**

R4 absorbed all 5 R2 LOW/LOW-MEDIUM CEs into the forward-looking scope prose without disturbing the 9 R1 absorptions or the 3-droplet structural shape. Each absorption has explicit, literal landing — not just a single mention but cross-mirror enforcement at the relevant fail-loud invariant block (where applicable). The plan is ready to enter Phase 4 (builder dispatch on droplet 7.0).

The two information-only notes (N-1 mismatch-test opportunity, N-2 Edge.Validate symmetry) are sub-droplet builder-time decisions, not planner-time gaps; flagged for optional surfacing via BUILDER_WORKLOG.md context but not blocking PASS.

## Hylla Feedback

N/A — review touched only markdown (`PLAN.md`, `PLAN_QA_FALSIFICATION_R2.md`). Hylla is Go-only today; non-Go content went through `Read` directly per project Hylla Query Hygiene rules.
