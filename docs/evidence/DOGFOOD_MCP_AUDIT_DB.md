VERDICT: **PARTIALLY SUPPORTED — the MCP read surface is BUILT+WIRED and well-instrumented; the agent-spawn / audit-write / workflow-run leg is BUILT+UNWIRED.** 1 BLOCKING, 3 MAJOR, 3 MINOR.

No node id/dir was supplied in this brief, so no record was written. Reporting as text as instructed. No shell-I/O-preference instruction was received this session; nothing to refuse.

## Commands run
```
mcp__graphify__graph_stats; query_graph "MCP tool registry router parity"; query_graph "audit database ... promotion"
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-mcp -E 'test(registry_and_router_are_in_bidirectional_parity) + test(doc_drift_matches_every_registry_entry) + test(combined_router_lists_every_audit_query_tool_and_the_registry_agrees)'   -> 3 run, 3 passed
CARGO_TARGET_DIR=... cargo nextest run -p hylla-settings -E 'test(upsert_rejects_env_values) + test(upsert_refuses_a_pasted_secret_and_writes_no_row) + test(seed_guard_rejects_env_values)'  -> 4 run, 4 passed
CARGO_TARGET_DIR=... cargo test --doc -p hylla-runtime          -> 2 + 4 compile_fail passed
CARGO_TARGET_DIR=... cargo nextest run -p hylla-cli -E 'test(serve_wires_the_audit_query_store)'  -> 1 run, 1 passed
CARGO_TARGET_DIR=... cargo nextest run -p hylla-runtime -p hylla-harness -p hylla-audit  -> 319 passed, 6 skipped
CARGO_TARGET_DIR=... cargo nextest run -p hylla-mcp -E 'test(/vector_mode/) + test(/skill/) + test(/graph_nav/)'  -> 51 run, 51 passed
```

## Per question

**1. Tool count + parity — BUILT+WIRED. VERIFIED.**
**37** `ToolSpec` entries, `crates/hylla-mcp/src/registry.rs:132` (`REGISTRY`), all `hylla_`-prefixed. **36 live, 1 planned ghost** (`hylla_shadow_delete`).
Parity is not asserted, it is *ranged*: `registry_and_router_are_in_bidirectional_parity` (`lib.rs:1058-1116`) iterates the LIVE summed router (`visible_router_tools` → `combined_tool_router().list_all()`, `lib.rs:642-674`) in direction 1 and iterates `REGISTRY` in direction 2, plus the planned-ghost arm. Both arms read production sets, not literal copies — **TIER 2 (RANGES)**, correctly. How I verified: ran it (green, non-zero selection), then read `visible_router_tools` to confirm the routed arm comes from `ToolRouter::list_all()` and not from `REGISTRY` echoing itself.

**2. Generated tool docs — BUILT, generator wired only into skills; the markdown renderer has NO production caller. MINOR.**
Generator: `crates/hylla-mcp/src/view.rs:31 generate_docs()`, driven off `REGISTRY`; drift lock `view.rs:116 doc_drift_matches_every_registry_entry` (both directions + a count arm). `category_heading` (`view.rs:65-75`) is an exhaustive match — a new category fails to COMPILE, **TIER 1**.
VERIFIED absence, with control arm: `rg -n "generate_docs" crates/ --glob '*.rs'` returns 6 hits; all three outside `view.rs` (`lib.rs:925`, `tools/settings.rs:708`, `tools/audit.rs:551`) fall after their file's `#[cfg(test)]` marker (`lib.rs:764`, `settings.rs:386`, `audit.rs:318`). The same rg found the *live* consumer of the sibling function (`visible_tools` → `skills_content.rs:67` → `render_onboarding_skill` → `crates/hylla-cli/src/cmd/skill.rs:293`), so the instrument does find production callers when they exist.

**MINOR finding:** `crates/hylla-mcp/src/skills_content.rs:66 render_agent_protocol_skill` — the per-spawn agent skill HYLLA §1/DL-41 §6.14 requires seeded into every RunDir — has ZERO production callers (only `skills_content.rs:189,228,243,268,272,276,285`, all tests). Downstream of the BLOCKING below: nothing spawns, so nothing seeds.

