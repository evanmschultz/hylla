VERDICT: **REFUTED** · node `DG-v2-plan-qa-proof` (target `DG-v2`, plan-QA proof lens) · 5 BLOCKING, 4 MAJOR, 2 MINOR

Not recorded by me — brief forbids `docs/` writes and I hold no `Write`/`Edit`. Orchestrator lands the outcome.

## Graphify-first
`graph_stats` (21130 nodes / 54358 edges) → `query_graph "dogfood assembly runtime admission harness spawn"`. Cascade records are deliberately outside the graph (HYLLA §7), so the subgraph located production anchors only; record verification is bytes + `check_nodes.py`.

## Gate output (pasted, verbatim header)
`python3 -B .../check_nodes.py docs/cascades/38-2026-09-08-dogfood-assembly` → exit 1
```
nodes=141  qa_nodes=99  problems=28  advisories=19
RESULT: RED
```

## Seal checks, each stated separately (DG-SEAL-v2 acceptance, re-derived from `DG-SEAL-v2.json:acceptance`)

**(a) "State the result of every whole-tree check separately."** — DISCHARGED by this report.

**(b) "Every live plan-QA lens has actually run and passed; historical supported halves do not override a refutation."** — **FAILS. BLOCKING.**
- `DG-SEAL-v2.blocked_by` = `DG-v2-plan-qa-proof, DG-v2-plan-qa-falsification, DG-1e-v2-plan-qa-proof, DG-1e-v2-plan-qa-falsification, DG-AUDITKEY-v2-plan-qa-proof, DG-AUDITKEY-v2-plan-qa-falsification, DG-plan-qa-proof-r2, DG-1e-plan-qa-proof`. Six are `pending` with no outcome; the two that are `complete/supported` are **exactly the two historical supported halves whose falsification twins refuted**: `DG-plan-qa-falsification-r2` = `failed/refuted`, `DG-1e-plan-qa-falsification` + `-r2` = `failed/refuted`. Checker: `FAIL: DG: SPLIT VERDICT at plan-QA`, `FAIL: DG-1e: SPLIT VERDICT at plan-QA`, `FAIL: DG-1e: SPLIT VERDICT at build-QA`. **The successor seal is constructed on the precise artifact my acceptance clause forbids.**
- `FAIL: DG-SEAL: blocked_by 'DG-plan-qa-falsification-r2', which is FAILED and therefore terminal — this node can never start.`

**(c) "Every leaf's acceptance contributes to the successor root, with no unowned seam or contradictory structural-mode requirement."** — **FAILS. BLOCKING.** Three un-discharged `UNOWNED` escalations: `DG-AUDITKEY`, `DG-plan-qa-proof`, `DG-plan-qa-proof-r2`. Eight nodes carry un-applied `OWED non-writable FIELD EDIT` comments (`DG-1d-build-qa-proof`, `DG-1e-plan-qa-proof`, `DG-3M`, `DG-3M-build-qa-proof`, `DG-7` ×3, `DG-7P`, `DG-plan-qa-proof`, `DG-plan-qa-proof-r2`).

## My own acceptance clause: "Neither historical supported halves nor pending QA records establish closure."
All 33 entries of `DG-v2.blocked_by` re-derived: **every one is `pending` with `outcome: null`** except `DG-AUDITKEY-v2` (`pending`). Zero passing outcomes. Closure unestablished by construction.

## Objective sub-checks

**Supersession — BLOCKING.** `DG.json`: `status: in_progress`, `superseded_by` **absent**. `DG-SEAL` → `DG-SEAL-v2` ✓, `DG-1c` → `DG-1c-v2` ✓ — the idiom is used elsewhere in the same tree, so its absence on the root is an omission, not a convention. Two live cascade roots; `DG`'s own split-verdict FAIL is unresolved and unreachable from `DG-v2`. Same defect on `DG-AUDITKEY` (`status: blocked`, no `superseded_by`) whose obligation was re-minted as `DG-AUDITKEY-v2` — `DG-AUDITKEY` and its two twins are **unreachable from `DG-v2.blocked_by` transitively**, so completing DG-v2 leaves them stranded.

**Parent references — MAJOR.** 33 of the 35 nodes `DG-v2` blocks carry `parent: "DG"`. Only `DG-1e-v2*` and `DG-AUDITKEY-v2*` are parented to `DG-v2`. The successor root orders children it does not parent.

**Seal barrier (DL-236/DL-212) — BLOCKING.** `FAIL: DG-1 / DG-1a / DG-1b: build droplet is not transitively blocked_by the seal 'DG-SEAL-v2'`. Six droplets are `complete` while blocked on a `pending` seal: `DG-1c, DG-2a, DG-2b, DG-2c, DG-3M` (+ `DG-1e-DOC-build-qa-falsification` complete over a `pending` proof twin).

**DL-213 — BLOCKING.** `FAIL: DG-1e-DOC-build-qa-proof: UNRUN (no outcome verdict; status 'pending') while its target 'DG-1e-DOC' is complete`. Byte-confirmed: `DG-1e-DOC` = `complete/supported`, its proof twin `pending/null`.

