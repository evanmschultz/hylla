Read the planner's report. Critique below; text only, nothing written.

Access date for all new URLs: **2026-09-08**.

---

# A. The four questions

## Q1 — Is per-node retry-as-data universal, or do engines ALSO keep an engine-level policy?

**Both. Finding 5 is right about our gap but wrong about the axis, and if we publish it as written we overstate the outlier claim.**

Engine-level retry configuration **is** precedented:

- **Argo has a controller-level default layer.** PRIMARY, https://argo-workflows.readthedocs.io/en/latest/default-workflow-specs/: `workflowDefaults` in the workflow-controller ConfigMap, and *"Any values under `Workflow.metadata` and `Workflow.spec` can be set as workflow defaults."* Exact YAML: `workflowDefaults: |` → `spec: { ttlStrategy: {...}, parallelism: 3 }`.
  ⚠ **UNVERIFIED:** whether `retryStrategy` specifically is settable there, or exists at `WorkflowSpec` level. I attempted https://argo-workflows.readthedocs.io/en/latest/fields/ and it **timed out at 60 s**. The general sentence above is quoted; the retry-specific instance is NOT. Do not write it.
- **Conductor has a compiled engine ceiling.** PRIMARY taskdef docs (retrieved earlier): `retryCount` — *"Defaults to 3 with maximum allowed capped at 10"*. An engine-level maximum a user cannot exceed by declaration. **This is a §1 HARDCODES-NOTHING violation in someone else's product — cite it as the anti-pattern, never as the model.**
- **Temporal's policy is injected at start, not in a definition** — because there is no definition. Its RetryPolicy is *"an options parameter when starting a Workflow Execution or Activity Execution"* (retrieved earlier). **Structurally that is very close to our `Engine::new` injection.**

**So the precise, defensible sentence is not "we are the outlier for having engine-level retry."** It is:

> **Every engine surveyed that has a declarative definition lets the DEFINITION override the default. Ours has no override site at all.** SFN puts `Retry` on the state; Argo on the template; Conductor on the taskdef; n8n on the node. Argo additionally layers a controller default *beneath* the per-template field. Our `RetryPolicy` is a single layer with nothing above it and — the sharper point — **it is not user-declared at any layer**, which is the §1 problem. Engine-level-ness is not the defect; unoverridable-and-undeclarable is.

**Correction to the report:** §3(d) and table row 5 should say "no per-node override site, and the engine-level default is itself not a declaration" rather than implying engine-level policy is per se wrong.

## Q2 — How do SFN and Argo pass state BETWEEN retry attempts? (the concrete field)

**They largely do not — and that is the finding. Neither engine feeds the previous attempt's OUTPUT into the next attempt of the same unit.** What they expose is three distinct, named, *narrower* things:

**(1) Attempt COUNT to the body.**
- SFN: `$$.State.RetryCount`. PRIMARY https://docs.aws.amazon.com/step-functions/latest/dg/input-output-contextobject.html — Context object contains `"State": { "EnteredTime": ..., "Name": ..., "RetryCount": {{Number}} }`, reachable from `Parameters`, `InputPath`, `OutputPath`, `ItemsPath`, `Variable`, `ResultSelector`, as `"TaskToken.$": "$$.Task.Token"`-style paths or JSONata `$states.context`.
- Argo: `retries`. PRIMARY https://argo-workflows.readthedocs.io/en/latest/variables/ — *"the current retry number when `retryStrategy` is specified"*, available **throughout container and script templates**.

**(2) Previous attempt's ERROR to the retry DECISION only — not to the body.** Argo, same page: `lastRetry.exitCode`, `lastRetry.status`, `lastRetry.duration`, `lastRetry.message` (*"Message output from the last retry"*, v3.5+), available **only within the `expression` field of `retryStrategy`**. They *"evaluate as strings, requiring type casting (e.g. `asInt()`)"* — hence the earlier verbatim `expression: "asInt(lastRetry.exitCode) > 1"`.

**(3) The error PAYLOAD to a DIFFERENT state, via Catch.** SFN, error-handling page (retrieved earlier): *"the catcher adds the error output to the input as a field named `error-info` if there isn't already a field with this name in the input. Then, the catcher sends the entire input to `RecoveryState`."* — i.e. `Catch[].ResultPath` is the named mechanism, and its destination is `Next`, a different state.

