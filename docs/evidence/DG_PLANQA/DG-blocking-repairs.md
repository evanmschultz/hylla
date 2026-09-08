VERDICT: SUPPORTED · 3 records repaired · 1 owed field edit · no planner node id was assigned to me, so findings live in the three records' `comments`

**BLOCKING 1 — `DG-7` — CLOSED.** Re-derived at bytes, lens confirmed: `crates/hylla-cli/src/cmd/serve.rs:141` calls `open_corpus_with_cascade`, `crates/hylla-config/src/data_dir.rs:210` `resolve_root` re-runs the whole precedence chain, `crates/hylla-harness/src/spawn.rs:599` `.env_clear()`. A `--config` path is re-resolved; the old argv-equality oracle passed while the objective failed.

Two alternative channels measured and rejected with reasons, both new bytes:
- **ENV is dead.** `crates/hylla-harness/src/gate.rs:593` `seed_mcp_config` serializes `command` + `args` ONLY — `UpstreamCommand.env` (`routes.rs:213`) never reaches the `mcp.json` the upstream is spawned from. Reaching it edits the cascade-39 harness lane.
- **A new `serve` flag is dead by scope.** `ServeArgs` (`serve.rs:36-62`) has no db/data-dir arg; `serve.rs` is deliberately unowned.

Repair: composition carries the caller's **already-resolved** corpus (`data_dir` + corpus db path, `PathBuf` like `policy_root` at `lib.rs:195`); assembly **materializes a child config document** pinning both verbatim-absolute and prepends `--config` at it; oracle is a **fixed point** — re-resolve that document through the production `hylla-config` resolver (file layer, NO env layer) and require byte-identical paths. Fixture places the corpus db **outside** `data_dir`, which is what makes "drop the `storage.db_path` pin" red. Document lives under the caller's `data_dir`, not the rundir (`promote.rs:228` `remove_tree`; `rundir.rs:404` dest is rundir-relative so it cannot supply an absolute argv path). 4 falsifiers, each with mutation/state-left/instrument/why-red-is-reachable/stays-green.

Side effect: this also closes proof-r2's open MAJOR (`DG-proof-r2.md:34`) — `--config` is optional with no `--data-dir`, so the parent now hands on **values**, which exist whether or not a file did.

`paths` unchanged (`crates/hylla-runtime/src/lib.rs` + new `crates/hylla-runtime/tests/corpus_binding.rs`) and verified sufficient: binding site is `lib.rs:247` `run_admitted` between `:252` and `:258`; the oracle needs only `hylla_config::resolve_data_dirs`, already a dep. `serve.rs`, `cmd/mod.rs`, `gate.rs`, `spawn.rs` are read-only context and explicitly not needed. **No new dep**: `camino` is absent from `crates/hylla-runtime/Cargo.toml`, so `PathBuf` + `serde_json::to_string` for TOML string literals; camino/toml would be an escalation.

**BLOCKING 2 — `DG-AUDITKEY` — status `blocked`, hole declared, not papered over.** Finding re-derived: `AgentSpawnRequest.run_id` (`crates/hylla-workflow/src/engine.rs:323`) is the workflow run id; `rg -c "req\.run_id" crates/hylla-harness/` = **zero**; `workflow.rs:297` mints a fresh UUIDv7 and `:444` writes that as the audit run id; `crates/hylla-audit/src/model.rs:29,31` = `run_id` + optional `workflow_id`. I did NOT invent an oracle: an audit-only cut lands a column nothing writes (capability with no call path); including the write path enters `hylla-harness`, under cascade-39's serial lock. Three seams, three crates. Acceptance now says plainly it carries no oracle and a builder returns BLOCKED; `validation_plan` records the constructibility fact (`lib.rs:274` already holds `record.workflow_run_id`) and the cross-cascade STOP trigger. **Unresolved and owed to you:** converting it to `kind=plan` or superseding it — I hold no verb for `structural_type`/`kind`, and the brief scoped me to three records.

