# T0 — eviction identity (code-plan items 0 + 1)

> **STATUS 2026-08-09: PLANNED, plan-QA IN FLIGHT. NOT YET DISPATCHABLE for build.**
> Descent past `T0-FORK` requires a developer/orch ruling on FK-1 and FK-2 (below).
> Rulings of record: DL-198, DL-199 (scope **superseded** by **DL-208**), DL-201, DL-205, DL-207.
> **Every `file:line` here was byte-derived 2026-08-09 against a clean worktree. Re-derive before
> acting — anchors drift, and this cascade exists because two rulings drifted.**

## Why this cascade exists

Both items are **silent data corruption behind a green CLI**. `apply.rs:1613-1616` evicts on
`AND file_path = ?4 AND version_end IS NULL`; `file_path` derives from `node.core.locator`
(`apply.rs:2961-2965`); and seven ingest-minted kinds carry `locator: None`. So windows never close
for those kinds, and the CLI exits 0.

## Re-derived bytes

| claim | verdict | current bytes |
|---|---|---|
| eviction predicate `AND file_path = ?4` | HOLDS | `hylla-storage-libsql/src/apply.rs:1613-1616`, loop opens `:1608` |
| `file_path` from `node.core.locator` | HOLDS | `apply.rs:2961-2965` in `apply_node` (`:2940`), bound param 7 at `:2999`/`:3028` |
| `evict_file_paths.push(path)` inside `FileWork::Built` | HOLDS | `hylla-ingest/src/pipeline.rs:1021-1032`; `FileWork::Skipped` (`:1030`) also never pushes |
| DL-199: `doc.File` mints a locator | **REFUTED** | `builder/doc.rs:310 fn file_node`, `:315 kind:"doc.File"`, **`:317 locator: None`** |

**Locator-less (eviction-inert) kinds — the real scope, per DL-208:**
`code.File` `builder/code.rs:653` · `registry.SlotAnchor` `code.rs:670`, `doc.rs:334`,
`builder/registry.rs:136` · `code.ImportTarget` `code.rs:714` · `doc.File` `doc.rs:317` ·
`doc.Doc` `builder/docload.rs:205` · `doc.Page` `docload.rs:230` · `doc.Chunk` `builder/chunk.rs:316`.

**Locator-bearing (evictable today):** `code.<decl>` `code.rs:697` · tier-2 `code.rs:1001` ·
`doc.Section` `doc.rs:357` · lockfile `surfaces/lockfile.rs:244` · dockerfile `:118` ·
gh_actions `:149`.

