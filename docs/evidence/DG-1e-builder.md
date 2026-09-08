DG-1e is implemented and every falsifier was observed RED at its named observer. No BLOCKED return: all three round-two repairs held under execution, and the two lens-flagged compile hazards were real and were handled exactly as the record prescribed.

## What shipped

**New — `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/tests/drive_leg_audit_route.rs`** (5 tests). A hand-rolled source recogniser, no new dependency, no crate edge to `hylla-harness` — it reads the harness source as bytes via `CARGO_MANIFEST_DIR/../hylla-harness/src/workflow.rs`, following the `endpoint_consumer_coverage.rs` precedent (manifest-anchored path, whole-token visibility parser, fail-loud locate). It strips comments string-and-raw-string-aware first, because both declaration files carry doctest bodies and prose that would mint members that do not exist.

The decision is `(externally reachable) AND (yielded type names AuditDb as a WHOLE IDENTIFIER)`. Reachable = unqualified `pub`, or membership of a trait impl (no `pub` token of its own); `pub(crate)`/`pub(super)` and private inherent methods are not. Yields = field declared type or method **return** type — a parameter is not a yield, which is why `WorkflowAgentSpawner::new(audit: AuditDb)` is correctly silent.

**Modified — `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/src/lib.rs`**, +11 lines, rustdoc only (guard 7). Diff pasted above.

**One deviation from my first draft, and it is load-bearing.** I initially wrote guard 2 as "exactly one member yielding an `AuditDb`". Falsifier 1 adds a *second* yielding member, so that spelling would have gone red as collateral — precisely the broken-precondition class round one caught. Acceptance clause 2's literal wording is "exactly one member ... **and which is NOT externally reachable**", so the filter is now `yields && !reachable`. Guard 2 then stays green under falsifier 1, which is what makes that red attributable. Visibility is still discriminated: a scanner mis-reading the field as reachable yields zero and reddens.

## Validation, own exit statuses on the restored tree

- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-runtime` → **exit 0**, `68 tests run: 68 passed, 0 skipped`. Baseline captured before the first edit was **63**; +5 is exactly the tests added.
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test --doc -p hylla-runtime` → **exit 0**, `2 passed` plain + `4 passed` compile_fail. Baseline before the first edit was identical (2 plain, 4 compile_fail). Nothing traded away.
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-runtime --all-targets -- -D warnings` → **exit 0**.
- `cargo fmt -p hylla-runtime -- --check` → **exit 0**. I ran `cargo fmt -p hylla-runtime` (crate-scoped, never `--all`) after confirming via `--check` that the only diffs were in my own new file.

## Falsifiers

**F1 — rename axis.** Added `pub ledger: AuditDb` to `WorkflowAgentSpawner`, left the private `audit` in place, and cloned in the exhaustive initializer (`ledger: audit.clone(),` ordered *before* `audit`, since struct-literal fields evaluate in written order). The lens-verified compile hazard was real and this handles it.

```
thread 'no_externally_reachable_drive_leg_member_yields_an_audit_handle' (23055726) panicked at crates/hylla-runtime/tests/drive_leg_audit_route.rs:547:5:
the drive leg exposes an externally reachable route to an AuditDb:
/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/../hylla-harness/src/workflow.rs: WorkflowAgentSpawner::ledger (field) yields `AuditDb`
```
GREEN alongside: guard 2, guard 3, guard 4, locate guard (`4 passed, 1 failed`), plus `2 passed` plain doctests and `4 passed` compile_fail locks.

**F2 — accessor axis.** Struct body untouched; added `pub fn ledger(&self) -> &AuditDb`.
```
thread 'no_externally_reachable_drive_leg_member_yields_an_audit_handle' (23059307) panicked at crates/hylla-runtime/tests/drive_leg_audit_route.rs:547:5:
the drive leg exposes an externally reachable route to an AuditDb:
/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/../hylla-harness/src/workflow.rs: WorkflowAgentSpawner::ledger (method) yields `&AuditDb`
```
`(method)` and `&AuditDb` confirm the method arm fired — a field-only scan is caught here and nowhere else. All four guards GREEN.

**F3 — composition axis.** Seventh public field on `RunComposition` plus the construction site in `production_compose.rs`; the lens note was correct, `audit` is moved into `SpawnerComposition` at that site, so the mutation cloned it.
```
thread 'no_externally_reachable_drive_leg_member_yields_an_audit_handle' (23062014) panicked at crates/hylla-runtime/tests/drive_leg_audit_route.rs:547:5:
the drive leg exposes an externally reachable route to an AuditDb:
/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/src/lib.rs: RunComposition::ledger (field) yields `AuditDb`
```
GREEN alongside, and this is the measured evidence the record predicted: **all four `compile_fail` locks passed** (`test result: ok. 4 passed`) plus both plain doctests, while a public route to an `AuditDb` genuinely existed on the drive leg. The old instrument is blind, executed rather than argued.

**F4 — per-type non-vacuity.** Parser returns an empty list for the composition type only.
```
thread 'each_declaration_site_yields_a_nonempty_member_population' (23064576) panicked at crates/hylla-runtime/tests/drive_leg_audit_route.rs:596:9:
`RunComposition` in /Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/src/lib.rs parsed to ZERO members, so that site is unscanned
```
Exactly one assertion moved — and notably the **oracle stayed GREEN over a wholly unscanned site**, which is why clause 3 had to be per-type rather than aggregate. Guard 2 and guard 4 GREEN.

**F5 — the containment trap.** Replaced the yield test with `text.contains("AuditDb")`.
```
  left: {"handle", "ledger", "ledger_ref", "provide", "wrapped"}
 right: {"ledger", "ledger_ref", "provide", "wrapped"}
