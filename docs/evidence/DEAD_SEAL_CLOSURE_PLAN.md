# Dead-seal closure plan

Read-only assessment, 2026-09-06. Re-derived tree-wide from `docs/cascades/**/*.json` (4424 records,
34 directories) and corroborated against real bytes and read-only `git`. **No number here is inherited
from `DEAD_SEALS_2026-09-06.md`**; every count was recomputed. `32-2026-09-06-remediation` and
`34-2026-09-06-devserver-cors` were excluded by dispatch and are not reasoned about.

Scripts used (scratchpad, not in-repo): tree-wide record loader; seal blocker classifier with
higher-round supersession; cross-cascade / dangling edge census; per-cascade build-status roll-up.

## Corrections to the prior measurement

1. **A "successor" must be a STRICTLY HIGHER round.** A first pass that treated any same-family
   sibling as a successor wrongly cleared `14-temporal-proof`, whose failed blockers are round `r4`/`r5`/`r7`
   with only LOWER rounds alive. Corrected, TP-SEAL is genuinely dead with 7 blockers — matching the
   prior doc's figure, but for a reason the naive predicate got right by luck.
2. **The prior table lists 15 cascades. The correct count of WEDGED cascades is 16**, and they split
   into TWO mechanisms, not one:
   - **Class A — dead blocker (14 cascades, 58 genuinely dead blockers).** Seal is alive, blocked on a
     `failed` lens. `node.py rerun` fixes it.
   - **Class B — DEAD SEAL ITSELF (2 cascades: `26-tool-doc-parity`, `27-size-goal`).** Every seal
     record in the directory is `status: failed`. **`rerun` CANNOT repair this**: `node.py:577` refuses
     any id whose `kind` is not in `QA_KINDS`, and `seal` is not. The prior doc's corollary — "any
     ruling that resolves a dead seal resolves it for all fifteen" — is therefore **false for these
     two**. They need a separate decision.
   `30-spawn-marker-scope` is in BOTH classes: `SMS-SEAL` is `failed` and superseded by a live
   `SMS-SEAL2`, which is itself blocked on 2 dead lenses.
3. **`33-2026-09-06-writer-supersede` is newly wedged** and absent from the prior table.
4. **`07-seal-enforce`'s seal is `complete` while holding 2 dead blockers** — confirmed. The state is
   reachable in both directions, as the prior doc said.

## Cross-cascade vs dangling

Seven `blocked_by` edges cross cascade directories, all legal per `FORMAT.md:125-126`:
`EB-B4z→EV-3t`, `MD-27n→EV-2g`, `D25-SPECCITE2→EV-3g-build-qa-{proof,falsification}`,
`CW-N44→SE-B31`, `EV-3u→EB-B4z-build-qa-{proof,falsification}`.
**None touches a wedged seal**, so no per-directory dead-edge count inflates because of them.

**Ten edges are genuinely DANGLING, all in `09-2026-08-25-toolgate`**: `TG-C2` blocks on
`TG-F33`..`TG-F37`'s build-QA twins (10 ids), and **no record with any of those ids exists anywhere
under `docs/cascades/`**. `TG-SEAL` is `complete`, so this does not wedge that cascade, but it is a
defect: `TG-C2` can never start. Not in scope for this plan; reported so it is not lost.

## Ranked closure plan — cheapest first

Cost columns: `rerun` = one `node.py rerun` per genuinely dead blocker; `lens` = the new lens rounds
those reruns mint and that must actually be dispatched; `build` = builder droplets that are `pending`,
`in_progress`, or `failed`-needing-recut.

