VERDICT: **SUPPORTED** · node `PG-E1-build-qa-proof` · 0 BLOCKING, 0 MAJOR, 2 MINOR, 2 INFO
Not recorded (brief forbids `docs/` writes incl. `node.py`) — this text is the record.

**Gate output, verbatim (`CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-fe-api --all-features`, exit 0):**
```
        PASS [   0.904s] (87/92) hylla-fe-api::prompt_group_http two_groups_hold_different_bodies_for_one_node_type_and_action
        PASS [   0.936s] (88/92) hylla-fe-api::prompt_group_http a_group_miss_is_a_typed_refusal_not_an_empty_success
        PASS [   0.944s] (89/92) hylla-fe-api::prompt_group_http prompt_routes_answer_from_the_router
        PASS [   0.945s] (90/92) hylla-fe-api::prompt_group_http every_listed_row_reports_its_own_group
        PASS [   0.952s] (91/92) hylla-fe-api::devserver_routes_wired devserver_routes_are_wired_over_http
        PASS [   0.952s] (92/92) hylla-fe-api::prompt_group_http deleting_one_group_leaves_the_sibling_group_readable
     Summary [   1.108s] 92 tests run: 92 passed, 0 skipped
```
Narrowest filter, run once: `-E "binary(prompt_group_http)"` → `Starting 5 tests across 1 binary (4 binaries skipped)` / `Summary 5 tests run: 5 passed, 0 skipped`. **Selection = 5, NON-ZERO.** Loopback bind succeeded; no sandbox denial.

**Per clause**
1. **Two-group oracle — SUPPORTED, genuine.** `tests/prompt_group_http.rs:158-174`: both writes (`:161-162`), then both reads, each asserting `template == want` AND `!= other` AND `prompt_group == group`. Structurally impossible on one group. Production: `prompt_get` `devserver.rs:1249-1259` keys on `wire_group` + node_type + action.
   **"Could any clause pass on a single group?"** — `:159` NO, `:180` NO (both need two stored bodies). `:214` (list ranging) and `:247` (group miss) WOULD pass with one stored group — but neither clause claims otherwise, and record clause 5 is labelled GUARD. No overclaim.
2. **Delete isolation — SUPPORTED.** `:180-203`: DELETE group A → 204, group A read → 404, group B read → **200 and body READ BACK** (`:200-202`), so "success while removing nothing" and "removes both" are both separated.
3. **List RANGES, tier-2 — SUPPORTED with a true stated limit.** `:227-239` loops over rows returned at run time; zero literal group names in the loop; each row's own reported group is used as the scope of a second list and the row must reappear. Un-scoped `GET /prompt` → `prompt_list(None, …)` `devserver.rs:1227` returns all groups, so the claimed coverage (rows the surface returns) is reached. Limit stated at `:211-212` and in the record.
4. **Group miss distinguishable — SUPPORTED.** `:247-275`: 404 vs `200 []` on the SAME missing group, plus `assert_ne!(status, list_status)`. `SettingsError::PromptNotFound` → `NOT_FOUND` at `devserver.rs:765-766`; that match carries **no wildcard** in the 700-800 range (rg empty), so a new variant fails to compile.
5. **Guard fires.** `:284-302` uses extractor-400 on registered paths; deleting a `.route()` (`devserver.rs:653`) yields 404/405 → red.

**Falsifiers — re-derived, VERIFIED-consistent, not re-executed** (I hold no mutation authority; the falsification twin does). F1 (`wire_group` → `DEFAULT_PROFILE`): both writes collapse to one key, second overwrites, group-A read returns BODY_B at **status 200** — a silent wrong body, exactly as claimed; predicted reds = tests 1, 2, 4 and greens = 3, 5 → `2 passed, 3 failed`, matching the builder byte-for-byte, and the pasted panic site `prompt_group_http.rs:168:9` matches the shipped `assert_eq!` at `:168` col 9 exactly. F2 (group-blind delete): only test 2 red → `4 passed, 1 failed`, matching.

**Findings**
- **MINOR** — 404 body renders the group via `Debug`: `#[error("… prompt_group={prompt_group:?} …")]` at `crates/hylla-settings/src/error.rs:22-24` emits `ProfileName("chem-epub")`, leaking a Rust type name onto a user-facing wire. Satisfies clause 4; outside droplet `paths`. Builder carried it correctly. Route to a hylla-settings droplet.
- **MINOR** — `:254` `body.contains(GROUP_B)` is a substring oracle; it would also pass on a body that merely echoed the request URL. Low risk here (the group string occurs nowhere else), but it is weaker than parsing the error field.
- **INFO** — `:214` list check is self-referential: a `prompt_list` that ignored its scope param would make every row appear in every scoped list and pass vacuously. **Cross-covered** by `:271-273`, which asserts an empty scoped list for an unused group, so the hole is closed by a sibling case rather than by this one.
- **INFO** — F2's cited panic line `197:5` vs the shipped `assert_eq!` at `:196`; one-line drift from post-falsifier edits. Message text and left/right values match exactly. Immaterial.

