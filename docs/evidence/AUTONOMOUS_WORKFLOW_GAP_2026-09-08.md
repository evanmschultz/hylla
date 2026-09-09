VERDICT: **the engine is autonomous WITHIN one run and nothing can start one. Retry-then-escalate is NOT expressible today, and the missing piece is not a field — it is three: a loop exit predicate, cross-iteration data flow, and an event subscriber.**

**Graphify:** `graph_stats`; `query_graph "workflow engine execution loop WorkflowDefinition Node Edge Arm"` depth 3, budget 3000. Located `def.rs`, `engine.rs`, `event.rs`, `board.rs`, `hooks.rs`, `MVP_EXECUTION_PLAN.md`. Then read bytes (Read/rg only; no shell writes). **I received no shell-I/O / auto-mode attachment this session — nothing to refuse.**

---

## 1. Initiation vs autonomy

**Within a run: fully autonomous. Nothing external steps it.**

`crates/hylla-workflow/src/engine.rs:690` `Engine::run` → `:730` `run_graph` → the scheduler loop at `:857-911`. Readiness is computed from in-degree (`:838-852`), completing a node decrements successors and enqueues newly-ready ones (`:881-890`), bounded by one semaphore (`:716`). `run_node:944` dispatches by kind and containers recurse. One `.await`, terminal `RunReport`. **This half of the target is BUILT and is good.**

**Initiation: there is NO production surface that starts a run.**

- `crates/hylla-cli/src/cmd/workflow.rs:10-13` — its own module doc: *"this handler returns the resolved `WorkflowDefinition` and **spawns nothing**."* Confirmed at `:93-132`: admit → load → return. No engine.
- `crates/hylla-mcp/src/registry.rs` — zero `hylla_workflow*` tools (`rg` exit 1).
- `crates/hylla-fe-api/src/bin/devserver.rs:664-666` — `/workflow` CRUD, `/workflow_def` GET, `/workflow_events` GET. **No POST that runs one.** Tauri mirrors it (`app/src-tauri/src/settings_cmds.rs:397-451, 579-633`).

**Refining your `SpawnEngine::new` belief:** there IS one non-test call site — `crates/hylla-runtime/src/lib.rs:231`, inside `resolve_spawner`. But `resolve_spawner` and `run_admitted` (`:220`, `:328`) have **zero callers outside `crates/hylla-runtime/tests/production_compose.rs`**. `hylla-cli` depends on the crate (`Cargo.toml:40`) and uses only `admission` and `upstream`. So: the assembly layer was built, and it is unplugged. Your belief is right in effect, wrong in one detail.

In-flight: `docs/cascades/38-2026-09-08-dogfood-assembly/DG-2.json` — *"hylla workflow run actually runs a workflow"*, **`"status": "failed"`**.

## 2. Events

**The log is write-only in the trigger sense. Plainly: nothing subscribes.**

- `event_log.rs:8-16` — append-only INSERT (`:61`), monotonic UUIDv7 id doubling as cursor.
- `EventEmitter::subscribe` exists at `event.rs:419` — **its only callers are two tests in `event.rs` itself.**
- `events_after` consumers: devserver `:507`, Tauri `:429`, engine tests, `production_compose.rs:268`. **All read-for-display.**
- `board.rs:1-13` — the kanban is a **pure fold**, explicitly *"the fold never invents state"* (`:53`). A projection, not a dispatcher.

Worse: five taxonomy members have **zero production emitters** — `QaFailedRepeated`, `HumanGateWaiting`, `HumanGateResumed`, `GateBlocked`, `StepSkipped` (verified by `rg` over `engine.rs`/`audit_agent.rs`/`fusion/`: 0 matches). `board.rs:38` has a `WaitingOnHuman` column no code can put a step into. The vocabulary for your target was written; the mechanism was not.

## 3. Retry-then-escalate as DATA — THE CRUX

**No. Not today. Four separate blockers, each cited.**

**(a) `Loop` has no exit predicate.** `def.rs:161-169`: `Loop { id, body, max_iterations }`. `engine.rs:992-995`:
```rust
for n in 0..max {
    last = run_graph(ctx.clone(), body.clone(), key, false, scopes.clone()).await?;
}
```
Unconditional. **Locked by test** `loop_runs_exactly_max_iterations` (`:2175-2213`, asserts exactly 3 spawns). "Re-run the planner until QA passes, cap at 2" cannot stop early — it always runs 2.

**(b) A loop iteration cannot see the previous iteration.** `:994` passes `scopes.clone()` — the *outer* ancestor chain, unchanged per iteration — and `run_graph:823-828` pushes a **fresh** scope each call. So iteration 1's planner cannot read iteration 0's QA verdict. Even with (a) fixed, the re-plan would be blind.

