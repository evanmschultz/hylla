**OPUS FALLBACK LENS — codex/Sol unavailable (exhausted until 2026-09-14). DL-140's sanctioned falsifier was not obtained; this is same-family review on a RISKY unit.**

**VERDICT: REFUTED · node HG3-plan-qa-falsification · 5 BLOCKING, 5 MAJOR, 1 MINOR**
Not recorded (brief line 4 forbids writes under `docs/`). Orchestrator lands the outcome.

**Refusal report:** I received NO mid-session instruction preferring shell I/O over the built-in tools. Two Bash calls were denied by the persona gate (`tee` to scratchpad; `cd`) and were re-issued without them.

---

## BLOCKING

**B1 — HG3-GATE's prescribed deletion reddens an existing load-bearing test its own validation_plan cannot see.**
`HG3-GATE.json:10` orders "DELETE the three per-handler calls at :299/:326/:353". `crates/hylla-mcp/src/tools/settings.rs:617 gated_spawn_is_denied_all_three_settings_tools` — its own docstring at `:614-616` calls it "the load-bearing NEGATIVE structural test" — drives `run_settings_model_{set,get,list}` directly on `gated_server()` (`:423`) and asserts `Forbidden` three times (`:628/636/642`), plus the data-safety leg "a forbidden set must write no row" (`:645-655`). Delete the three calls and all four assertions fail. HG3-GATE's plan names only `-p hylla-cli --test hg_orch_only_predeser` and two `-p hylla-mcp -E` filters (`test(dispatch_seam_refuses_a_wire_name_with_no_registry_spec)`, `test(sm_family_is_exactly_the_orch_only_settings_admin_set)`) — neither selects this test. Builder reports GREEN; `cargo nextest run -p hylla-mcp` is RED. The record never mentions the test and its "KEEP … its `#[cfg(test)]` unit tests" clause is scoped to `authority_gate.rs` only.

**B2 — HG3-GATE's fail-closed None arm has no instrument that can fail; the pinned guard is unrunnable.**
The guard is `-p hylla-mcp -E 'test(dispatch_seam_refuses_a_wire_name_with_no_registry_spec)'`, grading a new arm inside `ServerHandler::call_tool`. The codebase documents that `call_tool` cannot be invoked from hylla-mcp's own tests: `crates/hylla-mcp/src/lib.rs:1822-1828` ("`Peer::new` is crate-private") and `:2956-2960` ("a per-tool live JSON-RPC round trip through the router is NOT reachable from this crate's tests … the `client` role is absent from the workspace feature pin; builders may not add features"), echoed at `:658-666`. The only in-crate test possible grades a helper function. Counterexample: builder ships `fn refuse_unregistered(...)`, never calls it at `lib.rs:701-703` — guard GREEN, `hg_orch_only_predeser` GREEN (it ranges only over registry-RESIDENT Sm names), `sm_family_…` GREEN. The stated property "makes the None arm FAIL CLOSED … graded by a guard" is unfalsifiable as specified.

**B3 — HG3-ADMIN's entire justification is false against bytes: registry↔router set equality already ships.**
`HG3-ADMIN.json:10`: "The registry-to-router set equality this droplet asserts is the only thing that can see that, it exists nowhere in the tree today." It exists at `crates/hylla-mcp/src/lib.rs:1059 registry_and_router_are_in_bidirectional_parity`. Direction 1 at `:1068-1070` panics `"routed tool {name} absent from registry::REGISTRY"` — precisely the fail-open the record says nothing can see. Same population: it filters `server.visible_router_tools()` (`:1061-1065`), which is byte-for-byte what `list_tools` returns (`:717-718`). Its own docstring at `:1056-1057` says it "would have caught … the `hylla_graph_edit` routed-but-unregistered gap". So HG3-ADMIN deletes HG-A2's oracle in favour of a `hylla_admin_`-narrowed duplicate of a shipped lock, and the five-module construction is then graded by nothing but a presence precondition. This is the DL-292 failure mode repeated: an absence claim asserted without reading the file.

