VERDICT: RECONCILED · 108 droplets · BUILT 3 / PARTIAL 15 / NOT BUILT 90 / OVERTAKEN 0

Checked HEAD `ed9b4e24004e78efe0b68af1204e09cbb0bb1f3b`. **All three orphaned `in_progress` droplets contain their intended implementation and acceptance assertions.**

Graphify: **116 substantive calls**—8 queries and 108 per-record explanations—plus one failed help attempt. Each record received a path-scoped `git log -S`; absence findings also used `rg` symbol searches, file inventory, and source inspection. [Search inventory](/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/reconcile-inventory.json).

This is source reconciliation, **not a fresh compilation or test-pass claim**. No cargo, sockets, transitions, `node.py`, or repository writes. Where acceptance demands stronger measurements than the existing tests provide, that gap remains explicit below.

For compactness, paths beginning `hylla-…/` mean `crates/hylla-…/`. “Oracle absent” means its acceptance-named symbol was searched with `rg`, corroborated against the relevant implementation and file inventory—not inferred from graph absence.

**38 — dogfood assembly · 24 droplets**

| id | status | verdict | evidence |
|---|---|---|---|
| DG-1c-DOC | pending | **NOT BUILT** | Contradictory contract remains: `hylla-runtime/src/lib.rs:216` claims exclusive downstream audit reachability; `:312` says spawner exposes only `new` and `recover`. `rg` also finds the universal claim at `tests/drive_leg_audit_route.rs:1`. The required consistent bounded commentary is absent. |
| DG-1c-REGRESSION | pending | **PARTIAL** | `assert_the_declared_agent_ran`, `hylla-runtime/tests/production_compose.rs:288`, asserts exactly one matching `agent_spawned` at `:297`; production test invokes it at `:512`. **Missing:** the required observed empty-graph mutation/red/restoration sequence. Existing assertions alone do not establish that observation. |
| DG-1c-v2 | in_progress | **BUILT** | [drive_leg_api_contract.rs:43](/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/tests/drive_leg_api_contract.rs:43): exhaustive six-field pattern; independent concrete assignments at `:53`; typed async wrapper calls `run_admitted` at `:74`; `the_drive_leg_declares_exactly_these_inputs` references both helpers at `:88`. Pickaxe introduction: **`c42b782c`**. |
| DG-1e-v2 | pending | **NOT BUILT** | `rg` for `syn::`, `parse_file`, AST visitor/type constructs finds no replacement. `hylla-runtime/tests/drive_leg_audit_route.rs:301` still uses delimiter counting; `:384` scans method text. Its own `:25` describes the bare-function truncation hole. |
| DG-2a-CEILINGS | pending | **PARTIAL** | `hylla-config/src/workflow_run.rs:86` implements exact keyed rejection for `x < 1` and lossless positive conversion; all three callers at `:138`. Tests `zero_step_concurrency…`, `zero_emitter_capacity…`, `negative_spawn_concurrency…` assert representative errors at `:227`, `:239`, `:256`. **Missing:** required per-key/per-layer sweep and signed endpoints. Introduction: `53c7c8cc`. |
| DG-2a-CONSUMER | pending | **PARTIAL** | All six declarations reach construction: `hylla-cli/src/cmd/workflow.rs:232`, `:237`, `:249`, `:253`. **Missing:** handler-boundary tuple capture, independent 1–16 variations, environment/file comparisons, and zero-retry control. `rg` finds no such capture oracle. Introduction: `a906b459`. |
| DG-2a-ENVSEAM | pending | **PARTIAL** | Production assembly layers defaults and operator overrides at `hylla-cli/src/cmd/common.rs:76`. `workflow_run_bounds_resolve_from_the_shipped_definition_with_no_operator_file` checks values at `:1360`; `an_operator_file_overrides_every_shipped_run_bound_and_reports_file_provenance` checks file values at `:1398`. **Missing:** 128-point whole-record value/provenance comparison. Introduction: `53c7c8cc`. |
| DG-2a-RETRY | pending | **PARTIAL** | Domain implementation exists at `hylla-config/src/workflow_run.rs:106`, with checked `u32` conversion at `:132`. `zero_retries_declared_over_a_nonzero_definition_is_accepted` asserts all-zero results at `:211`; negative/error tests at `:268`, `:280`, `:297`. **Missing:** complete prescribed layer sweep and exact endpoint/error-payload coverage. Introduction: `53c7c8cc`. |
| DG-2b-EXACT | pending | **PARTIAL** | Correct accessor exists at `hylla-config/src/data_dir.rs:167`. But `step_cache_is_under_root_and_ignores_corpus_db_override` still asserts `starts_with` at `:557`, plus provenance at `:563`. **Missing:** whole `ResolvedPath` equality across all three fixtures. Introduction: `e72c38e0`. |
| DG-2c-ADMISSION | pending | **PARTIAL** | Production admission precedes settings opening at `hylla-cli/src/cmd/workflow.rs:181`/`:198`. Real-binary test `an_unadmitted_capability_refuses_before_settings_is_opened_or_anything_is_driven` checks file absence at `tests/workflow_run_executes.rs:392` and positive events at `:414`. Handler test checks typed refusal at `src/cmd/workflow.rs:543`, **but creates settings first at `:518`**. Required handler-side fresh-settings boundary remains unproved. |
| DG-2c-INPUTS | pending | **PARTIAL** | Resolver constructs `MissingSpawnInputs` at `hylla-runtime/src/routes.rs:254`; its test matches the variant/key at `:959`. Binary test `a_declared_route_with_no_spawn_inputs_refuses_by_name_and_drives_nothing` checks failure/name/no events at `hylla-cli/tests/workflow_run_executes.rs:337`. **Missing:** corresponding typed handler fixture; binary assertions remain string-based. |
| DG-2c-SECRET-ERROR | pending | **PARTIAL** | Complete rendering helper at `hylla-cli/src/cmd/workflow.rs:462`; `workflow_run_refuses_an_unadmitted_capability_and_admits_the_minted_one` scans it at `:552` and has a positive control at `:564`. **Missing:** missing-definition and unsupplied-route handler chains, with branch verification. Introduction: `90162132`. |
| DG-2c-SECRET-OUTPUT | pending | **PARTIAL** | `workflow_run_drives_the_admitted_run_and_the_log_carries_the_reported_id` scans complete stdout/stderr at `hylla-cli/tests/workflow_run_executes.rs:268`/`:276`; refusal tests scan stderr. **Missing:** four fixtures × both report modes, all durable rows, recursive payload-key/value scanning, and unfiltered transcript capture. |
| DG-2c-SEED | pending | **PARTIAL** | Required argument at `hylla-cli/src/cmd/workflow.rs:82`; `workflow_run_requires_a_hook_seed_through_the_command_tree` asserts `MissingRequiredArgument` at `src/cmd/mod.rs:402`. **Missing:** actual command-tree positive assertions for `0` and `u64::MAX`; existing positive assertion is `42` at `:330`. Introduction: `a906b459`. |
| DG-2c-TRANSCRIPT | pending | **PARTIAL** | Existing report/event join asserts admitted run identity at `hylla-cli/tests/workflow_run_executes.rs:230` and terminal consistency at `:256`. **Missing:** independent complete expected projection. `events_for` filters by run at `:180`; expected terminal is derived from the report at `:238`. Introduction: `a906b459`. |
| DG-2d | pending | **NOT BUILT** | `rg prompt_get/prompt_upsert` finds no stored-template producer in the declared runtime path. `hylla-runtime/src/routes.rs:140` accepts caller-supplied task text; `hylla-cli/src/cmd/workflow.rs:231` supplies an empty spawn-input map. No edit-to-delivered-prompt oracle. |
| DG-3 | in_progress | **BUILT** | Selector/default: [ingest.rs:152](/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-cli/src/cmd/ingest.rs:152), `:211`; both omitted and explicit full take the typed refusal at `:293`. `an_omitted_mode_is_full_and_refuses_leaving_the_corpus_empty` asserts mode `:2092`, type `:2097`, missing-route wording `:2103`, zero nodes `:2112`. Narrow-mode control asserts published rows `:2142`/`:2159`, structural completion `:2172`; structural still withholds embeddings through the ordinary pipeline at `:367`. All selector spellings asserted at `:2207`. Caller migrations: `fresh_install_e2e.rs:240`, `search_after_cli_ingest.rs:71`, `scripted_agent_drain.rs:81`; filesystem assertions `:252–274`, search assertion `:176`, persisted-summary assertion `:166`, wire-refusal assertions `:209–218` remain. Commit diff adds mode arguments without removing assertions. Pickaxe introduction: **`7dcaa142`**. Suite execution was not rerun. |
| DG-4 | pending | **NOT BUILT** | `rg IngestMode::Full` and enrichment searches confirm `hylla-cli/src/cmd/ingest.rs:293` immediately refuses full mode. No full-ingest enrichment loop or runtime-derived eligible-set oracle. |
| DG-5 | blocked | **NOT BUILT** | `rg prompt_get` finds no lookup in `hylla-runtime/src/routes.rs`; task text remains externally supplied at `:140`/`:204`. Stored edit/delete cannot drive the required resolver observation. |
| DG-6 | pending | **NOT BUILT** | `rg` inventory finds no `packaging/defaults/enrichment.toml`; searches of `hylla-cli/src/cmd/config.rs` find no route/workflow seeder. Existing `packaging/lagom/enrichment.toml` is a policy asset, not this declaration installer. |
| DG-7 | pending | **NOT BUILT** | `rg materialize_corpus_binding` and `ResolvedCorpus` find no implementation. `SpawnerComposition`, `hylla-runtime/src/lib.rs:220`, has no `resolved_corpus`; route upstream arguments remain copied at `src/routes.rs:213`. |
| DG-7P | pending | **NOT BUILT** | `rg` inventory and symbol search find no `child_opens_bound_corpus.rs`; production materializer is also absent. No bound-versus-decoy real-child oracle. |
| DG-AUDITKEY-SCHEMA | pending | **NOT BUILT** | `workflow_run_id` hits belong to **admissions**, e.g. `hylla-audit/src/model.rs:220`. Promoted `RunMeta` at `:26` lacks it; `runs_by_workflow`, `src/lib.rs:620`, filters definition `workflow_id`. Required promoted-run column/query/migration is absent. |
| DG-AUDITKEY-WRITER | pending | **NOT BUILT** | `rg workflow_run_id` finds no writer in the declared harness path. `hylla-harness/src/workflow.rs:443` promotes `workflow_id`, not workflow-run identity. Concurrent runtime test joins through event-to-child IDs, not the required fresh audit-only run-ID query. |

