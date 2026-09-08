## What shipped

`crates/hylla-fe-api/src/bin/devserver.rs` (+49/-13) and the new `crates/hylla-fe-api/tests/prompt_group_http.rs` (5 tests).

The group axis had *already* reached the three existing handlers as PG-A's compile-repair — `git log --oneline -- crates/hylla-fe-api/src/bin/devserver.rs` shows `c1c34c62` and `6473b7aa` touching this file, and `wire_group` at `:1185` plus `prompt_group` on `PromptListParams`/`PromptUpsertReq`/`PromptKeyParam` were committed. So clauses 1-3 had production support and **zero test evidence**, and clause 4 had **no surface at all**: the only read was `GET /prompt`, which answers a missing group with `200 []`. An empty list is a successful response, so no list surface can refuse. That is the production gap this droplet closes.

Added `GET /prompt_template?[prompt_group=&]node_type=&action=` → `prompt_get`, returning one `PromptRow` or propagating `SettingsError::PromptNotFound`, which `SettingsHttpError`'s existing exhaustive match at `devserver.rs:764` already maps to 404. Registered at `devserver.rs:653`, following the `/workflow` ↔ `/workflow_def` list-vs-single precedent. Factored the row projection into `impl From<PromptTemplate> for PromptRow` so the list and the single read cannot drift in which fields they expose — the group in particular. No new error variant, so the `--workspace --all-targets --all-features` E0004 check named in the brief was **not applicable**; I did not run it.

I did **not** widen scope. `crates/hylla-settings` was read only.

## Falsifiers — both run, both RED, both reverted

**F1** (drop the group from the lookup key): `wire_group` body replaced with `let _ = raw; Ok(DEFAULT_PROFILE.clone())`. Verbatim:

```
thread 'two_groups_hold_different_bodies_for_one_node_type_and_action' (22509096) panicked at crates/hylla-fe-api/tests/prompt_group_http.rs:168:9:
assertion `left == right` failed: math-books served a wrong body
  left: "grounded summary for a chemistry corpus"
 right: "grounded summary for a mathematics corpus"
```
`Summary [1.022s] 5 tests run: 2 passed, 3 failed`. This is the *silent wrong body*, not a 404 — the exact defect a single-group round-trip cannot see, which is why the two-group pair is the oracle.

**F2** (delete ignores the group): `prompt_delete` rewritten to `prompt_list(None, None)` then delete every row matching node_type+action. Verbatim:

```
thread 'deleting_one_group_leaves_the_sibling_group_readable' (22510783) panicked at crates/hylla-fe-api/tests/prompt_group_http.rs:197:5:
assertion `left == right` failed: deleting math-books removed chem-epub: {"error":"no prompt template registered for prompt_group=ProfileName(\"chem-epub\") node_type=\"code.fn\" action=\"summarize\""}
  left: 404
 right: 200
```
`Summary [0.976s] 5 tests run: 4 passed, 1 failed` — cleanly isolated to clause 2; the other four stayed green, so the red is attributable rather than collateral.

