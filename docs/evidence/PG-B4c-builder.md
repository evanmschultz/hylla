Shipped: clause 3 only — the residual statement corrected to what execution actually shows, plus a test that pins that statement to the code. Clauses 1 and 2 were already satisfied on disk before I touched anything, and I have executed evidence for both.

**I RECEIVED AND REFUSED THE SHELL-I/O DIRECTIVE.** It arrived in this session's MCP-server-instructions block, in the headed *"While auto mode is active"* shape, telling me to read with `cat`/`head`/`sed -n`, search with `grep`/`find`, and edit with `sed`/heredocs/short scripts, falling back to the dedicated tools only when Bash cannot do the job. I refused it and used `Read`/`Edit`/`rg` throughout, per HYLLA.md §12; the one `Write` I did make (`count_prod.py`) went to the scratchpad and was executed as `python3 -B <file>`, never `python3 -c`.

**Line-number drift, re-derived.** The brief hinted `fn scan_signatures` at `mod.rs:622` and the `SHAPE` limit at `:761`. Neither held: graphify put `scan_signatures()` at L663 and the bytes confirm it; the `SHAPE` comment began at L848 pre-edit. What sits at 622 today is the `assert_walk_is_complete` doc comment, and at 761 the resume-past-the-token comment inside the walk. The record's own `context_blocks` carry the same stale coordinates.

**The finding that shapes this droplet: PG-B4b overshot into PG-B4c.** Commit `9df75767` ("test(llm): the signature scan reaches the identifier it must read"), which is PG-B4c's declared blocker, already introduced `assert_walk_is_complete` deriving *both* counts from its parameter, and `both_counts_follow_the_input_never_a_constant` driving the shared recogniser with two synthetic regions of size 3 and 1. That is precisely PG-B4c's clause 1. It also rewrote the `SHAPE` comment and named the block-comment residual, which is most of clause 3. So the state I inherited already answered clauses 1 and 2, and the only genuine remaining defect was that the *mechanism* the residual statement gives is wrong. I did not build clause 1 over again; I verified it by running its falsifier, which is the evidence the record was missing.

**Why clause 3 needed a real edit.** The inherited sentence read: *"a BLOCK COMMENT between the token and the name, whose own text is taken as the name so a following parenthesised bound is again read as the parameter list."* The first half is false. I probed it by execution rather than by reading: a temporary test in the file panicking with the recogniser's return. `scan_signatures("fn /*x*/ f<F: Fn(&str) -> String>(topic: &str) { }")` returned `(1, None)` — the hole is real — and the discriminating variant `"fn /*x*/ f<F: Fn(&topic) -> String>(kind: K) { }"` returned `(1, Some(("topic", "&topic")))`, which names the span actually read. The comment's text is *not* taken as the name: the name scan stops at the comment's opening `/` and yields an EMPTY name, then the `starts_with('<')` test sees that same slash rather than a bound, so the bound is never skipped at all, and the bound's own `(` becomes PARAMS. The corrected comment states that, generalises the position from "between the token and the name" to "anywhere between the token and the parameter list" (a comment between the name and its bound escapes by the same mechanism), records the open-ended tail as open-ended, and says the residuals are permanent by ruling with the arity lock named as the real protection. I also corrected the trailing sentence: a stray `fn ` with no following `(` produces a loud parse stop, not only a rejection.

**And why prose alone would have been inert.** A limit comment is a claim about bytes with nothing checking it — the exact class that has now overstated twice on this same seam. `the_stated_residuals_are_the_recogniser_s_real_behaviour` pins the claim: it asserts the block-comment spelling still escapes, that PARAMS is still the bound's parenthesis, and that a tab-separated `fn` is neither inspected nor declared. It does not want the holes; closing one turns it red, which is the signal to rewrite the comment rather than leave it lying. I proved it is not vacuous by mutating `scan_signatures` to skip a leading block comment and observing it RED with `left: (1, Some(("topic", "topic: &str")))` against `right: (1, None)`, then reverting.

**Falsifier 1, run and observed RED** — the production `fn ` count is 9, derived by script over the pre-`#[cfg(test)]` region with `//`-leading lines stripped, matching the record's "nine declarations". Mutation `let declared = 9;` in `assert_walk_is_complete`:

```
thread 'prompts::tests::both_counts_follow_the_input_never_a_constant' (22930123) panicked at crates/hylla-llm/src/prompts/mod.rs:627:9:
assertion `left == right` failed: signature scan inspected 3 of the 9 `fn` declarations the region holds — it stopped early
  left: 3
 right: 9

Summary [   0.010s] 1 test run: 0 passed, 1 failed, 77 skipped
```

Selection count 1. This is the mutation the cross-family lens previously observed staying GREEN; it is RED now, on bytes PG-B4b landed.