**44 — hardcode conformance · 23 droplets**

| id | status | verdict | evidence |
|---|---|---|---|
| HC-1 | in_progress | **BUILT** | [e2e_golden.rs:602](/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/tests/e2e_golden.rs:602), `hc1_declared_composite_spawn_trace`: first exact trace assertion `:639`; edited exact trace `:677`; difference `:695`; typed unknown reference and named payload `:708–726`. Loader refuses before engine construction at `:564`. Schema guard `:611` uses production `executable_node_kinds`, which derives from `schema_for!(WorkflowDefinition)` at `src/def.rs:240`/`:263`. Pickaxe introduction: **`80923418`**. |
| HC-2 | pending | **NOT BUILT** | `rg hc2_classifier_uses_declared_taxonomy` absent. `hylla-workflow/src/audit_agent.rs:93` retains compiled `FailureMode`; no declaration-driven classifier taxonomy. |
| HC-3 | pending | **NOT BUILT** | `rg hc3_declared_hook_changes_graph_result` absent. `hylla-workflow/src/hooks.rs:71` retains fixed `HookKind`; `src/def.rs:108` has no named producer/reducer registry. |
| HC-5 | pending | **NOT BUILT** | Fourth-harness oracle absent. `hylla-harness/src/adapters/mod.rs:88` closes `HarnessKind`; `hylla-runtime/src/routes.rs:281` matches only claude/codex/omp. A persisted quill declaration still refuses. |
| HC-7 | pending | **NOT BUILT** | Third-composition oracle absent. `hylla-workflow/src/fusion/mod.rs:296` still dispatches on `bage_unit_level`; required declaration-selected aggregation/attribution path absent. |
| HC-8 | pending | **NOT BUILT** | Custom-event oracle absent. `hylla-workflow/src/event.rs:39` remains a closed `EventName` enum; no declared custom-name admission path. |
| HC-9 | pending | **NOT BUILT** | Declared-transition oracle absent. `hylla-workflow/src/board.rs:24` fixes columns and `:54` fixes event-to-column mapping. |
| HC-R2-10 | pending | **NOT BUILT** | Render oracle and `projection.rs` absent. `app/src/features/kanban/board.ts:41` retains frontend columns; its switch at `:100` consumes compiled event names rather than backend declared projections. |
| HC-R2-11 | pending | **NOT BUILT** | Router-service oracle absent. Router at `hylla-fe-api/src/bin/devserver.rs:631` has no kanban projection registration; `rg projection/kanban` confirms no implementation there. |
| HC-R2-12 | pending | **NOT BUILT** | IPC oracle absent. `app/src-tauri/src/lib.rs:351` registers workflow commands but no projection command; `rg` finds no corresponding command implementation. |
| HC-R2-4 | pending | **NOT BUILT** | Declared-budget oracle absent. `hylla-workflow/src/engine.rs:1179` still calls `HookLimits::default()`; defaults remain at `src/hooks.rs:125`. |
| HC-R2-6 | pending | **NOT BUILT** | Active-worker oracle absent. `hylla-ingest/src/pipeline.rs:962` retains `concurrency.max(1)`; defaults are injected at `:585`. Required nonzero declaration type and missing/zero refusal are absent. |
| HC-R2-9F | pending | **NOT BUILT** | Frozen-context oracle and projection module absent. Existing `content_hash` at `hylla-workflow/src/def.rs:206` is not persisted declared board/event projection context. |
| HC-R3-1 | pending | **NOT BUILT** | `rg persist_declared` finds no writer. `hylla-workflow/src/lib.rs:169` serializes the executable definition; `load_declared` at `:216` supplies only the read/lowering half. |
| HC-R3-10 | pending | **NOT BUILT** | Version-reopen oracle absent. `hylla-settings/src/composite.rs:36` has no `schema_version`; upsert at `:62` accepts only name/body. |
| HC-R3-11 | pending | **NOT BUILT** | `rg hc_r3_http_authored_composite_changes_successful_spawn_trace` absent. HTTP authoring prerequisite is absent; current workflow POST parses executable definitions at `hylla-fe-api/src/bin/devserver.rs:1655`. |
| HC-R3-3 | pending | **NOT BUILT** | Stored-override oracle and `CompositeLibrary::from_settings` absent. `hylla-workflow/src/def.rs:409` loads only `SHIPPED_COMPOSITES`. |
| HC-R3-4 | pending | **NOT BUILT** | Binary judge-roundtrip oracle absent. Devserver still uses typed deserialize/`persist` at `:1655`/`:1663` and ordinary `load` at `:1684`. |
| HC-R3-5 | pending | **NOT BUILT** | HTTP authoring oracle absent. `rg composite` finds no composite handlers/registration in `hylla-fe-api/src/bin/devserver.rs`; no 400→204 authoring transition. |
| HC-R3-6 | pending | **NOT BUILT** | Tauri judge-roundtrip oracle absent. `app/src-tauri/src/settings_cmds.rs:632` deserializes executable `WorkflowDefinition`; `:685` calls ordinary `load`. |
| HC-R3-7 | pending | **NOT BUILT** | IPC authoring oracle and `hylla_composite_upsert` absent from implementation and registration searches. |
| HC-R3-8 | pending | **NOT BUILT** | `rg cli_run_resolves_a_stored_composite` absent. CLI explicitly selects `CompositeLibrary::shipped()` at `hylla-cli/src/cmd/workflow.rs:199`. |
| HC-R3-9 | pending | **NOT BUILT** | Recognizer test absent. Its forbidden wording still exists at `hylla-workflow/src/engine.rs:28`, `:172`, `:394`, `:1243`, and `hylla-harness/src/workflow.rs:5`. |