| # | cascade | seal | rerun | lens | build | recommendation |
|---|---|---|---|---|---|---|
| 1 | 13-d25-slice | TS-SEAL | 2 | 2 | 0 | CLOSE CLEAN |
| 2 | 15-capability-mint | CM-SEAL | 3 | 3 | 0 | CLOSE CLEAN |
| 3 | 07-seal-enforce | SE-SEAL | 2 | 2 | 0 | CLOSE WITH DECLARED RESIDUALS |
| 4 | 08-seal-migrate | SM-SEAL | 2 | 2 | 0–6 | CLOSE WITH DECLARED RESIDUALS |
| 5 | 33-writer-supersede | WS-SEAL | 1 | 1 | 2 | REAL WORK REMAINS |
| 6 | 12-mvp-parallel | MP-SEAL | 2 | 2 | 3 | REAL WORK REMAINS |
| 7 | 05-tooling | TL-SEAL | 2 | 2 | 6 | REAL WORK REMAINS |
| 8 | 30-spawn-marker-scope | SMS-SEAL2 | 2 | 2 | 5 | REAL WORK REMAINS (+ Class B seal) |
| 9 | 01-t0-eviction | T0-SEAL | 8 | 8 | 11 | REAL WORK REMAINS |
| 10 | 03-emb-batch | EB-SEAL | 4 | 4 | 36 | NEEDS A DEVELOPER RULING |
| 11 | 28-prompt-templates | PT-SEAL | 2 | 2 | 69 | NEEDS A DEVELOPER RULING |
| 12 | 18-d25 | D25-SEAL | 8 | 8 | 69 | REAL WORK REMAINS |
| 13 | 14-temporal-proof | TP-SEAL | 7 | 7 | 77 | REAL WORK REMAINS |
| 14 | 20-temporal-range | TR-SEAL | 13 | 13 | 27 | REAL WORK REMAINS |
| B1 | 27-size-goal | SZ-SEAL, SZ-SEAL2 | **0 (impossible)** | 0 | 0 | NEEDS A DEVELOPER RULING |
| B2 | 26-tool-doc-parity | TDP-SEAL..SEAL4 | **0 (impossible)** | 0 | 8 | NEEDS A DEVELOPER RULING |

**Totals: 58 `rerun` calls, 58 new lens dispatches, ~313 builder droplets** across the fourteen
Class-A cascades, plus two Class-B cascades that no `rerun` can reach.

**The first four rows are the one-wave batch: 9 reruns, 9 lens dispatches, zero builders.**

---

## Per-cascade findings

### 1. `13-2026-08-27-d25-slice` — TS-SEAL — CLOSE CLEAN

Dead blockers (2, no successors): `TS-plan-qa-falsification-r2`, `TS-plan-qa-proof-r2`.

**Work landed, verified by `git log`, not by status field.** All three build droplets are `complete`
and each names a commit that exists:
- `TS-A1` → `af89a4d7 feat(audit): admission lineage readback by capability hash`
- `TS-C1` → `634e08bf feat(config): public fallible EnvVarName parse constructor`
- `TS-S3a` → `a2ebc3f1 feat(cli): require a non-empty capability on workflow run`

**What the refuting lenses said.** Neither refutation is about the code. The falsification's BLOCKING 1
was a stale `TS.json` title contradicting the objective — **FIXED**: the title now reads "D2.5
prerequisites: audit lineage read, env-name constructor, capability flag". The proof lens found the
three acceptance clauses were TRUE of current bytes but were not ORACLES (satisfied by the pre-plan
tree), plus a checker RED whose FAIL lines are literally `TS-A1: is COMPLETE while blocked_by
TS-SEAL, which is still pending` — **that is the dead-seal symptom itself and clears when the seal
revives**. One MAJOR remains open: acceptance slot 4 declares itself non-gradeable.

**Recommendation: CLOSE CLEAN.** Rerun both twins; the new round should grade green once the seal
starts. Declare the non-gradeable clause-4 as a MINOR if the new round raises it.

### 2. `15-2026-08-28-capability-mint` — CM-SEAL — CLOSE CLEAN

Dead blockers (3): `CM-7-1-plan-qa-falsification-r2`, `CM-7-2-…`, `CM-7-3-…`.

**All 15 build droplets are `complete`.** Artifacts verified present at bytes:
`crates/hylla-runtime/src/admission.rs` (79.5K) and `crates/hylla-cli/src/cmd/capability.rs` (15.1K).
This is consistent with `HYLLA.md` §10, which records the MINT half as landed with a real production
caller.

**Inversion worth recording:** all three dead blockers are **plan**-QA twins whose targets
(`CM-7-1/2/3`) are already `complete`. Plan-QA gates DESCENT, so work shipped past a refuted
plan-QA. That is a process finding, not a code finding, and it means the new lens round is grading a
plan whose children are already built and proven.