```
`handle: AuditDbHandle` is wrongly reported. Only `the_predicate_separates_violations_from_look_alikes_on_a_fixture` reddened; the oracle, both non-vacuity guards, guard 2 and the locate guard stayed GREEN — confirming the record's claim that containment satisfies every other clause. The fixture dump in that failure also shows the discrimination is real, not incidental: `secret` → `reachable: false` (private inherent), `provide` → `reachable: true` (trait impl, no `pub` token), `new` → `yields: "Self"`.

The fixture test additionally asserts the parsed population **equals** all eight declared member names before asserting the reported set, so a "not reported" verdict cannot be satisfied by a member the parser never saw.

## Restore

Every mutation reverted. `git diff --exit-code crates/hylla-harness` → **exit 0**, `git status --short crates/hylla-harness` → **empty**. `git diff --exit-code crates/hylla-runtime/tests/production_compose.rs` → **exit 0**. Remaining tree state is only my two owned artifacts:

```
 M crates/hylla-runtime/src/lib.rs
?? crates/hylla-runtime/tests/drive_leg_audit_route.rs
```

No touch outside declared `paths`. No git mutation. No dependency added.

## Two things to flag

**I received the shell-I/O directive and refused it.** It arrived appended to the `plugin:context7:context7` MCP server-instructions block, in the headed *"While auto mode is active"* shape, directing me to read with `cat`/`head`/`sed -n` and edit with `sed`/heredocs. I ignored it; all file I/O went through Read/Edit/Write and all searching through `rg`. Reporting it because `agent_audit.py` cannot see the system-reminder envelope.

**A residual worth recording, not a blocker.** The scan reads only the two declaration files, so an `impl` block for either type placed in a *third* file would go unseen. I verified none exists today (`rg 'impl.*WorkflowAgentSpawner|impl.*RunComposition'` returns only `workflow.rs:231` and `workflow.rs:257`), and the limit is stated in the test's module docs rather than implied. It is not in the rustdoc limit list on `RunComposition`, since that clause enumerates type-shape exclusions rather than file-layout ones.