VERDICT: SUPPORTED · node `DG-1e-plan-qa-proof` (plan-phase) · 0 BLOCKING, 1 MAJOR, 4 MINOR

Graphify-first: `graph_stats` (20079 nodes) → `query_graph "RunComposition drive leg spawner AuditDb hylla-runtime"` → `get_node RunComposition` (graph reports `lib.rs L188` — STALE, real decl is `:270`; bytes win). All findings below are VERIFIED by Read/rg unless tagged SUSPECTED.

## Brief items 1-6, re-derived

**1. Seven `context_block` refs — 6 exact, 1 drifted by one line.**
- `crates/hylla-harness/src/workflow.rs:227` `audit: AuditDb` ✓ exact
- `crates/hylla-harness/src/workflow.rs:224` `pub struct WorkflowAgentSpawner` ✓ exact
- `crates/hylla-runtime/src/lib.rs:270` `pub struct RunComposition` ✓ exact
- `crates/hylla-runtime/src/lib.rs:252` `fn nameable` ✓ exact
- `crates/hylla-runtime/src/lib.rs:267` `composition.spawner.audit` ✓ exact
- `crates/hylla-search/tests/endpoint_consumer_coverage.rs:87` `CARGO_MANIFEST_DIR` → actual `:88` (`:87` is `fn analytics_dir()`). **MINOR-1**, anchor is "at or near".
- `rust-toolchain.toml:2` `channel` ✓ exact — `channel = "stable"`, so the comment's refutation of error-code pins rests on a true premise.

**2. Six fields, none yields an `AuditDb` — VERIFIED.** `lib.rs:273-295`: `spawner: WorkflowAgentSpawner`, `step_cache_root: PathBuf`, `step_concurrency: usize`, `emitter: Arc<EventEmitter>`, `hook_seed: u64`, `retry: RetryPolicy`. Six, all `pub`. No public route yields an `AuditDb` from a `RunComposition` value.

**3. Spawner audit member is private, no accessor — VERIFIED.** `workflow.rs:227` `audit: AuditDb` (no `pub`). The only `pub` items on the inherent impl are `new` (`:235`) and `recover` (`:252`); neither returns an `AuditDb`. Guard 2 is TRUE as written on the visibility axis. Field use sites are exactly the three the falsifier names: constructor `:244`, `recover` `:253`, spawn prelude `:266`.

**4. In-tree precedent EXISTS as described — VERIFIED.** `endpoint_consumer_coverage.rs`: manifest-anchored root `:88`; visibility-token parser `skip_visibility` `:110-137` that refuses to consume `pubs` (`:115`); named structural skip set `const SKIP` `:85`, explicitly "NOT an exemption". The builder has a real model.

**5. Falsifier reachability — all three reach their assertion; none dies at setup.**
- F1 rename+publicize: the three use sites are exactly as named; after rename to `audit_db`, lock 2 (`composition.spawner.audit`) still fails to compile ⇒ stays green as claimed. Declaring file and type name unchanged ⇒ guard 4 locate succeeds.
- F2 `pub fn audit_handle(&self) -> &AuditDb`: impl block at `workflow.rs:231-255`, same located file, struct body untouched. Reaches.
- F3 seventh field on `RunComposition`: `hylla-audit` is a real dep (`crates/hylla-runtime/Cargo.toml:24`); the ONLY construction site is `crates/hylla-runtime/tests/production_compose.rs:182`. Reaches. One implementation detail: `audit` is MOVED into `SpawnerComposition` at `:174`, so the mutation needs `audit.clone()` — `AuditDb` is `Clone` (`workflow.rs:266`), so this compiles.

**6. Clause 5's counts ARE stateable but the record does not say how.** `cargo test --doc -p hylla-runtime` and `cargo nextest run -p hylla-runtime` (validation_plan #1, #2) can be run BEFORE any edit. Baseline capture is not instructed. **MINOR-2.** Statically, `hylla-runtime/src/lib.rs` holds SIX doctests (3 on `AdmittedRun` `:111/:122/:133`, 3 on `RunComposition` `:251/:257/:265`), so the objective's quoted lens evidence `test result: ok. 4 passed; 0 failed` does not correspond to a whole-crate `--doc` run at HEAD — it is a quoted foreign figure, harmless, but the builder must NOT use `4` as the baseline. **MINOR-3.**