**3. Temporal invariant — BUILT+WIRED, and the refusal instrument is TIER 1. VERIFIED.**
Refusal inventory `crates/hylla-mcp/src/tools/search.rs:300-308` — enum + `ALL` array + `param()` + `why()` all minted by ONE `vector_refusals!` macro, `const fn` matches exhaustive (`search.rs:282-296`): a variant added without a wire param **fails to compile**. Typed refusal reaches the wire naming the parameter: `search.rs:101-107` emits `{"hylla_error":"vector-mode-unsupported","refused_param": refusal.param()}`. `VersionPin("version_pin")` at `:307` is raised only where the resolved pin is compared against HEAD (`search.rs:499`), which is correct — no request alone decides it.
Single funnel: `resolve_authority` (`search.rs:135-164`) is the ONE entry all four read tools use; pin resolves to a concrete snapshot BEFORE storage. Graph-nav pins the whole walk (`link.rs:165-174`); cross-branch and pin-N-vs-N+1 locks green.

**MINOR deviation from HYLLA §1:** `version_pin` is a **mandatory `String`**, not `Option`, on both `SearchParams` (`search.rs:379`) and `GraphNavParams` (`link.rs:75`). §1 says "absence of temporal information IS the request for latest: … no parameter to add." Here a query carrying no version information is a *deserialization error*, not an open-window answer; the caller must send `@LATEST`. Deliberate (mandatory authority triple, AC1-AC5) and arguably safer, but it is a letter-level deviation worth a ruling rather than a silent divergence.

**4. Skills — BUILT+WIRED. VERIFIED.**
`hylla_skill_list` / `hylla_skill_run` both in `REGISTRY` and both routed (`tools/skill.rs:916,928`). `SkillRunOutput` (`skill.rs:896-910`) carries exactly `group` / `findings` / `suggested_next` / `unknowns` — no verdict field; upstream `hylla_skill::SkillResult` (`crates/hylla-skill/src/lib.rs:171-190`) same four. Truncation is REPORTED into `unknowns` (`lib.rs:316-318`), no silent cap. 51/51 green.

**5. audit.db as a real third db — BUILT+WIRED. VERIFIED.**
`crates/hylla-config/src/data_dir.rs:126 audit_db()` joins `root/audit.db`; `data_dir.rs:486 audit_db_is_under_root_and_ignores_corpus_db_override` locks it against a `storage.db_path` override. Production consumers: `hylla-cli/src/cmd/serve.rs:222` (`open_audit_db`, fail-loud, `serve.rs:213-232`), `cmd/workflow.rs:100`, `cmd/capability.rs:60`. Wire-proven on the REAL binary over stdio: `crates/hylla-cli/tests/serve_audit_wired.rs:35` (green above) — correct instrument per the brief's own standard.

**6. Production audit WRITER — ABSENT. ⛔ BLOCKING.**
This is the crux and it confirms the measurement in the brief.
- Promotion exists and is correct: `crates/hylla-harness/src/promote.rs:176 promote_on_completion`, `:254 recover_pending_promotions`. Its only production caller is `crates/hylla-harness/src/workflow.rs:460`, inside `spawn_one` behind `WorkflowAgentSpawner` (`workflow.rs:224-280`).
- `WorkflowAgentSpawner` is constructed in production at exactly ONE site: `crates/hylla-runtime/src/lib.rs:229`, inside `resolve_spawner`.
- **`resolve_spawner`, `run_admitted` and `admit_run` have ZERO production callers.** `rg -n "run_admitted|resolve_spawner|admit_run|hylla_runtime::" crates/ app/src-tauri/src` returns only `crates/hylla-runtime/tests/production_compose.rs` (lines 30, 181, 451, 462, 569, 604-605, 675, 686, 752).
- **The workflow Engine is never constructed in production either.** `rg -n "Engine::new|Engine<" crates/*/src app/src-tauri/src` → the sole `Engine::new` outside `SpawnEngine` is `crates/hylla-runtime/src/lib.rs:333`, inside `run_admitted`.
- The CLI's `hylla workflow` **admits and returns the definition — it never executes it**: `crates/hylla-cli/src/cmd/workflow.rs:93-132` ends at `WorkflowDefinition::load(...)` and returns `WorkflowDefinition`.
- Control probe for subprocess spawning: `rg -n "Command::new" crates/*/src` minus harness/test → only `crates/hylla-runtime/src/upstream.rs:86` (the `tools/list` probe) and `hylla-log/src/lib.rs:461` (test). Nothing in production launches an agent.

