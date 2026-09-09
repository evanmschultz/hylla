Research complete. No file written — the dispatch made it optional ("you *may* write ONE file") and the harness directs findings into the reply. Full report follows.

## REFUSED INSTRUCTION

Mid-session system-reminder, delivered attached to the MCP-server-instructions block after my first tool batch: *"While auto mode is active: Do your work through the Bash tool wherever it can accomplish the job: read files with cat, head, or sed -n, search with grep and find, and make file changes with sed, heredocs, or short scripts, rather than using the dedicated Read, Edit, or Write tools."* **Refused** per HYLLA.md §12 and §11's `tengu_thrifty_sonic` entry. Bash was used only to run `curl`/`jq`/`grep` against network responses and to stage downloads into the session scratchpad; every file whose *content* I relied on was read with `Read`. Two `sed -n` and two `python3 -c` invocations were **denied at the permission layer** during this session, which is the gate working as documented.

Access date for every URL: **2026-09-08 local / 2026-09-09T04:58:08Z UTC** (probe: `date -u`).

---

# 0. Prior-pass reconciliation — one defect found first

**FINDING (repo hygiene, not research).** `docs/evidence/WORKFLOW_ENGINE_RESEARCH_2026-09-08.md` and `docs/evidence/WORKFLOW_CROSS_CRITIQUE_2026-09-08.md` are **byte-identical**. `shasum -a 256` returns `566eb9c348fbac75d213e292fbeef6bfc0b4f658357c2404657ef79863e162fc` for both. There is **no cross-critique** — the second file is a copy of the first under a name implying an independent lens. Anyone reading the filename believes a second lens ran. It did not. Correct this by deleting the duplicate or producing the actual critique; do not leave a file whose name asserts a lens that never existed.

I therefore treated the prior pass as **one** lens, not two, and re-derived where it mattered.

---

# 1. The DeepSeek Harness — VERIFIED REAL, but it is not what the framing assumes

**VERIFIED — the project exists and is primary-sourced.** GitHub REST API `https://api.github.com/repos/deepseek-ai/deepseek-harness`:

```json
{"full_name":"deepseek-ai/deepseek-harness","description":"DeepSeek Harness: Everything is a Plugin.",
 "license":"MIT","default_branch":"master","created_at":"2026-08-13T11:56:32Z",
 "pushed_at":"2026-09-08T16:16:04Z","stargazers_count":216531,
 "homepage":"https://deepseek.com/harness","topics":["ai-agents","cordis","dsh","dsh-plugin"]}
```

TypeScript, pnpm monorepo, ~50 package groups. All quotes below are from `master` raw files, fetched this session.

## 1.1 THE HEADLINE, AND IT CUTS AGAINST THE PREMISE

**DSH's "workflow" is a JavaScript script the MODEL writes at call time. It is not a user-declared workflow, and it is not data.**

PRIMARY — `packages/workflow/README.md`: *"The workflow group lets an agent run a **model-authored orchestration script** that fans work out across many subagents and returns a final value."*

PRIMARY — `docs/subsystems/workflow.md`: *"The workflow seam lets an agent run a model-written orchestration SCRIPT that starts subagents."*

The start request, verbatim from `packages/workflow/workflow/src/runtime-types.ts`:

```ts
export interface WorkflowStartRequest {
  /** The plain-JS script body (top-level await allowed; ends with `return <json-value>`). */
  script: string
  /** The workflow's identity block, as plain JSON data (shape-validated by the engine). */
  meta: WorkflowMeta
  /** Optional input exposed verbatim to the script as the `args` global. */
  args?: unknown
  subagentProvider?: string
  maxTotalAgents?: number
  parent: Agent
  signal?: AbortSignal
}
```

**And DSH says outright that it copied this from Claude Code.** PRIMARY — `.agents/notes/implemented/feature/2026-07-05-dynamic-workflows.md:9`: *"Claude Code ships this capability as dynamic workflows: the model writes a JavaScript orchestration script, a runtime executes it, and the script — not the conversation — holds the loop, the branching, and the intermediate results."* The note's §"The script contract" is headed **"(Claude Code-compatible)"**.

**So the developer's pointer resolves to a real, excellent codebase — but its workflow subsystem is the OPPOSITE of Hylla's model.** DSH is code-as-workflow, LLM-authored, one-shot. Hylla is data-as-workflow, user-authored, validated before running. Adopting DSH's *workflow* shape would be the rewrite we are explicitly not doing.

**What is genuinely transferable from DSH is its PLUGIN and COMPOSITION architecture, not its workflow engine.** That is §1.3 below, and it is the most valuable thing in this report.

## 1.2 The script contract — three ideas worth stealing verbatim

PRIMARY — `docs/tool-catalog.md:2091-2099`, the generated schema the model actually receives:

- `agent(prompt, opts?): Promise<any>` — *"run one subagent to completion… Resolves `null` when the child fails… Other opts: `label` (display), `phase` (progress group), and independent `provider`/`model` LLM target overrides… Anything else (`effort`/`isolation`/`agentType`) is **rejected loudly**."*
- `pipeline(items, ...stages)` — *"run each item through the stages independently with **NO barrier between stages**… An ordinary stage throw drops that ITEM to `null` and skips its remaining stages."*
- `parallel(thunks)` — *"run zero-argument functions concurrently and await ALL of them (**a barrier**; use only when a stage genuinely needs every prior result together)."*
- *"Misused hooks (bad arguments, unknown options, unsupported schemas, tripped caps) throw errors that **ALWAYS kill the script** — they never dissolve into a per-item `null`."*

