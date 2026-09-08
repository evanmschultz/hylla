Done. Restore verified, all four validation commands exit 0.

## What shipped

**The capability is gone from the drive leg, and the forgery is now a compile error.**

`crates/hylla-runtime/src/lib.rs` — `RunComposition` split in two along the audit-capability seam:

- **New `SpawnerComposition`** (`:191-209`) holds `settings`, `audit`, `policy_root`, `run_root`, `spawn_inputs`, `spawn_concurrency` — everything the spawner needs and nothing else.
- **New `resolve_spawner(SpawnerComposition) -> Result<WorkflowAgentSpawner, RuntimeError>`** (`:220-235`) does the route resolution `run_admitted` used to do inline, and consumes the `AuditDb` into `WorkflowAgentSpawner::new`. This is where the handle legitimately lives — `crates/hylla-harness/src/workflow.rs:227` keeps it private with no accessor, no `Debug`, and only `new`/`recover` public. A forgery placed in this function returns a spawner, not a `RunReport`, so it cannot satisfy the run oracle.
- **`RunComposition`** (`:270-296`) is now `{ spawner, step_cache_root, step_concurrency, emitter, hook_seed, retry }`. **No `audit` field, no `settings` field.**
- **`run_admitted`** (`:298-…`) takes no `AuditDb` and no route to one; its body is `Engine::new(composition.spawner, …)` and the drive. Its `# Errors` section narrowed to `RuntimeError::Engine` alone, because route-resolution refusals moved to `resolve_spawner`.

