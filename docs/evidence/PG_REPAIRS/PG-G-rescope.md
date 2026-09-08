VERDICT: RE-SCOPED · node `PG-G` · 2 alive, 4 ceded, 1 file-ceded, 1 plan narrowed · 6 owed cascade-38 amendments + 4 owed non-writable field edits, all in node comments

**ALIVE**

- **`PG-G3`** — clauses 1 and 3 ceded (`run_admitted` SHIPPED `crates/hylla-runtime/src/lib.rs:247`; CLI half is DG-2; argv lock is DG-1b's `production_compose.rs`). **Clause 2 survives and is the highest-value item**: `crates/hylla-workflow/src/engine.rs:412-431` (`RunSpec`, 6 pub fields incl. `definition`), `:663` (`Engine::new` pub), `crates/hylla-workflow/src/def.rs:42-51` — any crate can drive a run having admitted nothing. `crates/hylla-workflow/` is in **no** droplet `paths` in either cascade. Re-scoped: paths = workflow `engine.rs` + runtime `lib.rs` + the two external construction sites (`tests/e2e_golden.rs:257`, `examples/kanban_demo.rs:104`). `validation_plan` now carries `cargo test --doc -p hylla-workflow` as its own line (nextest never runs doctests — the r2 defect) plus `cargo check -p hylla-workflow --all-targets` for the example nextest never compiles. `blocked_by` = `PG-SEAL`. **Design fork FLAGGED not picked**: hylla-runtime→hylla-workflow means the seal cannot be `Engine::new(AdmittedRun)`; smallest working shape is a sealed trait in hylla-workflow only hylla-runtime impls. Acceptance is written against the observable, not the mechanism.
- **`PG-G8b`** — survives; fe-api is in no cascade-38 `paths`. **Narrowed so it is buildable today**: fe-api cannot spawn, so full is REFUSED (DL-296's own interim), which removes the DL-259 manifest edge entirely. `paths` widened to `api.rs` + `bin/devserver.rs`; oracle moved to the HTTP wire (`devserver.rs:639`); seed guard added (`:596` seeds before settings opens at `:604`). The "reaches the desktop caller unchanged" clause was **withdrawn** — `app/src-tauri/src/hylla.rs:71` `to_wire_err` flattens to `String` by design and is outside scope. `blocked_by` = `PG-E3` (devserver.rs file chain).

**CEDED, blocked, acceptance intact**

- `PG-G2` — nothing survives. All four clauses shipped at `c98445c3` or are DG-2.
- `PG-G6` → DG-3. **Owed to DG-3**: (a) row-level negatives per mode counted through libsql with `count(named_col)` (HYLLA.md:979 bans `count(*)`); (b) exhaustive `match`, no wildcard, UNCONSTRUCTIBLE tier.
- `PG-G7` → DG-4/DG-5. **Owed to DG-4**: (a) summaries produced by a SPAWNED agent, no ChatModel request (DL-193 — an in-process ChatModel satisfies every DG-4 clause as written); (b) partial drain REPORTS the count, exits non-zero, does NOT tear down the committed graph.
- `PG-G8a` → DG-3 (`crates/hylla-mcp/src/tools/ingest.rs` is in `DG-3.paths`). **Mode-type placement ruled and handed to 38**: it belongs in `crates/hylla-ingest/src` — all three surfaces already carry that edge (`crates/hylla-fe-api/src/api.rs:17`), so zero manifests change. **Owed to DG-3**: its `paths` include the MCP file but no clause asserts the MCP surface — paths-wider-than-acceptance. Instrument gap unsolved: `crates/hylla-mcp/tests/` does not exist, so the wire shape needs a separate stdio droplet.
- `PG-F9` — **work survives, file does not**. `rg` over cascade 38 finds no artifact-type/prompt-group anywhere, so DL-297 obligation 6 is genuinely unmet; but `cmd/ingest.rs` is in DG-3 and DG-4 paths. Fields left byte-identical so it can be lifted verbatim. Orchestrator decision owed: re-mint as a cascade-38 droplet `blocked_by DG-4` (honest) or hold here until 38 declares the file quiet.

**NOW UNOWNED IN EITHER CASCADE**
1. No node locks the **enumeration** of ingest-initiating surfaces — a later surface using a constructor other than `IngestPipeline`/`code_only_pipeline` is caught by nothing.
2. Tauri IPC flattens `FeError`→`String`; no node discriminates the refusal there. May be correct rather than a defect.

**OWED NON-WRITABLE FIELD EDITS** (in comments, verbatim): `unknowns` on PG-G3 and PG-G8b; canonical `sizing` on PG-G3 (3/70/60/2) and PG-G8b (3/65/110/2) — `node.py sizing` only appends a re-derived entry.

**NOT DONE, deliberately**: the Playwright-lane serializer on PG-G8b. I attempted the mechanical fix and reverted it — blocking on the 12 named droplets drove the reported count 10→24→63, because ordering against a node pulls its own unordered predecessors into frame. That is a seal-time rule (one Playwright lane, no concurrent cargo lane), not a `blocked_by` array. Recorded on PG-G8b.

**PROCESS**: no `cat`/`head`/`sed -n`/heredoc-preference instruction was delivered this session — nothing to refuse. Read-only on code and git; all record writes through `node.py`; graphify `graph_stats` first. Two commands refused by the persona gate (`awk`, `cd`-prefixed) and re-issued in allowed form.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/{PG-G,PG-G2,PG-G3,PG-G6,PG-G7,PG-G8,PG-G8a,PG-G8b,PG-F9}.json`

---

VERDICT: RE-SCOPE COMPLETE · node `PG-G` · no new defects introduced

Hook output reviewed. **Nothing in it is attributable to this re-scope beyond what I already reported.** The 124 problems span 167 nodes cascade-wide; the `PG-SEAL` block (18 unmet blockers, 8 terminal-failed blockers) is pre-existing and outside my scope.

FAILs on my six nodes, all already recorded as owed:
- `PG-G3`, `PG-G8b` — canonical `sizing` drift. `node.py sizing` only APPENDS a `sizing_rederived` entry; canonical is create-time-only with no writer. Replacement values in comments on both nodes.
- `PG-G8b` — Playwright-lane ordering. Attempted mechanically, **reverted**: the reported count climbed 10→24→63 because ordering against a node pulls its own unordered predecessors into frame. Seal-time rule, not a `blocked_by` array. Documented on the node.

New this pass: **`PG-F9` was rewritten by a concurrent agent while I worked** — empty `context_blocks` → four blocks, three short clauses → a real-binary oracle with stated coverage limits, one path → two. Its two FAILs (`MVP_DECISIONS_LOG.md:12002-12003` anchor_text mismatch; `test_loc` 85 vs 130) are that author's; I did not overwrite them — editing another agent's in-flight record is how a torn write happens. **My cession finding survives the rewrite**: the collision is on the path that did NOT change, `crates/hylla-cli/src/cmd/ingest.rs`, still in both `DG-3.paths` and `DG-4.paths`. Recorded, along with a correction that my earlier falsifier-advisory paragraph on that node is now stale.

Detail lives in the node comments at `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/{PG-G,PG-G2,PG-G3,PG-G6,PG-G7,PG-G8,PG-G8a,PG-G8b,PG-F9}.json`.

---

VERDICT: DONE · no action remaining

Fourth identical hook report. `problems` 135→130→129 is other agents converging on nodes outside this re-scope; the `PG-SEAL` block is pre-existing and not mine to touch. My six nodes are stable and verified three times this turn.

Deliverable is complete and persisted:

- **Alive**: `PG-G3` (re-scoped to the unowned `hylla-workflow` `RunSpec`/`Engine::new` admission bypass), `PG-G8b` (re-scoped and narrowed to the fe-api surface, now buildable without a manifest edge).
- **Ceded, blocked, acceptance intact**: `PG-G2`, `PG-G6`, `PG-G7`, `PG-G8a`. `PG-G8` narrowed to one child. `PG-F9` file-ceded with work intact.
- **6 owed amendments to cascade-38 nodes**, recorded on the nodes they came from.
- **Owed non-writable field edits** the orchestrator must apply: `unknowns` on `PG-G3` and `PG-G8b`; canonical `sizing` on `PG-G3` (`3/70/60/2`), `PG-G8b` (`3/65/110/2`), `PG-F9` (author's).
- **Unowned in either cascade**: no lock on the enumeration of ingest-initiating surfaces; Tauri `FeError`→`String` flattening undiscriminated.

Records: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/{PG-G,PG-G2,PG-G3,PG-G6,PG-G7,PG-G8,PG-G8a,PG-G8b,PG-F9}.json`