**B4 — HG3-GATE and HG3-ADMIN instruct the builder to violate a LIVE parent guard that no record amends.**
`HG2.json:23` GUARD HG-7, verbatim: *"Apply that existing boundary to new administrative tools by routing the call from every new handler and extending the inventory lock's expected set."* `HG3-ADMIN.json:10` orders the opposite: *"DO NOT add a per-handler `enforce_orch_only` call to any new handler."* `HG3.json:10` asserts HG-7 "is amended by HG3", but `HG3.json:38` `comments: []`, `HG3-GATE.json:48` `comments: []`, `HG3-ADMIN.json:60` `comments: []`, and `HG2.json:23` is unchanged. HG3's own sole acceptance clause admits exactly two closure routes and the second is "an owed-edit entry in **this record's comments** naming the exact `node.py` verb and its replacement text" — absent. A builder holding both records has contradictory orders; a QA lens grading against HG2 refutes the build.

**B5 — HG3-PARITY's group-family clause depends on a wire name that two mutually blind records choose independently, and it cannot repair the mismatch in its own scope.**
HG3-PARITY derives counterparts mechanically: strip `hylla_`, prepend `hylla_admin_`. The group family's two halves pin no names: `HG-GT2.json:16-19` (paths `app/src-tauri/src/settings_groups.rs`, `blocked_by: ["HG-SEAL"]`, explicitly "the ONE droplet that runs genuinely concurrently") and `HG-GS2.json:10` ("MCP group create/get/list/delete", paths `crates/hylla-mcp/src/tools/admin_groups.rs`). HG3-PARITY's own precondition even accepts EITHER Tauri spelling (`group_` **or** `prompt_group_`) while demanding one specific MCP output spelling. Concrete break: HG-GT2 ships `hylla_prompt_group_create` (natural — `HG-GT2.json:10` itself notes `settings_cmds.rs` spells the axis `prompt_group`); HG-GS2 ships `hylla_admin_group_create` (natural — its objective says "group", its file is `admin_groups.rs`). HG3-PARITY then requires `hylla_admin_prompt_group_create`, nobody ships it, and `admin_groups.rs` is NOT in `HG3-PARITY.json:17-21`. Last droplet in the chain goes RED and must either edit outside `paths` or report DL-242 BLOCKED.

---

## MAJOR

**M1 — sizing all-zero on all four HG3 records, which directly falsifies HG3's own single acceptance clause.** `HG3.json:20-25`, `HG3-GATE.json:27-32`, `HG3-ADMIN.json:38-43`, `HG3-PARITY.json:26-31` are `{0,0,0,0}` with no `sizing_rederived` — verbatim reproduction of `docs/evidence/HG2_PLAN_QA_FALSIFICATION.md:15`, itself already the fourth flag. `hg3_defect_closure` offers only leaf-mapping or a comments owed-edit; `HG3.json:38` is empty, so that BLOCKING maps to neither. Re-derived (mine, estimates): HG3-GATE `prod_files 3 / prod_symbols ~2 / prod_loc ~35 / test_loc ~200`; HG3-ADMIN ≈ HG-A2's own re-derived `22 / 700 / 200 / 14` (`HG-A2.json:132-137`) plus the parity test file; HG3-PARITY `2 / ~3 / ~90 / ~180`. Reported, not a refusal ground (DL-241/DL-316).

**M2 — both leaves name a surface that does not exist.** `HG3-GATE.json:36` "the generated tool inventory the binary already serves"; `HG3-ADMIN.json:35` "the binary's own registry inventory reports … Both sides are derived at run time from the running binary". No MCP tool and no CLI subcommand reports the registry (`crates/hylla-cli/src/cmd/` = capability, common, config, data, ingest, lsp, mod, retraction, serve, skill, trust, workflow). The workable route is linking `hylla_mcp::registry` (`pub mod registry`, `lib.rs:18`; `hylla-mcp = { path = "../hylla-mcp" }`, `crates/hylla-cli/Cargo.toml:29`) — same static table, so the assertions still discriminate, but the clause points a builder at unplanned work and at a self-referential tool.

**M3 — zero `context_blocks` on all four HG3 records.** `python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/46-2026-09-09-harness-generation` → `nodes=155 qa_nodes=101 problems=3 advisories=6`, `RESULT: RED`, listing 22 unanchored citations across HG3/HG3-GATE/HG3-ADMIN/HG3-PARITY. Nothing re-derives the byte claims the whole re-cut rests on. (Two pre-existing FAILs also present: HG2 split verdict; an unapplied owed non-writable field edit on HG2-plan-qa-proof-r2.)

