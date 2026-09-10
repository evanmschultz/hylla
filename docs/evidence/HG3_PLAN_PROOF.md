VERDICT: SUPPORTED (pass) · node `HG3-plan-qa-proof` · 0 BLOCKING, 7 MAJOR
Not recorded — brief forbids me writing under `docs/`; orchestrator lands the outcome.

## Graphify-first
`graph_stats` (21139 nodes) → `query_graph` dispatch seam → `get_node`/`get_neighbors enforce_orch_only`. Graph put `enforce_orch_only()` at `authority_gate.rs:568` and its three INFERRED callers at `settings.rs:299/326/353`, matching the record exactly. All bytes then re-derived by Read/rg.

## Every cited byte re-derives EXACTLY (VERIFIED, zero drift)
- `lib.rs:696` `call_tool` hand-written; comment `:677-686` (rmcp default has no scope check); `:701 self.scope().check_tool(...)` precedes `:702 ToolCallContext::new` — the pre-deserialization claim is TRUE.
- `lib.rs:718 tools: self.visible_router_tools()`; `:667-674` filters `combined_tool_router()` (`:642-654`), NOT the registry. The fail-open HG3-ADMIN names is REAL.
- `settings.rs:74-77` `{"hylla_error":"settings-admin-forbidden"}`; `:188-191 SettingsModelGetParams{algo_id:String}` (`{}` = serde death); `:195-199 SettingsModelListParams{limit:Option<u32>}` (`{}` deserializes → ANSWERS). HG3-GATE's falsifier discriminates for exactly the stated reason.
- `authority_gate.rs:561-564` "orch-only BY CONSTRUCTION" doc; `:568` fn; `:543-545` Display names the wire name (message assertion satisfiable).
- `registry.rs:657-663` doc, `:665` test, `:671-677` three-name hand list; `pub mod registry` / `pub const REGISTRY` / `pub fn find`.
- `HG2.json:20` = ORACLE HG-4 verbatim (op-level universal); `HG2.json:23` = GUARD HG-7 verbatim; `Cargo.toml:5 exclude=["app/src-tauri"]`; `hylla-cli/Cargo.toml:29 hylla-mcp = {path=...}`.
- `settings_cmds.rs:387 hylla_prompt_delete`, `:445 hylla_workflow_events` — exact.

## Defect closure (the one acceptance clause)
Five BLOCKING exist across the two evidence files. Four are closed by live leaves:
- R1 "by construction" + R1 unreachable falsifier → `HG-A2.json:11 status=failed`, `:185 superseded_by=HG3-ADMIN` (supersession, not prose) plus HG3-GATE's doc correction.
- R2 pre-deserialization → seam move, verified satisfiable.
- R2 HG-4 op-level universal → HG3-PARITY.

**Instrument executed.** I ran HG3-PARITY's recogniser by hand over `app/src-tauri/src`: **exactly 13** commands in the six family tokens (`harness_` 3, `prompt_` 4, `workflow_` 4, `routes_` 2), containing all three named commands. Precondition "at least thirteen" holds at HEAD with zero margin and grows after HG-GT2. Coverage limit verified by exceeding it: **every** `#[tauri::command]` in the tree is the bare form (the 3 non-bare hits are `//!` prose), and all 109 attributes reach their `fn` within the 3-line window — the recogniser loses nothing. Genuine tier-2 RANGE.
- HG3-ADMIN vs HG3-PARITY falsifiers **discriminate cleanly**: ADMIN deletes ToolSpec only (router keeps serving → equality RED, parity GREEN); PARITY deletes ToolSpec *and* handler (both sides lose it → equality GREEN, parity RED).
- `hylla_admin_` = **0 hits** across `crates/` + `app/` — the new oracle genuinely exists nowhere.
- HG3-GATE precondition satisfiable: `scope.rs:87` `allows_tool` is an allow/deny dimension **independent** of `authority` (`:64-73`), and `serve.rs:182-187` states Sm tools are ADVERTISED under a bound serve. Set is non-empty.
- DAG sound: HG-SEAL → HG3-GATE → HG3-ADMIN → HG-P2 → … → HG-RC2 → HG3-PARITY. Shared `admin_workflows.rs` (HG-WS2) and `registry.rs` are ORDERED transitively. Acyclic.