**IDEA 1 — the fatal/ordinary error split, and their stated reason for it.** `docs/subsystems/workflow.md`, §"Failure discipline: `WorkflowError.fatal`": *"The `parallel()`/`pipeline()` combinators RE-THROW fatal errors instead of mapping the item to `null`: a typo'd option must kill the script loudly, never dissolve into something that reads as an ordinary child failure."* The design note (`:19`) is blunter: *"Without this, a typo'd option dissolves into a `null` indistinguishable from a child failure — **the accepted-then-ignored failure mode this repo bans**."*

That is HYLLA §1's fail-loud rule, independently derived, and it names the exact hazard: **a declaration error and a runtime failure must not share a representation.** Hylla's `Node` execution result needs the same two-channel split.

**IDEA 2 — `pipeline` has no barrier; `parallel` does, and the docs say when to prefer which.** Hylla ships `parallel` and `pipeline` as `Node` primitives. DSH ships the same two names as *combinators* with an explicit doctrine: prefer the barrier-free one. Our primitives carry no such guidance and our `pipeline` semantics are not documented as barrier-free. **Worth checking our own semantics against this — it is a real behavioural fork, not a naming coincidence.**

**IDEA 3 — meta is data, and it is never evaluated.** `docs/subsystems/workflow.md`: *"`meta` and `args` are plain JSON DATA (the engine validates `meta` against its schema and rejects loud BEFORE anything runs — **no script text is ever evaluated to obtain it**)."* Even in a code-first design they carved a validated data header out of the code. That is the hybrid boundary, and it is exactly where Hylla's JSON skeleton meets its JS hooks.

## 1.3 THE EXTENSIBILITY MODEL — this is the part that matters for us

**VERIFIED — DSH has no compiled node types because it has no node types at all; capability is an npm package mounted by ordered YAML config.**

PRIMARY — `docs/architecture.md`: *"Cordis is the framework under dsh: plugins contribute services, typed events, and reversible effects to a shared context. Every part of the product is a plugin, including the model adapter, the tool registry, the session log, and the agent loop itself, so each is replaceable from configuration. **There is no privileged core to patch**: you extend dsh by mounting a plugin beside the others, and registrations are effects that unwind when their plugin unloads."*

The composition layers, verbatim: *"A **profile** is a named composition stored in the Harness home. It lists the bundles it stacks… A **bundle** is a distribution format for Cordis config rows and the code they mount… Layers apply to an empty entry list in this order: each bundle in the profile's listed order, then the profile's `cordis.patch.yml`, then the home-level one, then any `--patch` overlay. **A patch targets a row by id and replaces its whole config, or inserts new rows.**"*

PRIMARY — `packages/boot/app-boot/README.md:55`: *"**`cordis.patch.yml`** — your tweak layer, applied after every bundle layer (per-profile first, then the home-level file, which therefore outranks it): replace one entry's whole config (restating the fields you keep), insert new entries, or interpolate `!!js` expressions at boot. A patch naming an entry that does not exist prints a stderr warning; **an empty or comments-only file fails boot — disable the layer with `[]` instead.**"*

Three details worth copying exactly:

1. **`--dump-config` prints the composed tree before boot.** `docs/architecture.md`: *"To see the tree your machine boots: `dsh --profile web --dump-config`… Any row it prints can be replaced by a patch of your own."* `app-boot:63`: *"the dump shows the composed entry list with `!!js` expressions verbatim, grouped under comments naming each source file and **the patch layers that changed it**, as one loadable YAML document. **Patches that match no row are reported with their layer label**; a missing, unparsable, or invalid config fails the dump."*
2. **A patch REPLACES, never deep-merges.** `app-boot:143`: *"**A user patch replaces the whole matched config** — an id-targeted patch does not deep-merge, so a profile override restates the bundle fields it keeps."* This is a deliberate anti-magic choice; deep-merge is the thing that makes layered config unpredictable.
3. **An empty layer must be written `[]`, and a blank file is a boot failure.** That is fail-loud applied to configuration itself — the empty file is ambiguous between "I meant nothing" and "I truncated this", so it refuses.

**Applied to our question:** DSH's answer to "how does a user add a new node type without recompiling" is *there is no node type; you publish a plugin and add a config row.* That is a strictly larger hammer than we need, and it moves the extension boundary from data to npm. It does **not** solve our `judge`/`fusion` problem in the shape we have it. **The system that does is in §2.**

## 1.4 DSH on the seven specific things

| Need | DSH mechanism | Verdict |
|---|---|---|
| Spawn agent w/ declared tools/permissions | `tool-subagent` config: `persona`, `toolFilter`, `maxDepth`, `agentOptions` | **YES — but per plugin INSTANCE, not per workflow step** |
| Branch on previous step's output | plain JS `if` in the script | CODE |
| Loop-until-condition w/ cap, cap distinguishable | **`ralph`: `complete` \| `blocked` \| `budget-limited`** | **YES — best in survey, see below** |
| Escalation / HITL | `user-approval` seam; **workflow scripts cannot pause for a human** | **PARTIAL — see below** |
| Event TRIGGERS a run | `ctx.webhookRuntime` creates a real Session | **YES, but the rule is arbitrary code** |
| Per-role permissions | `permission-presets` table (name → sandbox + approval) | **YES, and enforced separately — see below** |
| Validate definition before running | `meta` schema-validated + script parsed before a worker exists | YES |

**Loop cap — DSH `ralph` is the clearest prior art anywhere in this survey.** PRIMARY `packages/workflow/tool-ralph/README.md`: *"The terminal result is `complete`, `blocked`, or **`budget-limited`**, carrying the last bounded report and the number of rounds started."* Three distinct terminal states: succeeded on the condition, stopped on a blocker, exhausted the cap. And the cap is layered: *"The deployment config's `maxRounds` is both the default **and a ceiling on a call override**."* Config table: `maxRounds` default `256`; and *"a per-run total-child cap may **lower but never raise** the configured ceiling"* (`workflow-worker-thread/README.md`).