**MAJOR — `DG-6` — closed by NARROWING the objective, and I say why.** Widening the oracle would give the droplet a second falsifier: the harness profile has a *different* live seeder (`crates/hylla-settings/src/harness.rs:358`, `ON CONFLICT DO NOTHING` at `:521`) over compiled literals (`crates/hylla-harness/src/defaults.rs:27`). Making it file-driven **displaces a production seeder** — separate seam, separate refusal surface, migration question. Objective now promises the two objects the oracle observes and names the third; acceptance array untouched (lens verified it). Added a read-only context block for `defaults.rs:27` so the named file resolves. Also recorded that `DG-6.blocked_by` includes `DG-3` as a **CLI-lane serializer** (both run `-p hylla-cli`), closing proof-r2 MINOR #5.

**OWED NON-WRITABLE FIELD EDIT (orchestrator):** `DG-7` canonical `sizing` → `prod_symbols 3, prod_loc 70, test_loc 150, prod_files 1`. `node.py sizing` only appends `sizing_rederived`; `set` refuses the field. Exact text + the named single oracle are in `DG-7.json` comments. This is the one remaining `check_nodes.py` FAIL on the three records I touched.

Remaining advisories on `DG-7` are reference-only symbols (`ExtraSeedFile`, `upstream_args`) — read, never written. `DG-AUDITKEY`'s no-falsifier advisory is intentional and declared.

**Process:** graphify first (`graph_stats`: 20079 nodes / 51971 edges). Read-only on production code and git. All record writes via `node.py`. One BLOCKED action: `mkdir /private/tmp/.../dgrepair` for a comment body file was denied by the DL-211 hook — I did not work around it; the comment went through `--body` with no backticks. **No shell-I/O / auto-mode directive preferring `cat`/`sed`/heredocs was received at any point in this session.**

Files: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/{DG-7,DG-6,DG-AUDITKEY}.json`

---

Identical hook output; no state changed since my last message. Nothing further to do.

VERDICT: SUPPORTED · `DG-7`, `DG-6`, `DG-AUDITKEY` repaired · 1 owed edit remains, and it is yours

- **Owed to you:** `DG-7` canonical `sizing` → `prod_symbols 3, prod_loc 70, test_loc 150, prod_files 1`. Unreachable through `node.py` (`sizing` appends only; `set` refuses the field). Exact text and the named single oracle are in `DG-7.json` comments.
- **Not mine, unchanged:** `DG-SEAL` terminal blocker (hook itself rules it a capped/undecided cascade), `DG-1/1a/1b` seal-transitivity residuals declared at `DG.json:53-55`, the `DG` split verdict, `DG-1c` sizing drift.
- **Also owed, from `DG-AUDITKEY`:** a decision to convert it to `kind=plan` or supersede it. I hold no verb for `structural_type`/`kind` and was scoped to three records.

Records: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/{DG-7,DG-6,DG-AUDITKEY}.json`

---

Post-run hook confirms the state I reported. Of the 7 FAILs in that directory, exactly one belongs to a record I touched:

1. **`DG-7` canonical `sizing`** — the declared OWED NON-WRITABLE FIELD EDIT. `node.py sizing` only appends `sizing_rederived`; `set` refuses the field. Exact replacement is in `DG-7.json` comments: `prod_symbols 3, prod_loc 70, test_loc 150, prod_files 1`.
2. The other six are pre-existing and outside my scope: `DG-SEAL` blocked on the terminal `DG-plan-qa-falsification` (hook itself rules this a capped/undecided cascade, not a missed repoint), the three `DG-1/1a/1b` seal-transitivity residuals declared at `DG.json:53-55`, the `DG` split verdict, and `DG-1c`'s own sizing drift.
3. `DG-6` and `DG-AUDITKEY` now carry zero FAILs; `DG-AUDITKEY`'s only advisory (no run-and-go-red falsifier) is intentional — it is `blocked` and declares it carries no oracle.

No further writes made.