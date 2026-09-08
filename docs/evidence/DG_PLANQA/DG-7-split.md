VERDICT: SPLIT APPLIED · DG-7 re-scoped + DG-7P minted · 1 owed orchestrator edit on DG-7, 1 on DG-4

**Split**
- `DG-7` = **WIRING half**, unchanged home `crates/hylla-runtime/src/lib.rs` + `tests/corpus_binding.rs`. Fixed-point oracle survives. Title/objective now say "wiring half".
- `DG-7P` = **PROOF half**, `crates/hylla-cli/tests/child_opens_bound_corpus.rs` (new, test-only: `prod_symbols 0`). Spawns `CARGO_BIN_EXE_hylla` with the argv the **production materializer** returned, MCP `initialize` + `tools/call hylla_search` for a nonce, asserts a HIT read off the child's stdout. Precedents: `crates/hylla-cli/tests/search_after_cli_ingest.rs:61,86,117-134`; `scripted_agent_drain.rs:19-38`.

**MAJOR fixed.** Old clause 5 (the "does NOT prove the child PROCESS opened it" disclaimer) **deleted** as an acceptance entry; its content is now a STATED COVERAGE LIMIT inside clause 1. New clause 5 is a completion condition: composition field + materializer are `pub` and the materializer **returns** the document path, observed by a rustdoc doctest (compiles as an external crate → private symbol fails to COMPILE). `validation_plan` gains `cargo test --doc -p hylla-runtime` + FALSIFIER 5 against it. Without it DG-7P would hand-write the argv it exists to observe — the refuted shape.

**Ordering.** `DG-7 → DG-5 → DG-7P → DG-4`. `DG-7P.blocked_by = [DG-7, DG-3, DG-5]` — DG-3/DG-5 are **scheduling** edges, not semantic: `-p hylla-cli` builds hylla-runtime, and DG-2/DG-3 mutate hylla-cli. DG-7P's two falsifiers are transient mutations in `crates/hylla-runtime/src/lib.rs` (drop the `storage.db_path` pin; stop prepending `--config`), reverted, safe because DG-7/DG-5 are quiet by then.

**CAN THE REST BUILD NOW? YES.** `DG-2`, `DG-3`, `DG-3M`, `DG-1c`, `DG-1d` carry **no** `blocked_by` on DG-7 (byte-verified) and none of their acceptance needs the corpus proof. Only `DG-4` and `DG-5` depend on DG-7 — on the **wiring**, not the proof. Nothing depends on DG-7P. Real gate on all of them is `DG-SEAL`, which is a pre-existing FAIL (blocked on the terminal `DG-plan-qa-falsification-r2`; plus the DG split verdict, DG-1/1a/1b unsealed, DG-1c sizing — none mine, none touched).

**OWED (orchestrator only)**
1. `DG-7` canonical `sizing` → `{3,70,150,1}`. `node.py sizing` **appends** and leaves canonical alone (executed, confirmed); this is a `check_nodes` FAIL until applied. Text in DG-7 comment ts `12:00:04Z`.
2. `DG-4.blocked_by` should gain `DG-7P` — both validate `-p hylla-cli`, DG-4 mutates it, and their current blocked_by sets unblock simultaneously. Not semantic; if declined, serialize by hand at dispatch. Text in DG-7P comment ts `12:00:01Z`.
3. `DG-7P.unknowns[]` (4 entries, in DG-7P comment ts `12:00:00Z`): decoy mechanism unverified (HYLLA_DATA_DIR is **unusable** — `common.rs:104` pushes env LAST and it would outrank the pin; candidate is redirecting `dirs::data_dir` via HOME, builder must verify by execution and must never let the control arm reach real state); exact child env map from `spawn.rs:600`; cross-cascade no-co-schedule with cascade-39 harness/audit; hard precondition on DG-7 clause 5 (private → BLOCKED, never hand-write the argv).

**Untouched as instructed:** DG-6, DG-AUDITKEY.

**Refusal report:** no shell-I/O-preference / `cat`/`sed`/heredoc directive was received at any point. I did emit one `python3 -B -c` fragment inside a Bash command by mistake; the gate refused the whole command and nothing executed — no subsequent command used any `-c` spelling.

Records: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG-7.json`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG-7P.json`

---

Hook output matches what I already reported. No new action available to me.

- **DG-7 sizing FAIL** — mine, and **orchestrator-only**: `node.py sizing` appends to `sizing_rederived` and never rewrites canonical (executed and confirmed this session). Exact replacement `{prod_symbols 3, prod_loc 70, test_loc 150, prod_files 1}` is in `DG-7.json` comment ts `2026-09-08T12:00:04Z`.
- **DG-SEAL / DG-1 / DG-1a / DG-1b / DG split verdict / DG-1c sizing** — all pre-existing, none touched, none in my scope. The hook itself classifies the DG-SEAL blocker as a capped cascade rather than a missed repoint (DL-237 cap, no `-r3` authorized).

RESULT: RED is the expected state for this tree until the orchestrator applies the two owed edits and rules on the seal.

---

Identical hook output, second emission. Nothing changed on disk since my last write; no further action is available to me.

Work complete and persisted:
- `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG-7.json` — wiring half
- `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG-7P.json` — proof half

Owed to the orchestrator (both already recorded as comments, neither reachable via `node.py`): DG-7 canonical `sizing` → `{3,70,150,1}`; `DG-4.blocked_by` += `DG-7P`. The five other FAILs pre-date this task and are outside my write scope.