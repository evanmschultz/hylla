# Summary enrichment, measured end to end

Executed probe, 2026-09-20, against `a5720798`. Real libsql, real bage, real rust-analyzer,
real OpenRouter `openai/text-embedding-3-small` @ 1536. No mocks, no fixture embedding server.
Fixture: a 4-file Rust crate → 38 nodes, 22 edges, in a scratch `HYLLA_DATA_DIR`.

**The loop works. The carryover does not.** Generation, persistence, summary-embedding and
crash-restart all pass. Re-ingest with ONE file changed destroyed all 14 summaries.

## What passes

**Ingest with embeddings** succeeds only under a complete declaration, and refuses loudly twice
before that — `--mode full` refuses because it declares no enrichment route, and `--mode embeddings`
without an embedding declaration refuses naming the 13 nodes carrying embeddable content. Both
refusals mutate nothing. 38 nodes, 22 edges, 11 eligible, 11 embedded, 0 rejected.

**The ready feed offers the right nodes.** 7 units, all level 0, zero statement-level, zero
interstitials, zero SlotAnchors. A function depending on another is correctly withheld until its
dependency carries a summary.

**The frontier drains bottom-up.** 7 → 4 → 2 → 1 → empty, 14 accepted, 0 rejected. Containers
become ready only once their children are summarized.

**A summary is always embedded.** `facet='summary'` = 14 rows against `facet='content'` = 11,
read back with `count(node_id)` (DL-192 forbids `count(*)` here).

**Restart loses nothing.** `SIGKILL` mid-drain: 3 summaries durable, zero already-summarized nodes
re-offered, and the frontier correctly advanced because the killed pass had satisfied dependencies.
Completion is a persisted node field read from the committed band.

## The defect

Changing one file's body destroys every summary in the artifact.

| | before | after |
|---|---|---|
| nodes with a summary at HEAD | 14 | 0 |
| summary embedding rows at HEAD | 14 | 0 |
| units the ready feed re-offers | 0 | 7 |

All 14 rows window-close at the new band and reopen with `enrichment` NULL, including nodes whose
content is byte-identical across both bands. By the graph's own dependency edges only 5 nodes
should have re-summarised — the changed function, its file, the caller reached through the `calls`
edge, that caller's file, and the artifact. **9 of 14 were destroyed with no cause.**

Ingest constructs every node with `enrichment: None` unconditionally
(`crates/hylla-ingest/src/embedding.rs:1823`, `crates/hylla-ingest/src/report.rs:1292`). There is
no carryover read and no path-id + content-hash compare. The `depends_on`/`calls` edges needed to
compute the correct carryover set already exist in the graph — the data is there, the logic is not.

## Reachability, separate from the defect

`hylla workflow run enrich` — the command the ingest refusal tells the user to run — cannot be
made to work from the CLI. It refuses first for an undeclared `lagom.policy_root`, then for an
unrouted `enrichment` agent kind (`crates/hylla-runtime/src/lib.rs:1361`). `agent_routes` is
writable only through fe-api `/routes` and Tauri; there is no CLI and no MCP surface for it. The
ready/context/submit surfaces are likewise MCP-only.

A failed `workflow run` also leaves a live admission that blocks the next `capability mint`, with
no abandon path.

## What this does not show

No model wrote a summary — the loop was driven by a scripted client against the real `hylla serve`
MCP surface with placeholder prose. This is evidence about the loop and the storage, never about
summary quality. Carryover on the GDD copy-merge path was not probed. `--mode structural` was not
exercised, so its summary-less labelling is unverified.
