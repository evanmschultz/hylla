VERDICT: SUPPORTED · node GI-A2-plan-qa-proof · 0 BLOCKING, 0 MAJOR, 3 MINOR, 1 INFO
recorded: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/41-2026-09-08-gdd-isolation/GI-A2-plan-qa-proof.json`

Findings:

MINOR | `GI-A2-1.json:22` | `"ORACLE: Direct libsql-backed ingest with working nodes and edges returns the typed refusal with the exact artifact and count, while complete raw before/after node and edge rows remain identical."` | Requires artifact + count only, no remedy — yet this is the node that MINTS the message. `GI-A2-2.json:25` and `GI-A2-3.json:23` both grade the remedy downstream, so a `-1` shipping without one passes its own QA and reddens two siblings later.

MINOR | `GI-A2-2.json:23` | `"ORACLE: An ingest invoked through the MCP TOOL BOUNDARY against working nodes and edges returns the artifact-and-count-bearing refusal, and complete raw before/after rows in both tables are identical."` | The raw-rows half is INERT on MCP (already true at HEAD — the trait default at `traits.rs:2194-2203` returns an empty report and `StorageAdapter` overrides nothing, verified by zero rg hits in `crates/hylla-mcp/src/tools/ingest.rs`). Parent records the corollary at `GI-A2.json:53`; the child's own record does not.

MINOR | `GI-A2.json:64` | `"...storage-side reconciliation stays destructive for OTHER callers even after this drop stops the ingest path calling it, which is DL-234 RULED 2 work deferred to a successor"` | Mislabel. That is RULED 1's tail (`docs/MVP_DECISIONS_LOG.md:8098`). RULED 2 (`:8089`) is the explicit override cleaning inside the candidate-apply txn, which this drop also omits and does not name.

INFO (outside this target) | `GI.json` context_block | `check_nodes.py` → `RESULT: RED`, 1 problem: root `GI` cites `HYLLA.md:114` expecting `ONE db`, those lines read `ingest, identity-triple upserts, persistent slug registry + rename alias edges.` | `GI-SEAL.json:37` demands GREEN, so this blocks the seal that blocks all three children.

What would have made me say REFUTED and did not: I expected `GI-A2-3` to be unbuildable inside its single path — a 409 carrying artifact/count/remedy looks like it needs a new `FeError` variant, and `FeError` is in `dto.rs:39`, outside `paths`. It is buildable: `impl IntoResponse for FeError` is at `api.rs:115`, `map_code_ingest_error` at `api.rs:270`, and `StorageError::Backend`'s `#[error("storage backend error: {0}")]` (`crates/hylla-storage/src/error.rs:758`) forwards the boxed inner Display, so downcasting the concrete `IngestError` ahead of the `_ => INTERNAL_SERVER_ERROR` arm at `api.rs:137` satisfies the oracle within `api.rs` alone. I also hunted a stale anchor (all 14 resolve exactly) and a live sibling holding `pipeline.rs` (`GI-A`, `GI-A-1` are both `status: failed`); neither exists.

Process notes: `brief.py` is refused by the planner/QA command gate, so I read the records directly with Read. No shell-I/O-preference instruction reached me this session. Read-only throughout; no code, git or `docs/` writes beyond `node.py` on my own node.