**45 — workflow autonomy · 27 droplets**

| id | status | verdict | evidence |
|---|---|---|---|
| WA-0 | blocked | **NOT BUILT** | `rg started_run_join` and `workflow_autonomy_start.rs` absent. CLI spawn-input map is empty at `hylla-cli/src/cmd/workflow.rs:231`; existing binary fixture proves a route-free failure, not a completed agent-bearing run. |
| WA-1 | pending | **NOT BUILT** | `custom_hook_dispatch` absent. Fixed `HookKind` at `hylla-workflow/src/hooks.rs:71`; no declaration-selected name/body/result-contract registry. |
| WA-10 | pending | **NOT BUILT** | `taxonomy_replacement` and shipped taxonomy asset absent. Compiled `FailureMode` remains at `hylla-workflow/src/audit_agent.rs:93`. |
| WA-11C | pending | **NOT BUILT** | `qa_failure_event_causes_declared_replanner` absent; cascade asset, supervisor, and causality fixture absent. No subscription-caused replanner activation join. |
| WA-11P | pending | **NOT BUILT** | `declared_agent_communication_boundary` absent; supervisor and permission fixture absent. Existing authority machinery does not implement this declared peer-delivery seam. |
| WA-12 | pending | **NOT BUILT** | `suspended_run_survives_restart`, continuation modules, and restart fixture absent. `hylla-workflow/src/def.rs:108` has no declared wait/continuation shape. |
| WA-2 | pending | **NOT BUILT** | `loop_exit_record` absent. Loop declaration at `hylla-workflow/src/def.rs:149` has only body/max count; execution at `src/engine.rs:1074` lacks predicate-exit outcomes. |
| WA-3 | pending | **NOT BUILT** | `previous_output_binding` absent. `hylla-workflow/src/selector.rs:19` contains only step/field; no previous-iteration selector or initializer. |
| WA-4 | pending | **NOT BUILT** | `failed_step_attempts` absent. Agent declaration `hylla-workflow/src/def.rs:110` has no retry declaration; execution uses shared `ctx.retry` at `src/engine.rs:1367`. |
| WA-5 | pending | **NOT BUILT** | `exhaustion_target_activation` and its fixture absent. No exhaustion-target declaration in `hylla-workflow/src/def.rs`; loop remains counted execution. |
| WA-6 | pending | **NOT BUILT** | `declared_event_roundtrip` absent. Durable event substrate exists, but `hylla-workflow/src/event.rs:39` closes names and definition has no declared payload registry. |
| WA-7 | pending | **NOT BUILT** | `declared_activation_causal_join`, `workflow_supervisor.rs`, and `workflow_dispatch.rs` absent. No durable event→activation store or subscriber execution path. |
| WA-8 | pending | **NOT BUILT** | `escalation_delivery_receipt`, notification module, and delivery fixture absent. No acknowledged declared-recipient delivery seam. |
| WA-9 | pending | **PARTIAL** | Five primitives and composite lowering exist at `hylla-workflow/src/def.rs:108`/`:430`. HC-1’s `hc1_declared_composite_spawn_trace` asserts different declaration-driven traces at `tests/e2e_golden.rs:639`/`:677`. **Missing:** `composition_replacement`, production installation/loading, edit-preserving reinstall, and required agent/reducer comparison. Introduction of lowering: `80923418`. |
| WA-R3-11K | pending | **NOT BUILT** | `replan_cap_is_declared_data`, cascade asset, supervisor, and cap fixture absent. No runtime-generated cap comparison or declared exhaustion transition. |
| WA-R3-11W | pending | **NOT BUILT** | `cascade_escalation_is_declared_data` and all three declared paths absent. Neither escalation variant nor its delivery receipt is implemented. |
| WA-R3-13 | pending | **NOT BUILT** | `resume_advances_saved_frontier_once`, continuation/supervisor modules, and resume fixture absent. Workflow CLI has no resume command. |
| WA-R3-14 | pending | **NOT BUILT** | `unanswered_wait_obeys_declared_timeout`, continuation/notification modules, and timeout fixture absent. No declared wait deadline executor. |
| WA-R3-14R | pending | **NOT BUILT** | `overdue_deadline_claimed_on_recovery` and all declared implementation/test paths absent. |
| WA-R3-14X | pending | **NOT BUILT** | `wait_race_has_one_winner` and all declared paths absent. No persisted wait-claim arbitration. |
| WA-R3-1K | pending | **NOT BUILT** | `generated_declared_hook_kind_dispatches` absent. `hylla-workflow/src/hooks.rs:71` still enumerates Predicate/FanOut/Reduce. |
| WA-R3-6E | pending | **NOT BUILT** | `engine_declares_no_compiled_taxonomy` and recognizer file absent. Both prohibited source sequences actually exist: `src/event.rs:39`, `src/hooks.rs:71`. |
| WA-R3-6F | pending | **NOT BUILT** | Browser oracle and `kanban-open-vocabulary.spec.ts` absent. `app/src/lib/hylla/types.ts:573` and `features/kanban/board.ts:100` retain compiled event vocabulary. |
| WA-R3-6V | pending | **NOT BUILT** | `generated_declared_event_round_trips` absent. Closed event names at `hylla-workflow/src/event.rs:39`; fixed board mapping at `src/board.rs:54`. |
| WA-R3-7C | pending | **NOT BUILT** | `activation_persists_if_and_only_if_its_cause_exists`, activation test, and dispatch repository absent. Migration/exports contain no corresponding durable activation/cause constraint. |
| WA-R3-7D | pending | **NOT BUILT** | `replay_live_overlap_activates_once` and all declared paths absent. No persisted deduplication key or subscriber replay path. |
| WA-v2-C | pending | **NOT BUILT** | `seven_path_exact_causal_join` and fixture absent; dispatch/supervisor modules absent. Existing lifecycle events do not supply the seven required activation-cause joins. |