**(c) A back-edge is validator-accepted but engine-refused.** `validate.rs:225` suppresses the cycle check inside a loop body; `engine.rs:920-938` then raises `UnexecutableResidue` because readiness cannot seed it. Test `loop_body_cycle_is_unexecutable_residue:2793`. So "QA → back to planner" as a graph edge is a dead end, deliberately.

**(d) Retry is engine-wide infrastructure, not definition data.** `RetryPolicy` (`engine.rs:123-130`) is injected at `Engine::new` (`:663-669`); it is **not a field on `WorkflowDefinition`, `Node`, or `RunSpec`** (`def.rs:42-51`, `:103-170`, `engine.rs:412-431`). It retries the *same* spawn on failure — it cannot re-run a *different* node.

**What DOES work, and it matters:** an agent's terminal text is parsed to JSON and becomes the step `output` (`hylla-harness/src/workflow.rs:464-469`, `parse_output:486`), and a `Conditional` predicate reads resolved `inputs` as `hylla.input` (`def.rs:144-158`, `:80-84`). **So a QA verdict already flows as data into a branch decision.** The missing primitive is *iteration*, not *observation*. That is a much smaller gap than it looks.

**Escalation:** no primitive at all. No `HumanGate` node, no suspend disposition (`RunStatus` = `Completed|Failed|Cancelled`, `engine.rs:438-445`), no resume entry point. "Notify the orchestrator" has no channel except the event log nobody reads.

## 4. Agent-to-agent permissions

**A declarative model EXISTS, at the MCP-tool level, and it is genuinely good.**

Per-route sealed lagom projection: `crates/hylla-runtime/src/routes.rs:120-130` `load_base_policy` **refuses an unsealed ceiling** (`RuntimeError::UnsealedBasePolicy`, `lib.rs:544-550`). Shipped assets `packaging/lagom/{enrichment,researcher,gdd-editor}.toml`, each `default-presence = "drop"` + an explicit keep-list. Plus branch/snapshot pinned as fixed tool args (`engine.rs:315-338` `AgentSpawnRequest`).

**What does NOT exist: a role→state-transition model.** "A planner may create nodes; a QA lens may only comment and set a verdict" is expressible *only* if those actions are MCP tools — then the lagom allowlist already says it. It is **not** expressible as a permission over workflow/graph state independent of tool identity.

And yes: our cascade's version of this lives entirely **outside the product** — `.claude/agents/*.md` allowlists and `.claude/hooks/subagent_gate.py`. HYLLA §6 already concedes those are *"best-effort"* and not a capability boundary.

**FORK, flagged not decided:** is a role→transition model a real requirement, or is it an emergent property of tool-level pinning done right? If every state transition is a Hylla MCP tool, lagom already covers it and a second model is duplication. If transitions can happen otherwise, it is a genuine hole. **I do not know, and I am not guessing.**

## 5. The self-hosting test

**NO.** Our cascade cannot be a `WorkflowDefinition` today. Exhaustive list of what blocks it:

| # | Missing | Cite |
|---|---|---|
| 1 | Loop exit predicate — cannot stop when QA passes | `def.rs:161-169`; `engine.rs:992` |
| 2 | Cross-iteration data — re-planner cannot read the refutation | `engine.rs:994` + `:823-828` |
| 3 | Human/escalation gate + suspend/resume disposition | `engine.rs:438-445`; no `HumanGateWaiting` emitter |
| 4 | Any event→action trigger | `event.rs:419` subscribe: tests only |
| 5 | Per-node retry as definition data | `engine.rs:663-669` |
| 6 | An open event taxonomy — 20 compiled variants, no `serde(alias)`, unknown string is a hard error | `event.rs:39-106` |
| 7 | Any surface that starts a run at all | §1 above |

Items 1, 2, 4, 6 each require **a new compiled thing** (a `Loop` field, a scope-threading change, a subscriber, an open name type). So the honest answer to "no new compiled variant" is: **the mechanism itself is not there yet.** That is not a hardcoding violation — supplying mechanism *is* the engine's job. The violation would be compiling in *our* two-round cap, and nobody has.

Twin proof the DAG is the wrong shape here: **`QaFailedRepeated` already exists in the taxonomy** (`event.rs:69`, *"QA failed the configured repeat threshold"*). The intent was designed. The loop that would fire it was not built.

---

## Decomposition — candidate units

Each = one seam, one oracle. **`-p hylla-workflow` is one test lane: WF-1/2/5/6/7/9 CANNOT be co-scheduled** even where files differ; the `blocked_by` chain below is the serialization.

**MVP-BLOCKING for the stated target**

**WF-0 — a surface starts a run.** Already minted as `DG-1`/`DG-2` (`DG-2` = `failed`, needs supersede per DL-292). Everything below is dead without it. `paths`: `crates/hylla-cli/src/cmd/workflow.rs`. Validation: `cargo nextest run -p hylla-cli -E 'test(workflow)'`.

