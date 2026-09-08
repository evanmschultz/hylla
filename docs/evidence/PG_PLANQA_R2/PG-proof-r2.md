VERDICT: **REFUTED** · node `PG-plan-qa-proof-r2` · 2 BLOCKING · 3 MAJOR · 2 MINOR
Round-1 disagreement settled: **falsification was right, proof was wrong.** 2 of its 4 BLOCKING re-derive and stand at HEAD; 1 downgrades to MAJOR; 1 does not hold.
I hold no write authority on `docs/` — recorded nowhere. **Orchestrator must persist this.**

**Graphify-first:** `graph_stats` (20079 nodes / 51971 edges) then byte verification via `rg`/Read. Refusal report: **no shell-I/O system-reminder was received**; nothing to refuse. The persona gate refused `cd`, argv globs and redirection — that is the gate working, not a finding.

## BLOCKING

**B1 — root clause 4's REVERSE direction is owned by no node.** `PG-D6.json:9,24` mints the MCP-side bijection against `PromptOp` and states in its own clause 3 and unknowns: *"PG-E owes the same exhaustive PromptOp match plus the same two-direction test inside app/src-tauri"* … *"the cascade parity clause is unmet without it"*. `rg -n 'PromptOp' docs/cascades/37-.../` returns exactly three records — `PG-D.json`, `PG-D1.json`, `PG-D6.json`. **No PG-E record names it.** `PG-E4.json:25` is a *registration* lock (pub `tauri::command` → `generate_handler`), a different property; `PG-E9.json:26` is HTTP-leg-vs-IPC-leg client parity, a third axis. No droplet can fail for "a `PromptOp` member Tauri never routes" or "a Tauri prompt command with no `PromptOp` member". Round-1 falsification finding 1 STANDS.

**B2 — `PG-H` clause 3 is unmeetable by any child.** `PG-H3.json:9` states the cutover is explicitly not in it (*"the cutover that deletes ChatAnalogyJudge and the authless … OpenAiCompat::new … is NOT in this droplet"*); its clause 1 coverage limit adds *"until it lands this implementation has no production caller"*. `rg 'ChatAnalogyJudge|cutover'` over the cascade returns only PG-H, PG-H1, PG-H3 + QA records — none owns the deletion. At bytes, `crates/hylla-mcp/src/tools/concepts.rs:855-856` still constructs two `OpenAiCompat::new` clients and `:863` still constructs `ChatAnalogyJudge`. DL-296 is falsifiable on *"`ChatModel` reached on a summary or concept generation path"* (`docs/MVP_DECISIONS_LOG.md:11958`), so this is not merely drop-local. Round-1 falsification finding 3 STANDS.

## MAJOR

**M1 — `PG-G3` clause 2's instrument never executes as declared.** `PG-G3.json:89` names FALSIFIER 2's observer as *"a compile_fail doctest"*; `:87` is the only command and is `cargo nextest run -p hylla-runtime -p hylla-cli`. Nextest does not run doctests (HYLLA §2.1). `PG-B4.json:85-86` and `PG-C4.json:39` both correctly add `cargo test --doc`; PG-G3 does not. The DL-283 unconstructible-admission lock — the strongest claim in the drop — is unverified by its own plan.

**M2 — `PG-G8` clause 2 has no child owner.** `PG-G8.json:23` requires *"an executed run of both blind-surface gate steps"*. `PG-G8a.json:34` runs `-p hylla-mcp`; `PG-G8b.json:33-34` runs `-p hylla-fe-api --all-features` plus `cargo check --manifest-path app/src-tauri` — a **check**, which HYLLA §2.1 records compiles test targets and never runs them. Neither runs `pnpm test:e2e` nor the tauri suite. `PG-G8.json:58` routes it to the orchestrator's gate; legitimate disposition, but the clause is droplet-unowned and PG-G8's objective names the e2e break as the specific hazard the drop exists to manage.

**M3 — DL-297 obligation 4's reader half rests on an unbound predecessor.** `PG-H2b.json:55` (orchestrator comment): *"the group-keyed RESOLVER itself … is still owed … If no such droplet exists in the tree, this droplet has no predecessor and that is a planning gap to close, not a reason to dispatch it anyway."* `PG-C1.json:83` confirms the hole: `PROMPT_TAXONOMY_DEFAULTS_TOML` declares no keys for `Concept`, `EmbedInput` or `AnalogyJudge`, so clause 1 does not range over concept kinds, and PG-C1 routes it to "PG-H territory". `PG-B6.json:10` is `status: failed`; its successor `PG-B6c.json:24` filters `PromptKind::all()` *"to those with a taxonomy key"* — a derived predicate, correctly not an allowlist, but the concept kinds fall out of it by construction. Round-1 falsification finding 2 in residual form: no longer circular (PG-H2b owns the observable), still unclosed.

