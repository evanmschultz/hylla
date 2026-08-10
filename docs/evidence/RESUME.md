# RESUME — 2026-08-10

Run `/cascade`. Read this file, then `docs/HANDOFF.md` §0-STOP.

## THE ONE THING THAT CHANGED TODAY

**Ratified intent now lives in `docs/MVP_DECISIONS_LOG.md` DL-217 … DL-223, and that file is
APPEND-ONLY.** It is the only authority in this repo that has never rotted, precisely because nothing
edits it in place. Every doc that was *maintained* decayed; the one that was only appended to did not.
**When SPEC and a DL disagree, the DL wins and SPEC is the defect.**

Read those seven rulings before acting on anything else. They are short and they are binding:

- **DL-217** — TWO ids on every node AND edge: a deterministic path id (navigable, shared across
  versions) plus a per-version UUID. Currently built NOWHERE. Carries the `a.b`/`y.z` worked example
  verbatim — preserve it; it is the whole justification.
- **DL-218** — user-configurable token limit + deterministic chunking, FE-reachable.
- **DL-219** — `version_start`/`version_end` hold `Snapshot` values and are renamed `snapshot_*`.
- **DL-220** — SPEC is REBUILT, not repaired, and is SELF-LIQUIDATING.
- **DL-221** — MVP GDD is git-tracked only; the non-git snapshot boundary is roadmap RM25.
- **DL-222** — enrichment metadata is FLAT INDEXED COLUMNS; the JSON blob is the defect.
- **DL-223** — over-cap CODE content SPLITS; permanent vector-invisibility by spec is repealed.

## WHY THE DOCS FAILED, IN ONE PARAGRAPH

`SPEC.md` is the designated home of normative detail and still describes the deleted Go/Wails system:
`internal/ports/*.go`, `DROP_N` sequencing, mage targets, `FakeStorage`, Wails-as-primary-UI. An agent
that correctly follows the documented authority hierarchy lands in a description of software that does
not exist. **That is not a discipline failure by the agents — the map is wrong.** All 3,220 lines are
classified: 589 claims, 158 keep-invariant, 102 keep-unbuilt, 81 delete-built, 114 delete-dead, 56
contradictions, 78 history-strips. Tables at `scratchpad/spec_extract_*.md`.

## THE RULE THAT DECIDES EVERY SPEC LINE (DL-220)

**If a reader could learn it by reading the code, it does NOT belong in SPEC.** Only three kinds
survive: invariants that span crates (each with a `Falsifiable:` clause AND a named enforcing gate),
design for what is not yet built (deleted when it ships), and research-backed decisions where the code
would mislead. This makes SPEC shrink monotonically — a section describing shipped code becomes a
DETECTABLE DEFECT. Stable `INV-NNN` ids, never §-numbers: §-numbering is itself a rot source.

## STANDING CONSTRAINTS — do not re-litigate

- **NEVER publish an Artifact or send repo content to any hosted service.** Absolute.
- **NO decision narrative in ANY doc except `MVP_DECISIONS_LOG.md`.** No "superseded", "formerly",
  "was X now Y", "AMENDED", dated dev decisions. Docs state what is true NOW. `git log` holds history.
- **Cascade never ships.** It is how WE build Hylla; users may adopt it, Hylla does not bundle it.
- Node records are written ONLY through `.claude/skills/cascade/node.py`.
- `docs/PLATFORM_VISION.md:200-204` PROTECTED. The fusion ruling is at `:202-204`; `:200-201` is omp.
- Gate dirs: exactly TWO standing, `/private/tmp/hylla-gate` and `-tauri`. Never `mktemp -d`.
- Orchestrator writes governance/docs/config only — NEVER production Rust or TS.

## VERIFY BEFORE YOU DELETE — the lesson that cost a restore today