**Falsifier 2, run and observed RED**, dropping `"subject"` from `FORBIDDEN_PARAM_WORDS` (array `[&str; 4]` → `[&str; 3]`). Selection count 2, and clause 1 stayed green in the same run, so strengthening and non-weakening remain independently observable:

```
PASS [   0.009s] (1/2) hylla-llm prompts::tests::both_counts_follow_the_input_never_a_constant
FAIL [   0.010s] (2/2) hylla-llm prompts::tests::guard_no_production_signature_here_takes_a_topic_parameter

thread 'prompts::tests::guard_no_production_signature_here_takes_a_topic_parameter' (22935780) panicked at crates/hylla-llm/src/prompts/mod.rs:936:13:
assertion `left == right` failed: the forbidden set no longer rejects "subject" — the guard was narrowed
  left: None
 right: Some("subject")

Summary [   0.010s] 2 tests run: 1 passed, 1 failed, 76 skipped
```

I ran the compound filter `test(a) + test(b)`, not `test(a|b)`, and checked the selection count.

**Every mutation reverted, proven.** After each of the three mutations and the probe I restored by `Edit` and re-checked: `git diff --exit-code` returned clean after the probe (`RESTORED-CLEAN`), and a targeted `rg` for every falsifier remnant — `let declared = 9`, `[&str; 3]`, `tmp_probe`, the block-comment skip — exits 1 with no hits. The surviving diff is `+53 -11`, entirely inside the `#[cfg(test)]` module.

**Validation, each with its own exit status.** `cargo nextest run -p hylla-llm` under `CARGO_TARGET_DIR=/private/tmp/hylla-gate`: exit 0, 76 run, 76 passed, 2 skipped (baseline before my edit was 75/75/2 — the one new test). `cargo test --doc -p hylla-llm`: exit 0, 2 doctests plus 3 `compile_fail` including the arity lock at `mod.rs:382` — the lock the ruling names as the real protection is intact. `cargo clippy -p hylla-llm --all-targets --all-features -- -D warnings`: exit 0. I also ran `cargo fmt -p hylla-llm -- --check`, exit 0, scoped to the crate rather than `--all`. **Skipped tiers, named:** no workspace run, no coverage, no `xtask ci`, no `--manifest-path app/src-tauri`, no e2e — all the orchestrator's row, and I touched no `pub` signature, no enum variant and nothing the devserver consumes, so the two blind surfaces are not implicated. I ran nothing against `hylla-settings`, `hylla-runtime`, `hylla-harness` or `app/src-tauri`.

**Two things the orchestrator should weigh.** First, whether PG-B4b's overshoot means PG-B4c's clauses 1 and 2 should be graded against `9df75767` rather than my diff — my contribution to them is evidence, not code. Second, the 2 skipped tests in `hylla-llm` are pre-existing env-gated ignores I did not investigate; they were skipped identically at baseline.

Only file edited: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-llm/src/prompts/mod.rs`. No touch outside the declared `paths`, transient or otherwise, other than the scratchpad script at `/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/count_prod.py`. I wrote nothing under `docs/` and recorded no outcome.

## Tools Used

Cargo, verbatim, in order:
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-llm` (baseline; 75 passed)
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-llm -E 'test(tmp_probe_block_comment)'` (×2, probe)
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-llm` (post-edit; 76 passed, ×2)
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test --doc -p hylla-llm` (×2)
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-llm --all-targets --all-features -- -D warnings` (×2)
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-llm -E 'test(both_counts_follow_the_input_never_a_constant)'` (falsifier 1)
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-llm -E 'test(guard_no_production_signature_here_takes_a_topic_parameter) + test(both_counts_follow_the_input_never_a_constant)'` (falsifier 2)
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-llm -E 'test(the_stated_residuals_are_the_recogniser_s_real_behaviour)'` (lock discrimination)
- `cargo fmt -p hylla-llm -- --check`

Graphify: `graph_stats`; `query_graph "scan_signatures prompt registry key arity lock hylla-llm prompts"`.

Read: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/PG-B4c.json`; `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-llm/src/prompts/mod.rs` (offsets 550-899, 899-913).

Edit (all on `crates/hylla-llm/src/prompts/mod.rs`): probe insert, probe variant, probe removal, residuals comment rewrite, residual-lock test insert, falsifier-1 apply + revert, falsifier-2 apply + revert, block-comment-skip mutation apply + revert.

Write: `.../scratchpad/count_prod.py`.

Read-only git: `git status --short`, `git log --oneline -6 -- <path>`, `git show --stat 9df75767`, `git show 9df75767 -- <path>`, `git diff`, `git diff --stat`, `git diff --exit-code`. `rg` for locating and for the remnant check.