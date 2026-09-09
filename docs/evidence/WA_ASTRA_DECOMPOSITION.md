VERDICT: SUPPORTED

**BLOCKING — The plugging work is still needed.** WA and its comments, both evidence files, and the cross-critique were read. Current bytes confirm the [CLI returns a definition](/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-cli/src/cmd/workflow.rs:10), the [loop unconditionally exhausts its count](/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/src/engine.rs:1079), and its [test requires three spawns](/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/src/engine.rs:2307). Preserve the existing readiness scheduler.

**BLOCKING — Starting already has owners.** DG-2a/b/c are pending; DG-2d is blocked and its stored-template prerequisite still encounters `Template.body: &'static str`. Do not duplicate their implementation. DG-2c alone deliberately refuses populated routes without their spawn inputs; DG-2d is necessary for the agent-bearing proof.

**MAJOR — Superseded proposals must not propagate.** Reject the gap report’s ambient previous-scope proposal and its relegation of declared crash retries to roadmap. AWS explicitly documents successful Map iterations being retried alongside failures; Argo’s recursion references outputs by step name. These support separate controls and explicit bindings, not vendor dependencies. [AWS](https://docs.aws.amazon.com/step-functions/latest/dg/state-map-inline.html), [Argo](https://argo-workflows.readthedocs.io/en/latest/walk-through/recursion/).

Proposed droplets follow. Paths include proposed new files; nothing has been created. The chain is deliberately serial: each predecessor owns shared files first. Every guard below is a prohibition.

**WA-0 — Prove an operator starts an agent-bearing run**

- **Objective:** Join the shipped command’s reported run identity to execution evidence after DG’s implementation lands.
- **Paths:** `crates/hylla-cli/tests/workflow_autonomy_start.rs`
- **ONE observable:** `started_run_join`: the command’s run ID joins to a completed agent step and terminal event in the temporary settings database.
- **Guards:** No admission bypass; no real user data directory; no compiled route or resource defaults.
- **blocked_by:** `[]`, with the external gate below.
- **Instrument:** Real CLI binary with a scripted stdio agent and explicitly isolated configuration/database.
- **External gate:** DG-2a/b/c/d outcomes plus byte verification of production route construction and the call to `run_admitted`. Cross-cascade dependency representation needs orchestrator handling; do not mint an invalid local `blocked_by`.

**WA-1 — Resolve hook kinds from the definition**

- **Objective:** Replace the closed hook-kind vocabulary with a definition-supplied registry and declared result contracts.
- **Paths:** `crates/hylla-workflow/src/hooks.rs`, `crates/hylla-workflow/src/def.rs`, `crates/hylla-workflow/src/validate.rs`, `crates/hylla-workflow/src/engine.rs`, `crates/hylla-workflow/src/lib.rs`, `crates/hylla-workflow/tests/e2e_golden.rs`, `crates/hylla-workflow/examples/kanban_demo.rs`, `crates/hylla-runtime/tests/production_compose.rs`, `crates/hylla-cli/src/cmd/workflow.rs`
- **ONE observable:** `custom_hook_dispatch`: a newly declared hook kind executes under its declared contract without a Rust variant.
- **Guards:** No undeclared-kind fallback; no sandbox weakening; no `Reduce` node; no unreported resource-limit substitution.
- **blocked_by:** `[WA-0]`
- **Instrument:** Persist/load/invoke test with a custom kind; undeclared-name and invalid-result rejection controls.

**WA-2 — Stop a loop on its declared predicate**

- **Objective:** Evaluate explicitly selected body outputs after each iteration and report why iteration stopped.
- **Paths:** `crates/hylla-workflow/src/def.rs`, `crates/hylla-workflow/src/engine.rs`, `crates/hylla-workflow/src/validate.rs`, `crates/hylla-workflow/tests/e2e_golden.rs`
- **ONE observable:** `loop_exit_record`: iteration count and exit reason distinguish predicate satisfaction from cap exhaustion, including satisfaction on the final permitted iteration.
- **Guards:** No silent cap completion; no missing/zero cap; no crash-retry interpretation; no scheduler replacement.
- **blocked_by:** `[WA-1]`
- **Instrument:** Existing engine fake harness. This droplet explicitly owns `loop_runs_exactly_max_iterations`: retain counted-loop coverage and add predicate-controlled cases.

**WA-3 — Bind a previous iteration’s named output**

- **Objective:** Extend ordinary selectors with explicit previous-iteration source selection and explicit first-iteration handling.
- **Paths:** `crates/hylla-workflow/src/selector.rs`, `crates/hylla-workflow/src/def.rs`, `crates/hylla-workflow/src/validate.rs`, `crates/hylla-workflow/src/engine.rs`, `crates/hylla-workflow/tests/e2e_golden.rs`, `crates/hylla-workflow/examples/kanban_demo.rs`
- **ONE observable:** `previous_output_binding`: iteration two’s planner input equals the named QA output from iteration one.
- **Guards:** No ambient inheritance or reserved previous scope; no undeclared initial value; no sibling-loop leakage; no cache reuse across differing resolved inputs.
- **blocked_by:** `[WA-2]`
- **Instrument:** Captured spawn inputs in the engine fake harness, with nested-loop isolation and an explicitly declared initial binding.

**WA-4 — Declare retries for a failed step**

- **Objective:** Let the definition override the declared installation retry policy for an individual agent step.
- **Paths:** `crates/hylla-workflow/src/def.rs`, `crates/hylla-workflow/src/validate.rs`, `crates/hylla-workflow/src/engine.rs`, `crates/hylla-workflow/tests/e2e_golden.rs`
- **ONE observable:** `failed_step_attempts`: changing that step’s declared retry allowance changes only its execution-attempt count.
- **Guards:** No rerunning successful siblings; no QA-verdict interpretation; no hidden retry multiplication; no ambiguity between total attempts and extra retries.
- **blocked_by:** `[WA-3]`
- **Instrument:** Three sibling agents, one failing, with per-step spawn counts and deterministic backoff instrumentation.

**WA-5 — Route exhaustion to a named target**

- **Objective:** Connect a declared exhausted outcome to a named escalation graph target.
- **Paths:** `crates/hylla-workflow/src/def.rs`, `crates/hylla-workflow/src/validate.rs`, `crates/hylla-workflow/src/engine.rs`, `crates/hylla-workflow/tests/exhaustion_transition.rs`
- **ONE observable:** `exhaustion_target_activation`: exhaustion activates exactly the target named by the definition.
- **Guards:** No activation after predicate success; no eager execution of the alternative target; no unknown/cross-scope target acceptance; no compiled escalation identity.
- **blocked_by:** `[WA-4]`
- **Instrument:** Engine execution trace comparing exhausted and predicate-exit cases; change only the declared target and observe the destination change.

**WA-6 — Persist definition-declared events**

- **Objective:** Permit declared event names and payload contracts to cross the existing durable emitter.
- **Paths:** `crates/hylla-workflow/src/event.rs`, `crates/hylla-workflow/src/def.rs`, `crates/hylla-workflow/src/validate.rs`, `crates/hylla-workflow/src/engine.rs`, `crates/hylla-workflow/src/board.rs`, `crates/hylla-workflow/src/audit_agent.rs`, `crates/hylla-workflow/src/fusion/bage.rs`, `crates/hylla-workflow/src/fusion/naive.rs`, `crates/hylla-workflow/examples/kanban_demo.rs`, `crates/hylla-workflow/tests/e2e_golden.rs`
- **ONE observable:** `declared_event_roundtrip`: an event named by the definition survives emission, persistence and replay with its identity and payload intact.
- **Guards:** No compiled QA threshold; no broadcast before persistence; no fabricated board movement for unknown annotation events; no weakening authored-definition validation.
- **blocked_by:** `[WA-5]`
- **Instrument:** Real temporary settings database plus emitter receiver and replay comparison.

**WA-7 — Make a subscribed event activate a declared action**

- **Objective:** Attach a production runtime subscriber that resolves event rules into authorized named actions.
- **Paths:** `crates/hylla-runtime/src/workflow_supervisor.rs`, `crates/hylla-runtime/src/lib.rs`, `crates/hylla-cli/src/cmd/workflow.rs`, `crates/hylla-workflow/src/def.rs`, `crates/hylla-workflow/src/validate.rs`, `crates/hylla-workflow/src/engine.rs`, `crates/hylla-settings/src/workflow_dispatch.rs`, `crates/hylla-settings/src/migrate.rs`, `crates/hylla-settings/src/lib.rs`, `crates/hylla-cli/tests/workflow_event_dispatch.rs`
- **ONE observable:** `event_action_join`: a matching durable event ID joins to one activation of its declared action.
- **Guards:** No action without a matching rule; no authority inferred from event payload; no duplicate activation from replay/live overlap; no silent subscriber lag; no second readiness scheduler.
- **blocked_by:** `[WA-6]`; also requires ruling R1.
- **Instrument:** Real command with scripted agents, temporary database and forced replay/live overlap. Disabling subscription must remove the activation while leaving event persistence intact.

**WA-8 — Deliver escalation to declared recipients**

- **Objective:** Dispatch escalation through declared delivery actions to the orchestrator and user.
- **Paths:** `crates/hylla-runtime/src/workflow_notifications.rs`, `crates/hylla-runtime/src/workflow_supervisor.rs`, `crates/hylla-runtime/src/lib.rs`, `crates/hylla-runtime/tests/workflow_notification_delivery.rs`
- **ONE observable:** `escalation_delivery_receipt`: the escalation event joins to acknowledged delivery at the declared destinations.
- **Guards:** No log-row-only “notification”; no compiled recipient/channel; no unauthorized delivery; no success receipt after delivery failure.
- **blocked_by:** `[WA-7]`; also requires ruling R2.
- **Instrument:** Declared transport’s receipt boundary using a scripted stdio peer where applicable; no listening socket.

**WA-9 — Ship judge and fusion as compositions**

- **Objective:** Replace specialized node variants with replaceable definitions using the five permitted primitives and reducer hooks.
- **Paths:** `crates/hylla-workflow/src/def.rs`, `crates/hylla-workflow/src/engine.rs`, `crates/hylla-workflow/src/selector.rs`, `crates/hylla-workflow/src/validate.rs`, `crates/hylla-workflow/src/lib.rs`, `crates/hylla-workflow/tests/e2e_golden.rs`, `crates/hylla-workflow/src/shipped_definitions.rs`, `packaging/workflows/judge.json`, `packaging/workflows/fusion.json`
- **ONE observable:** `composition_replacement`: editing a shipped composition changes its executed graph through ordinary definition loading.
- **Guards:** No `Judge`/`Fusion` node variants or equivalent identity-based dispatch; no `Reduce` node; no replacement of user-edited definitions.
- **blocked_by:** `[WA-8]`
- **Instrument:** Load and execute original/edited definitions with the same engine; old specialized serialized kinds must refuse.

**WA-10 — Resolve the audit taxonomy from a declaration**

- **Objective:** Make MAST a replaceable default rather than the audit agent’s compiled vocabulary.
- **Paths:** `crates/hylla-workflow/src/audit_agent.rs`, `crates/hylla-workflow/src/def.rs`, `crates/hylla-workflow/src/validate.rs`, `crates/hylla-workflow/src/shipped_definitions.rs`, `packaging/workflows/mast-taxonomy.json`
- **ONE observable:** `taxonomy_replacement`: replacing the declared taxonomy changes the accepted finding identifiers and generated classification instructions.
- **Guards:** No closed MAST enum gate; no silent default after an invalid declaration; no undeclared finding identifiers.
- **blocked_by:** `[WA-9]`
- **Instrument:** Audit-agent contract test with two disjoint declared taxonomies.

**WA-11 — Demonstrate the declared autonomy policy**

- **Objective:** Ship cascade as an example definition and prove the complete operator-to-escalation trace.
- **Paths:** `packaging/workflows/cascade.json`, `crates/hylla-workflow/src/shipped_definitions.rs`, `crates/hylla-cli/tests/workflow_autonomy_policy.rs`
- **ONE observable:** `declared_policy_trace`: the shipped command produces the declared planner/QA repetition and exhaustion-to-delivery trace.
- **Guards:** No compiled two-round cap, twin structure or recipient policy; no replanning after QA passes; no access outside declared agent permissions; no synthetic notification acknowledgment.
- **blocked_by:** `[WA-10]`
- **Instrument:** Real CLI, scripted agents and temporary persisted definitions. Change cap, step names and destination solely in data and compare the resulting trace.

**Developer rulings required before dependent droplets dispatch:**

- **R1 — BLOCKING:** Does “events fire transitions” require subscriber-driven transitions *inside the active run*, or are output-driven QA loops plus event-triggered follow-up actions sufficient? WA-7 must not silently decide this boundary.
- **R2 — BLOCKING:** Identify the orchestrator/user notification destinations and whether escalation must await a human response. Delivery does not imply suspend/resume; a required wait needs separately scoped continuation and timeout work.
- **R3 — MAJOR:** Must exhausted infrastructure failures become selector-addressable data at the target, beyond successful QA output containing a failed verdict? If yes, add a separate error-binding droplet before WA-5.
- **R4 — MAJOR:** Are declared tool permissions the complete communication boundary, or must non-tool state transitions carry independent actor authorization? Preserve existing sealed lagom enforcement; do not invent a second permission model without this ruling.

No files changed and no tests run. Final `git status --short` matches the initial state: only the pre-existing modification to `docs/MVP_DECISIONS_LOG.md`.