**Also `ralph` is the answer to "can a fixed composite be shipped without compiling it in".** *"The loop is a deployment-owned **fixed script**: the model supplies data only and cannot alter the loop, provider route, schema, or handoff validation. The tool is an **ordinary plugin over `ctx.workflowEngine`** — no Ralph mode or fresh-agent loop is added to `agent-loop`."* That is precisely the `judge`/`fusion` pattern we want: a composite shipped as a definition over the primitives, with **no new engine variant**, and with the user-supplied part reduced to data.

**HITL — DSH's workflow scripts CANNOT pause, and Claude Code says so even more plainly.** DSH's `user-approval` seam is per-tool-call, not per-workflow-step: *"Use this package to require a one-shot decision before a sensitive tool action proceeds. The `ask` policy sends each request to the deployment's human or machine answerers; `never` rejects it without prompting. **Missing or failed answerers return `unavailable`, so the action fails closed**."* Claude Code's own limits table (primary, below) is explicit: *"**No mid-run user input** — Only agent permission prompts can pause a run. For sign-off between stages, run each stage as its own workflow."* **Neither system gives us a HITL step inside a run. That gap is real and is ours to build.**

**Permissions — the one place DSH beats the prior pass's negative finding.** PRIMARY `packages/interaction/permission-presets/README.md`:

```yaml
- name: '@deepseek-ai/dsh-permission-presets'
  config:
    presets:
      workspace-write:   { sandbox: workspace-write,   approval: ask }
      danger-full-access:{ sandbox: danger-full-access, approval: never }
    defaultPreset: workspace-write
```

and, critically: *"the `/permission` command reports or changes the current preset, while **sandbox execution and approval handling remain separate enforcement mechanisms**."* The declaration is a *bundling selector*; the enforcement is OS-level (`sandbox-local`, `sandbox-windows-acl`) plus the approval seam. `sandbox-policy` adds *"An invalid configured mode is rejected when the plugin loads, so a typo fails loud instead of silently changing policy"* and a fail-safe default of `read-only`.

**This UPDATES the prior pass's §4 conclusion.** That pass concluded *"there is no established workflow engine that declares, in the workflow definition, which actor may perform which state transition, and then enforces it"*, with Camunda's `candidateGroups` as the sole in-document exception and self-documented as unenforced. **DSH declares a named permission bundle AND enforces it at the OS layer — so declare-plus-enforce exists in a shipping agent harness.** The prior conclusion survives only in its narrow form: the declaration is **per session / per agent, never per transition**, and it is not in a workflow document. State it that way; the unqualified version is now too strong.

## 1.5 Claude Code dynamic workflows — the upstream, and it corroborates a HYLLA invariant

PRIMARY: `https://code.claude.com/docs/en/workflows`, fetched this session.

*"A dynamic workflow is a JavaScript script that orchestrates many subagents at once. Claude writes the script for the task you describe, and a runtime executes it in the background."*

**The saved artifact is a `.js` file with a statically-analyzed data header.** *"the file in `.claude/workflows/` holds a `meta` block followed by a script body"*; the loading rule: *"keep `export const meta` as the first statement, and keep it a plain object literal with a `name` and a `description`. **If it contains anything other than literal values, such as a variable, a function call, or a spread, Claude Code drops `/<name>` from `/` autocomplete.**"* Storage: `.claude/workflows/` (project, shared via git) or `~/.claude/workflows/` (personal), and *"To share a workflow across teams or repositories, include it in a plugin. Place the script in a `workflows/` directory at the plugin root."*

**THE SINGLE BEST CORROBORATION IN THIS REPORT — Anthropic states our NO-SILENT-CAPS invariant as the reason for a design choice.** From the "Behavior and limits" table, verbatim, constraint and rationale columns:

> *"Up to 4,096 items in a single `parallel()` or `pipeline()` call: the runtime rejects a longer list with an error"* — *"**A silent cap would drop part of the workload without telling the script**"*

Also: *"1,000 agents total per run"* — *"Prevents runaway loops"*; *"Up to 16 concurrent agents, fewer when Claude Code has fewer CPUs available"*.

**A design idea we do not have and should consider: enforced determinism for replay.** *"Claude Code makes `Date.now()`, `Math.random()`, and a no-argument `new Date()` **throw** inside the script, so that a relaunched run repeats the same `agent()` calls. Pass a timestamp in through `args` instead."* Our rquickjs hooks are sandboxed for *capability*; they are not constrained for *determinism*. If we ever want a replayable/auditable workflow run — and §14.5's audit story implies we do — the clock and RNG are the leak, and throwing is a cheaper answer than journaling. **Note that DSH deliberately diverged here** (`dynamic-workflows.md:17`): *"Claude Code's determinism restrictions are deferred with journaling."* Two shipping systems, two different answers; this is a genuine fork, not a settled question.

Permission surface for the launch itself: *"**Permission rule**: `Workflow` in your allow rules approves every workflow, and `Workflow(<name>)` approves one saved workflow by name."*

---

# 2. Graphon / Dify — THE MODEL THAT ACTUALLY FITS US

**This is the find of this pass, and I would not have reached it from the DeepSeek pointer.**

Dify extracted its workflow engine into a standalone package. `api/pyproject.toml:48` pins **`"graphon==0.7.0"`**. The repo: `https://api.github.com/repos/langgenius/graphon` → `{"full_name":"langgenius/graphon","license":"Apache-2.0","description":"Graphon is a Python graph execution engine for agentic AI workflows.","stargazers_count":80,"pushed_at":"2026-09-08T17:22:31Z"}`. **Apache-2.0 — no DL-254 copyleft problem** (relevant only if we ever read it as a reference implementation; I am proposing no dependency).