`ENRICHMENT_PARALLELISM.md` was deleted after ONE of its sections was verified as duplicated in SPEC.
It also held a §4 "Prompt rules (HARD)" that production code cites as a dev ruling
(`hylla-llm/src/fence.rs:1`, `prompts/mod.rs:2,:17`). It had to be restored. **Check every section AND
every inbound reference INCLUDING FROM CODE before deleting any file.**

## PENDING WORK, in order

1. **REVISE the rebuilt SPEC, then install.** Draft R1 = `docs/evidence/SPECNEW_DRAFT_R1.md` (700
   lines, 155 `INV-` + 31 `DES-`). **BOTH QA LENSES RAN AND BOTH SAY DO NOT INSTALL.** Opus proof:
   NOT-SUPPORTED. Sol falsification (`docs/evidence/SPECNEW_SOL_FALSIFICATION.jsonl`): REFUTED.
   Measured citation drift 3.7% (n=54), under the 8% baseline — the citations are fine; the CONTENT
   is not. R2 must fix, in this order:

   **BLOCKING (Sol, byte-verified):**
   - `INV-040` states the `snapshot_*` rename as PRESENT FACT. DL-219 RULES it; the shipped DDL is
     still `version_start`/`version_end` (`schema.rs:79`). It is DESIGN, not current state.
   - `INV-209`'s gate **ENFORCES THE DEFECT** — the shipped test asserts SEVEN compiled variants
     including `Judge`/`Fusion` (`def.rs:535`), so the gate locks in the compiled architecture
     DL-196 rejects. An inverse gate keeps CI green while cementing the bug. Best finding of the day.
   - `INV-080`/`INV-181` contradict DL-221's git-only MVP, and wrongly equate non-git/read-only with
     `locator: None` — locator absence depends on BYTE-ADDRESSABILITY (`node.rs:309`), not VCS.
   - `INV-183` "never gate editing on a server" contradicts `INV-182`, a ratified DL, and production
     (`gdd.rs:3517,:3556` refuse a code edit with no registered LSP).

   **MAJOR:**
   - `INV-184` asserts edge provenance by "source file and region". Those fields DO NOT EXIST
     (`rg source_file|source_region crates/hylla-model/src/edge.rs` = ZERO). Orchestrator-verified.
   - `DES-181` (fusion: `fuse_naive:29`, `attribute:99`) and `DES-184` (retraction: five real modules)
     document SHIPPED code as unbuilt design. `DES-180` is half-built. Unwired is NOT unbuilt.
   - EIGHT invariants carry no named gate (`INV-002/007/008/100/119/129/194/216`) — "manual review"
     is not a gate, and the draft's own rule requires one.
   - Many `DES-` blocks and `INV-202` carry shipped-code STATUS INVENTORY ("Shadow ships today",
     "pre-parse gate ships", "zero production callers"), which is the self-liquidating rule violated.
   - Forbidden narrative survived at `S:251,643,700`: "REPEALED", "not repealed", "interim".
   - `INV-085`/`INV-122`/`INV-026` have VACUOUS falsifiers — `INV-122` would not catch
     embeddings-only OR llm-only membership, which is exactly the DL-161 failure it exists to forbid.

   **SIX KEEP-marked items were silently dropped** and must return — including **the edge
   `metadata`/`algo_metadata` bags the developer asked for directly** (user-supplied, client-filtered,
   distinct from DB-level filters). Also: SKOS five-divergence list, WordNet `sense_id` inversion,
   `node_language`, doc↔code `documents`/`cites`/`implements`, `code.*` core/extension split.
   **The fold also lost "minor overlap with neighbor chunks"** — a real retrieval property; the
   char-size guidance it sat beside was legitimately superseded, the overlap was not.

   **Deleting `ENRICHMENT_PARALLELISM.md` dangles three PRODUCTION doc-comment citations**
   (`hylla-llm/src/fence.rs:1`, `prompts/mod.rs:2,:17`). Fix in the SAME change.