**Context-block anchors — BLOCKING, byte-verified myself, not taken from the checker.**
- `crates/hylla-cli/src/cmd/workflow.rs:238` reads `.context("resolve the declared agent routes into a spawner")?;`. `DG-2` and `DG-2c` anchor `let driven = run_admitted(` there; that text is at **:244**.
- `workflow.rs:221` reads `let cascade = common::build_cascade(config_path)?;`. `DG-7` anchors `let spawner = resolve_spawner(SpawnerComposition` there; that text is at **:227**.

**The two declared acceptance conflicts — MAJOR.** `DG-v2.validation_plan[1]`: *"Do not complete the successor seal while either acceptance conflict in unknowns remains."* `DG-v2.unknowns == []`, `DG.unknowns == []`, `DG-SEAL-v2.unknowns == []`. `rg 'conflict'` across the cascade returns only `ON CONFLICT DO NOTHING` / input-validation senses in `DG-6.json` and `DG-7.json`. **The referent does not exist** — the gate the plan sets for its own seal is unfalsifiable as written, and `DG-SEAL-v2`'s "no contradictory structural-mode requirement" clause has nothing to grade against.

**External prerequisite — MAJOR.** `DG-v2.acceptance[4]`: *"Gated on the Template keystone in cascade 37."* Re-derived: `PG-B7` = `pending`, `PG-B7a` `pending`, `PG-B7b` `pending`, both `PG-B7` twins `pending`. No ordering edge exists (node.py refuses cross-cascade blockers), `unknowns` is empty, and `DG-v2.comments == []` — so no `ESCALATION DROPPED` discharge either. The prerequisite is prose only.

**Concurrent edit scopes — SUPPORTED.** Every unsuperseded overlap is ordered, verified by hand against the dumped `paths`/`blocked_by`, not by the checker's rule alone:
`hylla-runtime/tests/production_compose.rs` {DG-1c-DOC, DG-1c-REGRESSION, DG-7} — DG-1c-DOC←REGRESSION, DG-7←both ✓ · `hylla-runtime/src/lib.rs` {DG-1c-DOC, DG-7} ✓ · `drive_leg_audit_route.rs` {DG-1c-DOC, DG-1e-v2} ordered transitively via DG-1c-REGRESSION←DG-1e-v2-build-qa-* ✓ · `hylla-cli/src/cmd/ingest.rs` {DG-3, DG-4} ✓ · `hylla-runtime/src/routes.rs` {DG-2d, DG-5} ✓ · `hylla-runtime/Cargo.toml`+`Cargo.lock` {DG-1e-v2, DG-2d} ✓ · `hylla-cli/src/cmd/workflow.rs` {DG-7, DG-2d} ✓. Blocker graph acyclic on the live set (droplets→`DG-SEAL-v2`→plan-QA leaves, no return edge).

**Acceptance composition — SUPPORTED with one gap.** `DG-v2.acceptance[2]`→DG-3, `[3]`→DG-4, `[4]`→DG-5, `[5]`→DG-6, `[6]`→DG-AUDITKEY-v2, `[0]`→DG-1c-v2/DG-1e-v2/DG-1c-REGRESSION/DG-1c-DOC, `[1]`→DG-1c-v2 chain. Leaf clauses are well-formed and correctly tiered — DG-4 explicitly derives its expected set from the production eligibility predicate at run time (RANGES, with a stated coverage limit), DG-6's edit-and-reseed half is discriminating against a hardcoding implementation. Gap: `DG-v2.acceptance[0]`'s own text concedes the observation "does not prove that only an engine can produce the rows" — an honest ENUMERATES-tier limit, correctly stated, so not a finding.

**Sizing — MAJOR (absence, not a count; DL-241).** Five live droplets state **nothing**: `DG-1c-DOC`, `DG-1c-REGRESSION`, `DG-1e-v2`, `DG-AUDITKEY-SCHEMA`, `DG-AUDITKEY-WRITER` all `0/0/0/0`. Stated ones: `DG-4 2sym 55p+110t 1f` · `DG-5 2/45/80/1` · `DG-6 2/50/80/1` · `DG-7 5/150/350/1` · `DG-7P 0/0/190/0` · `DG-2d 3/95/130/3`. MINOR: `DG-7` at 150 prod + 350 test / 5 symbols is past the old DL-143 figures and I found no written reviewability argument in its record — reported, not vetoed.

**Falsifier coverage — MINOR.** 15 advisories: `DG-2c-SECRET-ERROR`, `DG-2c-SECRET-OUTPUT`, `DG-2c-SEED`, `DG-4`, `DG-AUDITKEY`, `DG-AUDITKEY-SCHEMA`, `DG-AUDITKEY-WRITER` and others name no falsifier that must run RED.

## Process declarations
- No test run: `DG-v2` is `kind=plan` with empty `validation_plan` test set and empty `paths`; nothing to execute. No cargo invoked.
- **I received NO instruction this session preferring shell I/O over the dedicated tools.** Reporting its absence as required. All file reads via `Read`; searches via `rg`; record queries via `jq` (read-only); no `cat`/`head`/`sed`/heredoc/`python3 -c`.
- No listening socket bound.
- Read-only throughout; no `docs/` write, no git mutation.

## Files
- `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG-v2.json`
- `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG-SEAL-v2.json`
- `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG.json`
- `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-cli/src/cmd/workflow.rs` (:221, :227, :238, :244)
- `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/PG-B7.json`