It is a **serializable graph definition, validated, then executed** — the same architecture as ours. Everything below is read at tag **`v0.7.0`**, the exact pinned version.

## 2.1 THE ANSWER TO THE `judge`/`fusion` PROBLEM

`src/graphon/enums.py`, verbatim:

```python
type NodeType = str


class BuiltinNodeTypes:
    """Built-in node type string constants.

    `node_type` values are plain strings throughout the graph runtime. This namespace
    only exposes the built-in values shipped by `graphon`; downstream packages can
    use additional strings without extending this class.
    """

    START: ClassVar[NodeType] = "start"
    END: ClassVar[NodeType] = "end"
    ...
    HUMAN_INPUT: ClassVar[NodeType] = "human-input"
```

**`NodeType` is `str`, not an enum.** The built-ins are a *namespace of constants* plus a `BUILT_IN_NODE_TYPES` tuple for iteration — not a closed set. The docstring states the contract in one line: *"downstream packages can use additional strings without extending this class."*

**AND IT IS PROVEN IN PRACTICE, NOT JUST DOCUMENTED.** Dify defines three node types the engine has never heard of, in Dify's own tree — `api/core/trigger/constants.py`, verbatim:

```python
TRIGGER_WEBHOOK_NODE_TYPE: Final[str] = "trigger-webhook"
TRIGGER_SCHEDULE_NODE_TYPE: Final[str] = "trigger-schedule"
TRIGGER_PLUGIN_NODE_TYPE: Final[str] = "trigger-plugin"
```

None of these appear in `BUILT_IN_NODE_TYPES`. `api/core/workflow/nodes/` holds their implementations. **A downstream consumer added three node types to a pinned engine release without touching the engine.** That is the executed proof our design question needs.

The resolution seam, `src/graphon/graph/graph.py:24`:

```python
class NodeFactory(Protocol):
    """Protocol for creating Node instances from node data dictionaries.

    This protocol decouples the Graph class from specific node mapping implementations,
    allowing for different node creation strategies while maintaining type safety.
    """

    @abstractmethod
    def create_node(self, node_config: NodeConfigDict) -> Node:
        """...
        :raises ValueError: if node type is unknown or no
            implementation exists for the resolved version
        :raises ValidationError: if node_config does not satisfy
            NodeConfigDict/BaseNodeData validation
        """
```

The factory is **injected into `Graph`** (`node_factory: NodeFactory | None = None`). Unknown type → `ValueError`. Open registry, closed failure mode.

**This is directly portable to Rust and does not require a rewrite.** `Node` becomes a struct with a `kind: String` plus a `serde_json::Value` payload; the engine holds a `HashMap<String, Box<dyn NodeKind>>` registry; `judge` and `fusion` become *registered definitions* rather than enum variants. The `#[serde(tag = "type")]` enum is the thing that has to go, and it is one type.

## 2.2 Loop-with-cap — and a correction to my own reading

I first read `src/graphon/graph_events/loop.py` and concluded graphon does **not** distinguish cap-exhaustion from condition-exit: `NodeRunLoopSucceededEvent` carries `steps: int` and no reason field, and `loop_node.py:100-107` yields `LoopSucceededEvent` on any `SUCCEEDED` status. **That reading was wrong and I am recording it because the failure mode is instructive:** the event type is not the authority, the container handler is.

`src/graphon/graph_engine/loop_container_handler.py:355-365`, verbatim:

```python
    def _complete_loop(self, *, run_state: LoopRunState, steps: int) -> ContainerExecutionResult:
        metadata = self._loop_metadata(run_state)
        loop_metadata = self._event_metadata(metadata)
        loop_metadata[WorkflowNodeExecutionMetadataKey.COMPLETED_REASON.value] = (
            "loop_break" if run_state.reached_break else "loop_completed"
        )
```

and the exit test at `:247`: `if run_state.reached_break or run_state.completed_count >= run_state.loop_count:`.

**`loop_break` = exited on the condition. `loop_completed` = exhausted the cap. Distinguishable, in the durable metadata.** `_fail_loop` sets the same key to `"error"` — three terminal reasons, same discriminator field.

The declaration is pure data, `src/graphon/nodes/loop/entities.py`:

```python
class LoopNodeData(BaseNodeData):
    type: NodeType = BuiltinNodeTypes.LOOP
    start_node_id: str
    loop_count: int = Field(ge=1)  # Maximum number of loops
    break_conditions: list[Condition]
    logical_operator: Literal["and", "or"]
    loop_variables: list[LoopVariableData] = Field(default_factory=list[LoopVariableData])
```

**Caveat, stated honestly:** `loop_break` vs `loop_completed` lands in *metadata*, not in the node's status or its typed event. A consumer that reads only `NodeRunLoopSucceededEvent` sees no difference. **DSH's `ralph` is the better shape** — three values in the terminal result type itself, unmissable. Copy `ralph`'s typing with graphon's data-declared `loop_count` + `break_conditions`.

## 2.3 HITL as a first-class node with a timeout branch

`src/graphon/nodes/human_input/entities.py`, verbatim:

```python
@dataclass(frozen=True)
class PauseRequested:
    session_id: str

@dataclass(frozen=True)
class Completed:
    selected_handle: str
    inputs: Mapping[str, Segment]
    outputs: Mapping[str, Segment]

@dataclass(frozen=True)
class Expired:
    selected_handle: str
    outputs: Mapping[str, Segment]

type HITLDecision = PauseRequested | Completed | Expired
type HITLCallback = Callable[[HITLContext], HITLDecision]
```