**46 — harness generation · 25 droplets**

| id | status | verdict | evidence |
|---|---|---|---|
| HG-C2 | pending | **NOT BUILT** | `rg hg_concept_generation` and file inventory: fixture absent. No correlated production extraction→sense/expresses→promoted-run assertion. |
| HG-E2 | pending | **NOT BUILT** | `hg_embedding_contract.rs` absent. Existing `declared_and_agreeing_binds_the_runtime_to_the_wire_model_and_width`, `hylla-ingest/src/content_runtime.rs:425`, checks model/width separately at `:433`; it explicitly makes no request. Required request/result tuple and returned-vector refusal oracle absent. |
| HG-GC2 | pending | **NOT BUILT** | `hg_group_consumption` absent. No stdio group-admin family and no production generation-group consumer; runtime still accepts externally supplied task text. |
| HG-GS2 | pending | **NOT BUILT** | `admin_groups.rs`, `hg_group_mcp.rs`, and `hylla_admin_group_` symbols absent. No requested stdio `{A,B}` listing oracle. |
| HG-GT2 | pending | **NOT BUILT** | `settings_groups.rs`, `hg_group_tauri.rs`, and `hylla_group_create` absent. Existing settings repository is not the requested Tauri operation sequence. |
| HG-HC2 | pending | **NOT BUILT** | `hg_harness_consumption` absent; no stdio harness-admin family. No paired edited-profile process receipts. |
| HG-HS2 | pending | **NOT BUILT** | `admin_harnesses.rs`, `hg_harness_mcp.rs`, and administrative harness wire names absent. |
| HG-J2 | pending | **NOT BUILT** | `harness_judge.rs` and analogy-generation fixture absent. `hylla-mcp/src/tools/concepts.rs:856` constructs HTTP chat; `:863` constructs `ChatAnalogyJudge`. |
| HG-L2 | pending | **NOT BUILT** | `hylla-llm/src/prompts/mod.rs:400` still exposes `pub fn lookup`. Existing compile-fail example at `:382` tests **arity**, and positive example calls public lookup at `:397`; it does not assert external inaccessibility. |
| HG-M2 | pending | **NOT BUILT** | `hg_missing_declarations` absent. No resolver-exposed complete generation declaration-kind population or matching no-spawn/no-generation sweep. |
| HG-OWN2 | pending | **NOT BUILT** | `hg_protocol_ownership` absent. Required deletion has not occurred: `ChatAnalogyJudge` remains at `hylla-concept/src/analogy/verdict.rs:150`. |
| HG-P2 | pending | **NOT BUILT** | `generation_prompt`, `hg_template_delivery`, and their files absent. `hylla-runtime/src/routes.rs:140` still receives task text rather than loading/rendering the selected persisted template. |
| HG-PC2 | pending | **NOT BUILT** | `hg_prompt_consumption` absent; no prompt-admin stdio family or paired production prompt-delivery oracle. |
| HG-PS2 | pending | **NOT BUILT** | `admin_prompts.rs`, `hg_prompt_mcp.rs`, and `hylla_admin_prompt_` symbols absent. |
| HG-R2 | pending | **NOT BUILT** | `generation_route` and `hg_route_selection` absent. Existing route lowering is present, but CLI supplies empty spawn inputs at `hylla-cli/src/cmd/workflow.rs:231`; no edited-route execution receipt. |
| HG-RC2 | pending | **NOT BUILT** | `hg_route_consumption` absent; no administrative route stdio surface or paired reopened-audit receipts. |
| HG-RS2 | pending | **NOT BUILT** | `admin_routes.rs`, `hg_route_mcp.rs`, and `hylla_admin_routes_` symbols absent. |
| HG-S2 | pending | **NOT BUILT** | `hg_summary_generation.rs` and `hg_harness.rs` absent. Existing scripted drain asserts corpus summaries at `hylla-cli/tests/scripted_agent_drain.rs:166`, but does not correlate them with the required promoted agent/harness/model run. |
| HG-W2 | pending | **NOT BUILT** | `hg_packaged_workflow` and the declared enrichment/analogy/generation packaging files absent. No production install/edit/reinstall execution oracle. |
| HG-WC2 | pending | **NOT BUILT** | `hg_workflow_consumption` absent; no workflow-admin stdio family or paired edited-step receipts. |
| HG-WS2 | pending | **NOT BUILT** | `admin_workflows.rs`, `hg_workflow_mcp.rs`, and `hylla_admin_workflow_` symbols absent. |
| HG-X2 | pending | **NOT BUILT** | `rg` finds both legacy identifiers: `ChatModel` at `hylla-llm/src/traits.rs:114`, implementation at `src/openai_compat.rs:232`; `ChatAnalogyJudge` at `hylla-concept/src/analogy/verdict.rs:150`. Transport-absence fixture also absent. |
| HG3-ADMIN | pending | **NOT BUILT** | `rg hylla_admin_` yields no source implementations/registrations. Combined router at `hylla-mcp/src/lib.rs:642` lacks all five families; registry/router parity fixture absent. |
| HG3-GATE | pending | **PARTIAL** | Existing `enforce_orch_only` runs inside typed handlers at `hylla-mcp/src/tools/settings.rs:299`, `:326`, `:353`. `gated_spawn_is_denied_all_three_settings_tools` asserts refusals at `:628`, `:636`, `:642`, and no write at `:645`. **Missing:** pre-deserialization dispatch gate; `src/lib.rs:701` performs only scope checking before router dispatch. Required ranged stdio `{}` oracle absent. Existing gate introduction: `6a0ce416`. |
| HG3-PARITY | pending | **NOT BUILT** | `hg_config_surface_parity`, `hylla_group_create`, and admin workflow module absent. Required ≥17-command family population and derived wire-counterpart comparison cannot be constructed. |

