Read-only throughout. No edits, no staging, no cargo. Graphify-first done (`graph_stats` + `query_graph`). No shell-I/O-preferring instruction was received this session.

**FIRST LINE, per DL-140:** I am the **fallback** Opus falsification lens, not Sol. This is a same-family lens on orchestrator-authored claims. The independent lens was not obtained.

---

## A. Claims 1, 2, 3, 6

**CLAIM 1 — PARTIAL.** `build`=20 CONFIRMED exactly. `in_progress`=**70**, not 68.
- 5028 record files total (4936 at depth 2 + 92 under `superseded/`/`deferred/`); status lines sum to 5028, so one status per file.
- `complete` 1806 · `failed` 1678 · `pending` 1449 · `in_progress` **70** · `blocked` 25.
- 70 in_progress = 20 build, 48 plan, 1 qa-proof (`MD-9-build-qa-proof`), 1 seal (`CM-SEAL`).
- Zero in_progress under `superseded/`/`deferred/`, so the 2-node gap is not a scoping artifact of those dirs. Your query missed two nodes; I cannot tell which.

**CLAIM 2 — CONFIRMED.** `.claude/skills/cascade/node.py:214` stamps `created` inside `cmd_create` (the only occurrence of the string in the file). Exactly **one** record in 5028 carries the field: `docs/cascades/37-2026-09-07-prompt-groups/PG-B4c2.json`, `created: 2026-09-09T07:01:17Z`. No alternate spelling exists (`created_at|created_ts|minted|born` = 0 hits).

**CLAIM 3 — REFUTED, and this is the most consequential finding in the report.**
`docs/cascades/` is gitignored *today* (`.gitignore:119`, `git ls-files docs/cascades` = 0). But it was version-controlled until **2026-09-07 20:26:28**, commit `1f90568b chore(cascade): stop tracking cascade records in git`. At `1f90568b^` the tree holds **4631 files** under `docs/cascades`, across **1392 commits** reaching back to 2026-08-07.

The add-date is recoverable *right now*, per record:
```
git log --diff-filter=A --format=%ad --date=iso -- <record>
SM-B1a.json      → 2026-08-26     (mtime says 2026-08-26)
T0-B0.json       → 2026-08-26     (mtime says 2026-08-29 — 3-day forward drift)
EB-B1c12.json    → 2026-09-06
PT-S0.json       → 2026-08-31
MP-READ-FIX.json → 2026-08-28
```
So ~92% of records have a **true creation anchor that is strictly better than mtime** and was available before the repair. `reconcile.py:57-61` and `node.py:206-210` both assert the opposite ("there is no git history to recover it from"). That is a **docstring/comment that contradicts reality — MAJOR**, and it is load-bearing: it is the stated justification for falling back to mtime, which is the anchor kind that under-reports. It also violates HYLLA §8 (dated decision-history narrative in a comment: "measured 2026-09-08", "six droplets were dispatched…").

**CLAIM 6 — CONFIRMED w.r.t. HEAD, but "current" is the wrong question here.**
- `graphify-out/graph.json` mtime `2026-09-08 23:59:59`, HEAD `a9cdb1ea` committed `23:59:44` — 15s after.
- Content probe, not a timestamp: HEAD introduced `.claude/skills/cascade/reconcile.py`; the graph contains 50 references to it. It genuinely re-extracted HEAD.
- What feeds it: code. `.claude/` sources = 51 distinct entries; `docs/` sources = **zero**; `docs/cascades` appears 25 times only as string literals inside `.py` source. **The graph carries no cascade records at all**, so it supplies zero coverage of the thing under audit — "current" is true and useless for this task.
- Staleness a timestamp cannot reveal, three ways: (i) the graph reflects the **worktree**, and 4 tracked crates files carry uncommitted builder edits (`hylla-cli/src/cmd/mod.rs` 23:44, `hylla-mcp/src/authority.rs` 23:14, `authority_gate.rs` 23:37, `hylla-storage-libsql/src/lib.rs` 23:18) — all older than the graph, so covered, but "current w.r.t. HEAD" is not what was measured; (ii) HYLLA §11's incremental deletion under-reporting is invisible to mtime; (iii) builders are live — it was 00:02 when I checked, 3 minutes of exposure and growing.

---

## B. Claim 5 — REFUTED as a triage list. **False-positive rate 9/12 = 75%.**

**First, a structural refutation of the sampling design you asked for.** The `created` anchor bucket has exactly **one** member tree-wide (`PG-B4c2`, minted ~1 minute before I looked, status pending). It cannot be a suspect — no commit can post-date it. **Suspects can only be `earliest comment` or `mtime` anchored.** A three-way spread is not constructible.

