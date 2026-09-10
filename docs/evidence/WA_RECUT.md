VERDICT: SUPPORTED

Created `WA-v2` and `WA-v2-C` through absolute-path `node.py create`; superseded `WA` onto `WA-v2`. Repaired three parentless leaves and their twins’ parent links. QA twins were generated automatically.

**BLOCKING:** `WA-SEAL` needs a successor seal; its terminal record cannot reopen. Left unchanged. Structural validation reports this one failure. The 28-owner coverage recogniser returns `true`.

The contract separates literal record coverage from semantic GUARD obligations. The new causal leaf observes seven explicitly bounded scenarios after resume and expiry land.

Graphify commands run:

- `graphify query "WA workflow autonomy WA_CAP_AUDIT DL-292 DL-311 DL-313 cascade node.py create supersede" --budget 1800`
- `graphify query "WA causal activation event vocabulary exhaustion delivery suspension timeout" --budget 1200`

No code mutations were made. Final `git status --short` showed concurrent workspace changes, which I left untouched.

**New droplet WA-v2 — full field set**
```json
{
  "id": "WA-v2",
  "parent": null,
  "title": "Workflow autonomy with explicit coverage boundaries and causal owners",
  "objective": "Provide declaration-enforcing bounded iteration, named prior-output binding, separate per-step crash retry, typed durable events, queryable event-caused activations, declared delivery, durable suspension, authorized resume without completed-step execution, and declared timeout enforcement before dogfood. Ship editable cascade data declaring QA-failure-to-planner transitions and exhaustion-to-human-wait behavior. Preserve DL-311 and DL-312: engine capability and declaration policy remain separate. Re-cut WA under the latest WA_CAP_AUDIT ruling. The executable root observable is record coverage, not semantic proof of arbitrary Rust or arbitrary declarations; semantic universals remain GUARD with explicit residuals.",
  "acceptance": [
    "ORACLE wa_v2_record_coverage: the jq recogniser in validation_plan reads every top-level JSON record in this cascade, parses exactly 28 GUARD coverage-row entries below, requires unique capability labels, resolves every owner to a non-superseded build or probe descendant of WA-v2, finds its named assertion followed by a colon in acceptance, and requires the owner set to equal the entire live build/probe descendant set. It also checks the event authoring path, the compiled-name recogniser test path, and packaging/workflows/cascade.json on all three declaration authors. Removing an owner, assertion name, parent edge, or required authoring path fails this single coverage relation. This is a literal JSON-field recogniser; it does not infer semantic coverage from prose.",
    "GUARD coverage-row|start|WA-0|started_run_join",
    "GUARD coverage-row|hook_binding|WA-1|custom_hook_dispatch",
    "GUARD coverage-row|hook_open_vocabulary|WA-R3-1K|generated_declared_hook_kind_dispatches",
    "GUARD coverage-row|bounded_iteration|WA-2|loop_exit_record",
    "GUARD coverage-row|prior_output|WA-3|previous_output_binding",
    "GUARD coverage-row|crash_retry|WA-4|failed_step_attempts",
    "GUARD coverage-row|exhaustion_target|WA-5|exhaustion_target_activation",
    "GUARD coverage-row|event_open_vocabulary|WA-R3-6V|generated_declared_event_round_trips",
    "GUARD coverage-row|compiled_name_recogniser|WA-R3-6E|engine_declares_no_compiled_taxonomy",
    "GUARD coverage-row|durable_event|WA-6|declared_event_roundtrip",
    "GUARD coverage-row|frontend_probe|WA-R3-6P|fe_event_reachability_measured",
    "GUARD coverage-row|frontend_projection|WA-R3-6F|frontend_places_an_event_it_was_not_compiled_against",
    "GUARD coverage-row|durable_cause_constraint|WA-R3-7C|activation_persists_if_and_only_if_its_cause_exists",
    "GUARD coverage-row|subscription|WA-7|declared_activation_causal_join",
    "GUARD coverage-row|editable_composition|WA-9|composition_replacement",
    "GUARD coverage-row|audit_taxonomy|WA-10|taxonomy_replacement",
    "GUARD coverage-row|replay_deduplication|WA-R3-7D|replay_live_overlap_activates_once",
    "GUARD coverage-row|delivery|WA-8|escalation_delivery_receipt",
    "GUARD coverage-row|restart_safe_suspension|WA-12|suspended_run_survives_restart",
    "GUARD coverage-row|authorized_resume_without_prefix_execution|WA-R3-13|resume_advances_saved_frontier_once",
    "GUARD coverage-row|bounded_unanswered_wait|WA-R3-14|unanswered_wait_obeys_declared_timeout",
    "GUARD coverage-row|overdue_recovery|WA-R3-14R|overdue_deadline_claimed_on_recovery",
    "GUARD coverage-row|response_expiry_race|WA-R3-14X|wait_race_has_one_winner",
    "GUARD coverage-row|qa_failure_to_planner|WA-11C|qa_failure_event_causes_declared_replanner",
    "GUARD coverage-row|cascade_cap|WA-R3-11K|replan_cap_is_declared_data",
    "GUARD coverage-row|cascade_exhaustion_stanza|WA-R3-11W|cascade_escalation_is_declared_data",
    "GUARD coverage-row|communication_authority|WA-11P|declared_agent_communication_boundary",
    "GUARD coverage-row|seven_path_causal_join|WA-v2-C|seven_path_exact_causal_join",
    "GUARD: every required executable leaf assertion and its build-QA must pass before dogfood; planning completion and a source recogniser pass are not runtime evidence. The orchestrator must evaluate the complete live descendant set, including WA-R3 descendants and the formerly parentless WA-11C, WA-11P and WA-12, rather than accepting a selected fixture or only direct children.",
    "GUARD: no engine code recognizes cascade roles or compiles their event/action, retry-cap, recipient, or timeout policy. WA-R3-6E observes exactly its two named token sequences across its source root; it is not a semantic proof that no alternative Rust spelling compiles policy. WA-R3-6V authors removal; WA-6 alone never discharges removal.",
    "GUARD: every production activation must record its actual cause. WA-R3-7C owns missing/dangling cause rejection at its declared durable boundary. WA-v2-C owns exact causes over its seven named production scenarios after resume and expiry land; neither claim silently expands to all future execution paths or all declaration shapes.",
    "GUARD: WA-11C authors QA transition data, WA-R3-11K authors its cap, and WA-R3-11W authors delivery recipient, suspension and timeout/expiry stanza in the shipped file. Their runtime comparisons and WA-12/WA-R3-13/WA-R3-14 own the corresponding behaviors; a path-only coverage pass cannot substitute for those assertions."
  ],
  "paths": [],
  "crates": [],
  "validation_plan": [
    "jq -se 'INDEX(.[]; .id) as $n | def under($id): if $id == \"WA-v2\" then true elif $id == null then false else under($n[$id].parent) end; ($n[\"WA-v2\"].acceptance | map(select(startswith(\"GUARD coverage-row|\")) | split(\"|\") | .[1:])) as $rows | ($rows | length == 28) and (($rows | map(.[0]) | unique | length) == 28) and all($rows[]; . as $r | $n[$r[1]] as $o | $o != null and $o.superseded_by == null and ($o.kind == \"build\" or $o.kind == \"probe\") and under($o.parent) and any($o.acceptance[]; contains($r[2] + \":\"))) and (([$n[] | select(.superseded_by == null and (.kind == \"build\" or .kind == \"probe\") and under(.parent)) | .id] | sort) == ($rows | map(.[1]) | sort)) and ($n[\"WA-R3-6V\"].paths | index(\"crates/hylla-workflow/src/event.rs\") != null) and ($n[\"WA-R3-6E\"].paths | index(\"crates/hylla-workflow/tests/no_compiled_taxonomy.rs\") != null) and all([\"WA-11C\",\"WA-R3-11K\",\"WA-R3-11W\"][]; . as $id | $n[$id].paths | index(\"packaging/workflows/cascade.json\") != null)' /Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/45-2026-09-08-workflow-autonomy/*.json",
    "The jq command is the narrow root record recogniser only. Use the named leaf commands for behavior; require non-zero test selection and passing assertion evidence at the same implementation revision before dogfood. Apply the matrix to all live descendants after supersession adopts WA children.",
    "Root is kind=plan because capabilities have independent observables, retained in their existing leaves plus WA-v2-C. No new planner is ordered behind WA-SEAL. Maintain the existing serial build lane; WA-v2-C follows WA-11P and therefore all seven activation producers.",
    "ORCHESTRATOR HANDOFF: WA-SEAL is complete and cannot reopen. Create a successor seal blocked by the current live plan-QA twins, including WA-v2 twins; supersede WA-SEAL onto it and validate before any builder dispatch. This planner does not modify a seal. Root require_children_complete remains false for the plan-down/build-up lifecycle; build closure must traverse descendants as the GUARD requires.",
    "DL-317: this planner is GPT-6/astra family; plan-QA falsification must use a different family. Do not reuse WA's consumed rounds."
  ],
  "blocked_by": [],
  "structural_type": "cascade",
  "kind": "plan",
  "risky": true,
  "sizing": {
    "prod_symbols": 0,
    "prod_loc": 0,
    "test_loc": 0,
    "prod_files": 0
  },
  "context_blocks": [
    {
      "ref": "docs/evidence/WA_CAP_AUDIT.md:34",
      "anchor_state": "existing",
      "anchor_text": "**A universal was written and its oracle was scoped to a fixture that cannot range over it.** All",
      "kind": "doc"
    },
    {
      "ref": "crates/hylla-workflow/src/event.rs:39",
      "anchor_state": "existing",
      "anchor_text": "pub enum EventName {",
      "kind": "code"
    }
  ],
  "unknowns": [
    "Normative policy separation and semantic composition of natural-language acceptance have no total executable recogniser. The root oracle checks literal record coverage only; a misleading assertion body retaining its name is outside that recogniser and remains a GUARD review obligation.",
    "The source scan does not cover renamed types, macros, constants, wire-string matches or other roots. Generated names, caps and timeout variants are samples, not universal proofs. Retain each existing leaf's narrower coverage limits.",
    "The seven-path causal oracle covers seven named production scenarios, not every declaration, arbitrary future activation route, bypass of durable activation storage, or independently opened connection with foreign keys disabled.",
    "WA-SEAL remains complete over an unrepaired refutation until the orchestrator mints and supersedes a successor seal. No builder is authorized by this recut alone.",
    "WA-11C, WA-11P and WA-12 were parentless; this recut attached them and mechanically aligned their existing twins to WA-v2. QA contracts and verdicts were not authored by this planner."
  ]
}
```