**47 — summary fidelity · 5 droplets**

| id | status | verdict | evidence |
|---|---|---|---|
| SF-F1 | pending | **NOT BUILT** | `rg DocsFidelity/docs_fidelity` yields no implementation. `hylla-model/src/enrichment.rs:56` remains the seven-field struct, with no defaulted fidelity enum or serialization oracle. |
| SF-F2 | pending | **NOT BUILT** | `docs_fidelity` absent from schema/apply searches. Promoted-column list at `hylla-storage-libsql/src/schema.rs:302` still contains only status/review_due/review_pass; no new column, backfill, index, or two-row oracle. |
| SF-F3 | pending | **NOT BUILT** | Field absent from MCP enrich/read searches; `sf_docs_fidelity_roundtrip.rs` absent. No present/omitted/invalid-value wire oracle. |
| SF-P1 | pending | **NOT BUILT** | `rg derive.from.code` finds no directive/recognizer. Shipped code bodies at `hylla-llm/src/prompts/mod.rs:403` request grounded summaries, but lack the required derive-from-code-versus-comments instruction and ranged marker assertion. |
| SF-P2 | pending | **NOT BUILT** | `DocsFidelity` absent; shipped bodies at `hylla-llm/src/prompts/mod.rs:403` contain no fidelity vocabulary. No exhaustive variant-derived prompt recognizer. |