**The mechanism that actually carries a refutation forward is not retry at all — it is re-invocation with arguments.** PRIMARY https://argo-workflows.readthedocs.io/en/latest/walk-through/recursion/: *"Templates can recursively invoke each other!"*, and the exit predicate reads the prior step's output —
```yaml
- - name: heads
    template: heads
    when: "{{steps.flip-coin.outputs.result}} == heads"
  - name: tails
    template: coinflip
    when: "{{steps.flip-coin.outputs.result}} == tails"
```

**This is my sharpest critique of the report. WF-2 as specified has no prior art.** The report proposes threading *"iteration N-1's scope into N's ancestor chain (or a reserved `hylla.previous`)"* — **implicit ambient inheritance**. No surveyed engine does that. Every one of them makes the carry-forward **an explicit declared binding**: Argo passes `arguments.parameters` on the recursive invocation and reads `{{steps.X.outputs.result}}` by name; SFN passes `ItemSelector`/`ResultPath`-shaped explicit paths and `$$.State.RetryCount` by explicit reference.

Recommend WF-2 be re-specified as: **the loop body's `inputs` may reference the previous iteration's step outputs by selector** — same resolution machinery the report says already works (`def.rs:80-84`, `hylla.input`), just given a previous-iteration scope to name. Ambient inheritance is hidden state; it will make two identical bodies behave differently depending on nesting depth, and it is far harder to audit than a named selector — which matters more for us than for Argo, because our step outputs are *agent text parsed to JSON* and provenance is the whole product.

## Q3 — Retry a step vs loop a subgraph until a condition: same primitive or different?

**Different, in all four declarative engines, with no exceptions found. And there are THREE concepts here, not two.**

| Engine | (1) retry same unit on failure | (2) fan out over a collection | (3) repeat until predicate |
|---|---|---|---|
| SFN | `Retry[]` — a **field** on a state | `Map` — a **state type** (`ItemProcessor`, `ItemsPath`, `MaxConcurrency`) | `Choice` + back-transition |
| Argo | `retryStrategy` — template field | `withItems`/`withParam`/`withSequence` | **recursion + `when`** |
| Conductor | `retryCount`/`retryLogic` on taskdef | `FORK_JOIN` / Dynamic Fork | `DO_WHILE` operator |
| n8n | `retryOnFail`/`maxTries` on node | Loop Over Items node | — |

PRIMARY for the SFN row: https://docs.aws.amazon.com/step-functions/latest/dg/state-map-inline.html — `Map` is a `Type`, with `ItemProcessor` (*"The definition contains the set of steps to repeat for processing each array item"*), `MaxConcurrency` (*"the upper bound on the number of `Map` state iterations that can run in parallel"*), and **separately** a `Retry` field. Argo loops: https://argo-workflows.readthedocs.io/en/latest/walk-through/loops/ — `withSequence` *"iterates over a sequence of numbers"*, `withItems` *"takes a list of things to work on"*, `withParam` *"takes a JSON array of items, and iterates over it"*.

**And a load-bearing warning from the same SFN page about conflating (1) with (2):** *"If you define Retriers for the *Inline Map state*, the retry policy applies to all `Map` state iterations, instead of only failed iterations. For example, your `Map` state contains two successful iterations and one failed iteration. If you have defined the `Retry` field for the `Map` state, the retry policy applies to all three."* AWS shipped that surprise and had to document it. **If we let one construct mean both, we inherit that bug class.**

**Verdict on finding 6:** the report's *decomposition* is correct by prior art — WF-1 builds concept (3) with an `until` predicate, WF-9 defers concept (1) to roadmap. Those are genuinely separate units and should not be merged. But the report's **prose** blurs them in §3(d): *"It retries the same spawn on failure — it cannot re-run a different node."* **Retry re-running a *different* node is not a capability any engine has, and framing it as a retry deficiency mis-aims the fix.** The mechanism for "on failure, go somewhere else" is universally a *catch/fallback transition*: SFN `Catch[] → Next`, n8n's `onError: 'continueErrorOutput'` plus an error-workflow reference, Argo's `hooks.expression`. **Our escalation gap is best closed by a declared failure-transition target, not by a smarter `RetryPolicy`.** That reframing also interacts with the report's UNKNOWN 1 (must a step FAILURE become data?) — SFN answers yes and gives it a name: `Cause`/`error-info` delivered to the catch target via `ResultPath`.

## Q4 — Does any engine bound a SUSPEND with a timeout?

**I must correct my own earlier report here, and correct the implied reading of Argo.**