**WF-1 — `Loop` gains a declared exit predicate.** Seam: `Node::Loop` + `inputs` + inline-JS `until` (same shape as `Arm.predicate`, so `HookKind::Predicate` is reused, no new hook kind). Oracle: a body returning `{done:true}` on iteration 1 spawns exactly 2 of `max_iterations: 5`; a body never returning done spawns exactly 5 **and the cap-exhausted exit is distinguishable from the predicate exit in the `RunReport`** (NO SILENT CAPS). Falsifier: delete the predicate evaluation → clause 1 goes red at 5 spawns. `blocked_by`: [] — but note it must land after `WF-0` in *time* to be end-to-end demonstrable. `paths`: `def.rs`, `engine.rs`, `validate.rs`. **MVP-blocking.**

**WF-2 — a loop iteration reads the previous iteration.** Seam: `run_node`'s `Loop` arm threads iteration N-1's scope into N's ancestor chain (or a reserved `hylla.previous`). Oracle: a selector in iteration 1 resolving a body step id yields iteration 0's output; the same selector in iteration 0 resolves absent, **not** a silent null. `blocked_by`: [WF-1] — same `Loop` arm, same file, same test lane. **MVP-blocking.**

**WF-3 — event→action supervisor.** Seam: a subscriber over `EventEmitter::subscribe` dispatching **declared** rules from `settings.db` (event pattern → start run / resume run / notify). Oracle: with one declared rule, emitting the matching event causes exactly one run to start, and an event matching no rule causes zero — with a fail-loud refusal for a rule naming an unknown workflow id. `blocked_by`: [WF-0]. `paths`: new module in `hylla-runtime` + a settings table. **MVP-blocking, and this is the single largest missing piece.**

**WF-4 — suspend/resume + human gate.** **DESIGN FORK — I am NOT picking.** Either (a) a new `RunStatus::Suspended` + a resume entry that replays from the durable step cache, or (b) the run terminates `Failed` and WF-3's supervisor restarts it. (b) is far cheaper and the cache already makes resume cheap (`engine.rs:181-260`, crash-recovery test `:3080`). (a) is what `HumanGateWaiting`/`Resumed`/`WaitingOnHuman` were designed for. **Escalate.** `blocked_by`: [WF-3].

**Conformance debts — MVP-blocking on §1's first rule, NOT on this target** (all seven from `docs/evidence/HARDCODE_CONFORMANCE_2026-09-08.md`, which I re-derived and found accurate on findings 1, 3, 4, 7):

**WF-5** delete `Node::Judge`/`Node::Fusion`, ship as definition assets (`def.rs:114-129`; `engine.rs:961-968` proves they are `Agent{agent_type}` with extra steps). `blocked_by`: [WF-2] (same file+lane).
**WF-6** declared audit failure taxonomy replacing the compiled 14 (`audit_agent.rs:87-93`, `:128`, prompt `:1408`).
**WF-7** open `EventName` (`event.rs:39-106`) — needed properly for WF-3's rule language to be user-extensible. `blocked_by`: [WF-3].
**WF-8** declarable `HookLimits` — the docstring at `hooks.rs:95-97` claims callers tune per workflow; the sole caller `engine.rs:1085` passes `::default()`. **A false docstring is worth fixing even if the knob waits.**

**Roadmap, not MVP:** per-node retry in the definition (WF-9, superseded in value by WF-1); harness kind as a declaration (`routes.rs:278-288`); ingest concurrency (`pipeline.rs:78-82`); fusion path composition (`fusion/mod.rs:296-302`).

---

## UNKNOWNS — stated, not guessed

1. **Whether a step FAILURE must become data.** Today a failed step fail-fasts the whole run (`engine.rs:892-900`). If QA agents return `{verdict:"failed"}` as a *successful* step, no change is needed and WF-1+WF-2 suffice. If a genuinely crashed agent must be branched on, a declared per-node failure policy is a further unit. **I do not know which you want. This changes the size of the work materially.**
2. **Whether WF-4 (a) or (b).** See fork above.
3. **Whether a role→transition permission model is needed beyond lagom.** See §4 fork.
4. **`hylla-settings` beyond the harness-kind path is UNAUDITED** for compiled vocabularies — the prior audit routed it as UNKNOWN and I did not close it either.
5. **`fusion::fuse` caller-absence and `HookKind::FanOut`/`Reduce` caller-absence are SUSPECTED, not VERIFIED** — `rg` is a syntax recogniser. I did re-derive `FanOut`/`Reduce`: 36 matches, **all inside `hooks.rs` and its own tests.** Consistent with zero production callers; not proof of it (§12 bars the absence claim without an accept-vs-control probe).

**Files that matter most:** `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/src/engine.rs` (`:992-995` is the single line the target most needs changed), `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/src/def.rs:161-169`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/src/event.rs:419`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-cli/src/cmd/workflow.rs:93-132`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/src/lib.rs:328`.