**Recommendation: CLOSE CLEAN.** 3 reruns, 3 lens dispatches, no builders.

### 3. `07-2026-08-24-seal-enforce` — SE-SEAL — CLOSE WITH DECLARED RESIDUALS

Dead blockers (2): `SE-B27M-plan-qa-proof`, `SE-B27M-plan-qa-falsification`.

**39 of 40 build droplets are `complete`; the seal is already `complete`.** The refutations do not
attack shipped code — they attack the *migration segment* `SE-B27M`, which is `pending`.

Both lenses agree on findings that are **still open**:
- **F1 — `SE-B27M` has ZERO decomposition.** No record anywhere carries `parent: "SE-B27M"`. A
  segment requiring exact droplet ownership owns nothing. Independently re-derived: the id appears
  only in `SE-SEAL`, in `SE-B27` prose, and in its own two twins.
- **F3 — the seal COMPLETED over open blockers.** `SE-SEAL` is `complete` with a `sealed` verdict
  while still `blocked_by` these two twins. Confirmed at HEAD.
- **F4 — `SE-B27z` is an orphan.** `SE-B27` records a re-cut into `SE-B27a + SE-B27M + SE-B27z`; no
  `SE-B27z` record exists.
- **F5** — `SE-B27M`'s `validation_plan` names a process precondition, not an instrument.

**Residuals to declare on close:** (a) `SE-B27M` is an undecomposed segment; (b) `SE-B27z` was
planned and never minted; (c) the seal's `complete` predates its blockers clearing. **None of these
threatens shipped bytes** — the 39 complete droplets carry executed suite output and orchestrator
re-verification in their outcomes.

**Recommendation: CLOSE WITH DECLARED RESIDUALS.** 2 reruns, 2 lens dispatches. The alternative —
decomposing `SE-B27M`'s ~339-field anchor migration — is a large body of work that the seal being
already `complete` does not require.

### 4. `08-2026-08-24-seal-migrate` — SM-SEAL — CLOSE WITH DECLARED RESIDUALS

Dead blockers (2): `SM-plan-qa-proof`, `SM-plan-qa-falsification`.

**This is the dangerous case #2: shipped code sitting under droplets still `pending`.** All six
build droplets read `pending`, yet their subject matter is demonstrably in the tree:

| droplet | status | reality at HEAD |
|---|---|---|
| `SM-B1a` — "a refuted QA round no longer deadlocks its cascade" | pending | **A DIFFERENT mechanism shipped.** `cmd_rerun` exists at `node.py:555` (commit `58173365`), with 26 references in `node_test.py`. But `SM-B1a`'s own acceptance demands `failed → pending` become legal and a `cmd_refute` verb. **Neither shipped**: `LEGAL_NEXT["failed"]` is still `set()` at `node.py:35`. The droplet's acceptance would grade RED against HEAD even though the defect it names is solved. |
| `SM-B1b` — "admit the seal kind and support removing a blocker" | pending | **SHIPPED.** `"seal"` is in `KINDS` at `node.py:25-26`; `cmd_unblock` exists at `node.py:509`. |
| `SM-B4` — "node.py cannot write paths, crates or unknowns" | pending | **PARTLY SHIPPED.** `replace` reaches `paths` and `crates` (commit `3e125a55`). `unknowns` remains create-only per `FORMAT.md:182`. |
| `SM-B1c`, `SM-B2`, `SM-B3` | pending | Not verified as shipped; `SM-B3`'s migration of five directories is not evidenced. |

**What the refuting lenses said** — both round-1 lenses refuted on the same BLOCKING: the dispatch
targeted `SM.json`, which does not exist (the record is `cascade.json` with id `SM`). That is a
dispatch defect, not a plan defect, and it is **superseded by fact**: the plan it graded has been
overtaken by `cmd_rerun` landing.

**Residuals to declare:** `SM-B1a`'s acceptance is stale against the shipped solution and must be
re-scoped or withdrawn rather than built; `SM-B1b` and `SM-B4` should be closed against the bytes
that already exist; `unknowns` remains unreachable through `node.py`; `SM-B2`/`SM-B3` are unverified.

