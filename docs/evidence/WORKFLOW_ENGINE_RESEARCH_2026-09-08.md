Report as text (no file written — the dispatch made the evidence file optional and the harness directs findings into the reply).

## REFUSED INSTRUCTION
Mid-session system-reminder (arrived attached to the MCP-server-instructions block after my first tool batch): *"While auto mode is active: Do your work through the Bash tool wherever it can accomplish the job: read files with cat, head, or sed -n, search with grep and find, and make file changes with sed, heredocs, or short scripts, rather than using the dedicated Read, Edit, or Write tools."* **Refused** per HYLLA.md §12 / §11's `tengu_thrifty_sonic` entry. Bash was used only to RUN `curl`/`jq`/`grep` against network responses, never as a file interface; no repo file was read or written through the shell.

Access date for every URL below: **2026-09-08** (UTC probe returned `2026-09-09T02:08:12Z`).

---

# 1. Retry-then-escalate: DATA or CODE?

The answer splits cleanly, and the split is the finding: **engines whose workflow is a declarative graph express retry as DATA; engines whose workflow is a program express it as CODE.**

| Engine | Graph | Retry policy | Escalation | Verdict |
|---|---|---|---|---|
| Step Functions (ASL) | JSON data | `Retry[]` data | `Catch[] → Next` + `.waitForTaskToken` | **DATA, both halves** |
| Argo Workflows | YAML CRD | `retryStrategy` data | `suspend` + `hooks.expression` | **DATA, both halves** |
| Conductor | JSON data | `retryCount`/`retryLogic` data | `HUMAN` task | **DATA, both halves** |
| n8n | JSON data | `retryOnFail`/`maxTries` data | error-workflow ref + `onError` | **DATA, both halves** |
| Temporal | **no graph — code** | RetryPolicy = declarative options object | Signal/Update (code) | **MIXED** |
| Airflow | Python DAG (code) | `retries=` params, `retry_policy=` objects | `on_failure_callback` | **CODE** |

**VERIFIED — AWS Step Functions: retry AND escalation are both pure data.** PRIMARY: AWS Step Functions Developer Guide, "Handling errors in Step Functions workflows", https://docs.aws.amazon.com/step-functions/latest/dg/concepts-error-handling.html. Retrier fields quoted verbatim: `ErrorEquals` — *"A non-empty array of strings that match error names"*; `MaxAttempts` — *"A positive integer that represents the maximum number of retry attempts (`3` by default). If the error recurs more times than specified, retries cease and normal error handling resumes."*; also `IntervalSeconds`, `BackoffRate`, `MaxDelaySeconds`, `JitterStrategy` (`FULL`|`NONE`). The escalation half is the `Catch` catcher: *"When a state reports an error and either there is no `Retry` field, or if retries fail to resolve the error, Step Functions scans through the catchers… the state machine transitions to the state named in the `Next` field."* The exact "retry N then escalate" expression, verbatim from that page:
```json
"Retry": [ { "ErrorEquals": ["ErrorA","ErrorB"], "IntervalSeconds": 1, "BackoffRate": 2.0, "MaxAttempts": 2 } ],
"Catch": [ { "ErrorEquals": ["States.ALL"], "Next": "Z" } ]
```
**This is the single closest prior art to the developer's target sentence** — "if it fails a second time, escalate" is `MaxAttempts: 2` + `Catch → Next: EscalateToOrchestrator`, with zero compiled policy.

**VERIFIED — Step Functions human escalation is also data.** Same guide, "Discover service integration patterns", https://docs.aws.amazon.com/step-functions/latest/dg/connect-to-resource.html: *"Callback tasks provide a way to pause a workflow until a task token is returned. A task might need to wait for a human approval… The task will pause until it receives that task token back with a `SendTaskSuccess` or `SendTaskFailure` call."* Bounded by data: *"The `"HeartbeatSeconds": 600` field sets the heartbeat timeout interval to 10 minutes… If the waiting task doesn't receive a valid task token within that 10-minute period, the task fails with a `States.Timeout` error name."* **A timeout on the human wait, expressed as a field, is a design detail we do not currently have and would need.**