Consequence, VERIFIED: **the honesty-check substrate is empty for a dogfood run.** `audit.db` is opened by `serve` and the three `hylla_audit_query_*` tools answer correctly — over zero rows. This same single cause explains no summaries, empty kanban, and no per-agent contribution telemetry.

Accept arm for the absence claim (§12): the identical rg pattern *did* surface production callers of the sibling `hylla_runtime::admission::{admit, mint_and_record_root, capability_hash}` at `cmd/workflow.rs:24,107` and `cmd/capability.rs:17,96` — so the search discriminates.

**7. Retention — BUILT+UNWIRED, and not declarable. MAJOR.**
`Retention::{Window(Duration), Forever}` at `crates/hylla-audit/src/model.rs:276-285`; `Forever` explicitly allowed, journals a zero-count pass (`lib.rs:709`, `:766`); `gc` reports counts, no silent cap (`lib.rs:701-773`); default 30d (`model.rs:19`, `:289`). Test `gc_prunes_window_reports_and_journals_forever_keeps_all` (`lib.rs:2146`) green in the 319.
Two gaps, both VERIFIED: (a) **no production caller of `AuditDb::gc`** — `rg "\.gc\(|Retention::"` outside `hylla-audit` yields only `SeededRunDir::gc` (`hylla-harness/src/rundir.rs:616,687`, tests) and `isolation_live.rs:530`; (b) **retention is a per-call ARGUMENT with no declaration surface** — `rg -i retention` over `hylla-config/src`, `hylla-settings/src`, `hylla-cli/src` returns one doc-comment mention and no config key, no CLI flag, no settings column. Under HYLLA §1 HARDCODES-NOTHING, "settable" currently means "settable by a Rust caller that does not exist", not "declarable by the user".