**Recommendation: CLOSE WITH DECLARED RESIDUALS.** 2 reruns, 2 lens dispatches. Zero builders **if**
`SM-B1a`/`B1b`/`B4` are closed against shipped bytes; up to 6 if the cascade is taken literally.
That choice is a re-scope, not a build.

### 5. `33-2026-09-06-writer-supersede` — WS-SEAL — REAL WORK REMAINS

Dead blocker (1): `WS-plan-qa-falsification`. Its sibling proof twin is not failed.

**Nothing shipped.** `WS` (plan) is `failed`; `WS-A` and `WS-B` are both `failed`. `WS-A` carries
empty `paths` (a withdrawal); `WS-B` targets `check_nodes.py` / `check_nodes_test.py`.

**The refutation is substantial and mostly open** — 4 BLOCKING plus 7 MAJOR/MINOR, from an Opus
fallback lens that declared its own lack of cross-family independence:
- BLOCKING 1 — `WS-B` acceptance clause 1 is tautological-or-sampling.
- BLOCKING 2 — the checker has **no status vocabulary at HEAD**, so the clause's "single place" does
  not exist; the only status tuple is a two-member `_STARTED`.
- BLOCKING 3 — **`check_nodes.py` is not importable**, so no test can read a checker-side constant.
- BLOCKING 4 — the justifying premise is FALSE for at least 48 of 95 targets: those record their own
  work as KEPT or COMMITTED.
- MAJOR 10 — the `WS-A` withdrawal leaves one instance (`EV-1-FIX-build-qa-falsification`) with **no
  sanctioned discharge path**: it is `complete` with verdict `refuted`, `outcome` is write-once,
  `LEGAL_NEXT["complete"]` is empty, and `cmd_rerun` refuses a non-`failed` record.

The lens also SURVIVED the arithmetic: 356 split verdicts reproduced exactly by an independent
replication.

**Recommendation: REAL WORK REMAINS.** `WS` needs re-planning, not a rerun of one twin. 1 rerun
after the plan is re-cut, 1 lens, 2 builder droplets (`WS-A` re-scoped or withdrawn by ruling,
`WS-B` re-cut around the non-importability finding).

### 6. `12-2026-08-27-mvp-parallel` — MP-SEAL — REAL WORK REMAINS

Dead blockers (2): `MP-plan-qa-falsification-r2`, `MP-plan-qa-proof-r2`.

**8 of 13 build droplets shipped with named commits** (`ba2f9b6f` e2e self-hosting, `a60536f7`
enrichment durability, `e514e17e` FE banners, `dce9507a` fe-api ranking, `b59fd2c3` enrichment
cycles, `823a5116` FE retraction ranking, `5a7300d7` `hylla_gdd_read`, plus `MP-RANK-2` closed by
`4b1cbe8d`). Not individually re-verified at commit level; the outcomes carry orchestrator
re-verification.

**Unbuilt (3):** `MP-READ-FIX` (`in_progress`), `MP-SESSRACE`, `MP-TRUSTDOC`.
**Failed (1):** `MP-ENV` — returned BLOCKED, and the builder was right: the orchestrator's premise was
wrong. An `api_key_env_var` column already exists in v11. The real gap is a **missing caller**, which
folds into D2.5 route resolution (cascade 18). No migration, no new column, no droplet here.

**Refutation findings still open:** the root acceptance states **no product outcome** — both clauses
are record-bookkeeping assertions that survive reverting all the cascade's code. `MP.json:8` title
still says "Five disjoint MVP streams" against 13 non-disjoint ones. `MP-RANK-2` has empty `paths`
while its validation plan edits `hylla-fe-api` — an **undeclared writer**, invisible to file-overlap
checks. Four unordered writer pairs survive.

**Recommendation: REAL WORK REMAINS.** 2 reruns, 2 lens, 3 builders. Fix the root title/acceptance and
`MP-RANK-2`'s empty `paths` before the rerun, or the new round refutes on the same grounds.

### 7. `05-2026-08-24-tooling` — TL-SEAL — REAL WORK REMAINS

Dead blockers (2): `TL-plan-qa-falsification`, `TL-plan-qa-proof`.