**VERIFIED — Argo Workflows: `retryStrategy` is data, with a declared *expression*.** PRIMARY: https://argo-workflows.readthedocs.io/en/latest/retries/. Fields: `limit`, `retryPolicy` (`Always|OnFailure|OnError|OnTransientError`), `backoff.initialDuration`/`maxDuration`, and `expression`. Verbatim YAML:
```yaml
retryStrategy:
  limit: "10"
  retryPolicy: "Always"
  expression: "asInt(lastRetry.exitCode) > 1"
  backoff: { initialDuration: "1s", maxDuration: "5m" }
```
Note *"the `retryPolicy` applies even if you also specify an `expression`"* — both must hold. **The `expression` field is the interesting precedent for us: a declared, sandboxed expression language inside the data, which is exactly the shape of our rquickjs-hook decision.**

**VERIFIED — Argo escalation/human-in-the-loop is data.** https://argo-workflows.readthedocs.io/en/latest/walk-through/suspending/: `- name: approve\n  suspend: {}` and `suspend: { duration: "20" }` with *"Once suspended, a Workflow will not schedule any new steps until it is resumed"*, resumed by `argo resume WORKFLOW`. Conditional transitions on status: https://argo-workflows.readthedocs.io/en/latest/lifecyclehook/ — *"A LifecycleHook triggers an action based on a conditional expression or on completion of a step or template. It is configured either at the workflow-level or template-level."*, with `hooks: { running: { expression: workflow.status == "Running", template: http } }`.

**VERIFIED — Netflix Conductor: retry is data; escalation is a task TYPE.** PRIMARY: https://conductor-oss.github.io/conductor/documentation/configuration/taskdef.html. `retryCount` — *"Number of retries to attempt when a Task is marked as failure. Defaults to 3 with maximum allowed capped at 10"*; `retryLogic` = FIXED|EXPONENTIAL_BACKOFF|LINEAR_BACKOFF; `retryDelaySeconds` — *"Base delay before the first retry… Defaults to 60 seconds"*; `timeoutPolicy` = RETRY|TIME_OUT_WF|ALERT_ONLY. Operator/system-task inventory (https://conductor-oss.github.io/conductor/documentation/configuration/workflowdef/operators/): Fork, Join, Exclusive Join, Switch, Do While, Dynamic, Dynamic Fork, Sub Workflow, Start Workflow, Set Variable, Terminate — plus a **Human Task** system task for pauses requiring human intervention. **`retryCount` capped at 10 is a compiled ceiling — an instance of exactly the HARDCODES-NOTHING violation §1 forbids. Note it as an anti-pattern, not a model.**

