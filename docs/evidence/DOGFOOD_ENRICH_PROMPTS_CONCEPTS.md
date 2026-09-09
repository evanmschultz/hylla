VERDICT: MIXED — enrichment WIRED, prompts and refine UNWIRED. No node id supplied in this brief; no record written (read-only text audit as instructed).

## Commands run
`graph_stats`, `query_graph` ×3 (graphify MCP) · `rg` (never `grep`) · `Read` · `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-enrich` → **63 tests run: 63 passed, 0 skipped**

---

## ENRICHMENT — **BUILT + WIRED**

**Production entry point:** `crates/hylla-cli/src/cmd/mod.rs:62` `Commands::Serve` → `crates/hylla-cli/src/cmd/serve.rs:97-101` `build_server` + `hylla_mcp::serve_stdio`. VERIFIED.

**Trio registered** (VERIFIED, `crates/hylla-mcp/src/registry.rs`):
- `:257` `hylla_enrichment_context` (R, non-mutating)
- `:265` `hylla_submit_summary` (Wm, mutating)
- `:273` `hylla_enrichment_ready` (R)
Router side: `crates/hylla-mcp/src/tools/enrich.rs:486/504/522` `#[tool(name=...)]` → `run_enrichment_context` `:538` / `run_submit_summary` `:645` / `run_enrichment_ready` `:800`, delegating to `hylla_enrich::handlers::{context,submit,ready}` at `:578/:789/:819`. Registry↔router parity asserted `registry.rs:754-756`.

**Dispatch predicate — CONFORMING.** `crates/hylla-enrich/src/ready.rs:90-106`: `deps_satisfied = unit.dep_nodes.iter().all(|d| state.is_satisfied(d))`. No level counter in the decision; `level` carried only for presentation (`ready.rs:62-68`, emitted at `:101`). VERIFIED.

**Dep set = {containment, imports} — CONFORMING.** `crates/hylla-enrich/src/handlers/ready.rs:123` `if is_containment_edge(&edge) || is_import_edge(&edge)`. VERIFIED.

**Durable-on-node completion — CONFORMING.** `handlers/ready.rs:95` `let enriched = node.enrichment.is_some();` — read from the committed node stream (`:79-83`) on every call, no cache, no side store. Write side is CAS on the node: `crates/hylla-enrich/src/handlers/submit.rs:167` `updated.enrichment = Some(enrichment);` → `:176 apply_enrichment_cas`. Restart proof executed and green: `ready::durable_completion_survives_restart::restart_re_emits_only_the_unsummarized_node` and `::cycle_re_emits_only_its_unsummarized_member` (both PASS above). VERIFIED.

**DL-193 — CONFORMING, no violation found.** `rg -n "ChatModel" --type rust -l` returns 6 files, **none in `hylla-enrich`**: `hylla-llm/src/{traits,guard,openai_compat,lib}.rs`, `hylla-llm/tests/ollama_live.rs`, `hylla-concept/src/analogy/verdict.rs`. Summary generation has no `ChatModel` call site anywhere; the path is agent-writes-then-`hylla_submit_summary`. VERIFIED.

---

## THE GAP THAT DECIDES THE DOGFOOD RUN — **no in-product spawner** (BLOCKING for an autonomous run; NOT blocking for an operator-driven one)

`crates/hylla-runtime/src/lib.rs:171 admit_run`, `:220 resolve_spawner`, `:328 run_admitted`.
`rg -n "run_admitted|admit_run" --type rust --files-with-matches` → **exactly two files**: `crates/hylla-runtime/src/lib.rs` (definition) and `crates/hylla-runtime/tests/production_compose.rs` (test). **Zero production callers.** VERIFIED.

The one CLI surface says so itself — `crates/hylla-cli/src/cmd/workflow.rs:10-13`:
> "Admission is separate from execution: this handler returns the resolved `WorkflowDefinition` and **spawns nothing**."