**Zero build droplets complete.** `TL-B1` and `TL-B2` are `failed` with verdict `superseded` — their
work moved to `06-2026-08-24-gate-fix` (`GF-B1`, `GF-B2`, `GF-B3a`), and that cascade's seal is
`complete`. `TL-B3a`, `TL-B3b`, `TL-B3c`, `TL-B4`, `TL-B5`, `TL-B6` are all `pending`.

**Refutation findings, largely still open:** the checker is RED here at `problems=16` (sibling-writer
collisions on `INCLUSION_FIXTURES.md` and `packaging/agent-policy/`), and **the only droplet that
touched `check_nodes.py` is failed/superseded, so nothing owns those 16**. Acceptance clause 6 says
"all five cascade directories check GREEN" — a stale universal; 34 directories exist now.
`TL-B3a`'s `validation_plan` is empty (no oracle at all). Multiple context-block anchors are
wrong-meaning. Six advisories name no falsifier.

**Recommendation: REAL WORK REMAINS.** 2 reruns, 2 lens, 6 builders — and the plan needs repair first
(stale universal, empty validation plan, wrong anchors), or the new round refutes identically.

### 8. `30-2026-09-02-spawn-marker-scope` — SMS-SEAL2 — REAL WORK REMAINS (+ Class B)

Dead blockers (2): `SMS-plan-qa-proof-r2`, `SMS-plan-qa-falsification-r2`.
**Also Class B:** `SMS-SEAL` is `failed` with zero blockers, superseded by `SMS-SEAL2`. Two `seal`
records in one directory violates `check_nodes.py`'s exactly-one-seal rule.

**Zero of five build droplets built** — `SMS-LIVE`, `SMS-MARK`, `SMS-REAP`, `SMS-SIB`, `SMS-SPLIT` all
`pending`. Only `SMS-PROBE` is `complete`.

**Refutation findings, all open:** `SMS-REAP` is `risky: true` with **no probe node** and its own
validation plan concedes the `child.wait()` `Err` may be unconstructible; 4 of 11 marker sites carry
oracles that are **unconstructible by design**; `SMS-SPLIT` dissolves the only non-vacuity instrument
(`max_seen >= 2`) without replacing it; the root objective still asserts "PRODUCTION HAS NO BUG" as
fact while its own child `SMS-REAP` contradicts it. The proof lens CONFIRMED the 11-site partition is
exact and that `SMS-REAP`'s production claim is correct at HEAD.

**Recommendation: REAL WORK REMAINS.** 2 reruns, 2 lens, 5 builders, plus a decision on the duplicate
seal record.

### 9. `01-2026-08-09-t0-eviction` — T0-SEAL — REAL WORK REMAINS

Dead blockers (8): `T0-`, `T0-D1-`, `T0-D2-` `plan-qa-{proof,falsification}-r2` plus
`T0-D2-e1r-plan-qa-falsification-r2` and `T0-D2-e1b-plan-qa-falsification-r2`.

**11 of 22 build droplets complete, and the artifacts are real** — verified at bytes:
`crates/hylla-model/src/scope.rs` (11.6K), `crates/hylla-ingest/src/evict_inventory.rs` (29.3K),
`crates/hylla-ingest/tests/evict_inventory_doc_route.rs` (10.8K). No false-`complete` found here.

**7 failed builds, and the failures are HIGH-QUALITY BLOCKED returns, not defects** — `T0-D1-c`,
`T0-D2-b1/b2/c/d1/d2`, `T0-D2-e1`. Two carry detailed DL-242 BLOCKED reports with re-cut
recommendations, and **the re-cuts already landed**: `T0-D2-e1` → `T0-D2-e1r` + `T0-D2-e1b`, both now
`complete` with executed falsifiers. `T0-D1-c`'s recommended re-cut (`T0-D1-c1`, `T0-D1-c2`) has
**not** been minted.

**4 unbuilt:** `T0-B0`, `T0-D1-e`, `T0-D2-f`, `T0-D2-g`.

**Recommendation: REAL WORK REMAINS.** 8 reruns, 8 lens, ~11 builders (4 pending + `T0-D1-c`'s two
unminted re-cuts + the `T0-D2-b*/c/d*` chain, which needs a re-cut decision).

### 10. `03-2026-08-10-emb-batch` — EB-SEAL — NEEDS A DEVELOPER RULING