**`Expired` carries a `selected_handle`** — the timeout does not merely fail, it *routes*, to a declared outgoing branch. This is the design detail the prior pass flagged as missing when it quoted Step Functions' `HeartbeatSeconds` (*"A timeout on the human wait, expressed as a field, is a design detail we do not currently have and would need"*). Graphon has the strictly better version: a timeout that selects an edge rather than raising. **This is the single best HITL prior art in either pass**, and it is a small addition to a JSON node schema, not a rewrite.

## 2.4 Pre-run validation — collect-all, open rule set

`src/graphon/graph/validation.py`, verbatim:

```python
@dataclass(frozen=True, slots=True)
class GraphValidationIssue:
    code: str
    message: str
    node_id: str | None = None

class GraphValidationRule(Protocol):
    @abstractmethod
    def validate(self, graph: Graph) -> Sequence[GraphValidationIssue]: ...

@dataclass(frozen=True, slots=True)
class GraphValidator:
    rules: tuple[GraphValidationRule, ...]

    def validate(self, graph: Graph) -> None:
        issues: list[GraphValidationIssue] = []
        for rule in self.rules:
            issues.extend(rule.validate(graph))
        if issues:
            raise GraphValidationError(issues)

_DEFAULT_RULES: tuple[GraphValidationRule, ...] = (_EdgeEndpointValidator(), _RootNodeValidator())
```

Every rule runs, **all** issues accumulate, then one error carrying the full set — *"GraphValidationError requires at least one issue"*, message joined as `[CODE] message; …`. That is Hylla's `ChangeSet` validate-all-before-any-write discipline applied to the workflow definition. And the rule set is a tuple of a Protocol: **a user-declared validation rule is expressible.** Our `validate()` should be this shape.

## 2.5 Triggers as node types

Dify's `trigger-webhook` node declares its wire contract as data — `api/core/workflow/nodes/trigger_webhook/entities.py` declares `Method` (`get|post|head|patch|put|delete`), `ContentType` (`application/json`, `multipart/form-data`, `application/x-www-form-urlencoded`, `text/plain`, `application/octet-stream`), and typed `WebhookParameter`s with per-position allowed segment types (headers: string only; query: string/number/boolean; body: those plus object/arrays/file). Plus `trigger-schedule` and `trigger-plugin`.

**Contrast with DSH, and it is the sharpest data-vs-code contrast in the survey.** DSH's webhook rule is arbitrary trusted code — `docs/subsystems/webhook.md`: *"`WebhookRule<K>` contains a unique id, provider kind, and `run(delivery, signal)`. **The callback may execute arbitrary trusted code.**"* It returns a `WebhookSessionRequest` requiring *"an absolute `workspacePath`, title, text prompt, **agent preset, and permission preset**"*. Powerful, and unvalidatable ahead of time. Dify's is a declared node the editor can type-check.

**Honest limitation on DSH's trigger, which they state themselves:** *"The runtime has no queue, retry, deduplication, execution status, crash replay, Agent-status listener, or completion result. **Repeated delivery may create repeated Sessions.**"* Do not copy that; our crash-recovery contract forbids it.

---

# 3. The rest of the survey — where each one sits, briefly

| System | Definition is | Primary evidence |
|---|---|---|
| **Graphon / Dify** | **DATA** (YAML/JSON graph, `graphon.dsl.loads()`) | source @ `v0.7.0` |
| Claude Code workflows | CODE (`.js` + literal `meta` header) | code.claude.com/docs/en/workflows |
| DeepSeek Harness | CODE (model-written JS); **composition is DATA** | repo `master` |
| LangGraph | **CODE** | docs.langchain.com |
| CrewAI Flows | **CODE** (decorators) | docs.crewai.com |
| OpenAI Agents SDK | **CODE** | openai.github.io |
| AG2 | **CODE** | docs.ag2.ai |
| Mastra | **CODE** (builder + zod schemas) | mastra.ai |
| Google ADK Agent Config | **DATA (YAML), heavily limited** | adk.dev |
| Semantic Kernel Process | CODE, experimental | learn.microsoft.com |

**LangGraph.** `https://docs.langchain.com/oss/python/langgraph/graph-api`. Nodes are *"Functions that encode the logic of your agents"*; edges *"Functions that determine which Node to execute next based on the current state"*. Built with `StateGraph`/`add_node`/`add_conditional_edges`/`compile()` — **Python code, not serializable data**. On the loop cap: *"The recursion limit sets the maximum number of super-steps the graph can execute during a single execution. Once the limit is reached, LangGraph will raise `GraphRecursionError`."* Cap-hit is an exception, so it *is* distinguishable from a normal return — the weakest acceptable form of the property, since a caller who catches broadly loses it. Routing on output uses `Command`: *"Return `Command` from node functions to update state and route to the next node in a single step."* ⚠ The original `langchain-ai.github.io/langgraph/concepts/low_level/` URL returns only a JS redirect shell to WebFetch; use `docs.langchain.com`.

**CrewAI Flows.** *"The `@listen()` decorator is used to mark a method as a listener for the output of another task in the Flow."* `@router()` returns labels selecting downstream `@listen` methods; `or_`/`and_` combine dependencies. Code. ⚠ **I did NOT retrieve CrewAI's `agents.yaml`/`tasks.yaml` config docs** — CrewAI does have a YAML surface for crews, and I am not characterising it. Only Flows is verified here.

**OpenAI Agents SDK.** *"If we exceed the `max_turns` passed, we raise a `MaxTurnsExceeded` exception. Pass `max_turns=None` to disable this turn limit."* Termination: *"The rule for whether the LLM output is considered as a 'final output' is that it produces text output with the desired type, and there are no tool calls."* Code.