CONSEQUENCE (VERIFIED for the enrichment leg specifically, corroborating today's two prior harness findings): **Hylla cannot start its own enrichment agents.** A dogfood enrichment run is only reachable by an EXTERNAL harness attaching to `hylla serve` over stdio and calling the trio itself. That route is real and green.

---

## PROMPTS — **BUILT + UNWIRED** (BLOCKING for prompt-governed enrichment)

**Profile axis exists only in settings.db, and nothing renders from it.**
- Store: `crates/hylla-settings/src/prompt.rs:25-36` `PromptTemplate { prompt_group: ProfileName, node_type, action, template: String }`; `:89 prompt_get` returns typed `SettingsError::PromptNotFound` on miss — no generic fallback, no cross-group fallback (`:82-84`, `:3-9`). Resolution semantics CORRECT.
- **Its only callers are the Tauri CRUD editor**: `app/src-tauri/src/settings_cmds.rs:293/323/352/379`. No render path, no enrichment path, no MCP tool. VERIFIED.
- **`crates/hylla-enrich` contains ZERO occurrences of `prompt`/`template`** (case-insensitive `rg`). Enrichment never resolves a template at all. VERIFIED.

**The compiled registry has exactly ONE production consumer, and it is not enrichment:** `crates/hylla-llm/src/prompts/mod.rs:400 lookup(kind)` ← `crates/hylla-mcp/src/tools/concepts.rs:860` (`PromptKind::AnalogyJudge`). Everything else is `hylla-llm`'s own tests.

**The registry key has NO profile dimension — by construction, deliberately.** `mod.rs:376-390` "ARITY LOCK … node type crossed with action — so there is no second argument a topic, profile or subject domain could arrive through", sealed by a `compile_fail` doctest at `:382-385` with a positive control at `:396-399`. Tier: **UNCONSTRUCTIBLE for arity** — and the docstring itself states the limit honestly (`:387-390`: pins arity, not key dimensionality; the marker guard is "a guard, not a proof"). Note nextest does not run doctests; `cargo test --doc` is what executes that seal — **I did not run it** (SUSPECTED-green, not verified).

**KEYSTONE CONFIRMED (DL-297).** `mod.rs:317-326`: `pub struct Template { pub body: &'static str, pub prompt_version: &'static str }`, `#[derive(Copy)]`. A stored body is `String` (`hylla-settings/src/prompt.rs:33`). No `From<String>`, no `from_stored`, no `leak` anywhere in `prompts/mod.rs`. **A settings.db template therefore cannot be turned into a `Template` at all** — this is precisely what blocks wiring the profile axis into the render path. VERIFIED. (Caveat, §12 discipline: `body` is a `pub` field and `String::leak` is stable, so this is a MISSING-BRIDGE fact, not an UNCONSTRUCTIBLE one.)

**⟪HYLLA_DATA⟫ fence — the fail-loud check is BUILT + UNWIRED. MAJOR.**
`crates/hylla-llm/src/prompts/render.rs:47 pub fn checked_render(body, content) -> Result<String, PromptError>` — rejects a body with zero slots (`:58-62`), multiple slots (`:69`), or a slot not enclosed by `⟪/HYLLA_DATA⟫` (`:84`).
`rg -n "checked_render" --type rust` → **5 hits, all inside `render.rs` itself**: its own doctest (`:35-45`) and its own unit test (`:251`), plus a docstring mention at `:52`. **Zero production callers.** VERIFIED (control: the identical query form returned 30+ hits for `prompt_get`).
The shipped path uses the UNCHECKED `Template::render` → `fence.rs:47 render_body`, which merely strips at `CLAUSE_MARKER` and `.replace(UNTRUSTED_SLOT, content)`. Safe today only because all 19 bodies come from the `shipped_body!` macro (`mod.rs:344-364`). **The moment a custom/stored body reaches a render, the fail-loud check HYLLA §1 requires is not on the path.** This is a latent, not an active, defect — it activates with the DL-297 bridge.

---

## CONCEPTS — mixed

**Prefilter + judge, both in the production path — CONFORMING, WIRED.** VERIFIED.
- Tool `hylla_link_corpus` registered `registry.rs:289` (authority `C`), handler `crates/hylla-mcp/src/tools/concepts.rs:801 run_link_corpus`.
- Wiring `concepts.rs:855-875`: `OpenAiCompat` embedder + `OpenAiCompat` chat → `ChatAnalogyJudge::new(chat, judge_model, judge_template)` → `hylla_concept::handlers::link_corpus(storage, &embedder, &judge, …)`.
- Both halves inside the handler: `crates/hylla-concept/src/handlers/link.rs:127 embed_and_rank(...)` then `:146 judge_pairs(judge, &cards, judge_threshold)`. **No slug-match-alone route.**
- DL-193 note: `ChatModel` here backs a pairwise **VERDICT**, which §1 explicitly requires; concept **GENERATION** is agent-submitted via `hylla_submit_concepts` (`registry.rs:281`). Not a DL-193 violation. VERIFIED.

**Zero/one/many never guesses — CONFORMING, WIRED.** `crates/hylla-concept/src/handlers/resolve.rs:185-201`: `Many → ResolveSlugResult::Ambiguous`, `Zero → Retired{..}` or `Missing{..}`, `One → Unique`. Consumed in production by `handlers/submit.rs:337` (Auto), `:354` (Exact), `:366` (New/opaque) — i.e. behind `hylla_submit_concepts`. VERIFIED.

**Concept group ≠ community — CONFORMING, WIRED.** `crates/hylla-search/src/analytics/concept_group.rs:19` "Nothing here DETECTS anything — it reads back already-minted `expresses` edges"; `:37 EXPRESSES_EDGE_KIND = "expresses"`; `:70 get_concept_group`, `:108 get_concept_group_bounded`. Zero occurrences of `community` in `crates/hylla-search/src/*.rs`. Wired: MCP `crates/hylla-mcp/src/tools/analytics.rs:421` (tool `hylla_concept_group`, `registry.rs:190`) and fe-api `crates/hylla-fe-api/src/api.rs:551`. VERIFIED.

**Atomic refine lowering — BUILT + UNWIRED. BLOCKING for any refine dogfood.** `crates/hylla-concept/src/refine.rs:431 compile(&self, ctx) -> Result<Vec<RefineIntent>, RefineError>` produces the close/open intent list (`:250-292`). `rg -n "RefineOp|RefineIntent|RefineContext" --type rust -l` → **exactly two files**: `crates/hylla-concept/src/refine.rs` and `crates/hylla-concept/src/lib.rs:24` (the re-export). **No MCP tool** — the registry's 37 `wire_name`s contain no `hylla_concept_refine` (`registry.rs:134-445`) — **no CLI subcommand, no other crate.** VERIFIED.
Therefore the "ONE typed multi-scope transaction, partial per-scope lowering FORBIDDEN" property is **UNGRADED, not confirmed**: no code outside `hylla-concept` consumes a `RefineIntent`, so nothing lowers intents into `apply_cas`. I make no claim that it is violated — there is no lowering path to grade. SUSPECTED: the lowering is the missing piece, not a defect in what exists.

---

## Severity-tagged findings (DL-139)
1. **BLOCKING** — no production spawner. `run_admitted`/`admit_run` have zero callers outside `hylla-runtime/src/lib.rs` + its own test. `cmd/workflow.rs:11` "spawns nothing". Autonomous enrichment cannot start. Operator-driven `hylla serve` + external harness IS viable.
2. **BLOCKING** — refine lowering unwired: no MCP/CLI surface for `RefineOp`; the atomicity invariant has no path to grade. `refine.rs:431`.
3. **BLOCKING (for prompt-governed enrichment)** — the profile-keyed template store (`hylla-settings/src/prompt.rs`) reaches only the Tauri editor; enrichment resolves no template at all. DL-253's PROFILE axis is unreachable from any generation path.
4. **MAJOR** — `checked_render` (`prompts/render.rs:47`), the fail-loud fence check §1 mandates, has zero production callers; the live path is unchecked `render_body` (`fence.rs:47`). Latent until #3/#5 land.
5. **MAJOR** — DL-297 keystone confirmed: `Template.body: &'static str` + `Copy` (`prompts/mod.rs:317-326`) vs stored `String` (`settings/prompt.rs:33`), no bridge. Blocks 3 and 4.
6. **INFO** — the `compile_fail` arity seal (`prompts/mod.rs:382`) is invisible to nextest; I did not run `cargo test --doc`. SUSPECTED-green.

## Explicitly NOT found (no defect)
`ChatModel` on any summary-generation path · slug-match-alone concept linking · a level-counter dispatch · a cached readiness store · a generic prompt fallback · community detection masquerading as a concept group.

I received no instruction preferring shell tools over the built-ins during this session; nothing to refuse.