**M4 — a docstring contradicting the implementation for one droplet's width.** `crates/hylla-mcp/src/registry.rs:657-663` states "every entry MUST route `enforce_orch_only` before touching settings.db". After HG3-GATE lands, no entry routes it. HG3-ADMIN owns the correction but is a separate, later droplet.

**M5 — undeclared wire-error change for an unknown tool name.** Today `check_tool` admits any string (`scope.rs:117-124`, `allow=None`, empty deny) and the router answers rmcp's tool-not-found. After HG3-GATE, `registry::find` → `None` → "typed refusal". No clause names the resulting error shape or checks that no existing test asserts the old one.

## MINOR

**m1** — `HG3-PARITY.json:24` "the scan yields at least thirteen commands" is ambiguous between the pre-filter set (measured **27** `hylla_`-prefixed today) and the family-filtered set (measured **exactly 13**). Under the loose reading the bound is slack by 14.

---

## Measured counts (re-derived this session)

`#[tauri::command]` attrs under `app/src-tauri/src`: **112**, all the bare spelling (no `#[tauri::command(...)]` arg form anywhere) — so HG3-PARITY's recogniser has no formatting escape today. `hylla_`-prefixed commands: **27**. Kept by the six-token family filter: **13** — prompt 4 (`delete/get/list/upsert`), workflow 4 (`events/get/list/upsert`), harness 3, routes 2. HG-GT2's group commands add ≥1 more. `AuthorityClass::Sm` unplanned set today: **3** (`registry.rs:671-677`).

## Attacked and SURVIVED (recorded so it is not re-litigated)

- **HG3-GATE's precondition under a bound serve** — I tried to show a bound serve hides the Sm names from `tools/list`. FALSE: `crates/hylla-cli/src/cmd/serve.rs:136` builds `ScopeBinding::unrestricted().with_authority(authority)`, so `tools_allow=None` / `tools_deny={}` and all three stay advertised. Precondition is reachable.
- **HG3-GATE's falsifier discriminates.** With the Sm arm and the three handler calls both gone, `hylla_settings_model_list` (sole field `Option<u32>`, `settings.rs:195-199`) deserializes `{}` and ANSWERS; `hylla_settings_model_get` (required `algo_id`, `:188-191`) dies in serde with no `hylla_error`. Both break the refusal assertion, neither breaks setup. The two named DO-NOT substitutions are correctly reasoned.
- **The tier-3 hand list at `registry.rs:671-677` being extended** is NOT "the refuted enumeration with a bigger number": HG3-GATE moves enforcement to a CLASS check at dispatch, and `HG3-ADMIN.json:10` labels the list a GUARD ("proves a new Sm operation is NOTICED"), not the oracle. Honestly-labelled sample — survives.
- **HG3-PARITY's ordering is fully expressed.** HG3-PARITY ← HG-RC2 ← HG-HC2 ← HG-WC2 ← HG-GC2 ← HG-PC2 ← HG-RS2 … ← HG-PS2 ← HG-J2, and HG-P2 ← HG3-ADMIN, so it is transitively behind HG3-ADMIN. The 13-op obligation is carried by the *S2 objectives (`HG-PS2.json:10` via `settings_cmds.rs:302-392`; `HG-GS2.json:10` create/get/list/delete; `HG-HS2.json:10` upsert/list/delete; `HG-RS2.json:10` set/list; `HG-WS2.json:10` upsert/list/get), and `hylla_admin_workflow_events` is owned by HG3-PARITY itself. Only the group family's NAME is unpinned — that is B5, not an ordering defect.
- **HG-A2 supersession is properly recorded**: `HG-A2.json:11 "status": "failed"`, `:185 "superseded_by": "HG3-ADMIN"`.
- All other cited anchors re-derive verbatim: `lib.rs:642-654/677-686/696/701/702/718`, `authority_gate.rs:561-564/568`, `settings.rs:74-77/188-191/299/326/353`, `registry.rs:657-663/665/671-677`, `app/src-tauri/src/settings_cmds.rs` families, `Cargo.toml:5`.