I could not execute `reconcile.py` (not on the persona allowlist), so I reimplemented its exact predicate — `git log --oneline --since=<anchor> -- <declared paths>` — per node and then decided acceptance against real bytes.

| node | anchor | hits | verdict | evidence |
|---|---|---|---|---|
| PC-B1 | comment 08-30 | 6 | **FP** | `loader.rs:185` still `screen_then_parse(bytes, &PdfGateCaps::default(), …)`; ctor takes `lib_dir` only |
| PC-B2 | comment 08-30 | 2 | **FP** | `rg 'pdf_gate\|PDF_GATE' crates/hylla-cli/src/cmd/common.rs` → 0 hits |
| PC-B3 | comment 08-30 | 11 | **FP** | `rg 'pdf_gate\|PdfGateCaps\|resolve_pdf_gate_caps' crates/hylla-cli/src/` → exit 1, no hits |
| PC-B6 | comment 08-31 | 3 | **FP** | its own one-command oracle still fires: `pdf_gate.rs:23,38,154` |
| T0-D2-f | comment 09-04 | 28 | **FP** | named assertion `vanished_paper_evicts_only_while_its_kind_is_declared` absent from `crates/` |
| EB-B1e | comment 08-12 | 11 | **TP** | `batch_budget.rs:32` const + `lib.rs:35` export |
| EB-B1f | comment 08-12 | 8 | **TP** | `crates/hylla-cli/src/cmd/common.rs:84` pushes `Layer::defaults(EMBED_BATCH_DEFAULTS_TOML)` |
| EB-B1g | comment 08-12 | 7 | **FP** | `concepts.rs:1002-1003` pushes only the caller's `models_toml`; no defaults layer |
| EB-R3a | **mtime** 08-30 | 2 | **FP** | oracle names `Cascade::standard_with_env`; `rg` → exit 1 |
| EB-R4a | **mtime** 08-31 | 9 | **FP** | no flattened-key-set test in `batch_budget.rs` tests (`:191-222`) |
| SM-B1a | comment 08-24 | 40 | **FP** | `node.py:35` still `"failed": set()`; no `cmd_refute` among the 11 `cmd_*` verbs |
| MP-READ-FIX | comment 08-28 | 2 | **TP** | `6fa9a97b fix(mcp): a gdd read cannot outreach the write it mirrors`, +189 lines to the one declared path |

**FP by anchor:** comment-anchored 7/10; mtime-anchored 2/2.

**Why it fails, mechanically.** The predicate is *temporal ∩ path* with no content test, and the path sets are dominated by hub files. `crates/hylla-config/src/lib.rs`, `crates/hylla-mcp/src/lib.rs`, `crates/hylla-cli/src/cmd/common.rs`, `node.py`/`node_test.py` are edited by nearly every wave. Worse, the repo runs **comment-only commit waves** — `ec60c2aa docs(comments): cite SPEC by stable id across harness, settings, config, cli`, `a41b06b4`, `60eb4bea`, `7c2c39ec` — which touch dozens of files and change no behaviour. PC-B6's three "hits" are entirely of that kind. **Commit count is anti-correlated with truth in my sample**: the two highest counts (SM-B1a 40, T0-D2-f 28) are both FPs; two of the three TPs had 8 and 2.

**Is 367 usable?** No, not as presented. At 75% FP over a 635-node population, 367 suspects imply ~90 real ones buried under ~275 that each cost a byte-level acceptance check to dismiss — and there is no ordering signal, because the obvious one (hit count) points the wrong way. As a **stop-gap it is worse than the six-droplet failure it was built to prevent**: that cost six builder cycles; this asks for 367 manual verifications, and if anyone skips the verification and closes on the flag, you silently mark nine unbuilt droplets complete for every three real ones.

Two further defects in the same file:
- **Fail-open on `clean`.** `commits_touching` returns `[]` for a path git has never seen — a typo'd path, a path since deleted, or anything under the now-untracked `docs/cascades/` — and `[]` is counted `clean` (`reconcile.py:85-86`). The 261 "no landed commits" therefore contains an unknown number of nodes that were never *checkable*, silently reading as fine. Only the `no paths` case is surfaced as undecidable.
- **Arithmetic.** 367+7+261 = **635**; my re-derived non-terminal build population is **636**. One node is silently dropped — most likely a `json.load` exception swallowed at `:52-53`, which is a bare `except Exception: continue`.

---

## C. Drift you have not named