## MAJOR (owed; none holds the seal per DL-316)
1. **Fifth BLOCKING unclosed.** R1's sizing BLOCKING (`HG2_PLAN_QA_FALSIFICATION.md:15`, "FOURTH lens to flag it") maps to no leaf and no comment — and HG3, HG3-GATE, HG3-ADMIN, HG3-PARITY **all reproduce `{0,0,0,0}`**. So `hg3_defect_closure` is literally FALSE as written. DL-316 names sizing MAJOR explicitly and DL-241/242 make counts non-vetoing, so I do not block — but the clause is unmet and I route the severity call upward. Fix: `node.py sizing docs/cascades/46-2026-09-09-harness-generation --id HG3-GATE --prod-symbols N --prod-loc N --test-loc N --prod-files N --by <planner> --ts <UTC>` (×3 leaves).
2. **Pre-existing test goes RED and the record is silent.** `settings.rs:617-618 gated_spawn_is_denied_all_three_settings_tools` calls the inner `run_settings_model_*` directly and `expect_err(Forbidden)` at `:628/636/642`. HG3-GATE deletes those calls → three panics. The file IS in HG3-GATE's paths, but the record names only what to KEEP (`authority_gate.rs:568` tests) and what to DELETE. The dangerous repair — re-adding a per-handler call — is forbidden only for NEW handlers by `HG3-ADMIN:10`. Owed: an objective clause saying this test is deleted (coverage moves to the stdio oracle), never repaired by restoring a handler call. Related: `SettingsModelToolError::Forbidden` (`:48`) loses its only production construction site; `-D warnings` at HG3-GATE:41 will surface it.
3. **A "registry inventory surface the binary serves" does not exist.** `HG3-ADMIN:35/47` and `HG3-GATE:36` say the registry side is read "from the running binary". `view::generate_docs` is called only from `#[cfg(test)]` (`lib.rs:925`, `settings.rs:708`, `audit.rs:558`); `lib.rs:708-711` states the registry view is "not itself wired into the live server". The satisfiable route is linking `hylla_mcp::registry::REGISTRY` (pub; `hylla-cli` has the path edge) — property and falsifiers unchanged. Left as written a builder may invent an inventory tool (scope creep that perturbs the very set equality) or return DL-242 BLOCKED. Owed: replace "the binary's own registry inventory surface" with "`hylla_mcp::registry::REGISTRY` linked into the test".
4. **GUARD HG-7 amendment closed by prose only.** `HG2.json:23` still reads "the per-handler `enforce_orch_only` call … routing the call from every new handler"; HG3-GATE deletes those calls and HG3-ADMIN forbids new ones. HG2 is `status=pending`, not superseded, and `HG3.json:38 comments=[]`. HG3's own clause requires an owed-edit comment naming the verb + replacement text. (Substance of HG-7 is preserved and strengthened — no relapse; the mechanism sentence is stale.)
5. **22 unanchored citations**, all four HG3 records (`context_blocks: []`). `check_nodes.py` RED on this. I re-derived all 22 and every one is TRUE — the anchor mechanism is missing, not the facts. Fix: `node.py anchor`.
6. **`HG3.json:30` factually wrong.** "`registry.rs` is edited by HG3-ADMIN, then by every `*S2`" — **no `*S2` record carries `registry.rs` in `paths`** (`rg -l` over the dir: only HG-A/HG-A2/HG2/HG3/HG3-ADMIN/HG3-PARITY). The `blocked_by HG-RC2` is still correct and errs safe; only the rationale is false.
7. **`HG3.json:28` self-contradictory.** Says HG-GT2 "stays genuinely concurrent with all of them" while `HG3-PARITY.json:13-16` is `blocked_by HG-GT2` (correctly — the `group_` precondition is unsatisfiable at HEAD; **zero** group-token commands exist today). The `blocked_by` is right; the prose is wrong.

Pre-existing, outside my target: `check_nodes.py` also FAILs on HG2 split verdict and an unapplied owed field edit on `HG2-plan-qa-proof-r2`.

## Process
Graphify-first: done. No source edits, no git mutation, no listening socket. **I received NO instruction preferring shell I/O over the built-in tools this session** — reporting its absence as required. Three persona-gate refusals, all correct and none worked around: script write to scratchpad (DL-211), `paste`, `cd`. Because scripts are denied I executed HG3-PARITY's recogniser via `rg -A3` + manual family filtering rather than code — counts above are from that output, which I read in full.
