VERDICT: REPAIRS APPLIED · node PG-H subtree · 5 findings dispositioned · 1 owed field edit · 1 fork escalated

## Per finding

**F1 BLOCKING — PG-H clause 3 unowned cutover.** VERIFIED at bytes (`concepts.rs:855-856` `OpenAiCompat::new` ×2; `openai_compat.rs:40-55` unbounded/authless). CHANGED: `PG-H` clause 3 restated with an honest coverage limit — the drop delivers the PORT AND ONE IMPLEMENTATION only, does not delete `ChatAnalogyJudge`, does not remove the `OpenAiCompat::new` construction, does not prove production routing. Now gradable by `PG-H3` alone. `PG-H3` re-scoped: title names the bound, objective rewritten, clause 1 coverage limit rewritten. **DID NOT mint a cutover droplet** (per instruction). REMAINS UNOWNED: the cutover itself; dependency recorded on `PG-H3` — it needs the port first, its deletion site is `crates/hylla-mcp/src/tools/concepts.rs`, and `-p hylla-mcp` builds `hylla-concept`, so it belongs at the END of the PG-H lane.

**Also corrected, false at bytes:** `PG-H3`'s objective attributed the cutover assembly to `PG-G`. `PG-G.json` acceptance is enrichment/ingest modes only. Removed.

**F2 MAJOR — PG-H2a false coverage limit.** VERIFIED: `handlers_libsql.rs:2384` mints it, candidate assertion `:2484-2495`. CHANGED: limit DELETED; clause 1 now asserts over BOTH edge kinds. NEW clause 2 GUARD: the surviving human-curated canonical keeps the whole string `human-curated` with no suffix (`mint.rs:185` equality; `link.rs:159` formats onto `candidate_edge` BEFORE `mint_or_resolve`, `mint.rs:179-197` returns the existing edge untouched). NEW FALSIFIER 2 suffixes BOTH minted edges so clause 1 stays green and only the guard fires. Clause numbering shifted; falsifier 3 renumbered to clause 5. `test_loc` 110→150.

**F3 MAJOR — PG-H2b resolver blocker.** VERIFIED `PG-C1` mints `resolve_prompt` in `render.rs` (absent at HEAD; `render.rs` holds only `checked_render`/`unfenced_fault`). CHANGED: `blocked_by += PG-C1`, as a hard edge, plus a comment instructing re-derivation before dispatch because the PG-C subtree is under concurrent repair and the edge names a CAPABILITY not a title. Also corrected the subtree's misleading phrase: the group does **not** key `resolve_prompt` — it keys the settings read (`prompt_templates` PK, `PG-A1` complete).

**F4 MINOR — PG-H4 false premise.** VERIFIED `checked_render` at `render.rs:47` already refuses both cases (`unfenced_fault:57-64`, doctest `:45`); `PG-C4` mints a different thing. CHANGED: `PG-C4` edge REMOVED, objective corrected, three line-anchored context blocks added (record had none). `PG-H1` (complete) and `PG-B7` retained.

**F5 MINOR — PG-H clause 1 vacuous comparand.** CHANGED: "exactly as summary prompts do" deleted; clause states the decidable half, names `PG-H2b` clause 1 as carrier, and records the inverted premise (concept mapping is the ONLY production resolution/render path at HEAD).

## Scheduling (my call, not in the verdict)

Five droplets, ONE lane: `PG-H2a/H3/H4/H5` all run `-p hylla-concept` and all mutate it; `PG-H2b`'s `-p hylla-mcp` BUILDS it. Only two were ordered. Chained: `PG-H2a → PG-H3 → PG-H4 → PG-H5 → PG-H2b`.

## Unowned / escalated

1. **The `ChatModel` cutover** — no node in this drop; separate planner.
2. **No declared taxonomy key for the analogy judge.** `crates/hylla-config/src/prompts.rs:58-85` declares code/doc/book kinds and NONE of `Concept`/`EmbedInput`/`AnalogyJudge`. `PG-C1` assigns the question to PG-H; the FILE is PG-B6 territory. Fork stated on `PG-H2b` for an orch ruling — (a) PG-B6 declares a judge key, or (b) key the stored read on a declared `(node_type, action)` pair with no taxonomy entry. HYLLA first rule forbids a compiled key; builder reports BLOCKED if unsettled.
3. **OWED NON-WRITABLE FIELD EDIT** — `node.py sizing` appends only; canonical `sizing` is create-only. `PG-H2a.sizing` → `{"prod_symbols": 3, "prod_loc": 35, "test_loc": 150, "prod_files": 2}`. Exact text in a `PG-H2a` comment.

## Process

Graphify first (`graph_stats`, `query_graph`). All searches `rg`. Writes only through `node.py`, only `PG-H*`. No status set on my own node, no self-grading. `check_nodes.py` clean on PG-H* except the owed sizing edit; two `PG-H3` advisories are referenced-symbol-only (`ChatModel`, `OpenAiCompat::new` named in the objective as things the droplet does NOT touch). **No shell-I/O / auto-mode reminder preferring `cat`/`sed`/heredocs was delivered in this session — nothing to refuse.** Three Bash calls were refused by the persona gate (`cd`, two piped/globbed forms); each re-run in an allowed form, no claim left unverified.

Records: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/{PG-H,PG-H2a,PG-H2b,PG-H3,PG-H4,PG-H5}.json`

---

VERDICT: UNCHANGED · PG-H subtree state is as reported.

Hook fired the DIRECTORY-wide check (168 nodes now, was 165 — three minted by concurrent planners on other prefixes). Re-derived PG-H* alone:

- 1 FAIL, mine, already dispositioned: `PG-H2a` canonical `sizing` vs re-derived. **`node.py sizing` APPENDS ONLY; canonical `sizing` is create-only** (`node.py:452-480` — `cmd_sizing` writes `sizing_rederived`, never `sizing`; `set` refuses the field, settable list is `objective/parent/require_children_complete/risky/status/title`). So the FAIL cannot be cleared by me. Exact replacement in the `PG-H2a` comment: `{"prod_symbols": 3, "prod_loc": 35, "test_loc": 150, "prod_files": 2}`.
- 2 advisories = the same owed edit, plus the pre-existing one on `PG-H`.
- 2 `PG-H3` advisories are referenced-symbol-only; the advisory text answers itself (`ChatModel`, `OpenAiCompat::new` appear in the objective solely as things the droplet does NOT touch).

Every other FAIL in the hook output belongs to `PG-SEAL`, `PG-XCARGO`, `PG-A/B/C/D/E/F/G`, `PG-NUL` — outside my write scope, untouched.

---

VERDICT: TERMINAL — no further action available.

Fourth identical hook fire (168 nodes, 135 problems, byte-identical to the prior one). The hook is report-only and re-fires on every stop; it reports the WHOLE directory, which other planners are still editing. It is not a signal directed at my subtree and cannot be cleared by me.

Final state, PG-H subtree, `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/`:

- All 5 round-two findings dispositioned in `PG-H.json`, `PG-H2a.json`, `PG-H2b.json`, `PG-H3.json`, `PG-H4.json`, `PG-H5.json`.
- 1 residual FAIL — `PG-H2a` canonical `sizing`, unwritable through `node.py`; exact replacement recorded as an OWED NON-WRITABLE FIELD EDIT comment on the node, for the orchestrator.
- 2 items escalated and unowned: the `ChatModel` cutover owner; the absent analogy-judge taxonomy key (`crates/hylla-config/src/prompts.rs:58-85`, PG-B6 territory).

Stopping. Repeating the check produces the same bytes.