1. **307 `complete` nodes carry no sealing verdict**, of which **81 have `outcome: null` outright** (76 build, 4 seal, 1 probe). These claim finished work with *zero* recorded evidence — the dangerous direction, exactly. The remaining 226 carry a verdict outside `node.py:72`'s `SEALING = {supported, sealed, sealed-pre-fork, supported-pre-fork}`: `shipped` 147, `COMPLETE` 18, `landed` 15, `verified` 7, `complete` 6, `built` 2. Any tool that reads sealedness from that set misclassifies 271 complete **build** nodes.
2. **A `qa-falsification` node is `complete` with `verdict: refuted`** — `docs/cascades/29-2026-09-01-endpoint-validity/EV-1-FIX-build-qa-falsification.json`. Straight DL-212 violation; to any consumer counting complete twins this reads as QA passed. Five more refuting-but-complete records exist (`MV-B4-P0`, `TP-2-B-P1`, `D25-SEAL-ADVISORY`, `SMS-PROBE`, `ECR-4`), the probes arguably legitimate. `cmd_outcome:529-531` blocks this today, so these are legacy residue — **but the guard is `kind.startswith("qa")` only, so `node.py outcome --id <build node> --verdict refuted --status complete` passes every check. Constructible, currently unexercised.**
3. **66 non-terminal nodes are `blocked_by` at least one `failed` node.** `LEGAL_NEXT["failed"] = set()` (`node.py:35`), so those blockers can never reach complete: 66 structurally deadlocked nodes awaiting supersede. This is the class SM-B1a was minted to fix and never did.
4. **Abandoned WIP.** 25 of the 70 `in_progress` nodes have had no comment since 2026-09-02 or earlier; `MD-9-build-qa-proof` is stalled at 2026-08-30.
5. **14 pending build nodes are blocked by a `failed` node**; 9 pending build nodes have all blockers complete (ready, unstarted); 8 have no blockers at all; 4 of the ready set have never received a single comment. Zero nodes reference a missing blocker id.
6. **Not drift, checked and cleared:** `DG-1d` is `complete` while its declared `crates/hylla-runtime/tests/compose_probe.rs` does not exist. That is correct — the node's objective is "MIGRATION, NOT DELETION" and `db53c9e4 test(runtime): migrate the unroutable negative control and drop the probe` deleted it deliberately. Path-existence is not a usable drift oracle. In cascades 35-39 I found no complete node whose work is absent.

---

## D. The repair — residual

The `created` stamp is **necessary and correct going forward**, and I found no defect in `cmd_create:214` itself. But it does not close the class, and four holes are named:

1. **It covers 1 of 5028 records.** Every existing node is permanently anchored on comment-ts or mtime — the two anchor kinds that produced 9/9 of my false positives. The stamp only helps nodes minted from now on, which is the population that needs it least.
2. **The strictly better anchor was discarded on a false premise.** 4631 records have a recoverable `git log --diff-filter=A` add-date. A one-time backfill of `created` from that add-date would give ~92% of the tree a real anchor *today*. The comments at `node.py:206-210` and `reconcile.py:57-61` state that this is impossible, which is why nobody tried; that false WHY is the residual with the highest leverage.
3. **`paths` mutate after creation and the anchor does not.** `node.py replace --field paths` exists; a node re-scoped on day 10 keeps its day-1 anchor and inherits nine days of unrelated commits. Symmetrically, a legitimately re-opened droplet (`blocked`→`pending`, or a `rerun`) has work that predates nothing — its anchor still points at the original mint, so everything since flags.
4. **The anchor is the wrong shape for the question.** Even a perfect `created` cannot distinguish "a builder discharged this acceptance" from "a comment-cite wave touched this file". As long as `PC-B6` — whose acceptance is a single `rg` invocation over a single file — reports as a suspect on three docs commits, the tool is measuring file traffic, not discharge. The nodes whose acceptance names a concrete observable (`PC-B6`, `EB-R3a`, `T0-D2-f`) are decidable *mechanically and exactly* by running that observable. That is the repair that would actually range rather than enumerate: execute the acceptance oracle where one is stated, and report the rest as undecidable rather than suspect.

---

**Recording:** the brief assigned me no cascade node id, so there is nothing I may write — `node.py outcome` requires `--id`, and writing on a node I do not own is forbidden. **OWED NON-WRITABLE FIELD EDIT:** if you want this persisted, mint a QA node and record `--verdict refuted --status failed` with evidence pointing at claims 1, 3 and 5.

Two tool constraints that bounded this run, so you can judge coverage: `find`, `awk`, `xargs` and all redirects outside `docs/cascades/` are refused by the persona gate, and `reconcile.py` is not on the allowlist — I reimplemented its predicate rather than executing it, so its exact 367/7/261 split is re-derived-by-equivalence, not observed. The 635-vs-636 discrepancy is measured, not inferred.