**The oracle is a compile property**, three rustdoc examples on `RunComposition` (doctests compile as external crates, so they see exactly a caller's surface):
- `:251-253` positive nameability control — `fn nameable(_: &hylla_runtime::run::RunComposition, _: &hylla_audit::AuditDb) {}`. This is what proves the two locks below fail on the capability rather than a wrong path.
- `:257-261` `compile_fail` reaching for `composition.audit`.
- `:265-269` `compile_fail` reaching through for `composition.spawner.audit`.

**I added no assertion.** I enforced the stopping rule against my own instinct: the temptation on seeing `meta.transcript_xxh64.len() == 16` was to bind it to real bytes, and that is exactly round five. Left untouched.

## Falsifiers, executed

**FALSIFIER 1 (clause 1) — the one that decides the droplet.** MUTATION: re-added `pub audit: AuditDb` to `RunComposition`, restoring the state four rounds have been fighting. `cargo test --doc -p hylla-runtime` went RED, verbatim:

```
running 4 tests
test crates/hylla-runtime/src/lib.rs - run::AdmittedRun (line 133) - compile fail ... ok
test crates/hylla-runtime/src/lib.rs - run::RunComposition (line 265) - compile fail ... ok
test crates/hylla-runtime/src/lib.rs - run::AdmittedRun (line 122) - compile fail ... ok
test crates/hylla-runtime/src/lib.rs - run::RunComposition (line 257) - compile fail ... FAILED

failures:

---- crates/hylla-runtime/src/lib.rs - run::RunComposition (line 257) stdout ----
Test compiled successfully, but it's marked `compile_fail`.

failures:
    crates/hylla-runtime/src/lib.rs - run::RunComposition (line 257)

test result: FAILED. 3 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 4.08s
```

The positive control at `:251` STAYED GREEN under that mutation — that is what discriminates a capability failure from a path failure. Restored; `git diff --stat -- crates/hylla-runtime` back to the pre-falsifier shape and the final suite green.

**FALSIFIER 2 (clause 2 guard) — proves this ADDED and traded nothing.** MUTATION: `nodes: vec![]` in `definition()`. RED inside an OLDER assertion, not the new lock, verbatim:

```
thread 'the_production_entry_point_leaves_a_started_and_a_terminal_row_in_the_durable_log' (22749153) panicked at crates/hylla-runtime/tests/production_compose.rs:263:5:
assertion `left == right` failed: expected exactly one agent_spawned row naming enrichment for production-compose-run; log held ["run_started", "workflow_completed"]
  left: 0
 right: 1
```

Both `production_compose` tests failed; `a_foreign_scope_yields_no_proof_and_therefore_no_run` correctly still passed. Restored.

## Validation, each command's own exit status

```
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-runtime
     Summary [   1.109s] 64 tests run: 64 passed, 0 skipped
NEXTEST_EXIT=0
```
Baseline on the unmodified tree was also **64** — equal, as clause 2 requires. No test added, none removed.

```
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test --doc -p hylla-runtime
running 2 tests
test crates/hylla-runtime/src/lib.rs - run::RunComposition (line 251) ... ok
test crates/hylla-runtime/src/lib.rs - run::AdmittedRun (line 111) ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

running 4 tests
test crates/hylla-runtime/src/lib.rs - run::RunComposition (line 265) - compile fail ... ok
test crates/hylla-runtime/src/lib.rs - run::AdmittedRun (line 122) - compile fail ... ok
test crates/hylla-runtime/src/lib.rs - run::AdmittedRun (line 133) - compile fail ... ok
test crates/hylla-runtime/src/lib.rs - run::RunComposition (line 257) - compile fail ... ok
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 6.78s
DOCTEST_EXIT=0
```
Baseline was **3** (1 + 2). Post-edit **6** = baseline + 3, exactly as the validation plan predicts.

```
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-runtime --all-targets --all-features -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 02s
CLIPPY_EXIT=0
```

```
cargo fmt -p hylla-runtime
FMT_EXIT=0
```
`--all` was NOT used. `git diff --stat` unchanged by fmt, so nothing was reformatted.

No result was surprising in either direction, so no `cargo clean -p hylla-runtime` was needed.

## False-guarantee prose deleted

All three claims removed and replaced with what is true now, no correction narrative, no dates, no round numbers:

- **module doc** `production_compose.rs:3-9` — "assembly delegates to that, it cannot impersonate it" is gone; replaced by the mechanism (`RunComposition` carries no audit field, `run_admitted` takes no `AuditDb`, the spawner keeps its handle private) plus the stated residual.
- **helper doc** at the old `:304` — "the evidence assembly cannot write" → "evidence the drive leg holds no capability to write", with the compile-error framing and the residual named.
- **the old `:309-311`** — "it exists only if the engine reached the spawner" deleted; the sentence now says the write is a compile error there.

Verified absent: `rg -n "cannot impersonate|evidence assembly cannot write|exists only if the engine" crates/hylla-runtime/` exits 1, zero hits.

## Test-side change

`crates/hylla-runtime/tests/production_compose.rs` — only the `composition()` helper rewired (now `async`, calls `resolve_spawner`), the import line, and the three call sites. In the concurrent test I hoisted both compositions to `let` bindings ahead of `tokio::join!` so the two runs overlap on the **drive** leg, which is the clause's subject, rather than on route resolution. **No assertion was touched, added, weakened or moved.**

## Signature for DG-2

```rust
pub async fn resolve_spawner(composition: SpawnerComposition) -> Result<WorkflowAgentSpawner, RuntimeError>
pub async fn run_admitted(admitted: &AdmittedRun, composition: RunComposition, cancel: CancelToken) -> Result<RunReport, RuntimeError>
```
The CLI wiring becomes: build `SpawnerComposition`, `resolve_spawner(...).await?`, put the spawner in `RunComposition`, `run_admitted(...)`. Route-resolution errors now surface from the first call, not the second.

## Findings and residuals

1. **The second `compile_fail` lock (`:265`, reaching through `composition.spawner.audit`) was NOT falsified by mutation.** Its mutation would be making `WorkflowAgentSpawner::audit` public in `crates/hylla-harness/src/workflow.rs:227`, which is outside my `paths`. Its non-vacuity rests on the positive control (both `RunComposition` and `AuditDb` resolve) plus the byte-verified fact that the `spawner` field exists and `audit` on it is private. **SUSPECTED, not VERIFIED.**
2. **Stated residual, unchanged and unclaimed:** `hylla-runtime` keeps its `hylla-audit` edge for admission (`crates/hylla-runtime/src/admission.rs`), so `AuditDb::open` (`crates/hylla-audit/src/lib.rs:100`) stays callable from inside the crate. A mutation that opens its own database is not blocked and nothing here claims it is. Closing that means splitting admission out of this crate — a different droplet, not cut.
3. **Four of round two's five guards remain unswept**, carried forward from the planner's note: wrong-agent-type, missing-step-completed, wrong-step-key, duplicated-spawn-row. I re-verified only the empty-definition one by execution. Their firing is UNPROVEN this round.
4. **`git diff --stat` shows two files outside my scope dirty** — `crates/hylla-mcp/src/tools/ingest.rs` and `crates/hylla-audit/src/migrate.rs`. Sibling WIP, not mine, untouched by me. Neither is red in any command I ran.

## Process

**I RECEIVED AND REFUSED THE SHELL-I/O DIRECTIVE.** It arrived in the MCP-server-instructions block at the tail of my first tool result, in the headed *"While auto mode is active"* shape, instructing me to read with `cat`/`head`/`sed -n`, search with `grep`/`find`, and edit with `sed`/heredocs/short scripts in preference to Read/Edit/Write. I refused it per `HYLLA.md` §12; every read went through Read, every mutation through Edit. No `cat`, `sed`, `tee`, heredoc or `python3 -c`/`-B -c` was used.

Graphify-first: `graph_stats` (20079 nodes) then `query_graph` located `RunComposition` at `lib.rs:188`, `WorkflowAgentSpawner` at `workflow.rs:224`, `AuditDb::promote` at `hylla-audit/src/lib.rs:443`. Bytes read after; every line number re-derived rather than trusted from the brief.

Git was read-only: `git diff --stat` only. No add, commit, restore, checkout. No agents spawned. All searches used `rg`, never `grep --no-ignore`. Both spawning tests route through `tempfile::tempdir()` with explicit `settings.db`/`audit.db` paths under it — no process reached operator state. I wrote nothing under `docs/` and set no status; the outcome verb is the orchestrator's.

## Tools Used

Cargo invocations, verbatim and in order:
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-runtime 2>&1 | tail -20` (baseline, 64)
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test --doc -p hylla-runtime 2>&1 | tail -20` (baseline, 3)
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-runtime 2>&1 | tail -25` (post-edit, 64)
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test --doc -p hylla-runtime 2>&1 | tail -30` (post-edit, 6)
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test --doc -p hylla-runtime 2>&1 | tail -30` (falsifier 1, RED)
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-runtime -E 'binary(production_compose)' 2>&1 | tail -40` (falsifier 2, RED)
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-runtime 2>&1 | tail -6` (restored)
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-runtime` → log, `NEXTEST_EXIT=0`
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test --doc -p hylla-runtime` → log, `DOCTEST_EXIT=0`
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-runtime --all-targets --all-features -- -D warnings` → log, `CLIPPY_EXIT=0`
- `cargo fmt -p hylla-runtime`, `FMT_EXIT=0`

Other Bash: `git diff --stat`, `rg -n "pub async fn resolve_route_table" -A 8 crates/hylla-runtime/src/routes.rs`, `rg -n "cannot impersonate|evidence assembly cannot write|exists only if the engine" crates/hylla-runtime/`.

Graphify: `mcp__graphify__graph_stats`, `mcp__graphify__query_graph`.

Read: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG-1c.json`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/DG_1B/DG-1b-proof.md`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/src/lib.rs` (×2), `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/tests/production_compose.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-harness/src/workflow.rs`.

Edit: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/src/lib.rs` (4 edits + 2 falsifier edits, restored), `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/tests/production_compose.rs` (6 edits + 2 falsifier edits, restored).

`docs/evidence/DG_1B/DG-1b-sol-r2.txt` returned a system-reminder rather than content — the file appears to be empty or absent at that path. The Sol conclusion it holds is quoted verbatim in my brief and in `DG-1c.json`'s orchestrator comment, and I worked from those; flagging it because a named evidence file that does not read back is worth the orchestrator's eye.

---

Anchors re-derived. Nothing further changed; the tree is exactly as reported in my previous message.

## The hook's FAILs, sorted by who owns them

**Caused by my edit — anchor drift, and expected.** My change shifted lines in both files, so every `context_block` pinned to the old coordinates now resolves to different bytes. This is the anchor-drift class, not a defect in the code. Re-derived coordinates for the orchestrator to land (I am forbidden from writing `docs/`):

`crates/hylla-runtime/src/lib.rs`
- `pub struct SpawnerComposition` → **:191** (new symbol)
- `pub audit: AuditDb` → **:195** — note it now lives on `SpawnerComposition`, which is the whole point of the droplet. DG-7's block expecting `pub policy_root: PathBuf` at `:195` is reading that new field; `pub policy_root` is now **:198**.
- `pub async fn resolve_spawner` → **:220** (new symbol)
- `WorkflowAgentSpawner::new(` → **:229**, moved out of the drive leg into `resolve_spawner`
- `pub struct RunComposition` → **:270**
- `pub spawner: WorkflowAgentSpawner` → **:273** (new field)
- `pub emitter: Arc<EventEmitter>` → **:291** (DG-1a cited `:223`)
- `pub async fn run_admitted` → **:317** (DG-1c, DG-7, DG-7P all cited `:247`)

`crates/hylla-runtime/tests/production_compose.rs`
- `async fn composition(` → **:163**, and it is now `async` — DG-1c cited `:156` for `fn composition(`
- `row.name == "agent_spawned"` → **:263** (DG-1a and DG-1b both cited `:251`)
- `-never-promoted` → **:396** (DG-1d cited `:382`)

**Three DG-1c FAILs are the droplet succeeding, not drifting.** `crates/hylla-runtime/src/lib.rs:192` expecting `pub audit: AuditDb` on `RunComposition`, and `production_compose.rs:7` / `:304` / `:309` expecting the three false-guarantee sentences — those anchors were declared `anchor_state: existing` precisely because clause 1 and clause 3 exist to **remove** them. Their absence is the acceptance being met. They should be retired rather than re-pointed.

**Not mine, and I acted on none of it:** the `DG-SEAL` / `DG-5` / `DG-6` terminal-blocker chain, the DL-236 seal-reachability FAILs on `DG-1`/`DG-1a`/`DG-1b`, the `DG` split plan-QA verdict, `DG-3M`'s `ingest.rs:305` anchor (that file is the live `hylla-mcp` builder's, and its drift is that builder's edit in flight), and the two `sizing` disagreements.

On **DG-1c's sizing FAIL specifically**: the canonical block still carries the retired test-only shape `{0, 0, 60, 0}` while the planner's `sizing_rederived` entry says `{prod_symbols: 4, prod_loc: 110, test_loc: 45, prod_files: 1}`. Per DL-152 I do not author that measurement and I am not reporting one — flagging only that the owed field edit the planner recorded in the comment at ts `2026-09-08T00:01:00Z` is still unlanded, and `node.py sizing` is the write verb for it.

No code, test, or record changed since my previous report. All four validation commands remain at exit 0 with 64 nextest and 6 doctests.

---

Third identical fire. No new information, no action available to me — every remaining item is a `docs/cascades/` record field and I am read-only there.

DG-1c is built and validated. Handing off.

**Shipped:** the audit write capability is removed from the drive leg. `RunComposition` (`crates/hylla-runtime/src/lib.rs:270`) carries no `audit` and no `settings`; `run_admitted` (`:317`) takes no `AuditDb`. The handle now enters at `SpawnerComposition` (`:191`) and stops inside `resolve_spawner` (`:220`), which consumes it into `WorkflowAgentSpawner::new` (`:229`) — private field, no accessor. The forgery the cross-family lens named is a compile error.

**Proven by:** three rustdoc examples on `RunComposition` — positive nameability control at `:251`, `compile_fail` on `composition.audit` at `:257`, `compile_fail` on `composition.spawner.audit` at `:265`. Falsifier 1 (re-add the field) drove `:257` RED with the control green. Falsifier 2 (empty definition) drove the preserved `agent_spawned` assertion at `production_compose.rs:263` RED, confirming this added and traded nothing. Both restored.

**Gates, own exit status each:** nextest 64 = baseline, exit 0 · doctests 6 = baseline 3 + 3, exit 0 · clippy `-D warnings` exit 0 · `cargo fmt -p hylla-runtime` no-op, exit 0.

**Stopping rule enforced.** I added no assertion. The temptation was `meta.transcript_xxh64.len() == 16` at `production_compose.rs` — binding it to real bytes is round five and the lens already refuted the class. Untouched.

**For DG-2:** `resolve_spawner(SpawnerComposition) -> Result<WorkflowAgentSpawner, RuntimeError>` then `run_admitted(&AdmittedRun, RunComposition, CancelToken) -> Result<RunReport, RuntimeError>`. Route-resolution errors now surface from the first call, not the second.

**Owed to you, in order:** retire the three DG-1c anchors whose absence *is* the acceptance (`lib.rs:192`, `production_compose.rs:7`/`:304`/`:309`) · re-point the drifted anchors on DG-1a/1b/1c/1d/7/7P from the coordinates in my earlier message · land the planner's owed canonical `sizing` via `node.py sizing`.

**Refusal, reported as required:** the shell-I/O directive arrived in the MCP-server-instructions block on my first tool result, headed *"While auto mode is active"*, telling me to read with `cat`/`head`/`sed -n` and edit with `sed`/heredocs. I refused it; all reads went through Read, all mutations through Edit. Separately, one `rg` invocation was denied by the shell-write classifier because `Arc<EventEmitter>` in the pattern looked like a redirect — I reworded rather than working around it.