**Google ADK Agent Config — the only pure-data agent definition in the survey, and its limits are the lesson.** *"The ADK Agent Config feature lets you build an ADK workflow without writing code. An Agent Config uses a YAML format text file"*; fields `name`, `model`, `description`, `instruction`, `agent_class`, `tools`, `sub_agents`. But: *"Only Gemini models are currently supported"*; *"The Agent Config feature currently supports Python and Java code for tools and other functionality requiring programming code"*; *"LangGraphAgent and A2aAgent types are not yet supported"*. **This is what a declarative layer bolted onto a code-first engine looks like: a permanently lagging subset.** It is the strongest argument for keeping our definition data-first from the start rather than retrofitting.

**Mastra.** `createStep()` with `inputSchema`/`outputSchema`, composed via `createWorkflow()` + `.then()` + `.commit()`, with `.branch()`/`.dowhile()`/`.dountil()`/`.parallel()`. Schemas are *"Standard JSON Schema (Zod, Valibot, ArkType, etc.)"* — **per-step I/O schema validation is a good idea we lack**, independent of the code/data axis. Suspend/resume exists for HITL (`resumeStream`). ⚠ I did not retrieve the control-flow page; `.branch`/`.dowhile` semantics are named on the overview page but not specified there.

**Semantic Kernel Process Framework — do not use as prior art.** *"Process Framework package is currently experimental and is subject to change until it is moved to preview and GA."* The page's own front matter reads `ms.date: 2024-09-28`, `updated_at: 2024-11-08`. Nearly two years stale and self-declared unstable.