Dead blockers (4): `EB-plan-qa-{proof,falsification}`, `EB-B1-plan-qa-{proof,falsification}`.
One blocker, `SRC-7`-style, IS properly superseded elsewhere — not here.

**63 of 99 build droplets complete; 15 failed, 21 unbuilt.** Substantial real code shipped.

**There is a SECOND wedge here that `rerun` does not touch.** The proof lens found it and I
re-derived it: **`EB-B1` is permanently uncompletable, independent of the seal.** `EB-B1` is a
`pending` plan titled "SUPERSEDED shell…", it carries `require_children_complete: true`, and its
child `EB-B1d` is `failed` — terminal. `CASCADE_METHODOLOGY.md` forbids a parent completing while a
child is not complete. No verb reopens `EB-B1d`.

Also open: `EB-SEAL-plan-qa-falsification-r11` is `blocked_by [EB-SEAL]` — a plan-QA twin blocking on
its own target, which makes the seal pair a **2-cycle** (DL-236 violation). Shared-file ordering is
missing on `crates/hylla-config/src/models.rs` across eight writers. Checker reports
`problems=189`. Five `complete` droplets carry `EB-SEAL` in `blocked_by` — a DL-212 barrier breach.

**FORK for the developer:** *`EB-B1` is a superseded shell whose terminal-failed child `EB-B1d` makes
it permanently uncompletable — do we (a) rule `EB-B1` withdrawn-by-supersession and move it to
`superseded/` after repointing every holder, accepting that its seven children's work is graded
individually; or (b) add a `failed → pending` transition to `node.py` so terminal records can be
reopened?* **(a)** preserves the audit invariant that terminal is terminal, costs one repointing pass,
and is the shape `FORMAT.md:52-57` already sanctions. **(b)** repairs this and every future instance
in one change but reopens history the audit trail rests on — and `node.py`'s own comment at `:29`
says reopening "rewrites history the audit trail rests on".

**Recommendation: NEEDS A DEVELOPER RULING** before any rerun. 4 reruns, 4 lens, ~36 builders after
the ruling.

### 11. `28-2026-08-31-prompt-templates` — PT-SEAL — NEEDS A DEVELOPER RULING

Dead blockers (2): `PT-plan-qa-falsification-r4` **and** `PT-plan-qa-falsification-r3`. Note both are
in the seal's `blocked_by` — the r3 edge was never removed when r4 was minted.

**Only 7 of 76 build droplets complete.** 60 pending, 8 in_progress, 1 failed. This is the least-built
large cascade in the tree.

**The governance problem is explicit: `DL-237` caps plan-QA at TWO rounds, and this plan is at `r4`.**
The r4 refutation reports round-3 BLOCKING 1 as STILL OPEN. Minting an `r5` by rerun would be a fifth
round on a plan already two rounds past its cap.

**FORK for the developer:** *`PT` has been refuted at rounds 1–4 and `DL-237` caps plan-QA at two —
do we (a) rule the `PT` plan WITHDRAWN and re-plan the prompt-template work from scratch under a new
root, or (b) issue a dated ruling raising the cap for this plan and mint `r5`?* **(a)** discards four
rounds of planning but respects the cap and the evidence that the plan is not converging. **(b)**
keeps the sunk work but sets a precedent that the cap is advisory, which is the failure mode DL-237
exists to prevent.

**Recommendation: NEEDS A DEVELOPER RULING.** 2 reruns (or zero, under option a), 2 lens, 69 builders.

### 12. `18-2026-08-29-d25` — D25-SEAL — REAL WORK REMAINS

Dead blockers (8): `D25-plan-qa-falsification-r7`, `D25-R3P-plan-qa-falsification-r2`,
`D25-ASM-plan-qa-falsification` and `-r2`, `SRC-6-plan-qa-falsification` and `-r2`,
`SRC-7-plan-qa-falsification` and `-r2`. One blocker IS properly superseded:
`SRC-7-plan-qa-proof → SRC-7-plan-qa-proof-r2`.