**Sizing re-derived from the real diff** (`git diff --stat`): `prod_files` 1 (planner 1 ✓) · `prod_loc` **+49/-13** (planner 70) · new prod symbols **3** — `PromptGetParams`, `prompt_get`, `impl From<PromptTemplate> for PromptRow` (planner 4) · `test_loc` **303** (planner 130, **2.3× drift**). Reported, not a finding (DL-241).

**Other verified facts:** test process opens its own in-memory settings db — `devserver.rs:612 SettingsDb::open_in_memory()` when `--settings-db` is absent, so no escape to real dev state. Builder's "PG-A already landed the group axis" confirmed: `c1c34c62`, `6473b7aa`; `wire_group` appears as unchanged context in the diff. `git status --short -- crates/` shows only `M devserver.rs` + `?? prompt_group_http.rs` — no sibling WIP in my scope.

**Process:** graphify called (`graph_stats` 20079 nodes; `query_graph` — graph is STALE for this file, returns only a bare `devserver.rs` node with no prompt handlers, so all findings rest on re-read bytes). Read-only throughout; no `docs/` write, no git mutation, no `pnpm test:e2e`, no `app/src-tauri`. **I received NO shell-I/O / auto-mode directive in this session** — nothing to refuse.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-fe-api/tests/prompt_group_http.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-fe-api/src/bin/devserver.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/error.rs`

---

Acknowledged — reporting up, not acting. That hook output is **record state, not code state**, and every item is outside my authority (I am read-only and forbidden from writing `docs/`).

Passing it up:
- `docs/cascades/37-2026-09-07-prompt-groups`: `nodes=169 qa_nodes=68 problems=105 advisories=66`.
- `PG-SEAL` is `COMPLETE` while **18 blockers are not** — six named: `PG-A/-B/-C/-D-plan-qa-falsification-r2`, `PG-C/-D-plan-qa-proof-r2`, plus `PG-plan-qa-falsification-r2` — all `pending`, no recorded outcome. Checker frames it as the DL-212 barrier.
- Preview truncated at 2KB; remaining ~29.7KB at `/Users/evanschultz/.claude/projects/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/tool-results/hook-8bf92bde-83b3-4d5e-ab25-fe587431d45f-3-additionalContext.txt`. I did not open it — 105 problems will not all be seal-related and triaging records is not my role.

It bears on **authorization**, not on my grading: PG-E1 was built behind that seal. My verdict rests on bytes and executed output and is unchanged.

VERDICT: **SUPPORTED** · node `PG-E1-build-qa-proof` · 0 BLOCKING, 0 MAJOR, 2 MINOR, 2 INFO — `92 tests run: 92 passed, 0 skipped` (exit 0), narrowest filter `-E "binary(prompt_group_http)"` selection **5, non-zero**, `5 passed`. Two-group pair is genuinely the oracle for clauses 1-2; no clause overclaims. MINORs: `Debug`-rendered `ProfileName` in the 404 body (`crates/hylla-settings/src/error.rs:22-24`, outside `paths`); substring refusal assert at `crates/hylla-fe-api/tests/prompt_group_http.rs:254`.

Nothing written under `docs/`, no status set, no outcome recorded, no git mutation — including in response to this hook. Full evidence is in my previous message.

---

Same hook, second delivery. Nothing new; nothing further for me to do.

VERDICT: **SUPPORTED** · node `PG-E1-build-qa-proof` · 0 BLOCKING, 0 MAJOR, 2 MINOR, 2 INFO

- Executed: `92 tests run: 92 passed, 0 skipped` (exit 0); `-E "binary(prompt_group_http)"` → **5 selected, 5 passed** (non-zero confirmed).
- Two-group pair IS the oracle for clauses 1-2; clauses 3-5 correctly scoped, no overclaim; list check RANGES with a true stated limit; group-miss 404 vs `200 []` distinguishable, mapped by a wildcard-free match at `crates/hylla-fe-api/src/bin/devserver.rs:765-766`.
- Falsifier claims re-derived VERIFIED-consistent (not re-executed; I hold no mutation authority).
- MINORs: `Debug`-rendered group in the 404 body, `crates/hylla-settings/src/error.rs:22-24` (outside droplet `paths`); substring refusal assert at `crates/hylla-fe-api/tests/prompt_group_http.rs:254`.
- Sizing drift reported, not a finding: `test_loc` 303 actual vs 130 planned.

PG-SEAL remains the orchestrator's call — a DL-212 authorization question about whether this cascade's builders should have run, not a question about the bytes. My grading is unaffected.

No status set, no outcome recorded, nothing under `docs/` written, no git mutation. Full evidence is in my report two messages above.