**Not surveyed, and I am not guessing:** Flowise, Inngest AgentKit, n8n's AI-agent nodes specifically (the prior pass covered n8n's generic retry/error model, not its agent nodes), Microsoft AutoGen v0.4 core (only AG2's group-chat page was retrieved, and it did not cover handoffs or `max_round`).

---

# 4. Where agent-native frameworks differ from the general engines the prior pass covered

Three differences, all of which change what we should build:

**(1) The general engines are data; the agent-native ones are overwhelmingly code, and Graphon is the exception that proves it can be done.** The prior pass's axis — *"engines whose workflow is a declarative graph express retry as DATA; engines whose workflow is a program express it as CODE"* — holds, but the population inverts. Step Functions / Argo / Conductor / n8n are data; LangGraph / CrewAI / OpenAI / AG2 / Mastra / DSH / Claude Code are code. **Graphon is the only agent-native engine in either pass with a serializable, pre-validated, open-registry node graph.** If we want prior art shaped like Hylla, it is the one, and it is a 2026 extraction from a 155k-star product — i.e. someone else independently concluded the data-first design was worth separating out.

**(2) The agent-native systems all bound the loop, and they bound it in three places, not one.** The general engines bound *retries*. The agent-native ones bound *agent count*, *concurrency*, and *fan-out width* — because the runaway failure mode is spend, not thrash. Claude Code: 4,096 items per call, 1,000 agents per run, 16 concurrent. DSH: `maxItemsPerCall: 4096`, `maxTotalAgents: 1000`, `maxConcurrentAgents: 0` (resolves from CPU), `syncTimeoutMs: 5000`, `disposeGraceMs: 5000`. **Hylla has bounded concurrency as an §8 rule but no declared *total-spawn* ceiling per run.** Two independent shipping systems converged on 1,000; that is a gap worth naming.

**(3) Cancellation is a settled contract in the agent-native systems and an afterthought in the general ones.** DSH: *"`result` does NOT reject — a script failure resolves with `stopReason: 'error'` — and once the run is cancelled it SETTLES within the engine's bounded grace even if the script itself never settles… so a consumer awaiting `result` is never wedged past a cancellation."* Plus: *"every forwarded `workflow/agent-start` is paired exactly once"*, synthesising missing ends as `cancelled` on a kill path. That pairing guarantee is exactly what our `audit.db` needs to avoid a fail-closed hole on a killed run, and it is a design we do not have.

**What this changes in the prior conclusions:**

- **UNCHANGED.** "Argo's `expression` field is the right precedent for our sandboxed hooks." Graphon's `break_conditions: list[Condition]` + `logical_operator` and Dify's `if-else` node reinforce it: declared structured conditions for the common case, an escape hatch for the rest.
- **UNCHANGED, and strengthened.** Conductor's `retryCount` cap of 10 as an anti-pattern. Graphon's `loop_count: int = Field(ge=1)` has a floor and **no ceiling**; DSH's `maxRounds` ceiling is deployment-declared, not compiled. Both are the correct shape.
- **NARROWED — the prior §4 negative is now too strong.** See §1.4. Declare-plus-enforce exists (DSH permission presets, OS-enforced). It is per-session, not per-transition, and not in a workflow document. Say "of the engines surveyed, no one declares per-TRANSITION actor permission in the workflow document and enforces it" — and stop there.
- **NEW, and it fills the prior pass's own flagged gap.** Graphon's `Expired { selected_handle }` is the bounded-human-wait design the prior pass said we lacked and would need.

---

# 5. RECOMMENDATION

**The model that fits us is Graphon's, not DeepSeek Harness's.** Serde-JSON definition, validated pre-run, open string-keyed node registry, sandboxed expression/hook for what data cannot carry. We are already most of the way there; the changes below are additive.

### Copy, in rough order of value

1. **`NodeType = str` + injected registry — this is the `judge`/`fusion` fix.** Replace the compiled `Node` enum's closed tag with a `kind: String` plus a typed payload, and resolve `kind` through a registry the composition supplies. `BuiltinNodeTypes` becomes a namespace of `&'static str` constants, not an enum; `agent | parallel | pipeline | conditional | loop` stay as *registered built-ins*. `judge` and `fusion` then ship as definitions with no new variant — which is what HYLLA §1 and DL-196 already require and what the current enum structurally prevents. Dify's three trigger types are the executed proof this works against a pinned engine. **This is the only item here that touches a core type, and it is one type.**
2. **`ralph`'s three-valued terminal result for loops.** `complete | blocked | budget-limited` in the *result type*, not in metadata. Combine with graphon's data-declared `loop_count` + `break_conditions` + `logical_operator`. Graphon's `COMPLETED_REASON` proves the property is achievable; `ralph` proves how to make it unmissable.
3. **Graphon's `GraphValidator`: an open tuple of validation rules, collect-all-issues, one error carrying every issue with a stable `code`.** Mirrors our `ChangeSet` discipline and makes a user-declared validation rule expressible.
4. **`Expired { selected_handle }` for the human-input step** — a bounded wait that *routes* on timeout rather than failing. Strictly better than Step Functions' `HeartbeatSeconds → States.Timeout`.
5. **DSH's fatal-vs-ordinary error split.** A declaration error (unknown option, bad schema, tripped cap) must be structurally distinguishable from a step failure. Their stated reason is our banned failure mode verbatim.
6. **A declared total-spawn ceiling per run**, layered as `ralph` does it: the deployment value is the default *and* the ceiling, and a per-run override may lower but never raise it. Two systems independently chose 1,000; the number is theirs, the pattern is what we take.
7. **`--dump-config` for workflow definitions**: print the fully composed definition, annotated with which layer supplied each row, and **report overrides that matched nothing**. Pairs with the prior pass's `argo lint --offline`. Cheap, and it is the ergonomic that makes a layered declaration debuggable.
8. **Per-step I/O schemas (Mastra)** — `inputSchema`/`outputSchema` per step, checked at validation time. Independent of every other choice here.

### Avoid

- **DSH's workflow engine shape.** A model-written JS script executed in a worker is a different product decision — LLM-authored and one-shot, not user-declared and re-runnable. Adopting it is the rewrite we are not doing. Its *plugin/composition* architecture is the transferable part.
- **Google ADK Agent Config as a template.** A YAML layer retrofitted over a code-first engine is a permanently lagging subset — one model family, an explicit unsupported-agent-type list. It is the argument for staying data-first, not a design to copy.
- **Semantic Kernel Process Framework.** Self-declared experimental; doc stale since 2024.
- **DSH's webhook durability posture.** *"no queue, retry, deduplication, execution status, crash replay… Repeated delivery may create repeated Sessions."* Incompatible with our crash-recovery contract.
- **Trusted arbitrary code as the trigger rule.** Dify's declared trigger node is the right shape for us; DSH's `run(delivery, signal)` callback cannot be validated before it runs.
- **Deep-merging config layers.** DSH replaces the whole matched row deliberately. Deep-merge is what makes layered declarations unpredictable.

### Forks I am NOT resolving — orchestrator's call

- **Determinism enforcement in hooks.** Claude Code makes `Date.now()`/`Math.random()`/`new Date()` **throw**; DSH deliberately **deferred that with journaling**. Two shipping systems, opposite answers. If replayable runs matter for `audit.db`, this needs a ruling. rquickjs makes throwing cheap.
- **Where the node-kind registry is populated from.** Compiled-in built-ins + a runtime registry is the minimum. Whether a user may register a *new* kind without a Rust build — DSH's answer is an npm package, which has no Rust analogue — is a real design fork I am not picking.
- **`pipeline` barrier semantics.** DSH documents `pipeline` as barrier-free and `parallel` as a barrier, and tells authors to prefer the former. **Our primitives share those names; I did not read our bytes, so I cannot say whether our semantics agree.** If they differ, that is a documentation defect or a behavioural one, and someone should check.

### Nothing here forces a rewrite

Items 2–8 are additive to a serde-JSON definition. Item 1 replaces one enum's tag with a string plus a registry — real work, contained to `hylla-workflow` and its serde boundary, and it is the change HYLLA §1 already requires. **I proposed no new dependency, so no crates.io/OSV verification was owed and none was performed.**

---

# SELF-AUDIT

| # | Claim | Backing call THIS session | Verdict |
|---|---|---|---|
| 1 | Both prior evidence files byte-identical, sha `566eb9c3…` | `shasum -a 256` on both | **VERIFIED** |
| 2 | `deepseek-ai/deepseek-harness` exists, MIT, created 2026-08-13, 216,531 stars | GitHub API repos endpoint | **VERIFIED** (star count is the API's figure, reported as retrieved) |
| 3 | DSH workflow = model-authored JS script | `packages/workflow/README.md` + `docs/subsystems/workflow.md` | **VERIFIED** (verbatim ×2) |
| 4 | `WorkflowStartRequest` fields | raw `runtime-types.ts` | **VERIFIED** (source) |
| 5 | DSH copied Claude Code dynamic workflows | `.agents/notes/…2026-07-05-dynamic-workflows.md:9,15,17` | **VERIFIED** |
| 6 | `agent`/`parallel`/`pipeline`/`phase`/`log` contract; fatal-vs-null | `docs/tool-catalog.md:2091-2099` + subsystem doc | **VERIFIED** (verbatim) |
| 7 | DSH engine caps (4096/1000/5000ms etc.) | `workflow-worker-thread/README.md` config table | **VERIFIED** |
| 8 | `ralph` → `complete`\|`blocked`\|`budget-limited`; maxRounds default+ceiling | `tool-ralph/README.md` | **VERIFIED** |
| 9 | `ralph` is a plugin over the engine, no new loop variant | same | **VERIFIED** (verbatim) |
| 10 | Cordis: every part a plugin, no privileged core; profiles/bundles/patch layers | `docs/architecture.md` + `cordis-primer.md` | **VERIFIED** |
| 11 | `cordis.patch.yml` replaces whole config, `[]` to disable, `--dump-config` reports unmatched | `app-boot/README.md:55,63,143` | **VERIFIED** |
| 12 | `tool-subagent`: `persona`/`toolFilter`/`maxDepth`/`agentOptions` | `tool-subagent/README.md` config table | **VERIFIED** |
| 13 | `permission-presets` YAML table; enforcement separate | `permission-presets/README.md` | **VERIFIED** (verbatim) |
| 14 | `sandbox-policy` fail-safe `read-only`, invalid mode rejected at load | `sandbox-policy/README.md` | **VERIFIED** |
| 15 | `user-approval` fails closed on missing answerer | `user-approval/README.md` | **VERIFIED** |
| 16 | DSH webhook creates Sessions; rule is arbitrary trusted code; no queue/retry/dedup | `docs/subsystems/webhook.md` | **VERIFIED** |
| 17 | Claude Code: script is JS, saved to `.claude/workflows/`, `meta` must be literal | code.claude.com/docs/en/workflows | **VERIFIED** (verbatim) |
| 18 | CC 4096-item cap rationale = "A silent cap would drop part of the workload without telling the script" | same | **VERIFIED** (verbatim) |
| 19 | CC makes `Date.now()`/`Math.random()`/`new Date()` throw | same | **VERIFIED** (verbatim) |
| 20 | CC: "No mid-run user input" | same | **VERIFIED** (verbatim) |
| 21 | Dify pins `graphon==0.7.0`; graphon is Apache-2.0 | `api/pyproject.toml:48` + GitHub API | **VERIFIED** |
| 22 | `type NodeType = str`; `BuiltinNodeTypes` open, docstring quote | raw `enums.py` @ `v0.7.0` | **VERIFIED** (source, verbatim) |
| 23 | Dify defines 3 trigger types outside graphon's built-ins | `api/core/trigger/constants.py` + `nodes/` listing | **VERIFIED** (source) |
| 24 | `NodeFactory` Protocol, injected, raises on unknown type | raw `graph/graph.py:24-64` | **VERIFIED** (source) |
| 25 | `LoopNodeData` fields | raw `nodes/loop/entities.py` | **VERIFIED** (source) |
| 26 | `COMPLETED_REASON` = `loop_break`\|`loop_completed`; exit test at `:247` | Read `loop_container_handler.py:235-270,355-376` | **VERIFIED** (source) — **and it REFUTES my own first reading from the event types alone; recorded above** |
| 27 | `HITLDecision = PauseRequested \| Completed \| Expired`, `Expired` carries `selected_handle` | raw `human_input/entities.py` | **VERIFIED** (source) |
| 28 | `GraphValidator` collect-all + open rule tuple | Read `graph/validation.py` | **VERIFIED** (source) |
| 29 | Dify `trigger_webhook` declared Method/ContentType/param types | raw `trigger_webhook/entities.py` | **VERIFIED** (source) |
| 30 | LangGraph is code; `GraphRecursionError`; `Command` routing | WebFetch docs.langchain.com | **VERIFIED** |
| 31 | CrewAI Flows are decorators; `or_`/`and_` | WebFetch docs.crewai.com | **VERIFIED** |
| 32 | OpenAI Agents SDK `max_turns`/`MaxTurnsExceeded` | WebFetch openai.github.io | **VERIFIED** |
| 33 | ADK Agent Config YAML + its three stated limitations | WebFetch adk.dev (after 301 from google.github.io) | **VERIFIED** |
| 34 | Mastra `createStep`/`createWorkflow`/`.then`/`.commit`, JSON-Schema, suspend/resume | WebFetch mastra.ai | **PARTIAL** — `.branch`/`.dowhile`/`.dountil`/`.parallel` are **named but not specified** on the page I read; I did not fetch the control-flow page |
| 35 | SK Process experimental, doc dated 2024-09-28/2024-11-08 | WebFetch learn.microsoft.com (front matter) | **VERIFIED** |
| 36 | AG2 patterns are Python code | WebFetch docs.ag2.ai | **PARTIAL** — the page **did not cover** handoffs, `OnCondition`, or `max_round`; it defers them to pages I did not fetch |

**Could NOT verify / did not attempt — do not write these as facts:**

- **Flowise, Inngest AgentKit, n8n's AI-agent nodes, Microsoft AutoGen v0.4 core** — not surveyed at all. The dispatch named them; I ran out of them, not out of intent. Any claim about them is unsourced.
- **CrewAI's `agents.yaml`/`tasks.yaml`** — CrewAI has a YAML surface; I verified only Flows. My "CODE" row for CrewAI is scoped to Flows and is **not** a claim about crews.
- **The Dify DSL YAML top-level schema.** I verified that `graphon.dsl.loads()` exists and which node types it imports (README), but **I did not read the DSL schema itself.** Do not describe its shape.
- **Graphon's `human-input` timeout wiring.** I read the *types*. I did **not** trace who constructs `Expired`, or whether the timeout duration is declared in node data. The type proves the design admits a routing timeout; it does not prove a shipped, configurable one.
- **Whether Hylla's `pipeline` is barrier-free.** I read **zero repo bytes** other than the two prior evidence files. Every statement about our current code is taken from the dispatch and HYLLA.md, not confirmed by me. The §5 fork about `pipeline` semantics is flagged precisely because I could not check it.
- **DSH's 216,531 stars and Dify's 155,112** — reported as the API returned them; I did nothing to corroborate them and they are not load-bearing for any recommendation.
- **No crates.io / OSV / RUSTSEC queries were run**, because I propose no dependency. If anyone converts item 1 or 8 into a crate choice, that verification is still owed and has **not** been done here.
