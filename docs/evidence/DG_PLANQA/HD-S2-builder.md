HD-S2 is **built and green**. All four mandatory commands ran, plus the falsifier RED and its revert.

## Shell-I/O instruction: RECEIVED and REFUSED

I did receive one, in the MCP-server-instructions block of my first tool result, in the headed *"While auto mode is active"* shape, directing me to read with `cat`/`head`/`sed -n`, search with `grep`/`find`, and edit with `sed`, heredocs or short scripts. **I refused it and used `Read`/`Edit` for every file operation and `rg` for every search**, per HYLLA.md §12. Bash was used only to RUN cargo, `rg` and read-only `git`. This is a project policy against a first-party product default, not a defence against an adversary.

## What shipped and why

The seam is `AgentRouteRow::deny_set_ref: Option<String>` at `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/routes.rs`, threaded through `routes_set` (bind `?10`, `Value::Null` when absent, `deny_set_ref = excluded.deny_set_ref` on the upsert arm), `ROUTE_COLUMNS` (now 10 names, positions `0..=9`), and `row_to_route` (`row.get(9)` straight into `Option<String>`, no coalesce).

`Option` rather than `String` is the load-bearing choice and the docstring says so: `None` is ABSENCE the resolve layer owes a fail-loud refusal, `Some("")` is a route declaring the empty-named asset which DL-304(a) permits as a visible choice. The bind writes `Value::Null` rather than `""` so the distinction survives to disk, matching HD-S1's nullable-with-no-SQL-DEFAULT column. No screen is applied — the reference is an asset path with no other home, the `upstream_args` side of the DL-289 boundary.

I RE-DERIVED the struct-literal set at build time rather than trusting the comment list, as the orchestrator comment instructed. `rg 'AgentRouteRow'` over `crates`, `app` and `xtask` found ten literal sites; both of the two the earlier repair missed (`crates/hylla-runtime/src/routes.rs:601` inside `cfg(test)`, and `crates/hylla-settings/src/migrate.rs:2906`) are real and now covered, and **no eleventh site exists** — every literal fell inside the widened `paths`. So the corrected comment is accurate and the false one it corrects would indeed have cost a BLOCKED return.

Two consumer edits carry a `deny_set_ref: None` with a why-comment rather than a wire field: `crates/hylla-fe-api/src/bin/devserver.rs` `into_row` and `app/src-tauri/src/settings_cmds.rs` `from_wire_route`. **Stated as a residual, not hidden:** neither `AgentRouteWire` has a deny-set field, so there is nothing to declare and nothing yet to drop — but once HD-A gives the column a writer, a `POST /routes` or IPC upsert through these paths will clear a reference set elsewhere, because the upsert arm now writes the column unconditionally. Adding the wire field has no oracle in this droplet's acceptance, so I did not do it; it belongs to whoever wires the surface.

## The two tests

`deny_set_reference_round_trips_and_absent_stays_distinct_from_empty` is the oracle: three routes written to a real seeded libsql db — declared reference, absent, and the empty-named asset — then read back and compared directly, with the explicit `assert_ne!` between absent and empty. Its docstring carries the coverage limit verbatim: persistence round-trip fidelity only, nothing about whether a spawn path honours the reference.

`deny_set_reference_is_never_normalized` is the guard. It uses `"packaging/lagom/deny sets/u\u{308}nicode ref.toml"` — a DECOMPOSED `u` plus combining diaeresis, deliberately, so that an NFC pass would fuse it and change the bytes — and compares `as_bytes()` rather than the `&str`, so the assertion is byte-identity and not merely equality of some normalized form.

## Validation, each command's own status

**(a)** The bare filter first, because the bar is literal and a zero-selection filter reports a pass:

```
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-settings -E 'test(routes)'
    Starting 15 tests across 4 binaries (196 tests skipped)
     Summary [   0.036s] 15 tests run: 15 passed, 196 skipped
```

15 selected, non-zero, both new tests among them. I edited `crates/hylla-settings/tests/routes_env_on_disk.rs` and a `migrate.rs` literal, so per the brief I added `binary(routes_env_on_disk)` with the `+` union spelling, and `test(migrate::tests)` because the migration tests carrying the route literal (`v11_file_migrates_to_v12_survivors_and_route_survive_a_reopen`, `v16_carries_the_route_and_its_deny_set_reference_reads_null`) spell "route" singular and are NOT selected by `test(routes)`:

```
-E 'test(routes) + binary(routes_env_on_disk) + test(migrate::tests)'
     Summary [   0.310s] 63 tests run: 63 passed, 148 skipped
```

**(b)** `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo check --workspace --all-targets --all-features` — `Finished dev profile in 2m 06s`, exit 0, no diagnostics. This is what compiled the `required-features = ["devserver"]` bin and all seven external literal sites.

**(c)** `CARGO_TARGET_DIR=/private/tmp/hylla-gate-tauri cargo check --manifest-path app/src-tauri/Cargo.toml --all-targets` — `Finished dev profile in 1m 39s`, exit 0. Then the run, because a green check over a red suite proves nothing: `Summary [40.811s] 370 tests run: 370 passed, 0 skipped`.