2. **Fold + delete the plan docs.** Analysis at `scratchpad/plandocs_fold.md`.
   `MVP_EXECUTION_PLAN.md` owns CS1/E7b/E7c/E8 sequencing and the DEFINITION of MVP feature-complete
   (`HANDOFF.md:934`, pointing at `MVP_EXECUTION_PLAN.md:20-57` `active_units[36]`) — HANDOFF must own
   that text directly before the file goes. Filtered against real code that is **18 OPEN UNITS**, and
   `HANDOFF.md:936` currently names a subset that OMITS 9 of them.
   `MVP_BUILD_PLAN.md` is cited as provenance at **16 sites across 14 files** (12 production Rust, 1
   production TS `app/src/lib/hylla/transport.ts:69`, 1 test); strip those (RM24 class), then delete.
   Three of those comments carry a fact that must survive the strip.
   `ENRICHMENT_PARALLELISM.md` deletes once the new SPEC lands with its content.
3. **Strip HANDOFF.** Measured 89% not-durable. It is current state ONLY.
4. **Then code**, in this order: `#46` embeddings batching (one ingest issues ONE request, 330,808
   tokens vs a 300,000 cap, HTTP 400, corpus publishes vector-less) · `#51` chunking · `#50` identity
   · `#47` id drift · `#27` vector read leg.

## CODE DEFECTS MEASURED TODAY — all byte-verified, none fixed

- **The FE "Max input tokens" control is INERT.** It validates and persists to settings.db; the only
  bridge into the config cascade is `AlgoModelSetting::to_layer_pairs`, which has ZERO PRODUCTION
  CALLERS. A user sets it, gets no error, nothing changes.
- **`fallback_policy = "split"` FAILS THE INGEST** (`hylla-ingest/src/embedding.rs:847`
  `SplitDeferred`). Only `reject` is usable, and reject leaves the node with no vector.
- **`split_prose` (`hylla-doc/src/split.rs:86`) has ZERO callers** and its own docstring falsely
  claims ingest consumes it today.
- **Every MCP ingest publishes vector-less** — `mcp/tools/ingest.rs:457` never calls
  `with_content_embedding`. The CLI is the only production caller.
- **The CLI bypasses the DL-161 resolver** — `cmd/ingest.rs:190` calls a duplicate local copy
  (`cmd/common.rs:277`) that returns `Ok(None)` and proceeds vector-less.
- **`review_due` has ZERO production writers** — nothing ever marks a summary stale, so the
  accumulating-summary model has no implementation.
- **GDD edit carries the pre-edit summary forward** (`reingest.rs` `existing.clone()`); **full ingest
  wipes every summary to NULL**. Neither recomputes.
- **Edges never close on an endpoint version change** — `close_incident_edges` is gated on file
  eviction only.
- **Id drift is ONE shared mechanism**, the slot registry — not scattered bugs. Two kinds can carry an
  id/name contradiction (`code.<kind>`, `doc.Section`); `doc.rs` is the weaker consumer, with no
  content-match pass. `ChangeSet::validate` never cross-references edge endpoints against nodes, so
  dangling edge targets are permitted BY CONSTRUCTION.
- **Only `cl100k_base` is wired** — `o200k_base` (every current GPT-4o/5/o-series model) returns
  `UnknownTokenizer`. Fail-loud, but a hard capability ceiling.

## AUDIT — the gate that now works

Before accepting ANY delegated result:

```bash
python3 -B .claude/hooks/agent_audit.py --agent <agentId>
```

Renders the full chronological call stream as bounded TOON. **Exit 1 = no transcript = FAILS CLOSED**;
re-dispatch, never accept. The hook had failed 440 consecutive times (`SubagentStop` reports the
SUBAGENT's session id, not the parent's) — resolution is now session-blind. The git-mutation detector
was also over-matching any git-ish token anywhere in a command; it now requires the verb in command
position. **Read raw JSONL directly and it overflows context — that is what the reducer prevents.**
