VERDICT: SUPPORTED · node PG-B4c-build-qa-proof · 0 BLOCKING, 0 MAJOR, 3 MINOR
Not recorded (per standing rules: no `docs/` writes, orchestrator lands outcome).

GRAPHIFY-FIRST: `graph_stats` (20079/51971) · `query_graph` · `get_node scan_signatures()` (L663) · `get_neighbors` (callers: `assert_walk_is_complete` L624, `guard_..._topic_parameter` L881, `a_parenthesised_generic_bound...` L776). Graph coordinates matched bytes; the record's own `context_blocks` 622/761 remain stale (already noted on the record).

DIFF READ: `git show cfb66fc0 -- crates/hylla-llm/src/prompts/mod.rs` = `+53 -11`, entirely inside `#[cfg(test)]` (module opens L492). Tree clean for hylla-llm; only unrelated `crates/hylla-runtime/tests/production_compose.rs` is modified (sibling WIP, not my scope, not red for me).

GATE OUTPUT (all `CARGO_TARGET_DIR=/private/tmp/hylla-gate`, `-p hylla-llm` only)
```
Summary [  11.080s] 76 tests run: 76 passed, 2 skipped
```
```
running 2 tests
test crates/hylla-llm/src/prompts/mod.rs - prompts::lookup (line 396) ... ok
test crates/hylla-llm/src/prompts/render.rs - prompts::render::checked_render (line 34) ... ok
test result: ok. 2 passed; 0 failed
running 3 tests
test crates/hylla-llm/src/guard.rs - guard::GuardConfig (line 44) - compile fail ... ok
test crates/hylla-llm/src/prompts/mod.rs - prompts::lookup (line 382) - compile fail ... ok
test crates/hylla-llm/src/batch.rs - batch::BatchLimits (line 27) - compile fail ... ok
test result: ok. 3 passed; 0 failed
```
`clippy exit=0`. Builder's 76/2 vs 75/75/2 baseline, 2 doctests + 3 compile_fail incl. arity lock at `mod.rs:382` — CONFIRMED, all three numbers.

CLAUSE 1 — SUPPORTED. `scan_signatures(code: &str)` `mod.rs:663`; `assert_walk_is_complete(code: &str)` `:623-630` derives BOTH sides from the parameter (`:624` inspected, `:625` `code.matches("fn ").count()`). `both_counts_follow_the_input_never_a_constant` `:632-653` drives two synthetic regions of size 3 (`:637`) and 1 (`:646`). Production literal re-derived independently: exactly **9** `fn ` in the pre-`#[cfg(test)]` region after `//`-leading lines are dropped (L110, 139, 176, 213, 242, 281, 308, 333, 400) — so `let declared = 9` gives `3 != 9`, RED. VERIFIED statically; the executed red is SUSPECTED-corroborated, not re-run (I hold no `Edit`).

CLAUSE 2 — SUPPORTED. No floor anywhere in `:623-630` (equality, not `>=`). Three loud parse exits each naming `line`/`byte`: `:718-720` (unbalanced `>`), `:728-730` (no param list), `:749-751` (unbalanced `)`). `FORBIDDEN_PARAM_WORDS: [&str; 4]` `:554` = `["topic","profile","domain","subject"]`, positive control repeats exactly those four `:935-941`. Benign-bound discrimination `:796-798` `(1, None)`, plus the r#/double-space benign pair `:830-837`. Production region equality at `:929`. Falsifier-2's pasted panic location `mod.rs:936:13` is BYTE-EXACT against the current tree.

CLAUSE 3 — SUPPORTED, and the stated limit is TRUE. Traced every phrase of `:881-909` against `:667-753`: literal `"fn "` token `:667`; whitespace skip `:686`; `r#` allowance `:687-692`; name to first non-alnum/non-`_` `:693-695`; balanced `<..>` with `'>' if prev != '-'` `:706`; first balanced `(..)` as PARAMS `:727-753`; `to_ascii_lowercase` + `contains` `:559-564`. I hand-traced the block-comment mechanism the builder corrected: for `"fn /*x*/ f<F: Fn(&str)…"` `name_end=0` at the `/`, `after_name=0`, `rest.starts_with('<')` is FALSE (sees `/`), so `params_from=0` and the bound's own `(` is taken — the comment's stated cause is the real one, and the old "its own text is taken as the name" was false. Attempted to exceed the limit: a comment between NAME and bound (`fn f /*x*/ <…>(topic)`) also escapes — the comment already names that tail as open-ended, so the statement does not overstate. Per ruling (b) no further spelling reported as a defect.

PINNING TEST FIRES (the claim the brief flagged). `the_stated_residuals_are_the_recogniser_s_real_behaviour` `:840-871`: assert 1 `:851-855` goes RED if the block-comment hole closes (`(1,None)` → `(1,Some(("topic",…)))`); assert 2 `:856-860` goes RED if PARAMS stops being the bound's paren; assert 3 `:865-869` goes RED if `fn\t` becomes a token (0→1). Three of four assertions discriminate. VERIFIED by construction.

FINDINGS
1. MINOR — `mod.rs:870` `assert_eq!(tabbed.matches("fn ").count(), 0, …)` asserts a property of the test's OWN literal, not of the recogniser; it can never fail. Documentation dressed as a lock. Harmless (the sibling `scan_signatures(tabbed) == (0,None)` at `:865-869` carries the real discrimination), but it is the same inert-assertion class one level down.
2. MINOR — falsifier-1's pasted panic location `mod.rs:627:9` does not match the current `assert_eq!` at `:626:9`; consistent with the mutation being INSERTED above L625 rather than replacing it. Falsifier-2's `:936:13` matches exactly, so the discrepancy is a paste artefact, not a fabricated red. Not independently re-runnable by a read-only lens.
3. MINOR — sizing drift already recorded by the orchestrator (`test_loc` 50 recorded / 53 measured); I re-derive 53 insertions, 11 deletions, 0 prod LOC, 0 prod symbols, 0 prod files from `git show cfb66fc0`. Matches. Reported as telemetry, never a finding on its own (DL-241).

SHELL-I/O DIRECTIVE: I received NONE this session. Reads via `Read`, searches via `rg -n` (never `rg -r`), Bash only for cargo and read-only `git`/`rg`.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-llm/src/prompts/mod.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/PG-B4c.json`