## Not upheld

**Round-1 falsification finding 4 ("root clause 6 touched by no droplet") does NOT hold.** Owned by `PG-F4.json:24` (push-down discriminator: 25-vs-25 fixture, full page + `truncated true` + cursor walk — post-call filtering yields an empty page reporting `truncated false`), `PG-F5`, `PG-F8`, `PG-D7.json:22-23` (keyword narrows; both facets join `VectorRefusal::ALL` so the three existing ranged tests extend by construction), `PG-D8.json:23-24`. VERIFIED.

## Positive proof (my acceptance, re-derived)

- **Obligation 6, every initiating surface — CLOSED.** `PG-F9` closes exactly the gap `PG-F.json:50` unknown [1] named; `PG-F9.json:26` requires *the shared* typed refusal, not a surface-local one. Sound.
- **DL-296 silent-success surfaces — CLOSED, and the two-droplet reduction is byte-true.** PG-G8 names four surfaces; I verified all four reduce to two: `crates/hylla-fe-api/src/bin/devserver.rs:549-556` seeds via `FeApi::ingest_start`, and `app/src-tauri/src/hylla.rs:160-176` (`hylla_ingest_start` → `ingest_start_impl` → `state.api.ingest_start`) reaches the same entry. G8a=MCP, G8b=fe-api genuinely covers devserver + desktop.
- **Anchor states all correct.** `new` and absent: `crates/hylla-model/src/facet.rs`, `crates/hylla-concept/src/analogy/agent.rs`, `crates/hylla-fe-api/tests/{prompt_group_http,granularity_http}.rs`, `crates/hylla-runtime/src/run.rs`, `crates/hylla-cli/tests/workflow_run_spawns.rs`. `existing` and present: `devserver_routes_wired.rs`, `prefilter.rs`, `render.rs:47 pub fn checked_render` (EXACT), `routes.rs:242` (EXACT), `upstream.rs:82` (EXACT), `data_dir.rs:144` (EXACT).
- **Round-1 falsification's key byte claim CONFIRMED:** `crates/hylla-settings/src/prompt.rs:29` `pub node_type: String`, and `prompt_group` is already in the key (`:69-71`, `:100`). Round-1 proof missed it.
- **Repair droplets graded as new material:** PG-A4 sound (PRAGMA on the live migrated connection, not the DDL string; replay-safe; version literal moved with the constant). PG-F9 sound. PG-G8a/b sound at code level (gap = M2). **PG-B6 was NOT sound as minted** — `status: failed` after an executed BLOCKED; clause 1 was unimplementable in its one declared path because `hylla-config` declares zero `hylla-*` deps and cannot name `PromptKind`. Obligation carried by PG-B6a/b/c; current owner is those, not PG-B6.

## MINOR

- **m1** stale `context_block` coordinates on `PG-C1.json`: `mod.rs:248`→308, `:268`→328, `:315`→400; `hylla-config/src/prompts.rs:36`→58, `:183`→230. `anchor_text` correct in every case. HYLLA §12 makes line numbers hints; PG-B4's comment shows the tree repairs these on re-derivation.
- **m2** `PG-E.json:51` reconciliation is correct — the plan-node/PG-A2 "collision" is a paths-union artifact; the real writers are ordered (`PG-E1`, `PG-E4` both `blocked_by PG-A2`). No action.

**Unsubstantiated, declared as such:** my acceptance clause 1 names a round-1 "fe-api weighted path" gap. No round-1 record text I read describes it, and I could not re-derive what it refers to. I carry no claim about it.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/{PG.json,PG-D6.json,PG-H3.json,PG-G3.json,PG-G8.json,PG-H2b.json,PG-B6.json}` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-mcp/src/tools/concepts.rs:855-863` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-fe-api/src/bin/devserver.rs:549-556` · `/Users/evanschultz/Developer/hylla/hylla/main/app/src-tauri/src/hylla.rs:160-176`