**48 — composite key · 4 droplets**

| id | status | verdict | evidence |
|---|---|---|---|
| CK-B1 | pending | **NOT BUILT** | `rg CAST(name AS BLOB)` finds fixes in other storage code, **not** composites. `hylla-settings/src/composite.rs:103`/`:152` select TEXT; `:165` reads `String`. `composite_name_bytes.rs` is absent, so the referenced formerly ignored oracle is not at HEAD. |
| CK-B2 | pending | **NOT BUILT** | `rg CompositeName` yields no implementation; `typed_name.rs` absent. Composite API still accepts `&str` at `hylla-settings/src/composite.rs:62`, and row name remains `String` at `:40`. |
| CK-B3 | pending | **NOT BUILT** | `composite_ddl_shape.rs` absent; searches find no composite-table CHECK-count recognizer or positive fixture. Existing `opaque_name_stores_and_the_column_defaults_to_nothing` uses the PRAGMA/default guard at `hylla-settings/src/composite.rs:244`; that cannot prove CHECK vocabulary absence. |
| CK-B4 | pending | **PARTIAL** | Correct shared comparison remains at `hylla-settings/src/util.rs:132`, introduced by `df8874c5`. `list_reads_return_their_rows_once_a_real_lock_clears_inside_the_budget` asserts unlimited length/no truncation at `:282` and capped truncation at `:286`. **Missing:** exact `limit == N` versus `N-1` boundary pair; fixture uses `None`/`Some(1)` with more than one seeded row. |

