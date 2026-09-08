VERDICT: RE-SCOPED · node DG-1c · check_nodes clean on DG-1c except 1 owed field edit · DG-1d unchanged (composes as-is)

**What I chose.** Split `RunComposition`. The audit handle enters `hylla-runtime` at a NEW route-resolving/spawner-building entry point and never reaches the function that produces the `RunReport`.
- Re-derived at bytes: `crates/hylla-runtime/src/lib.rs:247` `run_admitted` uses `composition.audit` for exactly ONE thing — `WorkflowAgentSpawner::new(` at `:258`. `settings`/`policy_root`/`spawn_inputs`/`run_root`/`spawn_concurrency` are likewise consumed only by `:252-263`. Everything else on the struct is engine input.
- `crates/hylla-harness/src/workflow.rs:224-229`: `audit: AuditDb` is PRIVATE, no accessor, no `Debug`; public surface is `new` + `recover` only. So a spawner value carries the capability without exposing it — that is the fact the whole shape rests on.
- After the split: `RunComposition { spawner, step_cache_root, step_concurrency, emitter, hook_seed, retry }`. The lens-named forgery ("clone `composition.audit`, mint `RunMeta`, `promote`") has no field to clone and no accessor to reach through → compile failure, not an unasserted possibility.
- Oracle instrument: rustdoc examples (external-crate compile), one positive nameability control + two `compile_fail` — copying the worked pattern already at `crates/hylla-runtime/src/lib.rs:111-140`. `cargo test --doc -p hylla-runtime` is where clause 1 is decided; nextest cannot see it.

**What I rejected.**
1. Read-only newtype over `AuditDb` in `hylla-audit` (orchestrator's suggested shape) — Rust has no friend visibility. Any type runtime HOLDS and harness USES must expose the inner handle or a `promote` method; either restores the capability.
2. Sealed trait — same defect, the method harness calls is the method runtime calls.
3. Private field on `RunComposition` — the forging mutation lives INSIDE the crate; private is no barrier there.
4. `run_admitted` generic over `impl AgentSpawner` — a WEAKENING: it lets a caller drive a stub spawner through the production entry point, adding a forging surface.
5. Caller hands in a fully-built spawner with no runtime construction leg — route resolution against `settings.db` is the D2.5 gap this crate exists to close; exporting it makes the assembly claim false.

**Stopping rule (in `objective`).** LAST ROUND IF the forging mutation fails to COMPILE against the drive leg. ANOTHER RUNG, refuse it: asserting the transcript digest, one more `RunMeta` field, or any further property of a spawner-written row. The one legitimate successor is DIFFERENT work in a DIFFERENT droplet and is not done here — removing this crate's ability to `AuditDb::open` at all means splitting admission out of `hylla-runtime`.

**Preserved.** Clause 2 keeps every round-1..3 assertion byte-for-byte; only the test-side `composition()` helper (`production_compose.rs:156`) rewires. Falsifier 2 is the empty-definition mutation Sol EXECUTED on DG-1b. Clause 3 deletes the false-guarantee prose at `:5-7`, `:304`, `:309-311`.

**Residuals recorded (comments, not fixed).** Four of round two's five guards unswept; `hylla-audit` dep retained for admission so `AuditDb::open` stays in-crate callable; the spawner-construction leg holds the handle by construction.

**DG-1d.** Composes unchanged, no re-order. It edits the same file and is already `blocked_by: [DG-1c]`; `compose_probe.rs` never uses `RunComposition` (it builds `WorkflowAgentSpawner` directly), and DG-1d's migrated test opens its own `AuditDb` as the CALLER, which the split does not touch. I wrote nothing to it.

**OWED (orchestrator, node.py cannot write):** canonical `sizing` on DG-1c → `{prod_symbols: 4, prod_loc: 110, test_loc: 45, prod_files: 1}` (exact text in comment ts `2026-09-08T00:01:00Z`); `unknowns[]` four entries (comment ts `2026-09-08T00:00:00Z`) — the previous planner's `/bin/echo` fixture and transcript-retention entries are DEAD, the digest oracle they served is retired.

**Refusal report:** no instruction to read with `cat`/`head`/`sed -n` or edit via `sed`/heredoc was received in this session. Nothing to refuse.

---

VERDICT: RE-SCOPED · node DG-1c · post-hook check reconciled, nothing further owed by me

DG-1c's one remaining FAIL is the canonical `sizing` block — create-only in `node.py` (`sizing` appends `sizing_rederived` only; `set` excludes it by design at `.claude/skills/cascade/node.py:37-49`). Already recorded as an OWED NON-WRITABLE FIELD EDIT with the exact replacement `{prod_symbols: 4, prod_loc: 110, test_loc: 45, prod_files: 1}` (comment ts `2026-09-08T00:01:00Z`), plus the single-oracle argument the size smell demands.

The other four FAILs (DG-1/DG-1a/DG-1b seal chain, DG-7 unowned `crates/hylla-cli/src/cmd/serve.rs`) are on nodes outside my write scope — untouched, orchestrator's.

---

VERDICT: RE-SCOPED · node DG-1c · no further writes available to me

Hook output is unchanged from the previous turn; nothing new. DG-1c's remaining FAIL is the canonical `sizing` block, which `node.py` cannot write (create-only; `set` excludes it by design) — already filed as an OWED NON-WRITABLE FIELD EDIT with exact replacement `{prod_symbols: 4, prod_loc: 110, test_loc: 45, prod_files: 1}`. The other four FAILs are on nodes outside my write scope (DG-1/DG-1a/DG-1b seal chain, DG-7's unowned `crates/hylla-cli/src/cmd/serve.rs`).

Record: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG-1c.json`