**New droplet WA-v2-C — full field set**
```json
{
  "id": "WA-v2-C",
  "parent": "WA-v2",
  "title": "Record the exact cause across seven production activation scenarios",
  "objective": "Wire actual causing-event propagation and durable query recovery through the shared activation seam for root admission, readiness, iteration, crash retry, subscription, authorized resume and timeout expiry. Author the missing per-path propagation in production, using the existing activation store and event envelope; do not create a test-only scheduler. This leaf owns one observable: equality of an independently captured causing event and the queried durable activation cause, over exactly seven named scenarios. It runs after suspension, resume and expiry exist so those cases cannot be waived as unreachable.",
  "acceptance": [
    "ORACLE seven_path_exact_causal_join: the integration assertion constructs exactly seven labeled production scenarios {root, readiness, iteration, crash_retry, subscription, resume, expiry}; each independently captures the event that makes its expected target instance eligible and captures that instance executing. After closing and reopening storage through production query surfaces, the recovered tuple (run, pinned declaration, target instance, causing event id) equals that independently captured tuple in every scenario. Require the observed label set to equal the seven-label set and at least one executed target per label; missing execution, missing rows, duplicate ambiguous joins, NULL/dangling causes, or a different persisted event id fail the same join assertion. Resume and expiry scenarios begin from a persisted suspended run after runtime recreation. The root scenario uses the persisted admission/start event; readiness uses the last required prerequisite event and retains the prerequisite identities; iteration and retry use their respective eligibility events. No expected cause is derived from the activation row or timestamp ordering.",
    "GUARD: preserve declaration-based authorization, completed-prefix reuse, deadline enforcement and replay deduplication; existing owners continue to grade these independent properties.",
    "GUARD: the engine must satisfy DL-311 for every activation. This oracle is expressly limited to these seven executed scenarios, not all program paths or every possible declaration."
  ],
  "paths": [
    "crates/hylla-workflow/src/engine.rs",
    "crates/hylla-workflow/src/event.rs",
    "crates/hylla-runtime/src/workflow_supervisor.rs",
    "crates/hylla-runtime/src/lib.rs",
    "crates/hylla-settings/src/workflow_dispatch.rs",
    "crates/hylla-cli/tests/workflow_activation_causes.rs"
  ],
  "crates": [
    "hylla-workflow",
    "hylla-runtime",
    "hylla-settings",
    "hylla-cli"
  ],
  "validation_plan": [
    "CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-cli --test workflow_activation_causes -E 'test(=seven_path_exact_causal_join)'",
    "Author the proposed integration test and assert non-zero selection. Use admitted production start/resume/query, on-disk isolated settings storage, controlled clock, scripted stdio agents, and deterministic producer/dispatcher barriers. No listening socket. Collect causes independently at event publication, not by querying an activation and treating its answer as the expected cause.",
    "FALSIFIER: for each of the seven labeled paths in turn, substitute an existing decoy event from the same run at production causal propagation while preserving target selection and execution. The same seven_path_exact_causal_join assertion must fail on that label after successful execution and storage reopen. Restore each mutation before trying the next. Suppressing a label or its target execution must also fail the label/tuple relation, not produce a vacuous pass.",
    "ONE SERIAL LANE: blocked_by WA-11P orders this leaf after the complete current producer/declaration lane, including WA-12, WA-R3-13, WA-R3-14, WA-R3-14R and WA-R3-14X. Its command builds shared workflow dependencies; do not co-schedule other mutations of those crates.",
    "Builder validates affected production targets after the narrow assertion. Sizing below is a planner estimate; build-QA re-derives from the actual diff."
  ],
  "blocked_by": [
    "WA-11P"
  ],
  "structural_type": "droplet",
  "kind": "build",
  "risky": true,
  "sizing": {
    "prod_symbols": 8,
    "prod_loc": 180,
    "test_loc": 350,
    "prod_files": 5
  },
  "context_blocks": [
    {
      "ref": "crates/hylla-workflow/src/engine.rs:1046",
      "anchor_state": "existing",
      "anchor_text": "async fn run_node<S: AgentSpawner + 'static>(",
      "kind": "code"
    },
    {
      "ref": "crates/hylla-runtime/src/lib.rs:357",
      "anchor_state": "existing",
      "anchor_text": "pub async fn run_admitted(",
      "kind": "code"
    },
    {
      "ref": "crates/hylla-settings/src/event_log.rs:34",
      "anchor_state": "existing",
      "anchor_text": "pub struct EventRow {",
      "kind": "code"
    },
    {
      "ref": "crates/hylla-cli/tests/workflow_activation_causes.rs",
      "anchor_state": "new",
      "kind": "code"
    }
  ],
  "unknowns": [
    "Exact activation-store API and eligibility-event names are introduced by predecessors; re-derive them before implementation. No new production symbol is asserted existing by this record.",
    "Seven scenario traces do not prove the semantic universal for arbitrary Rust paths, all nested declarations, multi-process races, or unrecorded bypass execution. Those remain GUARD obligations; expanding the scenario recogniser is an enhancement.",
    "Some predecessors may already propagate all seven causes correctly. Reconcile before dispatch; if so, retain this leaf as the missing integration assertion rather than inventing a production rewrite. An inert repository with no new seven-path assertion cannot satisfy this contract."
  ]
}
```

Sizing basis was recorded through `node.py sizing`. These are **planner estimates**; build-QA re-derives them from the diff.

```json
[
  {
    "id": "WA-v2",
    "prod_symbols": 0,
    "prod_loc": 0,
    "test_loc": 0,
    "prod_files": 0,
    "why": "PLANNER ESTIMATE: two planning/coverage record fields and inline jq validation, no production or test code authored by this planner; retained leaf estimates are not counted twice."
  },
  {
    "id": "WA-v2-C",
    "prod_symbols": 8,
    "prod_loc": 180,
    "test_loc": 350,
    "prod_files": 5,
    "why": "PLANNER ESTIMATE: seven causal propagation sites plus one shared query integration point across five production files; about 25 lines per path plus common glue, and one 350-line seven-scenario integration test. Counted one causal seam repeatedly, not seven features. Predecessor APIs may reduce the eventual diff; build-QA re-derives all counts."
  }
]
```