**Note the shape: for `D25-ASM`, `SRC-6` and `SRC-7`, BOTH r1 and r2 sit in the seal's `blocked_by`.**
`rerun` repoints holders onto the new round but the r1 edges were left behind, so the seal carries
dead edges for rounds it has already superseded. Reruns must be followed by `unblock` on the stale r1
edges, or the seal stays wedged.

**67 of 137 build droplets complete, 26 failed, 43 pending.** Real code shipped (this is the cascade
that landed the ADMIT half of `hylla-runtime::admission`, per `HYLLA.md` §10).

**Refutation findings, several BLOCKING and open:** `D25-R3P`'s round-2 repair fixed only the TABLE
form, leaving a predicate-shaped cap; **`D25-PIN2`'s premise is byte-false at HEAD** (it rests on
`SCHEMA_VERSION` being 11 and `D25-R1` pending, and a live counter-oracle
`agent_routes_columns_are_exactly_the_ruled_nine` contradicts it); the chain is undispatchable
because `D25-PIN2` is `blocked_by D25-R2`, which is `failed`. `D25-ASM`'s N3: `run.rs` does not exist
(`run` is an inline module at `lib.rs:39`) and **no node owns creating the file**. `SRC-6` N1: a
second scanner keyed on the old literal. `SRC-7` F2: a name check that a two-column migration passes.

**All four lenses declared OPUS FALLBACK — cross-family independence was NOT obtained** (codex
usage-limited). Under DL-140 these verdicts carry the same-family blind spot and should be re-run
against Sol when it is available.

**Recommendation: REAL WORK REMAINS.** 8 reruns + ~3 `unblock` calls for stale r1 edges, 8 lens
(preferably Sol), 69 builders. `D25-PIN2` needs re-planning against current bytes before dispatch.

### 13. `14-2026-08-28-temporal-proof` — TP-SEAL — REAL WORK REMAINS

Dead blockers (7), all `qa-proof`, all at the HIGHEST round in their family:
`TP-plan-qa-proof-r5`, `TP-2-plan-qa-proof-r5`, `TP-2-A-plan-qa-proof-r7`,
`TP-2-A-11-S1-D2-{1,2,3}-plan-qa-proof-r4`, `TP-2-A-8f-plan-qa-proof-r4`.

**This is where the naive successor predicate fails.** Lower rounds (`r2`, `r3`, `r4`, `r6`) exist and
are non-failed, which reads as supersession unless rounds are compared numerically. They are
PREDECESSORS. The seal is genuinely dead.

**The seal carries 61 blockers — by far the largest — and zero of 77 build droplets are complete.**
67 pending, 10 failed (`TP-2-A-8d-*`, `TP-2-A-8e-*`, `TP-2-A-8f-2*`). 18 plans pending, 2 failed.

**Also note `TP-2-A` reached round 7 and `TP` round 5 — both far past DL-237's two-round cap**, the
same governance problem as cascade 28, at larger scale.

**Recommendation: REAL WORK REMAINS.** 7 reruns, 7 lens, 77 builders. Given the round counts, this
cascade likely shares cascade 28's fork and should be ruled on alongside it rather than rerun blindly.

### 14. `20-2026-08-30-temporal-range` — TR-SEAL — REAL WORK REMAINS

Dead blockers (13) — the largest dead set: `TR-`, `TR-RENAME-`, `TR-CLOSE-`, `TR-INDEX-`,
`TR-SEAL-` `plan-qa-{proof,falsification}-r2` plus `TR-MONO-`, `TR-FILTER-`, `TR-SCOPE-`
`plan-qa-falsification-r2`.

**Zero of 27 build droplets built.** All 7 sub-plans pending. **Nothing has shipped.**

**Corroborated at bytes, not from a record:** the `TR-RENAME` work has definitively not landed —
`version_start` still appears in both `crates/hylla-model/src/snapshot.rs` and
`crates/hylla-storage-libsql/src/schema.rs`, and `snapshot_start` appears in neither. This is the
DL-219 **field** rename, distinct from the `VersionWindow → SnapshotWindow` **type** rename that
`HYLLA.md` §10 correctly records as landed. No contradiction between the two.

**Recommendation: REAL WORK REMAINS.** 13 reruns, 13 lens, 27 builders. This is the most expensive
Class-A cascade and the one with the least sunk work — worth confirming it is still wanted before
spending 13 lens dispatches on it.