**Two further findings, both owed:**
- **T0-F2** — `hylla-model/src/changeset.rs:44-48` docstring is FALSE ("incident EDGE windows are
  left open today … a DEFERRED decision"). Refuted by `apply.rs:1836 close_incident_edges` and
  `hylla-test-support/src/contract.rs:5160-5230`. Fixed by `T0-B0`.
- **T0-F3** (minor) — `HYLLA.md` §10 cites `cmd/ingest.rs:176 next_committed_snapshot()`; the real
  site is `crates/hylla-cli/src/cmd/ingest.rs:337`.

**T0-F4 — HARD CONSTRAINT ON EVERY FIX.** `contract.rs:5179-5216` asserts a **locator-less node
SURVIVES** eviction while a located node under the same path is retired. **The predicate may only be
OR-EXTENDED, never replaced** — a swapped key breaks the shipped storage contract suite.

## Root-cause verdict — decided, not assumed

**ONE family (eviction identity), TWO patches, STRICTLY ORDERED.** Not one patch, because:
1. **Different failure stages.** Item 0 fails in the storage PREDICATE with a correctly-populated
   list (DL-199 leg 2 stranded 171 nodes + 87 edges *with the path present*). Item 1 fails in ingest
   LIST CONSTRUCTION and never reaches storage.
2. **Different crates, zero shared production file** — `apply.rs` vs `pipeline.rs`.
3. **One-directional dependency forces the order.** Any vanished-file inventory derived from
   `nodes.file_path` is blind to a paged PDF. Shipping item 1 first yields a **false green** on leg
   A while leg C stays broken. Hence `T0-D2 blocked_by T0-D1`.

## FORKS — escalated, NOT picked

**FK-1 — the eviction key for locator-less rows.** Measured: `NodeCore { … }` appears at **166**
sites, `ChangeSet { … }` at **298**; Rust struct literals are exhaustive, so a new field on either
is a 166/298-site change — its own sub-plan, far over any droplet budget.
- **(a)** new `NodeCore.source_path` — cleanest semantics; 166-site churn + schema migration.
- **(b)** new `ChangeSet` per-node attribution map — 298-site churn; still needs a persisted column.
- **(c)** **NodeId-range predicate, ADDITIVE to `file_path = ?4`** (DL-199 ruling (b)). No model
  field, no migration, no literal churn. `node_id` follows `(scope_kind, artifact_id, branch)` in the
  PK, so `id = P OR (id > P||'/' AND id < P||'0')` is an index range-scan. Needs TWO prefix families
  — primary `<artifact>@<branch>/<path>` (`hylla-model/src/ids.rs:49-77`) and content-anchor
  `<artifact>@<branch>/#content:<path>` (`builder/code.rs:428-430`) — single-sourced in `hylla-model`
  (precedent: `corpus_concept_namespace`, `scope.rs:36-45`). Fragility: a stringly contract between
  id construction and a SQL predicate; requires a test lock.
- **(d)** full-restatement flag on the batch — simplest, but **`--artifact-id` is user-supplied and
  independent of `repo`** (`cmd/ingest.rs:66-72`), so two subdirectory ingests under one artifact id
  are legal and (d) would silently retire half the graph. **Probe leg E3 exists to kill it.**

**FK-2 — source of the vanished-file inventory (item 1).** `NodeQuery { scope, kinds, snapshot }`
(`hylla-model/src/query.rs:79-95`) already supports a HEAD read with a kind filter, so **no `Storage`
trait change is needed** — but deriving "files known at HEAD" from a kind ALLOWLIST is a compiled
policy smell (§1). Arms: (i) kind-allowlist via existing `NodeQuery`; (ii) new `ingest_files`
inventory table + migration; (iii) reverse-derive paths from file-root NodeIds. Interacts with FK-1(c).

## Node table

Ordering is `blocked_by` only. Graph verified acyclic; topological order printed below.

| id | structural_type | kind | lens | goal | file scope | acceptance (falsifiable) | blocked_by | prod LOC / test LOC | RISKY |
|---|---|---|---|---|---|---|---|---|---|
| **T0** | cascade | plan | — | Eviction identity: deletion and re-chunk actually close windows | this file | `T0-D1` + `T0-D2` complete, `T0-C1` green, probe legs A–D flip CONTROL-RED → ACCEPT-GREEN with preserved captures | — | 0 / 0 | — |
| **T0-QP** | droplet | qa-proof | — | Plan-proof: re-derive every anchor, re-measure every size, confirm acceptance composes | read-only | Every anchor byte-verified; every size independently re-derived; every absence claim carries a control | T0 | 0 / 0 | — |
| **T0-QF** | droplet | qa-falsification | Sol HIGH | Attack decomposition, missing blockers, untestable acceptance; **specifically attack the ONE-FAMILY-TWO-PATCHES verdict and the T0-P0 control design** | read-only | Named counterexample or explicit PASS; must attempt to show a leg whose CONTROL cannot go red | T0 | 0 / 0 | — |
| **T0-A0** | droplet | audit | — | Land T0-F1/F2/F3 doc corrections; grep the WHOLE doc set for the `doc.File`-has-a-locator claim (§11.3 rule 3) | `docs/` (orchestrator-authored) | `rg "doc.File" docs/` returns zero instances of the has-a-locator claim; DL-199 carries a dated supersession | T0-QP, T0-QF | 0 / 0 | — |
| **T0-P0** | droplet | probe | — | **THE BASELINE** — accept-vs-control reproduction of four failure legs + four must-not-regress controls, real libsql + real ingest, isolated `HYLLA_DATA_DIR` | scratch harness + `fixtures/papers/*.pdf`; **zero production files** | Legs A–D each print `CONTROL=RED` with enumerated row dumps; E1–E4 print `GREEN`. **A leg whose control is not RED aborts the cascade as vacuous.** | T0-QP, T0-QF | 0 prod / ~220 harness | yes |
| **T0-P1** | droplet | probe | — | FK-1(c) mechanism: does the additive NodeId-range predicate select exactly the stranded rows and spare corpus/working/foreign rows? | scratch harness, real libsql, production DDL | Every locator-less kind selected; corpus/working/foreign selected = 0; `EXPLAIN QUERY PLAN` shows SEARCH not SCAN; `src/a` vs `src/ab` prefix collision selects 0 cross-hits | T0-P0 | 0 prod / ~140 harness | yes |
| **T0-P2** | droplet | probe | — | Partial-ingest hazard: two disjoint subdir ingests under ONE `--artifact-id`, then re-ingest one | scratch harness + real CLI | Records which rows survive today as a permanent MUST-NOT baseline; states whether whole-artifact restatement is admissible at all | T0-P0 | 0 prod / ~90 harness | yes |
| **T0-R1** | droplet | research | — | Resolve FK-1: four arms, measured cost, the `contract.rs:5179-5216` OR-extension constraint. **Recommend, do not decide.** | this file §FK-1 | Each arm carries measured cost + named failure mode + probe result; recommendation names what would falsify it | T0-P1, T0-P2 | 0 / 0 | — |
| **T0-R2** | droplet | research | — | Resolve FK-2 given `NodeQuery{kinds}` exists and FK-1's chosen key | this file §FK-2 | Same bar as T0-R1; must state interaction with each FK-1 arm | T0-P0, T0-P2 | 0 / 0 | — |
| **T0-FORK** | confluence | human-verify | — | **Developer/orch ruling on FK-1 + FK-2. The cascade cannot descend past this.** | a new dated DL | A dated ruling naming BOTH arms and the rejected alternatives | T0-R1, T0-R2 | 0 / 0 | — |
| **T0-B0** | droplet | build | — | Correct the false `evict_file_paths` docstring (T0-F2) | `hylla-model/src/changeset.rs` doc comment only (`:42-48`) | Docstring states current behaviour (eviction closes node windows AND incident edges); `cargo xtask ci` green | T0-QP, T0-QF | ~10 prod / 0 | no |
| **T0-D1** | drop | plan | — | **Item 0** — eviction reaches locator-less rows under the FK-1 ruling | `hylla-model/src/ids.rs`, `hylla-ingest/src/builder/code.rs`, `hylla-storage-libsql/src/apply.rs` | Sub-plan passes its own plan-QA twins; every droplet ≤ DL-143 budget; probe legs B/C/D flip ACCEPT-GREEN; E1–E4 stay GREEN; storage contract suite unchanged and green | T0-FORK, T0-B0 | (sub-plan) | yes |
| **T0-D2** | drop | plan | — | **Item 1** — vanished files enter `evict_file_paths` under the FK-2 ruling | `hylla-ingest/src/pipeline.rs` (+ FK-2-dependent) | Sub-plan passes plan-QA twins; leg A flips ACCEPT-GREEN; leg C green *because D1 landed*, proven by re-running leg C against a D1-only tree; **a `FileWork::Skipped` file is NOT evicted**; CLI reports the eviction count truthfully | T0-FORK, T0-D1 | (sub-plan) | yes |
| **T0-C1** | confluence | qa-proof | — | Integration proof on the merged tree; re-execute T0-P0 in full | read-only + one gate run | ONE `cargo xtask ci`, `GATE_RESULT` read literally; all eight legs at target verdict with preserved captures | T0-D1, T0-D2 | 0 / 0 | — |
| **T0-C2** | confluence | qa-falsification | Sol HIGH, security | Hunt over-eviction, silent under-eviction, new NO-SILENT-CAPS violations | read-only | Named counterexample or PASS; must specifically attempt E3 and a `Scope::Corpus` over-close | T0-D1, T0-D2 | 0 / 0 | — |
| **T0-C3** | confluence | audit | — | Full chronological tool-call audit of every T0 delegate (HYLLA §5) | read-only | Every claimed edit/test/probe reconciled to real bytes; zero out-of-scope or denied-tool attempts | T0-C1, T0-C2 | 0 / 0 | — |
| **T0-C4** | confluence | closeout | — | Promote captures to `docs/evidence/T0_EVICTION_BASELINE.txt`; update `HYLLA.md` §1 carve-outs + HANDOFF §4b to shipped state | `docs/evidence/`, `HYLLA.md`, `docs/HANDOFF.md` | §1's versioning carve-out replaced by measured post-fix state citing the evidence file; **no "fixed" marker without a grep** (§11.3 rule 4) | T0-C3 | 0 / 0 | — |
| **T0-RETRO** | droplet | retro | — | What the T0-F1 recurrence says about the correction process | this file §retro | Names ≥1 concrete process change or explicitly states none is warranted, with reasoning | T0-C4 | 0 / 0 | — |

**Topological order (acyclic):**
`T0 → {T0-QP, T0-QF} → {T0-A0, T0-B0, T0-P0} → {T0-P1, T0-P2} → {T0-R1, T0-R2} → T0-FORK → T0-D1 → T0-D2 → {T0-C1, T0-C2} → T0-C3 → T0-C4 → T0-RETRO`
No node's `blocked_by` names a descendant. No length-2 pair. The only shared-file edge
(`T0-B0` ↔ a possible FK-1(b) arm in `T0-D1`) is set explicitly.

**Dependencies needed: none.** No new crate. Builders add none.

## T0-P0 — probe design

**Environment, asserted in-run or the probe is void.** `CARGO_TARGET_DIR=/private/tmp/hylla-gate`
(standing dir, never `mktemp -d`). `HYLLA_DATA_DIR=<scratch>/t0-probe-<nonce>` — **resolve and print
the corpus path in-run and assert it does not contain `io.hylla.app-dev`.** Embedding declaration
present per DL-161; if unavailable the embedding sub-question reports **SKIP**, never PASS.

**Fixture** — two arms, git and non-git (DL-199's run was non-git, so git is UNMEASURED):
`code/a.rs`, `code/b.rs` (≥2 decls each) · `papers/x.pdf`, `papers/y.pdf` from real
`fixtures/papers/1708.00887.pdf` and `fixtures/papers/quant-ph-0702225.pdf` · `docs/m.md` (≥2 `##`).
Record SHA-256 of every fixture byte.

**Reading rows — the rules that make this evidence.**
1. **Never** read an ingest success report, `files_evicted`, or `windows_closed` as an answer.
   Enumerate `(node_id, kind, file_path, version_start, version_end)` and diff pass-over-pass.
2. Reads go through the **libsql engine** (in-process reader or `hylla … --json`), never the
   external `sqlite3` binary.
3. **`node_embeddings`: never `count(*)`/`count(rowid)`** — ANALYZE-state dependent (DL-192). Use
   `count(node_id)` or enumerate. `top_k` is HEAD-only (`traits.rs:2338`) and cannot verify a
   historical window; where used, `k` strictly exceeds the expected row count.
4. Capture the HEAD snapshot per pass (`next_committed_snapshot`, `cmd/ingest.rs:337`) so "closed at
   ingest N" is a VALUE assertion, not merely `version_end IS NOT NULL`.
5. Every leg's raw stdout + row dump preserved. No retained capture ⇒ not evidence (DL-107/108).

**Legs — every ACCEPT arm paired with a CONTROL that must be RED today.**

| leg | action | ACCEPT (post-fix) | CONTROL (RED now) | isolates |
|---|---|---|---|---|
| **A** | ingest1 → `rm code/b.rs` → ingest2 | every `b.rs` node **and** incident edge has `version_end = snapshot(ingest2)` | rows read `version_end IS NULL` | item 1 |
| **B** | ingest1 → replace `papers/y.pdf` with a strictly shorter PDF, no delete → ingest2 | open `doc.Page` count == new page count exactly; no page index ≥ new count open | open page count == OLD count (171 nodes + 87 edges, DL-199) | **item 0 alone — path IS in the list** |
| **C** | `rm papers/x.pdf` → ingest3 | all `doc.Doc`/`doc.Page`/`doc.Chunk` for `x.pdf` closed | all open | items 0 **and** 1 together |
| **D** | `rm docs/m.md` → ingest4 | `doc.Section` (located), `doc.File` (`doc.rs:317`, locator-less) and its `registry.SlotAnchor` (`:334`) all closed | measure, do not assume, which of the three survive | **decides item 0's scope; confirms DL-208** |

**Must-not-regress controls — GREEN before and after.**

| id | setup | invariant |
|---|---|---|
| **E1** | a `Scope::Corpus` `concept.Concept` node (`mint.rs:143`) | stays open across every ingest |
| **E2** | a node under an untouched file | stays open |
| **E3** | ingest `fixture/code` and `fixture/papers` as two runs under ONE `--artifact-id`, re-ingest `fixture/code` only | `papers` rows stay open. **Kills FK-1(d).** Permanent must-not baseline. |
| **E4** | a GDD working-band row (scaled snapshot) under an evicted path | `reject_working_clobber` (`apply.rs:1629`) still fires; zero clobber |

**Abort conditions.** Any leg A–D whose CONTROL is not RED ⇒ the defect is not where the docs say ⇒
**STOP and re-plan**; do not proceed to T0-P1. Any control E1–E4 already RED ⇒ a second, separate
defect ⇒ escalate before any fix.

## UNVERIFIED — flagged, not asserted

Whether `node_embeddings` rows for stranded nodes are retired (T0-P0 sub-question, SKIP-able) ·
`.epub` behaviour (no loader ships, DL-202) · MCP and `hylla-fe-api` ingest surfaces — every anchor
above is the **CLI** path only · git-repo ingest under these legs · whether
`surfaces/lockfile.rs:811 locator: None` is production or test · whether `code.ImportTarget` and
`build_cross_file` outputs are evictable by ANY mechanism, or accumulate as permanent orphans
(suspected orphan accumulation; needs its own finding if T0-P1 confirms) · FK-1(c)'s claim that two
prefix families cover every ingest-minted id — primary (`ids.rs:49-77`) and content-anchor
(`code.rs:428-430`) were verified; **T0-P1 must enumerate every producer.**