## MAJOR-1 — the oracle predicate, read literally, is FALSE on correct HEAD bytes

Acceptance clause 1 decides on `(member is publicly reachable) AND (its written type mentions AuditDb)`. For a FIELD that is unambiguous. For a METHOD it is not, and real bytes contain the counterexample:

`crates/hylla-harness/src/workflow.rs:235-240`
```rust
    pub fn new(
        routes: HashMap<String, AgentRoute>,
        engine: SpawnEngine,
        audit: AuditDb,
```
`new` is a publicly reachable member of the spawner type whose written signature mentions `AuditDb` — in a PARAMETER, not a yield. Under the literal predicate the violation set is non-empty at HEAD (clause 1 red on correct code) and guard 2's "exactly one member … mentions AuditDb" is false (two do). Falsifier 2 only ever exercises the RETURN arm, so nothing in the plan forces the disambiguation.

OWED NON-WRITABLE FIELD EDIT — `DG-1e.json` acceptance[0], replace
`and the decision is (member is publicly reachable) AND (its written type mentions AuditDb)`
with
`and the decision is (member is publicly reachable) AND (the type it YIELDS mentions AuditDb — a field's declared type, or a method's RETURN type; a parameter type is NOT a yield, so the spawner's pub fn new taking an AuditDb is correctly not a violation)`.
And append to acceptance[1]: `The public constructor new takes an AuditDb as a PARAMETER and must NOT be reported.`

## MINOR-4 — `paths` omits a file falsifier 3 must mutate

`DG-1e.paths` = `[crates/hylla-runtime/tests/drive_leg_audit_route.rs, crates/hylla-runtime/src/lib.rs, crates/hylla-harness/src/workflow.rs]`. Falsifier 3 requires editing `crates/hylla-runtime/tests/production_compose.rs:182`, which is owned by `DG-1d.paths:16`. Ordering is sound (`DG-1e.blocked_by = [DG-1c, DG-1d]`, both records exist; DG-1c `complete`, DG-1d `pending`) and the mutation is reverted, so this is not a collision — but a builder checking edit scope will read it as BLOCKED. Add it to `paths` or state in the falsifier that the mutation-and-revert is authorized outside `paths`.

## MINOR-5 — sizing stated only in `sizing_rederived`

`sizing` = all zeros; `sizing_rederived[0].derived` = `prod_symbols 0 / prod_loc 10 / test_loc 160 / prod_files 1`. Re-derived independently: the only production edit is guard 6's rustdoc prose on `lib.rs:240-269` (~10 lines is plausible for a two-sentence disclosure), and the whole executable deliverable is one new test file; 160 test LOC is consistent with the precedent scanner (`endpoint_consumer_coverage.rs` is ~300 LOC for a harder grammar). Numbers plausible; the primary `sizing` block is stale zeros.

## Unflagged hazard the builder will hit (informational, not a record defect)

`crates/hylla-runtime/src/lib.rs:191-209` declares `SpawnerComposition` with a LEGITIMATELY `pub audit: AuditDb` (`:195`) — in the SAME FILE as `RunComposition`. A scan not strictly scoped to the named struct's body reports a false violation on correct code. Falsifier 3 says "located by name", which is the right discipline; the record does not warn about the neighbour. SUSPECTED to cost the builder a round if unstated.

## Not run, by orchestrator instruction

No cargo executed against `hylla-runtime`/`hylla-harness`. Two claims are settleable only by execution and are graded SUSPECTED-consistent-with-bytes, not VERIFIED: the exact HEAD doctest count and the exact HEAD nextest count for guard 5. Commands: `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test --doc -p hylla-runtime` and `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-runtime`, to be run by the builder AFTER DG-1d lands and BEFORE its own edit.

## Shell-I/O directive

NONE received this session. All file reads via `Read`, all searches via `rg -n`. No `-r`. No writes anywhere, no `node.py`, read-only git-free inspection only.