**BUILT and PARTIAL — exclude these 18 from an unchanged builder dispatch**

- **BUILT — DG-1c-v2:** external API contract; `c42b782c`.
- **BUILT — DG-3:** ingest modes, refusal, and caller migrations; `7dcaa142`.
- **BUILT — HC-1:** composite lowering and exact trace/schema oracle; `80923418`.
- **PARTIAL — DG-1c-REGRESSION:** existing assertion; mutation-response evidence outstanding.
- **PARTIAL — DG-2a-CEILINGS:** resolver implemented; prescribed coverage outstanding.
- **PARTIAL — DG-2a-CONSUMER:** wiring implemented; boundary-capture oracle outstanding.
- **PARTIAL — DG-2a-ENVSEAM:** layering implemented; 128-point oracle outstanding.
- **PARTIAL — DG-2a-RETRY:** resolver implemented; prescribed coverage outstanding.
- **PARTIAL — DG-2b-EXACT:** accessor implemented; whole-value oracle outstanding.
- **PARTIAL — DG-2c-ADMISSION:** ordering implemented; handler fixture incomplete.
- **PARTIAL — DG-2c-INPUTS:** refusal implemented; typed handler proof incomplete.
- **PARTIAL — DG-2c-SECRET-ERROR:** one chain covered; two fixtures outstanding.
- **PARTIAL — DG-2c-SECRET-OUTPUT:** limited stream coverage; complete transcript matrix outstanding.
- **PARTIAL — DG-2c-SEED:** required parser argument implemented; numeric boundary controls outstanding.
- **PARTIAL — DG-2c-TRANSCRIPT:** existing join; independent complete expectation outstanding.
- **PARTIAL — WA-9:** composite mechanism implemented; installation/replacement semantics outstanding.
- **PARTIAL — HG3-GATE:** handler gate implemented; pre-deserialization gate outstanding.
- **PARTIAL — CK-B4:** truncation behavior implemented; exact-boundary test outstanding.
