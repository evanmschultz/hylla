VERDICT: SUPPORTED (pass) · node `PG-B5a1-build-qa-proof` · 0 BLOCKING, 0 MAJOR, 2 MINOR, 2 INFO
**NOT RECORDED** — brief forbids any `docs/` write incl. `node.py`; node stays `pending`, orchestrator owes the landing.

## CENTRAL QUESTION — RANGES, not enumerates

**Population (P2, named):** every string `s` with `s.split_once('.') == Some(("code", _))`. Production emitter set P1 ⊆ P2, verified at bytes: `crates/hylla-ingest/src/builder/code.rs:700` `format!("code.{}", block.kind)` and `:1004` `format!("code.{family}")` — prefix is literally `code`, suffix is bage's outline kind, open.

**Why it ranges:** `namespace_fallback_key` (`prompts.rs:97-100`) is a pure string derivation — `split_once('.')` + `format!`, **no list consulted**. `resolve_node_type:238-243` builds `keys = [raw, "code.*"]`; `:245-261` returns on the first key any layer holds. Behaviour is **parametrically uniform in the suffix** — the suffix is never inspected. Given the `code.*` entry at `:73`, no member of P2 can miss. Totality is a property of the ARM, exactly as the objective claims. Tier: RANGES, structural.

**The test at :394 is a GUARD, not the ranging instrument.** 3 constructed subjects (`zqv_wxyz`, run-time concat, declaration-derived `concatenated` at `:405-409`). The universal is carried by the production code path I read, not by the sample. Docstring `:389` "RANGES STRUCTURALLY" is defensible (nothing sampled from a list) but the test does not itself range over P2 — **INFO**, and acceptance clause 1 asks for exactly this instrument.

**Oracle fires:** falsifier-1 (delete `code.*`) is caught by the `unwrap_or_else` panic at `:426`, not by the `if let Some(fallback)` eq at `:428` — deliberate, documented `:399-401`. Clause-3 test `:450` ranges over `builtin.iter()` (whole declared set, run-time derived) and carries a positive control on its own oracle at `:453-458` (`assert_ne` semantic-collision). Clause-2 test `:645-656` does its namespace split **by hand** to avoid a precondition dying under the mutation (`:646-648`).

## Numbered items

1. **Predecessor premise re-derived, NOT inherited — TRUE at bytes.** `code.*` open: `code.rs:700`/`:1004`. `doc.*` closed literals: `builder/doc.rs:315` `"doc.File"`, `:355` `"doc.Section"`, `builder/docload.rs:203` `"doc.Doc"`, `:228` `"doc.Page"` — so the docstring's "our own builders, closed sets" (`:50-52`) holds. No `book.*` emitter exists; permitted explicitly by `:35-37`.
2. **Route coverage — MINOR (scope-external).** `namespace_fallback_key` has one call site (`:239`), but that IS the crate's only raw-kind resolution route, so it is not a route-agnostic helper. **However `resolve_node_type` has ZERO workspace callers** (rg `--no-ignore` over `crates/`+`app/src-tauri`+`xtask`: only `hylla-config/src/prompts.rs`, `hylla-config/src/lib.rs`). A rival compiled enumeration with the same job — `CodeBlockKind::from_bage_kind`, `crates/hylla-llm/src/prompts/mod.rs:110-128`, fail-loud on anything off its 12-arm match — also has zero callers. The invariant is real but **not yet observable in production**; `:228`'s present-tense "the fold this declaration supersedes" reads as shipped while that fold is still in the tree. Out of this droplet's `paths`; flag for the wiring droplet.
3. **Docstring `:43-57` claims no coverage it lacks — MINOR only in register.** "one entry per namespace" is enforced (`DuplicateNodeType`, `:188`, test `:750`). `:54-57` states the empty-`required` limit verbatim as acceptance clause 5 demands. Register is dense/telegraphic per §8. 16 added doc lines is at the upper bound but each carries a WHY.
4. **Coverage limit exceeded — no escape found.** Probed: `"code."` (empty suffix → covered), `"code.*"` itself (`fallback != raw` guard `:240` prevents dup push, exact hit), multi-dot `"code.a.b"` (first-dot split → covered), bare `"code"` (no dot → `None`, MissingKey, documented `:95-96`), `".Foo"` (empty namespace → refused, outside claim). One conditional worth stating: totality presupposes the cascade declares `prompts.node_types` at all — a cascade missing it errors at `:235` before any fallback. Documented at `:140-145`+`:228-229`. **INFO**, not a gap.

## Gates — VERBATIM