**Argo's `suspend: {duration}` is NOT a timeout — it AUTO-RESUMES.** PRIMARY https://argo-workflows.readthedocs.io/en/latest/walk-through/suspending/: the workflow *"can be resumed manually by"* `argo resume WORKFLOW` *"or automatically when a `duration` limit expires"*. So `duration` is a **delay**, and the human-gate form `- name: approve\n  suspend: {}` — the one with no duration — **has no bound in that field at all**. It is not the analogue of `HeartbeatSeconds`, and my previous report should not be read as claiming it is.
⚠ **UNVERIFIED:** whether Argo bounds an unbounded suspend by some other field (`activeDeadlineSeconds` at workflow or template level is the obvious candidate). I did not retrieve it. Do not assert either way.

**SFN bounds the wait because the wait IS a task, not a suspend.** `HeartbeatSeconds: 600` on a `.waitForTaskToken` task → *"If the waiting task doesn't receive a valid task token within that 10-minute period, the task fails with a `States.Timeout` error name"* — and `States.Timeout` is then catchable, so the timeout feeds straight back into `Catch → Next`. **SFN has no suspend construct at all.**

**The best prior art for a bounded human gate is Camunda's timer boundary event.** PRIMARY https://docs.camunda.io/docs/components/modeler/bpmn/timer-events/. Interrupting: *"must have a time duration, or a time date definition. When the corresponding timer is triggered, the activity is terminated"* — explicitly *"commonly used to model timeouts."* Non-interrupting: *"must have either a time duration, a time cycle definition, or a time date definition"*, and with repetitions *"it schedules the timer again until the defined number of repetitions is reached"* — i.e. reminders. Verbatim XML:
```xml
<bpmn:boundaryEvent id="reminder" cancelActivity="false" attachedToRef="process-order">
  <bpmn:timerEventDefinition><bpmn:timeDuration>PT10M</bpmn:timeDuration></bpmn:timerEventDefinition>
</bpmn:boundaryEvent>
```
One construct gives both *nudge the human* and *escalate past the human*, entirely as data.

**Bearing on the report's WF-4 fork (which it correctly escalated rather than picked):** the prior art clusters on **"the human gate is a NODE that waits, with a declared timeout that raises a catchable error"** — SFN and Camunda both — rather than on a run-level `RunStatus::Suspended`. That is evidence the planner did not have, and it partially dissolves the fork: option (a)'s value was resume-without-restart, but neither engine models the gate as a run-level status. **I am not deciding it** — our durable step cache makes (b) genuinely cheap and the fork turns on facts about our replay semantics that I did not read.

---

# B. Where the report is CONFIRMED by prior art

1. **WF-3 placement in `hylla-runtime`, not `hylla-workflow`.** Strongly confirmed: **Argo put event→action in a separate product.** PRIMARY https://argoproj.github.io/argo-events/concepts/sensor/ — *"Sensor defines a set of event dependencies (inputs) and triggers (outputs). It listens to events on the eventbus and acts as an event dependency manager to resolve and execute the triggers."*, declared as a Kubernetes CRD. The engine stayed an engine; the supervisor is a separate declarative object. The report's "dependencies → triggers" rule shape is the exact Sensor shape, arrived at independently.
2. **WF-1's oracle requiring cap-exhausted to be distinguishable from predicate-exit.** Confirmed: SFN makes the two observably different — *"If the error recurs more times than specified, retries cease and normal error handling resumes"*, which fires `Catch`. Prior art agrees a cap exit must be a distinct, catchable outcome. Good NO-SILENT-CAPS instinct.
3. **WF-7 (open event taxonomy) does NOT conflict with `deny_unknown_fields` on the definition.** SFN's own guidance is openness on the *telemetry* side: *"Occasionally, new fields are added to the context. If you are processing the JSON context directly, we recommend crafting code that can gracefully handle new unknown fields… setting `FAIL_ON_UNKNOWN_PROPERTIES` to `false`."* Strict on the authored definition (fail loud on a typo), forgiving on the emitted stream (forward compat) is the standard split. **The report should say this explicitly** — otherwise WF-7 reads as a retreat from fail-loud.
4. **§4's fork should resolve toward "do not build a second model at MVP."** My prior research found authorization lives at the API/tool boundary everywhere: Temporal's `Authorizer` *"contains a single `Authorize` method, which is invoked for each incoming API call"*; Argo's is Kubernetes RBAC on `workflowtaskresults` verbs. The one in-definition example, Camunda `candidateGroups`, is disclaimed by its own docs — *"In Tasklist V2, candidate users and candidate groups are not evaluated by Tasklist for task visibility or assignment."* **So lagom tool-pinning is the mainstream shape, and the in-definition alternative is the one with a documented enforcement hole.** The fork is real but the evidence tilts hard; the report can carry that without deciding.