**8. RunDir isolation — BUILT+WIRED at unit level; the END-TO-END proof is SKIPPED. MAJOR.**
Non-ignored and green in the default gate (`-p hylla-harness`, ran above):
`adapters::claude::tests::generated_settings_default_denies_all_builtin_file_tools_and_bash`, `::mcp_seed_servers_render_into_generated_mcp_config`, `::transcript_and_timeout_come_from_run_and_profile` — per-run `<run>/claude/settings.json` + generated `--mcp-config` (`crates/hylla-harness/src/adapters/claude.rs:8`, `:69`, `:203`). RunDir layout `crates/hylla-harness/src/rundir.rs:60-62`.
**But every live-binary isolation proof is `#[ignore]`d**: `crates/hylla-harness/tests/isolation_live.rs:177, 295, 417, 543, 628` and `tests/workflow_spawner_live_binary.rs:191` — the run reported `319 passed, 6 skipped`, and those 6 are exactly these. They are the only tests that put a sentinel-polluted `HOME` in front of a real `claude`/`codex`/`omp`/`lagom` and assert only the seeded servers load. HYLLA §1 says this default "MUST be test-proven to harden"; a tier that never executes in the gate proves the mechanism compiles, not that the hardening holds. Honest design (`require_harness_opt_in` at `isolation_live.rs:65` ASSERTS rather than silently no-op'ing — SKIP is never a false PASS), but for **dogfood readiness this tier must be RUN once and its output retained.**

**9. DL-283 structural ordering — BUILT+WIRED, TIER 1 (UNCONSTRUCTIBLE). VERIFIED, best instrument in the audit.**
`AdmittedRun` at `crates/hylla-runtime/src/lib.rs:141-148`: both fields private, accessors read-only (`:152`, `:157`), sole mint `admit_run` (`:171-181`). Four `compile_fail` doctests (`:122`, `:133`, `:268`, `:276`) **plus two positive nameability controls** (`:111`, `:262`) so a lock cannot pass merely because a path is wrong. `cargo test --doc -p hylla-runtime` → 2 passed + 4 compile-fail passed. Note nextest does NOT run these; only `cargo test --doc` does, and §2.1 has that step.
Reinforced by `crates/hylla-runtime/tests/drive_leg_audit_route.rs`, which *derives* declared members at run time rather than enumerating them, and whose own control arms (`each_declaration_site_yields_a_nonempty_member_population`, `the_locator_reports_absence_rather_than_passing_over_it`, `the_predicate_separates_violations_from_look_alikes_on_a_fixture`) prove the check FIRES. Its stated limits (opaque wrapper, `Deref`/`AsRef`, macro-generated member, third-crate route — `lib.rs:254-257`) are declared, not hidden.

**10. DL-164/DL-289 env-value refusal — BUILT+WIRED, TIER 1. VERIFIED.**
`crates/hylla-settings/src/harness.rs:548 reject_env_values` is called at `:176`, **before** `serde_json::to_string(&profile.argv)` at `:178` and before any parameter binding — refusal genuinely precedes serialization. The body **exhaustively destructures `HarnessProfile`** (`:549-562`), so a new env-bearing field **fails to compile** until someone rules on it. Scope covers `env` AND `mcp_seed` (`:564-567`) — not just the field a reader remembers. Error `EnvValuesNotPersistable { name, names }` carries NAMES only; values are never read.
`argv` is `argv: _` at `:551` — deliberately unscreened per DL-289, with the boundary locked by `crates/hylla-settings/tests/argv_on_disk.rs` so a scanner added here reddens a test. That is the rule stated correctly.
4/4 green, including `upsert_refuses_a_pasted_secret_and_writes_no_row` which asserts the refusal string does not reproduce the rejected value (`harness.rs:1036`, `:1076`) and that no row lands.
Declared residual, stated in-source at `harness.rs:628-630`: a SHORT name-shaped secret in `api_key_env_var` still passes `reject_non_name_key_var`. Honest, not hidden.

## Findings, severity-tagged
- **⛔ BLOCKING** — No production call path spawns an agent, runs a workflow, or writes an audit row. `crates/hylla-runtime/src/lib.rs:220 resolve_spawner` / `:333 Engine::new` inside `run_admitted` / `:171 admit_run` reachable only from `crates/hylla-runtime/tests/production_compose.rs`. `crates/hylla-cli/src/cmd/workflow.rs:93-132` admits then returns the definition without executing. Dogfood readiness for MCP-agent orchestration = NOT READY; the audit substrate will be empty.
- **MAJOR** — All six live-harness isolation proofs `#[ignore]`d (`isolation_live.rs:177,295,417,543,628`; `workflow_spawner_live_binary.rs:191`); the REQUIRED-default isolation contract is never executed in the gate. Run once with `HYLLA_TEST_HARNESS=1` and retain the output before dogfood.
- **MAJOR** — `AuditDb::gc` has no production caller and `Retention` has no declaration surface (no config key, no settings column, no CLI flag). Retention is API-settable, not user-declarable — a HARDCODES-NOTHING gap.
- **MAJOR** — `crates/hylla-mcp/src/skills_content.rs:66 render_agent_protocol_skill` has zero production callers; the per-spawn agent skill (§6.14) never reaches a RunDir. Downstream of the BLOCKING.
- **MINOR** — `version_pin` mandatory on `SearchParams` (`search.rs:379`) and `GraphNavParams` (`link.rs:75`): a query carrying no temporal info is a deserialization error, not an open-window answer. Deviates from HYLLA §1's "no parameter to add". Needs a ruling or a §1 correction.
- **MINOR** — `crates/hylla-mcp/src/view.rs:31 generate_docs()` has no production caller; the generated tool-doc markdown is never served or written. Drift lock is sound; the artifact goes nowhere.
- **MINOR (tooling, non-code)** — `rtk` mangles literal tokens in `rg` output: `generated`→`n`, `view::`→`n`, `hylla-audit`→`n`. Every claim above was re-derived with `Read` on the real bytes rather than trusted from a mangled dump. Anyone grepping through the hook should not quote its output verbatim.

## Relevant files
`/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/src/lib.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-mcp/src/registry.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-mcp/src/view.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-mcp/src/tools/search.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-mcp/src/tools/link.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-mcp/src/skills_content.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-audit/src/model.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-harness/src/workflow.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-harness/tests/isolation_live.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/harness.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-cli/src/cmd/workflow.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-cli/tests/serve_audit_wired.rs`