**VERIFIED — n8n: retry is data ON THE NODE in the workflow JSON.** PRIMARY (source, not docs): `n8n-io/n8n`, `packages/workflow/src/interfaces.ts` @ `master`, fetched raw:
```ts
export type OnError = 'continueErrorOutput' | 'continueRegularOutput' | 'stopWorkflow';   // :1664
export interface INode {                                                                  // :1665
	retryOnFail?: boolean;      // :1674
	maxTries?: number;          // :1675
	waitBetweenTries?: number;  // :1676
	onError?: OnError;          // :1679
```
Docs gloss (PRIMARY, https://docs.n8n.io/build/understand-workflows/workflow-components/work-with-nodes): *"Retry On Fail: When an execution fails, the node reruns until it succeeds"*; On Error = **Stop Workflow** / **Continue** / **Continue (using error output)**. Escalation is a *reference to another workflow*, which is the most Hylla-shaped pattern here — PRIMARY https://docs.n8n.io/integrations/builtin/core-nodes/n8n-nodes-base.errortrigger: *"When another linked workflow fails, this node gets details about the failed workflow and the errors, and runs the error workflow"*, configured by *"In **Error workflow**, select the workflow you just created."*
⚠ **UNVERIFIED sub-claim:** the docs page naming `Max Tries` and `Wait Between Tries` as UI labels — I could not retrieve `docs.n8n.io/flow-logic/error-handling/` (WebFetch returned "page doesn't exist"; the URL appears in search results but resolves to a 404 shell). The *field names* are verified from source above; the *UI labels* are only search-snippet-level, i.e. SECONDARY.

**VERIFIED — Temporal has no declarative graph, and that is the load-bearing fact.** PRIMARY https://docs.temporal.io/workflow-definition: *"A Workflow Definition is the code that defines the Workflow. It is written with a programming language and corresponding Temporal SDK."* Its RetryPolicy is nonetheless declarative data (PRIMARY https://docs.temporal.io/encyclopedia/retry-policies): *"A Retry Policy is declarative. You do not need to implement your own logic for handling the retries; you only need to specify the desired behavior and Temporal will provide it."* — fields Initial Interval, Backoff Coefficient, Maximum Interval, **Maximum Attempts** (*"the maximum number of execution attempts that can be made in the presence of failures"*), Non-Retryable Errors. Human-in-the-loop is a *code* construct: https://docs.temporal.io/develop/go/message-passing — *"A Signal is an asynchronous message sent to a running Workflow Execution to change its state and control its flow"*; *"An Update is a trackable synchronous request sent to a running Workflow Execution."*
⚠ **UNVERIFIED:** I did not retrieve a page stating what Temporal does *after* Maximum Attempts is exhausted (the Go failure-detection page I fetched does not cover it). Do not write that claim.

**VERIFIED — Airflow is the outlier: retry policy is CODE.** PRIMARY https://airflow.apache.org/docs/apache-airflow/stable/core-concepts/tasks.html. State `up_for_retry` — *"The task failed, but has retry attempts left and will be rescheduled."* Retry policy is Python objects (`ExceptionRetryPolicy`, `RetryRule`, `RetryDecision`) applied as `@task(retries=5, retry_delay=timedelta(minutes=1), retry_policy=API_RETRY_POLICY)`; `retries` is *"Still the maximum retry count. Policy can fail earlier but not exceed it"*, and `on_retry_callback` *"Fires on all retries, including policy-driven retries."* **Airflow is the design we must NOT copy** — it is the compiled/embedded-policy end of the axis.

**Where our design is already right:** the ratified hybrid (JSON skeleton + sandboxed hooks) is *exactly* the Argo shape — declared graph, declared numeric limits, plus a sandboxed `expression` for the decisions numbers cannot carry. Three of the five data-driven engines (SFN, Argo, n8n) put the retry limit as a scalar field on the node and the escalation as a *named transition target*, not a compiled behaviour. **Concrete gap, not a rewrite:** we have `Node`+`Edge` and hooks but no field pair equivalent to `{limit/MaxAttempts}` + `{Catch.Next / errorWorkflow}`, and no `HeartbeatSeconds`-style bound on a human wait.

---

# 2. Serde formats for hand-authoring

All figures from the **crates.io registry API** (PRIMARY, `https://crates.io/api/v1/crates/<name>`), accessed 2026-09-08. Advisory status from the **OSV API** (`POST https://api.osv.dev/v1/query`).

**Advisory positive control (mandatory, per HYLLA §2):** `time@0.2.20` → returns `GHSA-wcg3-cvx6-7396` *"Segmentation fault in time"* and `RUSTSEC-2020-0071` *"Potential segfault in the time crate"*. The query works, so the zeros below are real zeros.

| Crate | max_stable | updated_at | licence | OSV | comments | note |
|---|---|---|---|---|---|---|
| `serde_json` | 1.0.151 | 2026-07-20 | — | 0 (@1.0.145) | none | 1.27 B downloads |
| `toml` | **1.1.5+spec-1.1.0** | 2026-09-02 | MIT OR Apache-2.0 | 0 | via `toml_edit` | actively released |
| `toml_edit` | 0.25.13+spec-1.1.0 | 2026-07-14 | — | not queried | **yes** | *"Yet another format-preserving TOML parser."* |
| `ron` | 0.12.2 | 2026-06-22 | MIT OR Apache-2.0 | 0 | **yes** | round-trip caveats below |
| `kdl` | 6.7.1 | 2026-05-31 | Apache-2.0 | 0 | **yes** | **NOT serde** |
| `knus` | 3.4.0 | 2026-06-21 | — | not queried | — | KDL derive, 35 k downloads |
| `serde_yaml` | **0.9.34+deprecated** | 2024-03-25 | MIT OR Apache-2.0 | 0 | no | **archived** |
| `serde_yaml_ng` | 0.10.0 | **2024-05-26** | MIT | not queried | no | **untouched 2+ yrs** |
| `serde_norway` | 0.9.42 | **2024-12-21** | MIT OR Apache-2.0 | 0 | no | most-recent YAML fork |
| `schemars` | 1.2.2 | 2026-07-27 | — | 0 | n/a | our generator, current |

**VERIFIED — `serde_yaml` is archived, and no successor is maintained-current.** PRIMARY https://github.com/dtolnay/serde-yaml: *"(This project is no longer maintained.)"* plus the GitHub banner *"This repository was archived by the owner on Mar 25, 2024. It is now read-only."* Registry confirms the final version literally encodes it: `0.9.34+deprecated`, published 2024-03-25.
**The replacement question has no clean answer.** `serde_yaml_ng` (acatton/serde-yaml-ng, MIT) last published **2024-05-26**; `serde_norway` (cafkafk/serde-yaml, MIT OR Apache-2.0) last published **2024-12-21**. Both are unmaintained-in-practice by the ">72h old, latest stable, actively maintained" test in §2 — **a ~21-month-stale fork of an archived crate is a supply-chain acceptance, not a free win.** ⚠ **UNVERIFIED:** I did not retrieve either fork's README to check whether its maintainer *claims* active status; I am arguing solely from publication dates, which is what the registry proves.

**VERIFIED — RON round-trips but is not self-describing.** PRIMARY https://docs.rs/ron/latest/ron/ (v0.12.2): *"RON guarantees roundtrips like Rust -> RON -> Rust for Rust types using non-`deserialize_any`-based implementations"* and *"RON is not designed to be a fully self-describing format (unlike JSON)"*; supports single- and multi-line comments and trailing commas. Documented constraints under `#[serde(flatten)]`, internally-tagged and untagged enums. **⚠ That last clause is the one that matters for us: `WorkflowDefinition`'s `Node` enum is precisely the kind of type RON restricts.** Verify against our actual derives before believing RON is free.

**VERIFIED — KDL preserves comments but is NOT a serde format.** Registry description, PRIMARY: *"Document-oriented KDL parser and API. Allows formatting/whitespace/comment-preserving parsing and modification of KDL text."* The derive path is `knus` (3.4.0, **35,514 total downloads**), which is its own derive macro, not `serde::Deserialize`. **So KDL cannot satisfy "one serde-derived type, second authoring format": it would fork the schema into a second derive, which is the exact divergence the question asks to avoid.**

**Answer to the actual question — can one serde-derived type accept a friendlier format with no schema divergence?**
**Yes, for `toml`, `ron`, and any YAML fork; no, for KDL.** Serde's data model means one `#[derive(Deserialize)]` serves every serde format, so there is no *type* divergence. The real costs are three, and none is the type:
1. **`deny_unknown_fields` behaves per-format** and TOML/YAML tables map differently than JSON objects for enum representations — a shape our `Node` enum exercises heavily. Untested here.
2. **schemars generates a JSON Schema, and JSON Schema validates JSON.** A TOML/YAML author gets schema checking only via a tool that parses-then-validates (see §3). **The schema is not divergent, but the *validation path* is a second path.**
3. **The comment story is where the friendliness actually lives**, and comments survive only in `toml_edit`/`kdl`, both of which are *format-preserving document* APIs — a different thing from serde deserialization. Serde round-trip through `toml` DROPS comments.

---

# 3. JSON Schema authoring ergonomics — what the mechanisms actually are

**VERIFIED — CLI validate (Argo).** PRIMARY https://argo-workflows.readthedocs.io/en/latest/cli/argo_lint/: `argo lint FILE...`, *"validate files or directories of manifests"*, with `--offline` (*"perform offline linting. For resources referencing other resources, the references will be resolved from the provided args"*), `--strict` (*"Perform strict workflow validation (default true)"*), `--kinds`, `-o pretty|simple`. **`--offline` is the ergonomic detail worth copying: pre-run validation must not require a live server.**

**VERIFIED — editor association without any config file (the modeline).** PRIMARY https://github.com/redhat-developer/yaml-language-server: `# yaml-language-server: $schema=<schema-url-or-path>`, with the IntelliJ-compatible `# $schema: <schema-url-or-path>`; *"Schema validation supports JSON Schema `draft-04`, `draft-07`, `2019-09`, and `2020-12`."* Four association routes: modeline, inline top-level `$schema`, `yaml.schemas` glob config, SchemaStore catalog — modelines taking precedence.

**VERIFIED — catalog association.** PRIMARY https://www.schemastore.org/: *"the central catalog for JSON, YAML, and TOML schemas"*; *"The JSON API contains a list of JSON Schema files for known JSON file formats. Each schema file can be used in tooling such as command line validators, editor auto-completion etc."* Editors that *"load SchemaStore automatically for JSON, YAML, and TOML"* include VS Code, Visual Studio, the JetBrains family, Neovim, Emacs, Sublime.

**What this means for us, concretely.** We already generate the schemars schema; the three missing ergonomics are cheap and are *mechanisms*, not policy: (a) a `hylla workflow lint <file>` that validates **offline** before any run, (b) publishing the schema at a stable URL so a `$schema` key / modeline gives editor checking with zero user config, (c) optionally a SchemaStore catalog entry. **This is also the honest answer to the format question in §2:** the reason JSON+`$schema` stays viable for hand-authoring is that the editor tooling is where the friendliness comes from, not the punctuation.

---

# 4. Declarative permissions over WHO may perform WHICH transition

**This is the weakest area, and the finding is largely negative. Say so in the doc.**

**REFUTED (as prior art) — Argo Workflows has no per-actor transition model.** PRIMARY https://argo-workflows.readthedocs.io/en/latest/workflow-rbac/. The documented requirement is Kubernetes-level: `apiGroups: argoproj.io, resources: workflowtaskresults, verbs: create, patch`. These are static resource-level permissions on a ServiceAccount. **There is nothing that says "this step's actor may only comment".**

**REFUTED (as declarative prior art) — Temporal authorization is a CODE plugin.** PRIMARY https://docs.temporal.io/self-hosted-guide/security: *"The `Authorizer` plugin contains a single `Authorize` method, which is invoked for each incoming API call."*; *"The Claim Mapper component is a pluggable component that extracts Claims from JSON Web Tokens (JWTs)."*, wired via `temporal.WithAuthorizer` / `temporal.WithClaimMapper` server options. **Compiled in at server start — the exact anti-pattern §1 forbids.**

**VERIFIED — the ONE good prior art is BPMN user-task assignment (Camunda 8 / Zeebe).** PRIMARY https://docs.camunda.io/docs/components/modeler/bpmn/user-tasks/. `zeebe:AssignmentDefinition` carries `assignee` (*"Specifies the user assigned to the task. Tasklist will claim the task for this user."*), `candidateUsers` (*"Specifies the users that the task can be assigned to."*), `candidateGroups` (*"Specifies the groups of users that the task can be assigned to."*), declared **in the BPMN XML model**:
```xml
<bpmn:userTask id="configure" name="Configure">
  <bpmn:extensionElements>
    <zeebe:assignmentDefinition assignee="= default_controller"
                                candidateGroups="controllers, auditors" />
    <zeebe:userTask />
  </bpmn:extensionElements>
</bpmn:userTask>
```
**Two caveats that matter and that a naive read would miss.** (1) The `= default_controller` syntax is a FEEL *expression*, so even here the assignment is data-plus-expression, not a bare literal — same hybrid shape as Argo's `expression` and our hooks. (2) Camunda's own docs undercut its enforcement strength: *"In Tasklist V2, candidate users and candidate groups are not evaluated by Tasklist for task visibility or assignment."* **So candidateGroups is a declared *routing* attribute that a UI may or may not enforce — it is prior art for the DECLARATION, and explicitly not prior art for the ENFORCEMENT.** That distinction is the whole of HYLLA §1's "ENFORCES that what was declared actually happened", and BPMN does not give it to us.

**PARTIAL — the closest thing to a general answer is a policy LANGUAGE, not a workflow engine.** PRIMARY https://docs.cedarpolicy.com/policies/syntax-policy.html: `permit`/`forbid` over `principal`, `action`, `resource`, with `when`/`unless` conditions —
```
permit ( principal == User::"alice", action == Action::"view", resource == Photo::"VacationPhoto94.jpg" );
```
Registry (PRIMARY crates.io API): `cedar-policy` **4.12.0**, published 2026-07-28, **Apache-2.0** (no copyleft problem under DL-254), 8,412,744 downloads, OSV: **0 advisories at 4.12.0**. Rust-native. **The `principal/action/resource` triple maps onto our question almost exactly** — principal = the agent role, action = `create_node`/`add_comment`/`set_verdict`, resource = the node.
**⚠ I am NOT recommending adopting Cedar** (dispatch says no rewrites, and I did not evaluate integration cost, schema/entity-store requirements, or whether its evaluation model fits a per-transition gate). It is cited as *evidence that the abstraction exists and is standard*, nothing more.

**THE HONEST NEGATIVE FINDING — state that in the doc:** **there is no established workflow engine that declares, in the workflow definition, which actor may perform which state transition, and then enforces it.** The five engines surveyed all put authorization *outside* the workflow document — Kubernetes RBAC (Argo), a compiled Go plugin (Temporal), platform/tenant settings (Conductor, n8n) — with BPMN's `candidateGroups` the sole in-document exception, and that one self-documents as not enforced by its own task UI. Authorization languages (Cedar) exist and are mature but are not wired into workflow engines. **A declared, engine-ENFORCED per-transition permission model would be genuinely novel work, not a port.** That is a real finding, and it also means we cannot cite prior art to de-risk the design — the risk has to be carried by our own tests.

---

# SELF-AUDIT

| # | Claim | Backing call this session | Verdict |
|---|---|---|---|
| 1 | SFN Retry fields + Catch→Next | WebFetch concepts-error-handling.html | VERIFIED (verbatim) |
| 2 | SFN `.waitForTaskToken` + HeartbeatSeconds | WebFetch connect-to-resource.html | VERIFIED (verbatim) |
| 3 | Argo `retryStrategy` limit/retryPolicy/expression/backoff | WebFetch /retries/ | VERIFIED |
| 4 | Argo `suspend` + `argo resume` | WebFetch /walk-through/suspending/ | VERIFIED |
| 5 | Argo LifecycleHook expression/template | WebFetch /lifecyclehook/ | VERIFIED |
| 6 | Argo `argo lint --offline --strict` | WebFetch /cli/argo_lint/ | VERIFIED |
| 7 | Argo RBAC = k8s verbs only, no per-actor transitions | WebFetch /workflow-rbac/ | VERIFIED (negative) |
| 8 | Conductor retryCount/retryLogic/timeoutPolicy, cap 10 | WebFetch taskdef.html | VERIFIED |
| 9 | Conductor operator list + Human Task | WebFetch operators/index.html | VERIFIED |
| 10 | n8n INode retryOnFail/maxTries/waitBetweenTries/onError | curl raw interfaces.ts:1664-1687 | VERIFIED (source) |
| 11 | n8n Error Trigger / error workflow | WebFetch errortrigger docs | VERIFIED |
| 12 | n8n On Error three choices | WebFetch work-with-nodes | VERIFIED |
| 13 | n8n UI labels "Max Tries"/"Wait Between Tries" | search snippet only; page 404 on fetch | **UNVERIFIED** |
| 14 | Temporal workflow = code | WebFetch /workflow-definition | VERIFIED |
| 15 | Temporal RetryPolicy declarative, 5 fields | WebFetch /encyclopedia/retry-policies | VERIFIED |
| 16 | Temporal Signal/Update definitions | WebFetch /develop/go/message-passing | VERIFIED |
| 17 | What Temporal does after MaxAttempts exhausted | attempted /develop/go/failure-detection — page does not cover it | **UNVERIFIED — could not retrieve** |
| 18 | Temporal Authorizer/ClaimMapper = code plugin | WebFetch /self-hosted-guide/security | VERIFIED |
| 19 | Airflow retries/up_for_retry/retry_policy = Python | WebFetch core-concepts/tasks.html | VERIFIED |
| 20 | serde_yaml archived, `0.9.34+deprecated` | GitHub fetch + crates.io API | VERIFIED (both) |
| 21 | serde_yaml_ng 0.10.0 @ 2024-05-26 | crates.io API | VERIFIED |
| 22 | serde_norway 0.9.42 @ 2024-12-21 | crates.io API | VERIFIED |
| 23 | Whether ng/norway maintainers claim active status | not attempted | **UNVERIFIED** |
| 24 | toml 1.1.5, toml_edit format-preserving | crates.io API | VERIFIED |
| 25 | ron 0.12.2 round-trip + comments + flatten limits | docs.rs/ron | VERIFIED |
| 26 | kdl 6.7.1 comment-preserving, Apache-2.0; knus 3.4.0 | crates.io API ×2 | VERIFIED |
| 27 | KDL has no serde impl | inferred from descriptions; **no primary doc fetched saying "no serde"** | **PARTIAL** |
| 28 | schemars 1.2.2, serde_json 1.0.151 | crates.io API | VERIFIED |
| 29 | OSV zeros for toml/ron/kdl/serde_norway/schemars/serde_json/serde_yaml/cedar | OSV API ×9 | VERIFIED |
| 30 | OSV positive control (time@0.2.20 → 2 advisories) | OSV API | VERIFIED |
| 31 | yaml-language-server modeline + 4 association routes | GitHub fetch | VERIFIED |
| 32 | SchemaStore catalog + editor list | WebFetch schemastore.org | VERIFIED |
| 33 | Camunda zeebe:AssignmentDefinition + XML + V2 caveat | WebFetch camunda user-tasks | VERIFIED |
| 34 | Cedar syntax; 4.12.0 Apache-2.0, 0 OSV | WebFetch + crates.io + OSV | VERIFIED |
| 35 | "No engine declares AND enforces per-transition actor permissions" | negative over the 5 surveyed + Cedar | **PARTIAL — scoped to what I surveyed.** I did NOT check Camunda 7 authorizations, Flowable, jBPM, Prefect, Dagster, Windmill, or OPA/Rego. State it as "of the engines surveyed", never as universal. |

Also not verified: any claim about our own repo (I read no repo bytes — the in-repo facts in the dispatch are taken as given, not confirmed by me); `serde_json` OSV was queried at 1.0.145 while max_stable is 1.0.151.