---

# C. Misapplications / things I would change before this is acted on

1. **WF-2's ambient scope threading** — §A/Q2. Strongest objection. Re-spec as an explicit named binding.
2. **§3(d)'s framing of retry** — §A/Q3. The gap is a failure-transition target, not a better `RetryPolicy`. As written it will send a builder at the wrong seam.
3. **Table row 5 / finding 5's outlier framing** — §A/Q1. Argo layers a controller default; Conductor compiles a ceiling. Say "no override site, and the default is undeclared", not "engine-level retry is the defect".
4. **Any inherited claim that Argo's `suspend: {duration}` is a human-gate timeout** — §A/Q4. It auto-resumes. My earlier report is the likely source of that error if it propagated; correcting it here.
5. **Not a defect, a gap in coverage:** the report's UNKNOWN 1 (does a step failure become data?) is answerable from prior art and worth resolving before WF-1 is built, because it determines whether the `until` predicate reads a *successful* step's `{verdict:"failed"}` or a *failed* step's error payload. SFN, Argo and n8n all support the latter as data (`Catch.ResultPath` → `error-info`; `lastRetry.message`; `onError: 'continueErrorOutput'`). **The industry answer is "yes, failure is data."** That does not decide our scope, but it means choosing the cheaper option is a deliberate narrowing to declare, not a neutral default.

---

# SELF-AUDIT (new claims only; prior report's table stands)

| # | Claim | Backing call | Verdict |
|---|---|---|---|
| 1 | Planner report contents as quoted | Read AUTONOMOUS_WORKFLOW_GAP_2026-09-08.md | VERIFIED |
| 2 | Argo `workflowDefaults` + "any values under Workflow.spec" | WebFetch default-workflow-specs | VERIFIED |
| 3 | Argo has a spec-level or defaultable `retryStrategy` | fields page **timed out at 60 s**; not retrieved | **UNVERIFIED — do not publish** |
| 4 | Temporal default Activity RetryPolicy values | WebFetch failure-detection#activity-retry-simulator — page does not cover it | **UNVERIFIED — could not retrieve** |
| 5 | Argo `lastRetry.*` only in retryStrategy expression; `retries` in templates | WebFetch /variables/ | VERIFIED |
| 6 | SFN `$$.State.RetryCount` in Context object + access paths | WebFetch input-output-contextobject | VERIFIED (verbatim) |
| 7 | SFN error payload reaches only the Catch target as `error-info` | error-handling page, prior batch | VERIFIED for the Catch path |
| 8 | SFN does NOT inject the previous error into a retry attempt | **absence claim** — no doc retrieved stating it either way | **PARTIAL — argued from what IS documented; label SUSPECTED** |
| 9 | SFN Map fields; Map `Retry` applies to all iterations | WebFetch state-map-inline | VERIFIED (verbatim) |
| 10 | Argo withItems/withParam/withSequence | WebFetch walk-through/loops | VERIFIED |
| 11 | Argo recursion + `when` reading prior step output | WebFetch walk-through/recursion | VERIFIED |
| 12 | Argo `suspend: {duration}` auto-resumes, is not a timeout | walk-through/suspending, prior batch | VERIFIED |
| 13 | Whether Argo bounds an unbounded suspend by another field | not attempted | **UNVERIFIED** |
| 14 | Camunda timer boundary event interrupting/non-interrupting + XML | WebFetch timer-events | VERIFIED |
| 15 | Argo Events Sensor definition | prior batch | VERIFIED |
| 16 | SFN forward-compat advice on unknown context fields | input-output-contextobject | VERIFIED (verbatim) — **analogy to our events, not prior art for them; labelled as such above** |
| 17 | n8n has no engine-level retry layer | **not checked** | **UNVERIFIED** |
| 18 | "No exceptions found" for retry≠loop | scoped to SFN/Argo/Conductor/n8n only | **PARTIAL — scope-limited, not universal** |

I read no `crates/` bytes this session; every statement about our code is the planner's claim, quoted, not re-derived by me. Received no further shell-I/O attachment after the one already reported as refused.