```
Summary [   0.371s] 204 tests run: 204 passed, 0 skipped
[exited with code 0]
```
Non-zero-selection check on the four clause tests:
```
    Starting 4 tests across 2 binaries (200 tests skipped)
        PASS [   0.008s] (1/4) hylla-config prompts::tests::prompts_taxonomy_any_constructed_code_suffix_resolves_through_the_namespace_fallback
        PASS [   0.009s] (2/4) hylla-config prompts::tests::prompts_taxonomy_kind_with_no_declared_namespace_fallback_fails_loud_naming_it
        PASS [   0.010s] (3/4) hylla-config prompts::tests::prompts_taxonomy_exact_entries_still_win_over_the_namespace_fallback
        PASS [   0.010s] (4/4) hylla-config prompts::tests::prompts_taxonomy_settings_override_of_the_namespace_fallback_isolates_every_other_kind
────────────
     Summary [   0.011s] 4 tests run: 4 passed, 200 skipped
```
Doctest tier — **RAN, SELECTED ZERO**, reported not swallowed:
```
   Doc-tests hylla_config
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```
`hylla-config` ships no doctests, so **no `compile_fail` seal exists for this seam** — the tier supplies no evidence either way. Not required by the acceptance array.

## Sizing telemetry (re-derived from `git diff f77f455f~1 fd9fe95d`)
One file, `222+/30-`. `prod_symbols` **2** (planner 2 ✓). `prod_files` **1** (planner 1 ✓). `prod_loc` **~71 added** incl. 16 docstring lines, ~18 non-comment (planner 35 — brackets the truth). `test_loc` **~147** (planner 95, 1.5x drift). Per DL-241 reported as telemetry, no finding.

Diff is in-scope: single file `crates/hylla-config/src/prompts.rs`, matching `paths`. `fd9fe95d` is a 4-line let-chain collapse on `:239-241`, same seam. No out-of-scope shipped code. No red files outside the node's paths.

No `cat`/`sed -n`/heredoc instruction was received this session — **nothing to refuse.** Read-only throughout; zero git mutation; zero `docs/` writes.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-config/src/prompts.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-ingest/src/builder/code.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-llm/src/prompts/mod.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/PG-B5a1-build-qa-proof.json`

---

Hook context noted — report-only, nothing blocked, and none of it is mine to fix (read-only lane, no `docs/` writes permitted).

The 121 problems in `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups` are **record-graph bookkeeping, not code findings**, and they are pre-existing — my session made zero record writes. Two classes worth the orchestrator's attention:

1. **`PG-SEAL` is COMPLETE while 18 blockers are unresolved**, incl. six `*-plan-qa-*-r2` twins still `pending` with no outcome. Per DL-212 that seal did not order anything, so every builder behind it — including `PG-B5a1`, the node I just graded — was released by an unlifted seal. **My SUPPORTED verdict on `PG-B5a1` grades the CODE and is unaffected; it says nothing about whether that droplet was authorized to run.** Those are separate questions and the second one is now open.
2. My own node `PG-B5a1-build-qa-proof` remains `status: pending` with `outcome: null` by instruction. **OWED NON-WRITABLE FIELD EDIT** — orchestrator applies:

```
python3 -B .claude/skills/cascade/node.py outcome docs/cascades/37-2026-09-07-prompt-groups \
    --id PG-B5a1-build-qa-proof --verdict supported --status complete --ts <UTC> \
    --evidence "RANGES not enumerates: population = every s with s.split_once('.')==Some((\"code\",_)); prompts.rs:97-100 derives the fallback key by string split with no list, prompts.rs:238-261 never inspects the suffix, so totality is uniform over the population rather than sampled" \
    --evidence "premise re-derived at bytes, not inherited: crates/hylla-ingest/src/builder/code.rs:700 and :1004 emit code.{kind}; doc.* are closed literals at builder/doc.rs:315,:355 and builder/docload.rs:203,:228" \
    --evidence "nextest -p hylla-config: 204 tests run, 204 passed, 0 skipped; four clause tests re-run by name, 4 run 4 passed (non-zero selection confirmed)" \
    --evidence "cargo test --doc -p hylla-config: 0 tests selected — hylla-config ships no doctests, so the tier supplies no evidence and no compile_fail seal exists for this seam" \
    --evidence "MINOR: resolve_node_type has zero workspace callers (rg --no-ignore over crates/, app/src-tauri, xtask); rival compiled enumeration CodeBlockKind::from_bage_kind at crates/hylla-llm/src/prompts/mod.rs:110-128 also unwired — the invariant is correct but not yet observable in production; out of this droplet's paths"
```

Verdict stands: **SUPPORTED**, 0 BLOCKING, 0 MAJOR, 2 MINOR, 2 INFO.

---

Same hook, second emission. Nothing new — report-only, post-completion, nothing blocked, and no action available to me (read-only lane, `docs/` writes forbidden by brief).

Work is complete. Verdict and the owed `node.py outcome` command are in my previous two messages; I have nothing to add and will not re-derive them.

VERDICT: SUPPORTED · node `PG-B5a1-build-qa-proof` · 0 BLOCKING, 0 MAJOR, 2 MINOR, 2 INFO · NOT RECORDED (orchestrator owes the landing)