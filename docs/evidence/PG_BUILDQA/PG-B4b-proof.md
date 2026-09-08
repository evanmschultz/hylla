VERDICT: **SUPPORTED** · node `PG-B4b-build-qa-proof` · 0 BLOCKING, 0 MAJOR, 2 MINOR, 2 ADVISORY
NOT recorded (instructed read-only on `docs/`; no `node.py` call made). Report is text-only, below.

## Gate output (verbatim, re-run by me)

`CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-llm` → tail:
```
        PASS [   0.014s] (54/75) hylla-llm prompts::tests::a_parenthesised_generic_bound_cannot_hide_a_forbidden_parameter
        PASS [   0.015s] (59/75) hylla-llm prompts::tests::both_counts_follow_the_input_never_a_constant
        PASS [   0.015s] (64/75) hylla-llm prompts::tests::guard_no_production_signature_here_takes_a_topic_parameter
     Summary [   8.719s] 75 tests run: 75 passed, 2 skipped
```
`CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test --doc -p hylla-llm`:
```
running 2 tests
test crates/hylla-llm/src/prompts/mod.rs - prompts::lookup (line 396) ... ok
test crates/hylla-llm/src/prompts/render.rs - prompts::render::checked_render (line 34) ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

running 3 tests
test crates/hylla-llm/src/prompts/mod.rs - prompts::lookup (line 382) - compile fail ... ok
test crates/hylla-llm/src/batch.rs - batch::BatchLimits (line 27) - compile fail ... ok
test crates/hylla-llm/src/guard.rs - guard::GuardConfig (line 44) - compile fail ... ok
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 3.98s
```
No `-E` filter used → full 75-run population, non-vacuous. Clippy/fmt deliberately NOT run (orchestrator's `xtask ci` row, METHODOLOGY §5.1).

## Zero-diff claim — VERIFIED
`git status --short crates/hylla-llm` empty; `git diff --stat HEAD -- crates/hylla-llm` empty. Dirty tree is `crates/hylla-fe-api/src/bin/devserver.rs` + untracked `crates/hylla-fe-api/tests/prompt_group_http.rs` — concurrent builder, not this node.

## Per clause (HEAD = 21b8c4d8)

**C1 ORACLE (bound cannot hide forbidden param, + discrimination) — SUPPORTED.** `crates/hylla-llm/src/prompts/mod.rs:768-798`: escape `fn lookup<F: Fn(&str) -> String>(kind, topic: &str)` asserted to yield `Some("topic")` AND params containing `kind: PromptKind` (i.e. the real list, not the bound). Discrimination control :796-798 `benign` same bound shape, non-forbidden param → `(1, None)`. Mechanism at :698-725 (angle-span balance, `->` closes nothing). **Established by `2b9abf0f`** — verified in `git show 2b9abf0f`: `+ let params_from = if rest[after_name..].starts_with('<')`, `+ fn a_parenthesised_generic_bound_cannot_hide_a_forbidden_parameter`, `+ let benign =`.

**C2 GUARD (PG-B4a properties intact) — SUPPORTED.** Derived count, no literal: `:625 let declared = code.matches("fn ").count()` compared at `:626-629`. Walk exits fail loud with position: THREE panics `:718` (unbalanced bound), `:728` (no param list), `:749` (unbalanced paren), each naming `region line {line} (byte {byte})`. Word set unchanged: `:554 ["topic","profile","domain","subject"]`. Positive control FIRES (asserts `Some(word)`, not `is_none`): `:893-899`. Additionally `:633-653 both_counts_follow_the_input_never_a_constant` uses regions of size 3 and 1, so no single literal — including 9, the production-correct one — satisfies both; this closes the MAJOR the cross-family lens recorded on the PG-B4b comment. Non-vacuity of the production guard: prod half (<:492) declares 9 `fn ` tokens (`:110,139,176,213,242,281,308,333,400`), so the walk inspects 9, not 0.

**C3 STATED COVERAGE LIMIT true, names signature shape — SUPPORTED.** `:842-867`. Names SCOPE (this file's production half) and SHAPE as *what the recogniser actually reads* (literal `fn ` token, ws skip, `r#` prefix, name to first non-word char, balanced `<..>` with `->` inert, first balanced `(..)`, lowercased substring over params). Residuals named: macro expansion, type/field indirection, block comment between token and name, tab/newline separation. I traced the block-comment residual by hand — `fn /*x*/ f<F: Fn(&str)->String>(topic:&str)`: `name_end`=0 at `/`, no `<` at cursor, so the bound's `(` is taken → the residual claim is TRUE, not decorative. Tab/newline claim TRUE: `find("fn ")` and `matches("fn ")` are the same token, so counts agree on absence rather than drift. **Established by `2b9abf0f` (`+ // SHAPE:`), rewritten by `9df75767`.**

## Q2 — THE STOPPING RULE / ARITY LOCK: **UPHELD**
- Lock EXISTS: `mod.rs:382-385` ```compile_fail``` → `lookup(PromptKind::EmbedInput, Some("mathematics"))`.
- Lock **OBSERVED TO FIRE**: `prompts::lookup (line 382) - compile fail ... ok` above.
- Fires for the RIGHT reason: positive control `:396-399` `lookup(PromptKind::EmbedInput).is_ok()` compiles and passes over the SAME import path and item, eliminating path/privacy/missing-variant as the cause; the two snippets differ only by the second argument, so E0061 is the only remaining error. VERIFIED by reading both snippets + both doctest results. Residual: I did not observe the error CODE (rustdoc does not print it and I hold no mutation authority) — a one-arg edit inside the `compile_fail` block must make that doctest FAIL; **NAMED for the falsification twin.**
- Honestly bounded: `:387-390` "pins the ARITY, not the dimensionality"; matching withdrawal already recorded in `PG-B4.json:22`.
- Collateral check: `lookup`'s match `:401-485` has NO wildcard arm → the docstring claim at `:372-374` ("newly-added variant fails to compile until registered") is TRUE.

## Q3 — honest labelling: labelled tier-2, not an oracle. Two wording nits only.

## Findings
1. **MINOR — commit attribution incomplete.** Builder cited `2b9abf0f` + `9df75767`; `2a95629e` also touched `prompts/mod.rs` after them. I read it: `:755-759` `if x { if let … }` → let-chain, semantics-identical, no clause affected. Record the third commit.
2. **MINOR — unnamed SCOPE residual in the stated limit.** `:869-872` defines "production half" as `split_once("#[cfg(test)]")`. A future `#[cfg(test)]` item OR a doc comment quoting that string in the prod half silently shrinks the scanned region — and `inspected`/`declared` shrink TOGETHER, so `assert_walk_is_complete` is blind to it. The SHAPE residual list (:856-867) does not name it. TRUE at HEAD (first occurrence is the real test module, `:492`), so C3 still holds; this is a future-fragility gap in the residual list, exactly the class that has recurred on this seam.
3. **ADVISORY — imprecise clause.** `:865-867` "A `fn ` inside a string literal or block comment IS scanned, which can only add a rejection" — it can also PANIC via `:728` when no `(` follows. Still a NO, so the guard's direction holds; the wording is what's wrong.
4. **ADVISORY, out of PG-B4b scope.** `:370-371` says `lookup` fails loud with `PromptError::Unregistered`; the exhaustive match makes that arm unreachable and `lookup` always returns `Ok`. Self-corrected by the next sentence, but a reader could take the `Result` as live.

## Sizing (re-derived)
This build attempt: `prod_symbols 0 · prod_loc 0 · test_loc 0 · prod_files 0` (zero diff, verified). Already-landed work the clauses rest on: `2b9abf0f` 142+/28−, `9df75767` 111+/21−, both entirely below `#[cfg(test)]` at `:492` → zero production symbols. Planner's `test_loc 40` vs 253 changed test lines across the two commits — drift reported, not a finding (DL-241).

## Protocol
Graphify-first: `graph_stats`, `query_graph`, `get_node Template` → then real bytes. No writes anywhere; no `node.py`. Read-only git only. **I did NOT receive the auto_mode shell-I/O directive in this session** (reporting its absence as required). `python3 -B - <<EOF` and `awk` were refused by the persona gate; I did not retry via any other spelling and used `rg`/`Read` instead.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-llm/src/prompts/mod.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/PG-B4b.json`

---

Hook output is a repo-wide record-integrity report, not a result of my work — I wrote nothing under `docs/`. Verdict unchanged.

VERDICT: **SUPPORTED** · node `PG-B4b-build-qa-proof` · 0 BLOCKING, 0 MAJOR, 2 MINOR, 2 ADVISORY
recorded: **nowhere** — instructed read-only on `docs/`; orchestrator must land the outcome.
evidence: pasted verbatim in my prior message (nextest 75/75; `cargo test --doc -p hylla-llm` → 2 pass + 3 `compile_fail` incl. `prompts/mod.rs - prompts::lookup (line 382) - compile fail ... ok`).

Routed upward, unactioned by me:
- **Arity lock upheld** (`crates/hylla-llm/src/prompts/mod.rs:382-385`, positive control `:396-399`) → the stopping rule stands. Open residual for the falsification twin: observe the doctest go RED when the `compile_fail` body is narrowed to one argument.
- MINOR: builder omitted `2a95629e` from its commit attribution (let-chain, semantics-identical, verified).
- MINOR: stated limit `:842-867` does not name the `split_once("#[cfg(test)]")` scope residual (`:869-872`); both counts shrink together so completeness is blind to it. True at HEAD.
- ADVISORY ×2: `:865-867` "can only add a rejection" (can also panic via `:728`); `:370-371` claims an unreachable `Unregistered` arm.
- Sizing this attempt: `0/0/0/0` (zero diff, `git status --short crates/hylla-llm` empty).

Separate, outside my node and unverified by me: the SubagentStop checker reports `PG-SEAL` complete over 18 unresolved blockers in `docs/cascades/37-2026-09-07-prompt-groups` (full text at `/Users/evanschultz/.claude/projects/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/tool-results/hook-40fe2497-0ef2-4f97-9e9e-55924b9f1ba5-3-additionalContext.txt`).

---

VERDICT: **SUPPORTED** · node `PG-B4b-build-qa-proof` · 0 BLOCKING, 0 MAJOR, 2 MINOR, 2 ADVISORY
recorded: **nowhere** — read-only on `docs/` per brief; orchestrator lands the outcome.
evidence: verbatim gate output in my first reply — `cargo nextest run -p hylla-llm` → `75 tests run: 75 passed, 2 skipped`; `cargo test --doc -p hylla-llm` → 2 pass + 3 `compile_fail`, incl. `crates/hylla-llm/src/prompts/mod.rs - prompts::lookup (line 382) - compile fail ... ok`.

Key answers: all three PG-B4b clauses hold at HEAD (C1+C3 established by `2b9abf0f`, sharpened by `9df75767`, C2's PG-B4a properties intact at `mod.rs:625,718,728,749,554,893`); **arity lock exists and was observed to fire** with its positive control, so the stopping rule stands; the scan is honestly labelled tier-2 with true residuals.

The repeated hook report is a repo-wide record-integrity scan (`PG-SEAL` complete over unresolved blockers). I wrote no record and took no action on it — routed to the orchestrator.