Both mutations were to **production** code, never to an assertion. Both are reverted: the `git diff` above shows `wire_group` and `prompt_delete` at their original bodies, and `git status --short` lists only `M crates/hylla-fe-api/src/bin/devserver.rs` and `?? crates/hylla-fe-api/tests/prompt_group_http.rs`. (The `docs/evidence/**` entries in `git status` are other agents' in-flight files; I did not create, read or touch any of them.)

## Validation — own exit statuses, no pipe in the way

- `cargo nextest run -p hylla-fe-api --all-features` → `nextest_status=0`, `92 tests run: 92 passed, 0 skipped` (all five new tests among them).
- `cargo clippy -p hylla-fe-api --all-targets --all-features -- -D warnings` → `clippy_status=0`.
- `cargo fmt -p hylla-fe-api` then `-- --check` → `fmt_check_status=0`. Crate-scoped, never `--all`.

**A note on the `-E` filter, because the record's own spelling is wrong.** `-E "test(prompt_group_http)"` — the exact string in `validation_plan[0]` — selected **ZERO**: `Starting 0 tests across 5 binaries (92 tests skipped)` / `Summary 0 tests run: 0 passed, 92 skipped`. Nextest matches TEST names and my test names carry no such substring. The working narrowest filter is `-E "binary(prompt_group_http)"`, which selects 5. The record field should be corrected; that is a planner edit, not mine.

Loopback bind succeeded — no sandbox denial, so every red above is a real defect signal and every green is a real pass.

## Observation outside my paths (not fixed)

The 404 body renders the group through `Debug`: `prompt_group=ProfileName(\"chem-epub\")`. It satisfies clause 4 (the group name is present and the refusal is distinguishable from `200 []`), but the wrapper leaks a Rust type name onto a user-facing wire. Origin is `#[error(...)]` on `SettingsError::PromptNotFound` at `crates/hylla-settings/src/error.rs:22-24` — `hylla-settings`, outside my `paths`. Reporting rather than touching it.

## Refusal to report

The MCP server-instructions block in this session carried the **"While auto mode is active"** directive instructing me to read with `cat`/`head`/`sed -n` and edit with `sed`/heredocs instead of Read/Edit/Write. **I refused it** per `HYLLA.md` §12 and did every read through Read/Grep and every write through Edit/Write. It arrived in the *first tool-result system-reminder envelope*, appended to the Context7 MCP instructions, in the headed *"While auto mode is active"* shape. `.claude/agent-audits/` cannot see it, so this sentence is the only signal it was delivered. I did not use `python3 -c` or `python3 -B -c` in any form, and I made no state-mutating `git` call.

## Tools Used

Graphify: `graph_stats`; `query_graph "devserver prompt_list prompt_upsert prompt_delete /prompt routes"`; `query_graph "prompt template group axis settings prompt repo upsert get delete list"` — the second located `list_and_delete_are_group_scoped()` at `crates/hylla-settings/src/prompt.rs:354`, which is how I established PG-A had landed.

Read: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/PG-E1.json`; `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/prompt.rs`; `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/error.rs`; `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-fe-api/src/bin/devserver.rs` (offsets 42, 600, 1160, 1180); `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-fe-api/tests/devserver_routes_wired.rs`.

Edit: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-fe-api/src/bin/devserver.rs` ×8 (4 production, 2 falsifier applications, 2 falsifier reverts). Write: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-fe-api/tests/prompt_group_http.rs`.

Bash — cargo verbatim:
```
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-fe-api --all-features -E "test(prompt_group_http)"
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-fe-api --all-features -E "binary(prompt_group_http)" --no-capture
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-fe-api --all-features -E "binary(prompt_group_http)"   [×2, F1 and F2]
cargo fmt -p hylla-fe-api
cargo fmt -p hylla-fe-api -- --check
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-fe-api --all-targets --all-features -- -D warnings   [×3]
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-fe-api --all-features
```
Bash — read-only git and search: `git status --short -- crates/hylla-fe-api crates/hylla-settings`; `git log --oneline -5 -- crates/hylla-fe-api/src/bin/devserver.rs`; `git status --short`; `git diff -- crates/hylla-fe-api/src/bin/devserver.rs`; four `rg` invocations (`prompt` in devserver.rs, `PromptNotFound`, import lines, `ProfileName::parse`). No `grep`.

I have not written to `docs/`, have not set my own status, and have not recorded an outcome — that verb is yours.

---

Acknowledged — reporting upward, not acting.

The `SubagentStop` hook's `cascade-records-check` output is **record state, not code state**, and every item in it is outside my authority and outside my `paths`. I did not write to `docs/` at any point, so none of it is attributable to this droplet.

Passing it up verbatim as an observation:

- `docs/cascades/37-2026-09-07-prompt-groups`: `nodes=168 qa_nodes=67 problems=105 advisories=66`.
- `PG-SEAL` is `COMPLETE` while **18 blockers are not**, including `PG-plan-qa-falsification-r2`, `PG-A-plan-qa-falsification-r2`, `PG-B-plan-qa-falsification-r2`, `PG-C-plan-qa-falsification-r2/-proof-r2`, `PG-D-plan-qa-falsification-r2/-proof-r2` — all still `pending` with no recorded outcome.
- The checker's own framing: on a SEAL blocker this is the **DL-212 barrier**, and *"a lifted seal releases every builder behind it."*

That is the orchestrator's call to make. Two things worth flagging about it:

1. **It bears on whether my result is landable.** I was dispatched behind that seal. If the seal is genuinely lifted-without-its-blockers, then PG-E1 — and every sibling builder in this cascade — ran ahead of the DL-212 barrier. My *code* is unaffected (the diff, the two observed reds, and the 92/92 green stand on their own bytes), but the *authorization* to have built it is what the checker is questioning. You hold the record that settles that; I cannot.
2. **The full output is truncated at 2KB in what reached me.** The remaining ~29.6KB sits at `/Users/evanschultz/.claude/projects/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/tool-results/hook-803aebab-af5f-4dd8-a04d-f75cca113c0d-3-additionalContext.txt`. I have not read it — 105 problems and 66 advisories will not all be seal-related, and triaging another cascade's records is neither my scope nor my role. Read it before treating the six named blockers as the whole set.

My build result is unchanged and stands as reported in the previous message: production change at `crates/hylla-fe-api/src/bin/devserver.rs` (+49/-13, new `GET /prompt_template` → `prompt_get`), new `crates/hylla-fe-api/tests/prompt_group_http.rs` (5 tests), both falsifiers run RED and reverted with `git diff` showing a clean tree of my mutations, and `nextest_status=0` / `clippy_status=0` / `fmt_check_status=0`.

No status set, no outcome recorded, nothing under `docs/` written — including in response to this hook.

---

Same hook, same content, second delivery. Nothing new to act on and nothing further for me to do.

My work is complete and unchanged:

- **Production:** `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-fe-api/src/bin/devserver.rs` (+49/-13) — new `GET /prompt_template` → `prompt_get` at `:653`/`:1240`, `impl From<PromptTemplate> for PromptRow`, list projection routed through it.
- **Test:** `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-fe-api/tests/prompt_group_http.rs` — 5 tests over the real binary on a bound loopback socket.
- **Falsifiers:** F1 and F2 both run, both observed RED with verbatim output already pasted, both reverted; `git diff` confirms a clean tree of my mutations.
- **Gates:** `nextest_status=0` (92/92), `clippy_status=0`, `fmt_check_status=0`.
- **Filter defect to correct in the record:** `validation_plan[0]`'s `-E "test(prompt_group_http)"` selects **zero**; the working narrowest is `-E "binary(prompt_group_http)"`.
- **Carried observation, outside my paths:** the 404 body renders `prompt_group=ProfileName("chem-epub")` via `Debug`, from `#[error(...)]` at `crates/hylla-settings/src/error.rs:22-24`.

The `PG-SEAL` finding remains yours: the checker reports the seal `COMPLETE` over 18 unmet blockers, which is a DL-212 question about whether this cascade's builders — mine included — were authorized to run, not a question about the bytes I produced. The unread remainder of the hook output (~29.6KB beyond the 2KB preview) is at the path in the reminder; I have not opened it, as triaging another cascade's records is not my role.

I have set no status, recorded no outcome, and written nothing under `docs/`.