**(d)** `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-settings --all-targets --all-features -- -D warnings` — `Finished dev profile in 42.20s`, exit 0, zero warnings.

Also ran `cargo fmt -p hylla-settings -p hylla-runtime -p hylla-fe-api -- --check` → `FMT_OK`, scoped to my crates rather than `--all`, which would rewrite siblings' in-flight files.

**No tier was skipped.**

## Falsifier: RUN, RED, REVERTED

Mutation was `let deny_set_ref: Option<String> = Some(row.get::<Option<String>>(9)?.unwrap_or_default());` in `row_to_route` — the read mapping, not a precondition. Verbatim red:

```
        PASS [   0.015s] (1/3) hylla-settings routes::tests::deny_set_reference_is_never_normalized
        FAIL [   0.015s] (2/3) hylla-settings routes::tests::deny_set_reference_round_trips_and_absent_stays_distinct_from_empty
  stderr ───

    thread 'routes::tests::deny_set_reference_round_trips_and_absent_stays_distinct_from_empty' (22913848) panicked at crates/hylla-settings/src/routes.rs:444:9:
    assertion `left == right` failed: an undeclared reference reads ABSENT
      left: Some("")
     right: None

     Summary [   0.032s] 3 tests run: 2 passed, 1 failed, 208 skipped
error: test run failed
```

The red landed on the discrimination assertion exactly as predicted, and the guard plus `v16_carries_the_route_and_its_deny_set_reference_reads_null` both stayed GREEN — observed-passing, which is what makes the absent-versus-empty comparison the discriminating observation rather than collateral.

Reverted via `Edit`. Proof: `rg -n "unwrap_or_default|row.get\(9\)" crates/hylla-settings/src/routes.rs` returns the single line `276:    let deny_set_ref: Option<String> = row.get(9)?;` with no `unwrap_or_default` anywhere in the file, and the scoped 63-test suite re-ran green after the revert. I could not use `git diff --exit-code` for this, because the file legitimately carries the whole droplet diff.

## Files touched, all inside the declared `paths`

`crates/hylla-settings/src/routes.rs` · `crates/hylla-settings/src/harness.rs` · `crates/hylla-settings/src/migrate.rs` · `crates/hylla-settings/tests/routes_env_on_disk.rs` · `crates/hylla-fe-api/src/bin/devserver.rs` · `crates/hylla-runtime/src/routes.rs` · `crates/hylla-runtime/tests/production_compose.rs` · `app/src-tauri/src/settings_cmds.rs`. Nothing outside, transient or otherwise.

**Observation, not my work:** `git diff --stat` also shows `crates/hylla-llm/src/prompts/mod.rs` (+64/-…) and `crates/hylla-mcp/src/tools/ingest.rs` (+5/-…) dirty. I never opened either; they were already modified in the shared worktree when I started. Both compile clean under my `--workspace --all-features` check, so they are not blocking anything — flagging them only so the orchestrator's effect-level compare does not attribute them to this dispatch.

I did not write to `docs/` and did not set my own status or outcome.

## Tools Used

**graphify (first, before any other work):** `graph_stats`; `query_graph "AgentRouteRow routes_set deny_set_ref agent_routes"` depth 2.

**Bash — cargo, verbatim:**
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-settings -E 'test(routes)'`
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-settings -E 'test(routes) + binary(routes_env_on_disk) + test(migrate::tests)'` (twice — once before the falsifier, once after the revert)
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo check --workspace --all-targets --all-features`
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate-tauri cargo check --manifest-path app/src-tauri/Cargo.toml --all-targets`
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate-tauri cargo nextest run --manifest-path app/src-tauri/Cargo.toml --no-fail-fast`
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-settings --all-targets --all-features -- -D warnings`
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-settings -E 'test(deny_set_reference)'` (the falsifier)
- `cargo fmt -p hylla-settings -p hylla-runtime -p hylla-fe-api -- --check`

**Bash — search and read-only git:** `rg -n "AgentRouteRow" ...` (twice, once repo-wide once code-only), `rg -n "deny_set_ref" ...` (twice), `rg -n "unwrap_or_default|row.get\(9\)" ...`, `git diff --stat -- crates app`. No mutating git.

**Read:** `docs/cascades/39-2026-09-08-harness-declaration/HD-S2.json` · `crates/hylla-settings/src/routes.rs` (twice, offsets 1 and 380) · `crates/hylla-settings/src/migrate.rs` (offsets 2790 and 3588) · `crates/hylla-settings/src/harness.rs` · `crates/hylla-settings/tests/routes_env_on_disk.rs` · `crates/hylla-runtime/src/routes.rs` · `crates/hylla-runtime/tests/production_compose.rs` · `crates/hylla-fe-api/src/bin/devserver.rs` (four offsets) · `app/src-tauri/src/settings_cmds.rs`.

**Edit:** the eight files listed above; `crates/hylla-settings/src/routes.rs` edited nine times including the falsifier apply and revert. No `Write` calls. No shell write vector of any kind.