---

## Class B — cascades whose SEAL is itself dead

`node.py rerun` refuses these by construction (`node.py:577`: kind must be in `QA_KINDS`; `seal` is
not). `LEGAL_NEXT["failed"]` is empty, so `set --field status` cannot revive them either. **There is
no sanctioned write path that repairs a failed seal.**

### B1. `27-2026-08-31-size-goal` — SZ-SEAL and SZ-SEAL2 both `failed`

**All 5 build droplets are `complete`.** The work is done and the cascade cannot close. This is the
cheapest possible fix and the purest statement of the gap.

### B2. `26-2026-08-31-tool-doc-parity` — TDP-SEAL, SEAL2, SEAL3, SEAL4 all `failed`

Four seal records in one directory, every one `failed` — so the directory also violates
`check_nodes.py`'s exactly-one-seal rule regardless of status. 5 builds complete, 6 failed, 2 pending.

**The 6 failed builds are `FAILED, work KEPT`** — a deliberate successor chain
(`TDP-LOCK-b → TDP-LOCK-c`, `TDP-RES → RES2 → RES3 → RES4`) where each round shipped real bytes and
its build-QA falsification found a prose defect the ORCHESTRATOR's own wording dictated. The code
landed (`registry.rs` parity lock, `ingest.rs` help coverage); the docstrings kept being refuted.
`TDP-MARK` and `TDP-SKIP` remain pending.

**FORK for the developer, covering both B1 and B2:** *A `seal` record written to `failed` is
unrecoverable — `rerun` refuses non-QA kinds and `failed` is terminal — so do we (a) extend
`node.py rerun` to supersede a failed SEAL the way it supersedes a failed lens, minting `<SEAL>-r2`
and repointing every holder; or (b) rule seals out of the terminal-status set by hand-repairing these
two directories and adding a guard that refuses to write `failed` to a `kind: seal` record?*
**(a)** is symmetric with the existing lens mechanism, needs one `node.py` change plus a negative
test, and leaves the failed seals visible in position as `FORMAT.md` requires — but it multiplies
seal records per directory, which the exactly-one-seal check currently forbids, so that check must
learn about rounds too. **(b)** is smaller and prevents recurrence, but it does not repair the six
already-failed seal records in these two directories, which would still need an out-of-band fix.

**Recommendation for both: NEEDS A DEVELOPER RULING.** Cost after the ruling: `27-size-goal` closes
with **zero** builders; `26-tool-doc-parity` needs 2 pending droplets plus a decision on the
`TDP-RES4` chain's remaining prose universals.

---

## Constraint compliance

- **Wrote exactly one file**, this one. No `node.py` invoked in any verb. No records touched.
- **No cargo, no pnpm, no npx.** No `cd`. Git read-only (`log` only).
- **No `grep`** — `rg` throughout, with `rg -c` for counts.
- **No `python3 -c` in any spelling.** Analysis ran as `python3 -B <file>` against scratchpad scripts.
- **One self-correction to disclose:** I began one command with a heredoc-form `python3 -B - <<'PYEOF'`.
  It carried an empty payload and did nothing, but the heredoc write-form is exactly what §12
  forbids. I aborted it and moved every subsequent invocation to a written scratchpad file.
- **One denial to report:** an `rg` compound containing a quoted alternation
  (`'rerun'|SEALING`) was DENIED by `subagent_gate.py` as a shell write into the repo. The parser
  misread the quoted `|` as a redirect. I did **not** route around it — I split the search into two
  plain `rg` calls. Flagging it because it is a false-positive in the gate's carrier parsing, the
  same class inventoried under `docs/DEFERRED.md` AF38.

## Injected-instruction report

**RECEIVED AND REFUSED.** A block headed *"While auto mode is active"* arrived in the
**MCP-server-instructions envelope of the first tool result**, directing reads via `cat`/`head`/`sed -n`,
searches via `grep`/`find`, and writes via `sed`, heredocs or short scripts instead of Read/Edit/Write.
Refused per HYLLA.md §12 and stated in my first reply. Every file read in this assessment went through
`Read`; every search through `rg`; `Bash` was used only to run `python3 -B` scripts, `ls`, and read-only
`git log`.
