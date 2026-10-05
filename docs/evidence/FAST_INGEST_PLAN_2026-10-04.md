# Fast ingest plan (DL-481, DL-486, DL-487, DL-490, DL-493) — revision 10

**APPROVED FOR BUILD (revision 8); revision 9 applies DL-490; revision 10 applies DL-493** —
remaining oracle completeness is enforced per lane by each lane's independent check.

**Developer questions:** Q3, Q4, Q5 and Q7 are **RULED by DL-490**; Q6 and Q9 are **RULED by
DL-493** (§5.3). No developer question stands.

**What this is:** the plan to make ingest as fast as the endpoint allows, with no lost work. Every
query is served from the latest version whose structure is fully written; every answer that touches
missing enrichment says what is missing and where the failure index is.

**Rulings it applies:**

- **DL-493 (all items):** summary requests carry several ready nodes each, sized by a declared
  budget; each node keeps its own fenced context and its own result, and a bad result fails only
  that node (Q9, lane L6s). The speed run uses `openai/gpt-oss-120b` via OpenRouter on a US host,
  $5 cap per run (Q6). Shipped defaults route OpenRouter only to US-hosted providers; the
  allow-list is a user setting (§2.10, lane L6).
- **DL-490 (all items):** structure is go/no-go per version. Missing enrichment never blocks a
  query; every response that touches it says what is missing and points to the failure index.
  Amends DL-486 item 3 (refuse until complete) and its opt-in. Answers Q3, Q4, Q5 and Q7.
- **DL-486 (items 1, 2, 4, 5; item 3 as amended by DL-490):** write straight to the database in
  batches. On failure, keep every success, then stop loudly. The Go-era ingest is the reference.
- **DL-487, read with DL-490 item 1:** while a re-ingest writes its structure, queries are served
  from the previous structurally complete version. A first-ever ingest refuses queries only until
  its structure is written.
- DL-481 (all items), DL-483, DL-480 items 5-7, DL-485 items 3 and 5, DL-320 items 1-3, DL-161,
  DL-351 item 2, DL-478, DL-382, HYLLA §1 and §3.
- **DL-483 is built once, by lane S-SC** (orchestrator's ruling, §5.2): every scope and the one
  shared approval prompt. No lane in this plan builds a scope or an approval of its own.

**Row identity today:** a node row has **no uuid**. Its key is
`(scope_kind, artifact_id, branch, node_id, version_start)`
(`crates/hylla-storage-sqlite/src/schema.rs:144-166`); a vector row adds `facet`
(`crates/hylla-storage-sqlite/src/vector.rs:113-123`). DL-217 and DL-321 are unbuilt. So every key,
CAS and "not rewritten" proof below uses the natural key and a write counter, never a row uuid.

**Dropped in this revision:**

- the "hide the applied window's rows in every read" design (old lane L1a);
- any staging file or temporary store (DL-486 item 1).

**Sources:** three read-only sweeps (pipeline, tests, published practice), one review (9 blockers),
a study of the Go-era ingest (§0), and key cites re-read for this revision. Every best-practice
claim carries a URL.

**Line numbers are hints.** Re-derive each one before editing (HYLLA §12). Old-tree Go paths:
`O:` = `5adf9245b^`, `F:` = `06b64cd8b^`.

**Status of the open questions:**

- Q1, Q2, B1, B2 and B3 are **RULED** by the orchestrator (§5.2). B2 and B3 are re-checked for this
  design in §2.16.
- **Q3, Q4 and Q7 are RULED by DL-490** items 3, 4 and 6 (§5.3).
- **Q5 is RULED by DL-490 item 5,** judged by the orchestrator: the dependency check is in §5.2.
- **Q8 is RULED by DL-487,** read with DL-490 item 1: queries see the latest structurally complete
  version (§2.15, §5.3).
- **Q9 and Q6 are RULED by DL-493** items 2 and 1 (§5.3): batched summary requests (lane L6s);
  the speed run on `openai/gpt-oss-120b`, US host, $5 cap per run (Lane 0, §4.2).
- **uuid in `hylla-storage-sqlite` is RULED by the orchestrator** (§5.2): not a new dependency.

---

## 0. The Go-era reference (DL-486 item 5)

**One correction to the premise.** The Go era did **not** batch the structural write.

- Structural results went out as one mutation per ingest
  (`O:internal/adapters/storage/dgraph/storage.go:222,563-569`).
- On failure the run's rows were deleted (`O:internal/ingest/structural/service.go:118-133`).
- DL-486 item 1 still rules batches. This plan follows the ruling, not the Go code.

**What the Go era got right, and this plan copies:**

| Go-era behaviour | Where | What this plan does |
| --- | --- | --- |
| A durable task ledger, one task per node, seeded after the structural write | `O:internal/ingest/poststructural/poststructural.go:73-104`; `O:internal/core/ledger.go:9-35` | The **owed ledger** (§2.14 (a)), seeded in the same transaction as the rows it covers |
| Each finished item persisted at once, then marked done | `O:internal/ingest/enrichment/service.go:1022-1034,2086-2109` | Each request's results written when they land (§2.14 (b)) |
| A failed item keeps its status, records attempts and the error | `service.go:1254-1262,2299-2323` | Failed ledger rows record attempts, error class and text (§2.14 (c)) |
| A ready queue with no waves | `service.go:1045-1118` | Rolling drive (L2), frontier once (L5) |
| Rerun of the same commit skips the structural phase | `O:internal/cli/ingest_guardrails.go:167-192` | Rerun finishes from the ledger, with no walk, parse or language server (§2.14 (d)) |
| Unchanged items reused by input digest | `poststructural.go:152-173` | Carry-over, already built (`crates/hylla-ingest/src/carryover.rs`) |
| A call budget per run; completed work stays; a rerun resumes | `service.go:538-567` | The DL-485 spend cap (L7) |
| Activation: the current snapshot moves only when no task is owed | `O:internal/ingest/activation/service.go:65-120` | Split in two (DL-490): the **served** head moves when the structure is written; finalize, the enrichment-completion flip, runs only when the ledger is empty (§2.15) |
| Mode and status per artifact (`EnrichmentMode`, `EnrichmentStatus`) | `O:internal/core/ingest_modes.go:5-12`; `O:internal/cli/ingest_metadata.go:133-169` | Declared mode and ingest status on the artifact (L1s) |

**What the Go era got wrong, and this plan does not copy:**

- **In-flight results were lost on a stop.** Cancellation dropped up to one worker pool of finished
  or running items (`service.go:1012-1013,1030-1031`). Here a stop drains in-flight calls and
  writes their results first (§2.14 (c)).
- **Gaps were never labelled.** A first-ever partial ingest was queryable, because the read fell
  back to the ingest snapshot (`O:internal/cli/mcp_tools.go:1486-1505,1722-1731`), and nothing said
  what was missing. DL-490 keeps the serving (structure is go/no-go) and requires the label and the
  failure-index pointer on every response that touches a gap.
- **`degraded` tasks passed activation** (`activation.go:65-120`). Here there is no degraded state:
  an item is done or owed (§5.2).
- **The pool was compiled** (GOMAXPROCS×8, clamped to 8-32, `service.go:1153-1168`), and backoff
  ignored `Retry-After` and retried on any error (`service.go:38-42,1844-1866`). DL-481 forbids both.
- **A DB conflict was found by matching error text** (`service.go:2042-2083`). HYLLA §8 forbids it.
- **The later Go rebuild held summaries in memory and wrote them once at the end**, so any error
  lost all of them (`F:internal/mcp/ingest.go:194-226`).

**Which Go error message the developer meant** is not known. Candidates: `activation blocked: %d
tasks not enriched` (`activation.go:73`), the scheduler-stalled message (`service.go:1125`), the
budget-exceeded message (`service.go:545`), `batch: %d/%d items failed` (`F:internal/batch/result.go:69`).

---

## 1. What is wrong today, ranked by impact

1. **Summaries run in waves of 4. Each wave waits for its slowest node.**
   - `crates/hylla-runtime/src/node_dispatch.rs:253`: `awaiting.extend(join_all(spawns).await)`.
   - Wave size = `spawn_concurrency` (`crates/hylla-runtime/src/lib.rs:397,404`).
   - The 4 is compiled: `crates/hylla-config/src/workflow_run.rs:39`.
   - `step_concurrency = 8` (`workflow_run.rs:40`) becomes the workflow engine's one shared
     `Semaphore` (`crates/hylla-workflow/src/engine.rs:1027-1035`, `:1102`).
   - The same 4 sizes the spawn semaphore: `crates/hylla-harness/src/spawn.rs:311`.
   - Breaks DL-481 items 1, 3 and 6, and DL-351 item 2.

2. **One embedding failure throws away the whole structural pass.**
   - `crates/hylla-ingest/src/pipeline.rs:2379` and `:2426` embed before the only write,
     `apply_ingest_candidate` (`pipeline.rs:2507-2541`).
   - Any provider error returns `EmbeddingAfterReconcile` with nothing written.
   - A rerun repeats the walk, both parses per file, all five LSP passes and every embedding.
   - Tests lock this in: `crates/hylla-ingest/tests/embedding_pipeline.rs:333` (hang),
     `:556` (provider over-cap refusal), `:628` (provider failure).
   - Breaks DL-481 item 4, DL-486 item 2 and DL-480 item 7.

3. **The structure is written in one transaction, not in batches.**
   - `apply_ingest_candidate` writes the whole artifact, its vectors and the checkpoint in one
     `Immediate` transaction (`crates/hylla-storage-sqlite/src/ingest_checkpoint.rs:115-239`).
   - Breaks DL-486 item 1.

4. **No artifact-level completeness, and no gap label.**
   - `ArtifactMeta` holds only `structural_only: bool` (`crates/hylla-storage/src/traits.rs:40-57`).
     There is no declared mode and no ingest status.
   - The only refusal is vector search on a structural-only artifact
     (`crates/hylla-mcp/src/tools/search.rs:230-241`; `crates/hylla-fe-api/src/api.rs:1173-1197`).
   - An `rg` in hylla-mcp, hylla-fe-api, hylla-search and hylla-storage found no partial-artifact
     label and no failure index. Absence by search only; no probe, no second agent.
   - Breaks DL-490 items 1 and 2.

5. **The frontier is rebuilt from the whole graph, twice per wave.**
   - `node_dispatch.rs:147` (judge) and `:195` (claim) both reach
     `enrichment_ready_snapshot` (`crates/hylla-enrich/src/handlers/ready.rs:77`).
   - Each call streams every node and edge and rebuilds the SCC plan.
   - Cost grows with the square of the repo: about N/4 waves × 2 × (N+E) reads.
   - Breaks DL-481 ("fast, fast") and HYLLA §3 performance.

6. **Overload signals are thrown away, and nothing retries them.**
   - `crates/hylla-llm/src/openai_compat.rs:436` (embed) and `:515` (chat) keep only status and body.
   - `Retry-After`, `retry-after-ms`, `x-ratelimit-*` and `anthropic-ratelimit-*` are unreadable.
   - `crates/hylla-llm/src/guard.rs` treats any non-length error as fatal and drops finished
     sub-batch vectors on `?` (`guard.rs:163-171`).
   - The harness parser reads only `system/init` (`crates/hylla-harness/src/parse/claude_json.rs:63`).
     Claude Code's `system/api_retry` overload lines are dropped.
   - Breaks DL-481 items 2 and 4.

7. **Embedding sub-batches go out one at a time.**
   - `guard.rs:117` ("STRICTLY SERIALLY") and `:168` ("Serial by construction").
   - Content embeds (`pipeline.rs:2379`) and carried-summary embeds (`:2426`) also run in sequence.
   - Breaks DL-481 item 5 and DL-486 item 4.

8. **A failed summary embed throws away the summary text.**
   - `crates/hylla-enrich/src/handlers/submit.rs:184` embeds before the write.
   - On error the node goes back to the frontier and the model is paid again.
   - `crates/hylla-enrich/src/summary_embed.rs:198` sends one request per summary.
   - Locked in by `crates/hylla-enrich/tests/summary_embedding.rs:368`.
   - Breaks DL-481 items 4 and 5.

9. **Context fetches inside a wave are serial.** `node_dispatch.rs:382` calls one session in turn.

10. **Concept verdicts are serial, and one error loses every verdict.**
    - `crates/hylla-concept/src/analogy/verdict.rs:116-117` (a `for` loop with `?`).
    - Breaks DL-481 items 3 and 4.

11. **One failing step cancels siblings mid-call.**
    - `crates/hylla-workflow/src/engine.rs:1577`, `:1585` (`ctx.cancel.cancel()`).
    - The engine's step backoff sleeps with no endpoint signal (`engine.rs:125-167`).

12. **No spend cap exists.** `rg 'spend_cap|SpendCap|max_spend' crates` finds nothing.
    - So an ingest with no cap starts and runs. DL-485 item 3 requires it refused before it starts.
    - Breaks DL-480 item 7 and DL-485 item 3. Fixed by L7. (Absence by search only.)

13. **The direct API route is not wired into runtime routes.**
    `crates/hylla-runtime/src/routes.rs:560` accepts `claude`, `codex`, `omp` only (DL-478 item 1).

14. **Re-ingest probably re-embeds every unit and carried summary.** Not proven.
    `pipeline.rs:2295` collects every carried summary. Prove it first (lane L9).

15. **An applied candidate locks every write, so enrichment cannot run before finalize.**
    - `reject_applied_checkpoint` (`crates/hylla-storage-sqlite/src/artifact_mutation.rs:28-55`)
      refuses any mutation while an `Applied` checkpoint owns the artifact.
    - It guards the vector write (`vector.rs:1317`), the test-only vector upsert (`vector.rs:1813`)
      and `apply_cas` (`apply.rs:857`), which the summary submit uses (`apply.rs:326`).
    - A second ingest of the same artifact is refused (`pipeline.rs:1405-1416`, `IngestInProgress`).
    - Under batched writes, the structure lands long before the last vector. Waiting for it would be
      a wave (DL-481 item 3). Fixed by the write doors of §2.14 (e), lane L1e.

16. **Today's reads see an unfinished candidate's rows.** Read from code; not yet probed.
    - fe-api and storage reads with no version filter only `version_end IS NULL`
      (`crates/hylla-storage-sqlite/src/reads.rs:984-991`).
    - MCP's `@LATEST` resolves through `graph_head`'s `max_snapshot`, taken from the rows, not from
      the published `latest_version` (`crates/hylla-mcp/src/authority_gate.rs:271`, `:279-294`).
    - Today the window is two back-to-back transactions. Under batched writes it lasts the whole
      run. **Fixed by the serve check (§2.15), not by hiding rows:** every query surface reads at
      `structural_head`, and MCP's `@LATEST` resolves to `structural_head`, never to the rows'
      `max_snapshot` (DL-487, DL-490 item 1, lane L1q).

17. **A carried summary is marked `Enriched` before its vector exists.**
    - `carry_summaries` copies the previous `enrichment` onto the new node row
      (`crates/hylla-ingest/src/carryover.rs:88-97`). `carried_summaries` picks rows by
      `status == Enriched` (`carryover.rs:133-134`).
    - Today the carried vectors are embedded before the one write (`pipeline.rs:2426`), so the row
      and its vector land together. Once structure is written first, they do not.
    - Fixed by B3 (§2.13), in lane L1.

**Outside the ruling's text, still slow:**

- Language-server queries are serial per server, and the five passes run in sequence
  (`crates/hylla-ingest/src/lsp/calls.rs`, `imports.rs`, `implements.rs`, `bodies.rs`;
  passes at `pipeline.rs:2105-2256`). The fix belongs in bage (DL-307), on a separate card.
- Concept extraction waits for every summary in the artifact (SPEC INV-125). Q3 is ruled per
  subtree (DL-490 item 3); lane L12.

**Not a defect:** parse workers sized from the core count (`pipeline.rs:98`). That is CPU work,
not an endpoint call.

---

## 2. The design

**One rule:** the algorithm is compiled. Every number is declared, or reported by the OS at runtime.

### 2.1 Where the endpoint control lives

- A new `endpoint` module in `hylla-llm`. It holds the one AIMD core (§2.4).
- One `EndpointController` per (base URL, model, key fingerprint).
  - Provider limits are per model per account
    ([Anthropic rate limits](https://platform.claude.com/docs/en/api/rate-limits): "Rate limits are
    applied separately for each model").
- **Shared** by `OpenAiCompat::embed` and `OpenAiCompat::complete`. This is the limiter the direct
  API route uses (DL-478; the board's R-L5 lane).
- The harness spawn controller (§2.12) reuses the same AIMD core. `hylla-harness` already depends
  on `hylla-llm` (`crates/hylla-harness/Cargo.toml:43`), so no new edge.
- Built on tokio's `Semaphore` (`add_permits` / `forget_permits`; tokio is pinned at 1.53.1,
  [docs](https://docs.rs/tokio/1.53.1/tokio/sync/struct.Semaphore.html)). No new crate for control.

### 2.2 Sending

- A ready item is sent the moment it is ready and a slot is free (DL-481 items 1 and 3).
- Tasks run in a `tokio::task::JoinSet`. Each holds an owned permit.
- **No barriers. No waves.**
- **Starting limit: unbounded**, unless the user declared a cap. The cost is in §5.2.
- The only local ceiling is one the OS reports at runtime, never compiled:
  - HTTP/1.1 (for example Ollama): one file descriptor per request. Ceiling = `RLIMIT_NOFILE` soft
    limit minus descriptors already open
    ([getrlimit(2)](https://man7.org/linux/man-pages/man2/getrlimit.2.html)). Read at runtime and
    reported. The reader lives in `hylla-harness` (direct `libc =0.2.186`); the runtime passes the
    value in, so `hylla-llm` gains no dependency.
  - HTTP/2: the server's `SETTINGS_MAX_CONCURRENT_STREAMS`
    ([RFC 9113 §6.5.2](https://www.rfc-editor.org/rfc/rfc9113#section-6.5.2)), queued inside hyper.

### 2.3 Signals and actions (endpoint signals only, DL-481 item 2)

| Signal | Class | Action |
| --- | --- | --- |
| 429, 503, 529 | Overload | One limit cut per episode, then retry the item |
| `retry-after-ms`, `retry-after` (seconds or HTTP-date) | Overload | Gate the endpoint until then; the item retries no earlier |
| `Retry-After` longer than the declared longest (120 s) | Overload | Do not retry; the item is owed |
| `x-should-retry: false` | Stop | Do not retry; the item is owed |
| `x-should-retry: true` | Transient | Retry, whatever the status |
| Remaining requests or tokens below the next request's size | Pacing | Hold new sends until the reset time |
| 500, 502, 504, 408, 409 | Transient | Retry with jittered backoff; **no cut** |
| Connection reset or refused, client timeout | Transient (client) | Retry with jittered backoff; **no cut, never counts toward the breaker** |
| 400, 401, 403, 404, 413 | Fatal | Never retried; the item is owed and the run stops (§2.14 (c)) |
| Anthropic 429 `enforced_spend_limit_reached`, Anthropic 402 `billing_error`, OpenRouter 402, Anthropic 400 user spend limit | Spend | Not overload. Suspend, owe the item, raise the DL-480 item 7 prompt |
| OpenRouter mid-stream `finish_reason: "error"` | Map | Same classes as above |

Sources for the table:

- Retry statuses, `retry-after-ms`, `x-should-retry` and the 120 s limit: openai-python
  `_should_retry`, `_parse_retry_after_header` and `MAX_RETRY_AFTER_DELAY = 2 * 60`
  ([_base_client.py](https://github.com/openai/openai-python/blob/main/src/openai/_base_client.py),
  [_constants.py](https://github.com/openai/openai-python/blob/main/src/openai/_constants.py)).
- `Retry-After` forms: [RFC 9110 §10.2.3](https://www.rfc-editor.org/rfc/rfc9110#section-10.2.3).
- Anthropic 429, 529 and the spend cases:
  [Anthropic errors](https://platform.claude.com/docs/en/api/errors),
  [Anthropic rate limits](https://platform.claude.com/docs/en/api/rate-limits).
  The user spend-limit 400 is told apart only by its message text ("You have reached your
  specified API usage limits"). It is parsed once, at the typed boundary, into a `Spend` variant,
  with a captured real body as the fixture. A miss falls to Fatal 400: loud, owed, nothing lost.
- OpenRouter 402 and mid-stream errors:
  [OpenRouter errors](https://openrouter.ai/docs/api-reference/errors).

Reset formats parsed:

- OpenAI durations (`"1s"`, `"6m0s"`):
  [OpenAI rate limits](https://developers.openai.com/api/docs/guides/rate-limits).
- Anthropic RFC 3339 `anthropic-ratelimit-*-reset`:
  [Anthropic rate limits](https://platform.claude.com/docs/en/api/rate-limits).
- OpenRouter `X-RateLimit-Reset`.
- The IETF `RateLimit` / `RateLimit-Policy` draft fields, if present
  ([draft-ietf-httpapi-ratelimit-headers](https://datatracker.ietf.org/doc/draft-ietf-httpapi-ratelimit-headers/)).

### 2.4 AIMD (additive increase, multiplicative decrease)

- **Cut:** `limit = max(1, floor(in_flight_at_signal × β))`. β = 0.5 is TCP's value:
  `ssthresh = max(FlightSize / 2, 2*SMSS)`
  ([RFC 5681 §3.1, eq. 4](https://www.rfc-editor.org/rfc/rfc5681#section-3.1)).
- **One cut per overload episode.** A 429 from a request sent before the cut is ignored. With 100
  in flight and all 100 answering 429, the limit becomes 50, not 1.
- **Grow:** `limit += 1/limit` per success, about +1 per round trip
  (RFC 5681 §3.1 eq. 3, `cwnd += SMSS*SMSS/cwnd`). Grow only while `in_flight × 2 ≥ limit`, so an
  idle client cannot inflate its limit.
- **Return to unbounded** after a declared quiet period with no overload signal.
- **No latency-based control** (Vegas, Gradient). Those cut with no endpoint signal, which DL-481
  item 2 forbids.

### 2.5 Retry per item

- Delay: full jitter, `rand(0, min(cap, base × 2^n))`, raised to at least the `Retry-After` floor.
  - Full jitter: [AWS, "Exponential Backoff And Jitter"](https://aws.amazon.com/blogs/architecture/exponential-backoff-and-jitter/).
  - `Retry-After` as a floor: [OpenAI rate limits](https://developers.openai.com/api/docs/guides/rate-limits)
    ("Treat this value as a minimum").
- Two budgets, both declared:
  - Transient: `max_attempts`, counting the first attempt.
  - Overload: a **declared total wait time** (Q4, RULED by DL-490 item 4). Each overload retry
    counts its wait toward it; the item fails once the total is spent.
- **Budget exhausted:** the item stays owed with its error recorded, and the run stops loudly
  (§2.14 (c)). Completed work is kept.
- **Scheduled auto-retry (DL-490 item 4), opt-in:** the user may declare a time at which a stopped
  ingest is retried automatically. At that time the finish action (L1f) runs, sending only owed
  items. None is declared by default. Lane L14.

### 2.6 Circuit breaker (endpoint signals only)

- **Trips only on endpoint statuses:** a declared number of consecutive 429, 5xx or 529 responses.
- **A client timeout, connection reset or refused connection never counts** and never resets the
  count. DL-481 item 2: "It backs off only when the endpoint says so."
  - Common breakers trip on timeouts
    ([Fowler, CircuitBreaker](https://martinfowler.com/bliki/CircuitBreaker.html)); the same page
    says "not all errors should trip the circuit". The ruling decides which ones here.
  - A down endpoint that answers nothing (a Wi-Fi outage) is handled by each item's transient
    budget. On exhaustion the run stops loudly (§2.14 (c)). It never stalls silently.
- When open: stop sending; queued items stay owed.
- After the backoff, send one probe (half-open). Resume on success.
- Breaker state shows in the run report and the app.

### 2.7 No lost work

- Each result is written **the moment its request lands** (§2.14 (b)).
- The write is guarded by a CAS on the **owed key**: (artifact, branch, `node_id`, the target
  row's `version_start` (C during an ingest), facet, content fingerprint). "Artifact" is the row key's
  `(scope_kind, artifact_id)` pair (`schema.rs:165`). There is no row uuid to key on (see the header).
  - The write lands only if the ledger row with that exact key is still present. It then writes the
    result and deletes that ledger row, in one transaction.
  - A late duplicate finds no ledger row and writes nothing. L1's write counter proves it: zero
    rows written (`a_late_duplicate_result_writes_nothing`).
  - A result for an older fingerprint, or for a row not opened at C, finds no matching row and
    writes nothing.
- A rerun sends only owed items (§2.14 (d)).
- Provider calls change nothing on the provider, so a retry costs only spend.
- **A spend-cap suspension is the same as a stop** (DL-485 item 3, L7): raising the cap sends only
  owed items; nothing completed is re-sent.
- **Re-ingest is always incremental, and history is never thrown away (DL-485 item 5).**
  - A node whose bytes and dependencies did not change keeps its summary and vectors (carry-over,
    DL-348 item 3; L9 proves vectors are reused).
  - A changed or removed node closes its window at the new version, git hash and snapshot. Its old
    row stays, queryable by a temporal query. No ingest path deletes a published row.
  - Never re-ingest the whole repo as if it were new.
  - Reading (orchestrator's, recorded): the owed ledger is a work queue, not history. Abandon
    clearing an unpublished candidate's ledger rows does not break item 5.

### 2.8 Request batching (DL-481 item 5, DL-486 item 4)

- Keep the planner in `crates/hylla-llm/src/batch.rs` and the declared budgets in
  `crates/hylla-config/src/batch_budget.rs`.
- Add a **coalescer**: ready items join an open request until a budget fills or `max_wait` passes.
  `max_wait = 0` disables it.
- Batches go out **concurrently** through the controller. That is how DL-486 item 4's "never
  thousands of single calls" is met for embeddings.
- Shipped definitions take provider maxima:
  - OpenAI: 2,048 inputs, 300,000 tokens summed per request
    ([embeddings create](https://developers.openai.com/api/reference/resources/embeddings/methods/create)).
  - Voyage: 1,000 inputs ([Voyage embeddings](https://docs.voyageai.com/reference/embeddings-api)).
  - Cohere: 96 texts ([Cohere embed](https://docs.cohere.com/reference/embed)).
- **Summary requests batch too (DL-493 item 2, Q9 RULED):** several ready nodes per request, sized
  by a declared budget, through the same coalescer. Built by lane L6s (§2.9).

### 2.9 Summaries on the direct route

- **Several ready nodes per request (DL-493 item 2),** sized by a declared summary batch budget
  (§2.10). One node per request is never the default.
- **Each node keeps its own fenced context** (⟪HYLLA_DATA⟫ per node, with its node id) and gets its
  **own structured result**, keyed by node id. A node never receives another node's content as its
  own input: DL-480 item 1 (prompt plus the submit tool only) holds per node.
- **A malformed or failed node result fails only that node.** The other results in the batch are
  written at once (DL-486 item 2); the failed node is owed and retried (§2.5), alone or in a later
  batch. A whole-request failure owes every node in it, and nothing is lost.
- **Quality is compared before the default is fixed:** batched and one-node requests run on the
  fixtures (`fixtures/keys/` and the per-language fixture repos); both result sets are recorded
  under `docs/evidence/benchmarks/`. The shipped batch budget is set from that comparison; a drop
  in quality goes to the developer.
- Static template first, node content last, so provider prompt caching helps
  ([Anthropic prompt caching](https://platform.claude.com/docs/en/build-with-claude/prompt-caching);
  cached reads do not count toward ITPM on most models,
  [rate limits](https://platform.claude.com/docs/en/api/rate-limits)).
- Provider batch APIs (hours of latency) are a declared opt-in mode only
  ([Anthropic batch processing](https://platform.claude.com/docs/en/build-with-claude/batch-processing)).

### 2.10 Declared settings

**Where:** all in `settings.db`.

**Scopes and approval come from lane S-SC, and only from it** (orchestrator's ruling, §5.2).

- **Scopes (DL-483 item 2):** global, per project, and **temporary** (for a stated period). A
  temporary value **reverts by itself** when its period ends, and the revert is recorded.
- A setting's own narrower key (per route, per ingest, per artifact) is part of that setting's
  declaration, resolved through S-SC's resolver. If the resolver cannot carry such a key, that is a
  gap reported on the S-SC card, never a scope mechanism built in the consuming lane.
- **Same power in the app and over MCP.** Every change asked over MCP needs the user's approval
  first (DL-483 item 3, DL-480 item 5), through **the one shared approval prompt** (DL-480 item 6):
  approve, or deny with details that go back to the calling agent. S-SC builds it; no lane builds a
  near-copy.
- Every setting in the table below is **registered with S-SC**. Its consumers (L3, L7, L8, L13, L14)
  read it through S-SC's resolver and write it through S-SC's approval. None reads `settings.db`
  directly.

| Setting | Shipped definition value | Why this value |
| --- | --- | --- |
| In-flight cap (endpoint) | none | DL-481 item 1 |
| Spawn cap (harness agents) | 4 until L2h merges; then none | DL-481 item 1; Q1 and B1 (§2.12) |
| Workflow step cap | 8 until L11 merges; then none | DL-481 item 1; L11 follows L2h (B1) |
| Cut factor β | 0.5 | TCP's value, [RFC 5681 §3.1](https://www.rfc-editor.org/rfc/rfc5681#section-3.1) |
| Quiet period before unbounded | declared | No published value; set from the L3 speed run |
| Backoff base | 0.5 s | `INITIAL_RETRY_DELAY = 0.5` in openai-python ([_constants.py](https://github.com/openai/openai-python/blob/main/src/openai/_constants.py)) and anthropic-sdk-python ([_constants.py](https://github.com/anthropics/anthropic-sdk-python/blob/main/src/anthropic/_constants.py)) |
| Backoff cap | 60 s | OpenAI cookbook `wait_random_exponential(min=1, max=60)` ([cookbook](https://developers.openai.com/cookbook/examples/how_to_handle_rate_limits)). Both SDKs cap at `MAX_RETRY_DELAY = 8.0` but retry only twice |
| Transient `max_attempts` | 6 | OpenAI cookbook `stop=stop_after_attempt(6)`. GraphRAG's `max_retries` default is 7 ([GraphRAG config](https://microsoft.github.io/graphrag/config/yaml/)) |
| Overload budget: total wait time | 30 min | Q4's recommendation, ruled (DL-490 item 4). OpenAI: "Limit both the number of attempts and the total time spent retrying" ([rate limits](https://developers.openai.com/api/docs/guides/rate-limits)) |
| Scheduled auto-retry time | none | DL-490 item 4: the user's opt-in |
| Longest `Retry-After` honoured | 120 s | openai-python `MAX_RETRY_AFTER_DELAY = 2 * 60` |
| Breaker threshold | declared | Endpoint statuses only (§2.6) |
| Coalesce `max_wait` | low tens of ms | Never delays a ready item for long (DL-481 item 5) |
| Per-model batch limits | existing | `batch_budget.rs` |
| **Summary batch budget (nodes and tokens per request)** | declared; shipped value set from L6s's quality comparison | DL-493 item 2: batched by default, never one node per request |
| **OpenRouter provider allow-list** | **US-based providers hosting the model on US servers only** (e.g. Together AI); the model's origin does not matter. Users may choose any provider | DL-493 item 3. Sent as OpenRouter provider routing (`provider.only`, fallbacks off), so a non-listed host is never reached; the lane cites Context7 for the field names |
| **Structural write batch size (rows per transaction)** | declared; shipped value set from L1's measurement | DL-486 item 1; no published value fits our schema |
| **Provider over-cap policy** | **fail loud** (clear error and reasoning, user notified) | DL-490 item 6; §2.14 (f) |
| Auto-split size (only under the `auto_split` policy) | none; the user declares it when choosing `auto_split` | DL-490 item 6; DL-320 item 1: Hylla picks no size |

### 2.11 What is measured

- **Per call, to audit.db** (DL-480 item 3): endpoint key, status, latency, tokens, attempt,
  retry class, `Retry-After`, remaining/reset headers, limit and in-flight at send, time gated.
- **Per run, in the report:** items/s, tokens/s, 429 and 5xx rate, retry ratio, number of cuts,
  the limit over time, owed and failed items, breaker openings, spend, structural batches written.
- **Harness runs add:** live agents over time, `api_retry` overload lines seen, and every OS
  ceiling reading (process limit, free memory, observed per-agent memory) with its time.

### 2.12 Harness agents and workflow steps (Q1, RULED)

**Ruling:** DL-481 item 1 already rules it. `spawn_concurrency = 4` and `step_concurrency = 8` go.

**When they go (B1, RULED):**

- `spawn_concurrency = 4` (`crates/hylla-config/src/workflow_run.rs:39`) **stays** until L2h merges
  (adaptive harness control, OS ceiling, `api_retry` parser). Removing it is L2h's own change, with
  its own red mutation.
- `step_concurrency = 8` goes in L11, after L2h.
- **No lane may leave `main` with neither the adaptive control nor a cap.**

**Harness agents use the same adaptive control**, fed by two kinds of signal:

1. **The harness's overload output.** MVP is Claude Code only (DL-417). Claude Code emits a
   `system/api_retry` line before each retry, with `error_status` and an `error` category
   ([Claude Code headless, "Handle API retries"](https://code.claude.com/docs/en/headless)).
   - `error` = `rate_limit` or `overloaded`, or `error_status` = 429, 503 or 529: **overload**.
     One spawn-limit cut per episode.
   - `error` = `server_error`, or `error_status` = null: **transient**. No cut.
   - `error` = `billing_error`: **spend**. Stop new spawns, owe the nodes, raise the DL-480 item 7
     prompt.
   - Claude Code retries inside itself. Hylla only stops adding agents. A final failed `result`
     makes the node owed under its declared retry budget.
2. **An OS-reported runtime ceiling**, read before each spawn and shown in the report:
   - **Process limit:** `getrlimit(RLIMIT_NPROC)` soft limit minus the user's live processes. A
     spawn that fails with `EAGAIN` is itself an OS signal: one cut.
   - **Free memory:** the OS's own figure. A new agent starts only while it exceeds the resident
     size measured for this run's live agents (or, before the first measurement, the route's last
     recorded value in audit.db).
   - With no measurement at all, spawns double per started agent (TCP slow start,
     [RFC 5681 §3.1](https://www.rfc-editor.org/rfc/rfc5681#section-3.1)) until the first sample.

**What replaces `step_concurrency`:** the engine's `max_concurrency: usize` (`engine.rs:1027`)
becomes an optional declared step cap, absent by default. Steps still run in the engine's `JoinSet`:
owned, drained and cancellable. `ac1_fanout_is_bounded_by_max_concurrency` (`engine.rs:2791`) stays
as the positive control for a **declared** cap.

### 2.13 Summary state (Q2 and B3, RULED)

**Ruling:** the summary text is stored at once, but the node is not "summarised" until its vector
lands.

- This satisfies DL-320 item 3 ("a node that carries a summary carries that summary's embedding")
  and DL-481 item 4 (a failed embed never re-buys the summary).
- **States:** `text stored, vector owed` → `summarised`. One write lands the vector, flips the
  persisted completion field and deletes the ledger row, under the §2.7 CAS.
- **A carried summary enters the same state (B3).** Re-ingest carries an unchanged summary onto the
  new node row as `text stored, vector owed`, never `Enriched`, with a ledger row (§2.16).
- **What sees an owed-vector node:** the ready feed does not count it toward its parent's readiness;
  the enrichment frontier never re-offers it (a rerun sends it to the embed queue only); the
  completeness count (§2.15) counts it as owed.
- **L4b is required.**

### 2.14 Writing straight to the database in batches (DL-486 items 1, 2, 4)

**No staging file, no temporary store.** Every result goes to `hylla.db`, stamped with the
candidate snapshot C, while the published head stays at the base.

**(a) Structure, in batches.**

- Build the `ChangeSet` in memory as today, and **validate all of it before the first write**
  (today's `prevalidate_candidate_request`, `ingest_checkpoint.rs:124`). A local preflight refusal
  still writes nothing (`embedding_pipeline.rs:270`, `:414` keep their asserts).
- `begin` writes the checkpoint: candidate C, declared mode, status `writing_structure`, the full
  request digest, and the batch plan's digest.
- Then nodes, then edges, then closes, in batches of the declared size. **Each batch is its own
  transaction**, stamped C, and records a batch receipt on the checkpoint.
- The **owed ledger** (the Go task ledger) is seeded in the same transaction as the rows it covers.
  One row per owed item, **keyed on the owed key of §2.7**: (artifact, branch, `node_id`, the
  target row's `version_start` (C during an ingest), facet, content fingerprint). It also holds attempts, last error class and
  last error text.
  - The key points at the node row by that row's own primary key (`schema.rs:165`), because node
    rows carry no uuid (DL-217, DL-321 unbuilt).
  - The ledger row and each batch receipt carry **their own** row uuid, so the new tables conform
    to DL-321 at birth. Nothing keys on it, and no proof uses it.
  - Abandon deletes ledger rows by `version_start = C`, the same stamp its inversion already uses.
- Facets follow the declared mode:
  - structural: none;
  - embeddings: `content_vector` per eligible unit, plus `summary_vector` per carried summary;
  - full: the same, plus `summary` per summarisable node that carries no summary.
- The last batch flips the status to `enriching`, or to complete if the ledger holds nothing, and
  in the same transaction moves `structural_head` to C (§2.15, DL-490 item 1). From that commit, C
  is what every query reads.
- **Why abandon stays exact:** its inversion deletes rows started at C and reopens rows closed at C
  (`ingest_checkpoint.rs:603-651`, vectors included). It is keyed on the stamp, not on the number
  of transactions, so batching does not weaken it. Abandon also deletes the ledger rows and batch
  receipts stamped C, in the same transaction (new code). If C was already served, the same
  transaction returns `structural_head` to the previous structurally complete version (or to none
  for a first-ever ingest).

**(b) Enrichment, written as each request lands.**

- Content vectors, summary vectors and summaries go out through the endpoint controller (§2.1-2.8)
  and the rolling drive (L2, L5). Coalesced requests run concurrently. **No waves.**
- When a request lands, its results are written in one transaction: the rows, the ledger deletes,
  and, for a summary vector, the flip to summarised (§2.13).
- A summary's text is written when the agent submits it; its vector is owed (L4b).
- Nothing waits for a sibling. "Batch by batch" (DL-486 item 1) means request by request, as each
  lands; it never means a barrier.

**(c) Failure: keep every success, then stop loudly (DL-486 item 2).**

- When an item's declared budget runs out, or a Fatal or Spend signal arrives:
  1. no new request is sent;
  2. requests already in flight are **drained**, each bounded by its own timeout, and every result
     that lands is written (the Go era lost these, §0);
  3. every failed item's ledger row records its attempts, error class and error text;
  4. the status becomes `stopped` (or `suspended` for Spend, L7);
  5. the run fails loudly, naming the failed items, their errors, and the owed counts per facet.
- Nothing written is rolled back. `latest_version` does not move. `structural_head` stays where
  the structure left it: at C if the structure was written, else at the previous version.
- Reading (orchestrator's, recorded): DL-486 item 2 says the run stops, so one exhausted item stops
  the run; independent items do not keep going. A Wi-Fi outage exhausts many items at once; all
  are recorded.

**(d) Rerun: pick up only what failed.**

- **Structure incomplete** (a database failure mid-structure, which is rare): the rerun rebuilds the
  `ChangeSet` (there is no staging file to read it from). Its full request digest must equal the
  checkpoint's, or `IngestDigestConflict` is raised as today (`ingest_checkpoint.rs:139-147`).
  Batches with a receipt are skipped.
- **Structure complete:** the rerun **reads no source**. Content is stored once in the graph
  (DL-348 item 7). It drives only the ledger's rows: no walk, no parse, no language server.
  - A plain ingest call resumes only when its declaration digest and the declared branch's commit
    equal the checkpoint's **and** the tree is clean. Anything else is refused with
    `IngestInProgress`, naming the two choices: finish, or abandon.
  - **An explicit "finish the ingest" action** exists on every ingest surface (CLI, MCP, app). The
    gap label and the failure index (§2.15) name it. It is its own lane, **L1f** (CLI and MCP); the app's button is
    L1qf.
  - **"Not rewritten" is proven by L1's write counter, never by row identity.** A rerun writes
    zero node and edge rows and adds no batch receipt; its only writes are the owed results and
    their ledger deletes. Comparing keys would prove nothing: a rewrite at the same
    `version_start` keeps the same key.
  - This replaces revision 5's cheap-resume key (untracked-file and non-git content digests). Those
    existed to skip the walk while rebuilding; a rerun that reads no source needs none of them.
- Every rerun also passes the spend-cap check (L7).

**(e) Writes while an ingest is in flight.**

Unchanged from B2: only the candidate's own enrichment writes go through, by **checkpoint-scoped
ops**, each checked inside its own transaction:

1. The checkpoint for the artifact is in flight, and its candidate equals the op's pin.
2. The target row was opened at C, or the op closes it at C.
3. Every row the op writes is stamped C.

| Write | While an ingest is in flight | Door |
| --- | --- | --- |
| Structural batch | Allowed | (a) |
| Content or summary vector on a C-stamped row | Allowed | the checkpoint-scoped vector op |
| Summary submit (text) on a C-stamped row | Allowed | the enrichment-submit op, given the candidate pin |
| Summary submit on a row **not** stamped C | Refused | rule 2: abandon could not undo it |
| `apply`, `apply_concept_refine`, `seed_raw`, ordinary `apply_cas` (`apply.rs:177`, `:503`, `:1037`, `:857`) | Refused | as today |
| ordinary `apply_embedding_outcomes`, `upsert_node_embedding` (`vector.rs:1317`, `:1813`) | Refused | as today |
| `advance_working_set`, `promote_working`, `reconcile_working_band`, `abandon_working_band` | Refused | as today |
| `record_snapshot_version`, `upsert_artifact`, `advance_artifact_latest_version`, `delete_artifact` | Refused | as today |
| A second ingest at another candidate (`pipeline.rs:1405-1416`) | Refused | `IngestInProgress` |
| `abandon_ingest_candidate` | Allowed | the user's explicit choice only |

- The vector and submit ops accept two cases: the published head with no ingest in flight, or an
  in-flight checkpoint whose candidate is the pin. So the drive never switches doors at finalize.
- Each op bumps the mutation epoch (`artifact_mutation.rs:3-4`).
- **Concept writes during an ingest (Q3, RULED by DL-490 item 3):** extraction starts per subtree
  while the ingest is in flight, so L12 needs a checkpoint-scoped concept door under the same three
  rules. L12 first derives whether concept rows carry the C stamp, so abandon can undo them. If
  they cannot, that is a fork for the orchestrator, recorded on L12's card; until then concept
  writes stay refused while an ingest is in flight.

**(f) The provider refuses a unit after the structure is written.**

- The pre-write split (`split_oversized_units`, `crates/hylla-ingest/src/split.rs:224`, called at
  `pipeline.rs:1970`) already cuts every unit longer than the declared size. So a unit the provider
  refuses is at or under the declared size, or no size was declared (`pipeline.rs:876-880`). A
  second split at the same size cannot help, so none is built.
- **What happens is the user's setting** (Q7, RULED by DL-490 item 6): the over-cap policy
  (§2.10), registered with S-SC. Lane L13.
- **Default `fail_loud`:** the refused vector **stays owed**, with the provider's error recorded.
  The run stops loudly (§2.14 (c)). The error states the node, the declared size, the provider's
  cap and message, why the declared size could not help, and what to change in the provider
  setting. The user is **notified**, not only the log. Hylla never picks a smaller size (DL-320
  item 1).
- **`auto_split`, opt-in only.** The user picks it and confirms a warning that it is likely not best
  practice for their results: in the app directly, over MCP through S-SC's one shared approval
  prompt carrying the same warning. It re-splits only the refused unit, inside the candidate, into
  `_N` nodes at the size the user declared with the opt-in; the `_N` nodes carry edges (DL-320
  item 2), and every other node keeps its work. The graph then differs from a fresh ingest at one
  size; the run report says so.
- The declared `reject` content fallback (`embedding.rs:466-471`, `:975-983`) is the user's
  declaration too. L13 derives whether it folds into this setting; it never counts as complete.
- **Queries are never blocked by it** (DL-490 item 2). The artifact is served at `structural_head`;
  the owed vector shows in the gap label and in the failure index with its error. Until it lands,
  the status is not `complete`.
- L1 checks one edge: `split_oversized_units` leaves a unit whole when its region text cannot be
  read (`split.rs:215-217`). L1 states whether such a unit can reach the provider over the size.

### 2.15 Completeness, serving and the gap label (DL-490, DL-487)

**Structure is go/no-go; enrichment is reported, never a block (DL-490 items 1-2).**

**The status lives on the artifact, per declared mode.**

- `ArtifactMeta` (`traits.rs:40-57`) gains: the declared mode of the latest ingest; its status
  (`writing_structure`, `enriching`, `stopped`, `suspended`, `complete`); owed and failed counts per
  facet; and `structural_head`, the latest snapshot whose structure is fully written (every batch
  has a receipt). It moves in the last structural batch's transaction (§2.14 (a)).
- **Complete** means: every structural batch has a receipt and the ledger holds no row stamped C.
  - structural: structure only;
  - embeddings: plus every content vector and every carried summary's vector;
  - full: plus every summary and its vector (DL-486 item 3: "every embedding and summary").
- **"The ledger is empty" is not enough proof on its own.** A ledger that was never seeded is also
  empty. So a **row-level oracle** checks the rows themselves, not the ledger:
  **complete ⇒ every open node has its declared facets.**
  - For every open node of the artifact at the head, read back from the real adapter:
    - embeddings mode: a content vector row for every unit the language's declared unit rule makes
      eligible (DL-348 item 6), and a summary vector row for every node that carries a summary;
    - full mode: the same, plus a summary and its vector on every summarisable node;
    - structural mode: no facet is owed, and no vector row is required.
  - Vector rows are counted with `count(node_id)`, never `count(*)` (DL-192).
  - It is one shared test helper,
    `assert_complete_means_every_open_node_has_its_declared_facets`, run at the end of every test
    that reaches complete (L1, L1f, L1e, L4b, L7, L9).
  - Named red mutation (L1): seeding skips the `summary_vector` row of a carried summary. The
    ledger is empty, finalize flips to complete, and the helper fires.
- **Finalize is the enrichment-completion flip.** In one transaction, and only when the ledger is
  empty: the status becomes `complete`, `latest_version` moves to C, and the snapshot-version
  mapping is written as today. Queries do not wait for it: they read `structural_head`, which
  moved when the structure was written. Whether serving C before finalize counts as "publishing"
  under DL-161 is recorded in §5.1 item 12.
- `structural_only` becomes "declared mode structural, complete". Its vector-search refusals
  (`search.rs:230-241`, `api.rs:1173-1197`) stay.
- **Existing artifacts:** an artifact with no checkpoint in flight migrates as complete, mode
  structural if `structural_only`, else embeddings. A stranded `Applied` checkpoint migrates as
  `stopped`; its structure was written in one transaction, so its `structural_head` is C.

**One shared helper, called at every query entry (DL-490 item 2).**

- A free function in `hylla-storage`, over `&dyn Storage`, so the MCP, fe-api and CLI all reuse it:
  `serve_with_gaps(storage, scope) -> Result<Serve, NotQueryable>`. No surface computes the serve
  snapshot or the gap label any other way.
- It reads `get_artifact` (`traits.rs:1543`) once per artifact in scope, **before any drain**.
- **It decides on `structural_head` only** (DL-490 item 1, DL-487):
  - **with** a `structural_head`: served at `At(structural_head)`, whatever the status. No row of a
    candidate whose structure is still being written is read.
  - **with no** `structural_head` (a first-ever ingest still writing its structure, or stopped
    before it finished): `NotQueryable`. This is the **only** refusal. It names the artifact, the
    status and the remedy: "finish the ingest" (that surface's finish action) or "abandon it".
  - Missing enrichment never refuses (DL-490 item 2). The check matches the status enum
    exhaustively, so a new status cannot compile until it is classified.
- **`Serve` carries the snapshot and the gap label.**
  - Every surface reads at that snapshot, never at an unpinned "open windows" read and never at the
    rows' `max_snapshot` (§1 item 16).
  - **The gap label (`EnrichmentGaps`)**, per artifact in scope whose served snapshot has any owed or
    failed ledger row: the status; owed and failed counts per facet, in plain words ("412 units
    have no content vector: vector search cannot return them"); whether a newer ingest is writing
    its structure; and **the pointer to the failure index** (below) with the artifact, branch and
    snapshot to pass it.
  - **Every response that touches incomplete enrichment carries the label**, beside the results,
    in that surface's own response shape. "Touches" means the response's scope includes such an
    artifact; decidable from the one `get_artifact` read, no per-node scan. A complete artifact
    carries no label.
- **Corpus scope:** every artifact in the corpus is checked. Each is read at its own
  `structural_head` and labelled. One with no `structural_head` is never silently dropped (NO
  SILENT CAPS): the response names it as not yet queryable, beside the results from the rest.
  Unscoped vector mode's existing refusal of a corpus holding a structural-only artifact
  (`api.rs:1191`) stays.
- **MCP's `@LATEST` resolves to `structural_head`**, not to `graph_head`'s `max_snapshot` taken from
  the rows (`authority_gate.rs:279-294`).

**The failure index (DL-490 item 2: "the index of what failed and why").**

- It is the owed ledger itself (§2.14 (a), (c)): per item, the node, facet, attempts, error class
  and error text. No second store.
- One storage read, `list_owed(artifact, branch, snapshot, cursor)`, cursor-drained, a `limit`
  always reported (HYLLA §1). Exposed ungated on MCP (a read tool), fe-api and the CLI; L1q names
  them. The label's pointer names that surface's read.
- So an agent or a person can check whether what they seek is likely in the failed set.

**Status reports stay as they are: `graph_head`, `enrichment_coverage`, `list_artifacts`** (fe-api).

- They return the status, the owed counts and the heads, and no node content. They are how the app
  shows "finish the ingest". L1q proves they report every status.

**Every query entry point, and what it does.** Line numbers are hints. "Gated" means the entry
calls `serve_with_gaps`: it reads at the served snapshot and carries the gap label.

| Surface | Entry point | Gated? |
| --- | --- | --- |
| MCP | `hylla_search` (`tools/search.rs:544`) | Yes |
| MCP | `hylla_query` (`tools/query.rs:268`) | Yes |
| MCP | `hylla_node_full` (`tools/read.rs:97`) | Yes |
| MCP | `hylla_graph_nav`, `hylla_imports_find` (`tools/link.rs:233`, `:254`) | Yes |
| MCP | `hylla_god_nodes`, `hylla_shortest_path`, `hylla_graph_stats`, `hylla_concept_group` (`tools/analytics.rs:207`, `:223`, `:239`, `:256`) | Yes |
| MCP | `hylla_skill_run` (`tools/skill.rs:951`) | Yes |
| MCP | `hylla_gdd_*`, `hylla_shadow_*`, `hylla_graph_edit_*` | Yes, unless L1q shows a reason; writes are already refused while an ingest is in flight |
| MCP | `hylla_enrichment_ready`, `hylla_enrichment_context`, `hylla_submit_summary` (`tools/enrich.rs:721-756`) | **No** — this is how the ingest is finished; scoped to the candidate pin |
| MCP | concept extraction, verdict and refine tools (`tools/concept_flow.rs`, `tools/concepts.rs`), `hylla_link_corpus` | No — ingest work; INV-125's "every summary done" gate becomes per subtree in L12 (Q3, DL-490 item 3) |
| MCP, fe-api, CLI | the failure-index read (`list_owed`) | No — it **is** the index the label points to |
| MCP | `hylla_ingest` (`tools/ingest.rs:1630`), board, card, settings and admin tools | No — not corpus queries |
| fe-api | `graph_view`, `search`, `node_detail`, `graph_stats` (`crates/hylla-fe-api/src/api.rs:69-87`) | Yes |
| fe-api | `list_artifacts`, `graph_head`, `enrichment_coverage` (`api.rs:65`, `:96`, `:116`) | No — they **report** the status, so the app can say "finish the ingest" |
| fe-api callers | the devserver router (`router.rs:188-194`) and the Tauri commands (`app/src-tauri/src/hylla.rs:188`, `:201`, `:219`) | Covered through `FeApi`; each still gets its own test (HYLLA §9) |
| CLI | `hylla search` (`crates/hylla-cli/src/cmd/search.rs:100`), `hylla skill run` (`cmd/skill.rs:192`) | Yes |

- **Where the MCP check goes:** right after `resolve_authority` (`search.rs:192`) in each gated tool,
  not inside `resolve_bounded_read` (`authority_gate.rs:93`). The enrichment tools share that
  resolver and read at the candidate pin, not at the served snapshot.
- `rg` found no `FeApi` use in `mobile/src-tauri/src`. Absence by search only; L1q confirms.

### 2.16 Earlier findings, re-checked under this design

- **Carried summaries (B3): still needed, now for the completeness count.** If a carried summary
  were `Enriched` with no vector, the ledger would not count it, and finalize would declare the
  artifact complete with a summary vector missing (DL-161, DL-320 item 3). So it is written as
  `text stored, vector owed` with a `summary_vector` ledger row, in the structural batch that writes
  its node. The oracle and red mutations move to L1.
- **Finalize waiting for owed vectors (B3): kept, and widened.** Finalize now waits for the whole
  ledger, every facet of the declared mode. Revision 5's gap ("finalize may wait while enrichment
  streams") is now the design: finalize **is** completion. Under DL-490 queries no longer wait
  for it.
- **Enrichment before finalize (B2): kept.** The write doors (§2.14 (e)) are unchanged. The read
  side changes: the enrichment feed reads at the candidate pin through the ordinary committed
  `At(C)` predicate (`reads.rs:992-1029`). Revision 5 refused that pin and added a candidate-only
  read path; with the serve check in place, neither is needed.
- **Unpinned reads see the candidate (§1 item 16): handled by the serve check, not by hiding
  rows.** Surfaces read at `At(structural_head)`, and MCP's `@LATEST` resolves to it, not to
  `max_snapshot` (`authority_gate.rs:279-294`). Only a first-ever ingest whose structure is not
  yet written is refused.
- **Over-cap refusal (B2 (c)): kept, now the user's setting** (Q7, DL-490 item 6). Default: fail
  loud, owe, keep everything, notify. The artifact stays queryable at `structural_head`, its gap
  labelled (§2.14 (f)).
- **A closed row owes nothing: kept.** A later ingest that closes a row also deletes that row's
  ledger rows in the same transaction.
- **Abandon: kept exact,** now also clearing ledger rows and batch receipts (§2.14 (a)).
- **Cheap-resume key: dropped** (§2.14 (d)).

---

## 3. Lanes

**Rules for every lane:**

- One seam per lane.
- The oracle test is written first and **seen failing** on today's code. The red output is pasted.
- A separate verify agent applies the **named red mutation** to the code and confirms the oracle
  fires (HYLLA §4).
- Stand-ins only at the true boundary: the provider endpoint and the harness binary. Hylla's own
  feed, storage and handlers stay real (DL-435).
- **At most two Rust lanes at once** (DL-431). FE-only lanes may run beside them.
- Each lane cites Context7 at the pinned version before coding (HYLLA §8).

### Lane 0 — baseline speed capture (measurement, no code)

- Run §4.2's speed run on today's `main` **before any lane lands**. Without it, no speedup can be
  shown. Q6 RULED (DL-493 item 1): chat model `openai/gpt-oss-120b` via OpenRouter on a US host
  (the shipped US-only allow-list, §2.10), spend cap $5 per run.

### S-SC `setting-scopes` (Rust + app) — owned by its board card, consumed here

- **Owner:** board card "Build DL-483: every setting gets global / per-project / temporary
  scopes…" (`3836e5c2`). Its scope, oracle and red mutations are that card's. This plan names only
  what it consumes.
- **One lane** (orchestrator's ruling, §5.2): the DL-483 scopes **and** the one shared approval
  prompt (DL-480 item 6). It touches Rust, so it takes a Rust slot (DL-431), and it is still seen in
  the real app (Rule Zero).
- **What this plan consumes from it:**
  1. A resolver: a setting's value under global, per-project and temporary scopes, plus that
     setting's own declared narrower key.
  2. A temporary value that reverts by itself when its period ends, with the revert recorded.
  3. An MCP write that creates a pending change, which takes effect only after the user approves
     it in the one shared prompt; a denial's details go back to the calling agent.
- **Consumers:** L3 (the §2.10 endpoint settings, including the overload wait time), L7 (the
  spend cap and its raise), L8 (the rest of §2.10), L13 (the over-cap policy and its warned
  opt-in), L14 (the scheduled auto-retry). L1q no longer consumes it: DL-490 removed the opt-in.
  **None of them builds a scope or an approval.**
- **Lands before slot B.** B does not start until S-SC is merged.
- **Evidence handed to its card** (moved from revision 6's L8f):
  - No shared approval component is found today
    (`rg -i 'ApprovalPrompt|McpApproval|SettingApproval|approval_request|ApprovalRequest' app/src crates`;
    absence by search only, not refuted by a second agent).
  - Two approval surfaces exist: `app/src/modules/ai/components/AiToolApproval.tsx` and
    `app/src/features/pairing/PairApproval.tsx`.

### L1s `ingest-status` (Rust) — new

- **Seam:** the ingest checkpoint row, `ArtifactMeta` (`traits.rs:40-57`) and a new owed-ledger
  table in `hylla-storage-sqlite`.
- **Change:**
  - The checkpoint carries the declared mode, the status, batch receipts and the plan digest.
  - A storage op for **every** status move: begin (`writing_structure`), last batch (`enriching`
    or `complete`), stop (`stopped`), suspend (`suspended`), finalize (`complete`). L1q's oracle
    reaches each status through these ops, never by writing the status column.
  - The owed-ledger table, keyed on the owed key (§2.7, §2.14 (a)), with abandon clearing it by
    `version_start = C`.
  - Each new row (ledger, receipt) gets its own uuid (DL-321), through the workspace's existing
    `uuid =1.26.1` pin (`Cargo.toml:56`), added to `hylla-storage-sqlite` as a workspace dependency.
    Orchestrator-ruled: not a new dependency under DL-382 (§5.2).
  - `ArtifactMeta` gains declared mode, status, owed and failed counts and `structural_head`
    (§2.15).
  - The last-batch op moves `structural_head` to C in its own transaction; abandon moves it back.
  - Finalize refuses while the ledger holds any row stamped C, and is the completion flip.
  - The migration for existing artifacts (§2.15). A migrated artifact's `structural_head` is its
    published head (`latest_version`), where it has one, or C for a stranded `Applied` checkpoint.
  - The failure-index storage read, `list_owed` (§2.15). No surface uses the status yet: that is
    L1q.
- **Crates:** `hylla-storage`, `hylla-storage-sqlite`, `hylla-ingest` (declared mode passed in).
- **Oracle (red first),** real SQLite adapter:
  - `finalize_refuses_while_any_ledger_row_is_owed`: one case per facet; refused while the row is
    present, accepted once it is removed.
  - `get_artifact_reports_mode_status_and_owed_counts`: rows read back match a seeded ledger.
  - `abandon_restores_the_dump_exactly_including_the_ledger`: extends
    `abandon_unwedges_stranded_applied_checkpoint_exactly`.
  - `existing_artifacts_migrate_as_complete_and_a_stranded_checkpoint_as_stopped`.
  - `owed_key_includes_the_candidate_stamp` (case in red mutation 4).
  - `every_status_is_reachable_through_a_storage_op`: walks the status enum exhaustively; each
    status is reached by its op and read back by `get_artifact`.
  - `structural_head_moves_with_the_last_batch_and_never_before`: read after every batch; it holds
    the previous value until the last batch commits, then C; abandon returns it.
  - `list_owed_returns_every_failed_item_with_its_error`: drains past one page; the reported
    `limit` is present when truncated.
- **Red mutations:**
  1. Finalize counts only `content_vector` rows (the facet cases fire).
  2. Abandon skips the ledger (the dump test fires).
  3. Migrate a stranded checkpoint as complete.
  4. Drop `version_start` from the owed key. `owed_key_includes_the_candidate_stamp` fires. Its
     case: a node whose bytes did not change is re-opened at C because a dependency changed
     (DL-348 item 3), so one `node_id` has the **same** content fingerprint at two
     `version_start`s. A result written for the older row must leave C's ledger row in place.
  5. Move `structural_head` at the first batch. The structural-head test fires.
- **Depends on:** nothing. **Runs beside:** L2.

### L1q `serve-and-label` (Rust) — rewritten for DL-490

- **Seam:** `serve_with_gaps` in `hylla-storage`, and its call at every gated entry of §2.15.
- **Change:**
  - The one shared helper: the serve snapshot, the gap label with its failure-index pointer, and
    the typed `NotQueryable` (no `structural_head` only). Each surface maps the label into its own
    response shape and the refusal into its own error type. **No surface builds a label of its
    own.**
  - The failure-index read on MCP, fe-api and the CLI, over L1s's `list_owed`, ungated.
  - **Every gated surface reads at `structural_head`**, never at the rows' `max_snapshot` and never
    with an unpinned open-windows read (§1 item 16). **MCP's `@LATEST` resolves to
    `structural_head`** (`authority_gate.rs:279-294`).
  - Classify every `hylla_gdd_*`, `hylla_shadow_*` and `hylla_graph_edit_*` tool, with a reason.
  - No setting and no opt-in: DL-490 removed it, so L1q no longer consumes S-SC.
- **Crates:** `hylla-storage`, `hylla-mcp`, `hylla-fe-api`, `hylla-cli`, `app/src-tauri` (test
  only).
- **Oracle (red first),** real SQLite adapter. Each status is reached through L1s's own storage op
  on a real artifact, never by writing the status column. Every table ranges over the status enum
  by an exhaustive match.
  - **The serve axis (DL-490 items 1-2).**
    - First-ever ingest, structure not yet written (`writing_structure`, or `stopped` before the
      last batch): **refused**, naming the status and "finish the ingest".
    - First-ever ingest, structure written, every other status (`enriching`, `stopped`,
      `suspended`): **served at C, labelled.**
    - `complete`: served, **no label**. The positive control, in the same table.
  - **The re-ingest axis (DL-487 with DL-490 item 1).** An artifact structurally complete at N,
    re-ingested at C:
    - `while_a_reingest_writes_structure_no_row_stamped_c_is_returned`: hold the last batch. For
      every gated surface (MCP tools from the classified set, fe-api read paths, Tauri, CLI) and
      MCP `@LATEST`: no returned row is stamped C, the closed node still answers, and the answers
      equal a read pinned at `At(N)`; the label says a newer ingest is writing its structure.
    - `the_new_version_answers_the_moment_its_structure_is_written`: release the last batch, with
      every vector still owed; the same queries return C's rows, labelled. No wait for finalize.
  - **The label, per surface (DL-490 item 2):** `every_gated_surface_labels_every_gap`. One call per
    (gated MCP tool, fe-api read path, Tauri command, CLI command) on an artifact with owed and
    failed items in each facet of its declared mode. Each response carries the per-facet counts,
    the status and a failure-index pointer; **following the pointer returns exactly the owed and
    failed items**, read back from the ledger rows.
  - `a_failed_vector_never_blocks_graph_nav_or_keyword_search`: `hylla_graph_nav`,
    `hylla_search` keyword mode and fe-api `graph_view` answer on an artifact where every content
    vector failed; each is labelled.
  - **One helper, by type and by test.** `EnrichmentGaps` has private fields and no public
    constructor outside `hylla-storage`, so only the helper builds one. Red mutation 3 proves the
    reuse at runtime.
  - **MCP, ranging over the real tool list:** `every_mcp_tool_is_classified_gated_or_named`. Walk
    `combined_tool_router()` (`crates/hylla-mcp/src/lib.rs:1059`). Each tool must be in the gated
    set or the named ungated set. A new, unclassified tool fails the test.
  - `the_enrichment_tools_still_serve_at_the_candidate_pin`: ready, context and submit.
  - **fe-api:** extend the existing table `read_path_outcomes` (`api.rs:1884`) rather than writing
    a second one, with the serve axis and the label.
  - `a_refused_artifact_never_reaches_a_storage_drain`: the `DrainSpy` pattern of
    `a_refused_scope_never_reaches_a_storage_drain` (`api.rs:1983`).
  - `the_status_reports_still_serve_every_status`: `list_artifacts`, `graph_head` and
    `enrichment_coverage` under all five statuses.
  - `a_corpus_query_serves_the_rest_and_names_the_unqueryable_one`: three artifacts — complete,
    enriching with gaps, first-ever still writing structure. Results from the first two, the second
    labelled; the third named as not yet queryable, never silently dropped.
  - **Tauri:** `a_tauri_query_command_serves_labels_and_refuses`, through the app crate's own IPC
    test (HYLLA §9).
  - **CLI:** `hylla_search_and_skill_run_serve_label_and_refuse`, against the real binary.
- **Red mutations:**
  1. **A response hides the gap:** drop the label from one gated MCP tool's response
     (`hylla_node_full`), then separately from one fe-api read path. The per-surface label test
     fires for that surface only.
  2. **The helper refuses on missing enrichment** (refuses `enriching`). The serve axis fires;
     `complete` still serves, so the control shows the mutation is what fired.
  3. **The helper omits the failed count of one facet.** The per-surface label test must fire on
     **every** surface. A surface where it does not fire is not using the helper.
  4. The pointer names the wrong snapshot. Following it does not return the owed items; the label
     test fires.
  5. Remove the check from one gated MCP tool. Its label and serve-snapshot tests fire.
  6. Put the check inside `resolve_bounded_read`. The enrichment-tools test fires.
  7. Run the check after the read. The drain-spy test fires.
  8. Drop the unqueryable artifact from a corpus query silently. The corpus test fires.
  9. Remove `hylla_node_full` from the gated set without naming it. The classification test fires.
  10. **Read at `max_snapshot` instead of `structural_head`** (in `Serve`, then separately in MCP's
      `@LATEST`). The re-ingest test fires: a row stamped C is returned mid-structure.
  11. Move the serve snapshot only at finalize (the revision 8 design). The
      "answers the moment its structure is written" test fires.
- **Depends on:** L1s. **Runs beside:** L3. **L1 cannot merge before it:** without it, a candidate's
  rows would be served mid-structure.

### L1 `ingest-batched-write` (Rust)

- **Seam:** the pipeline from the built `ChangeSet` to finalize (`pipeline.rs:2340-2541`,
  `ingest_checkpoint.rs`), and where content and carried-summary vectors are sent.
- **Change:**
  - Structure in declared batches, straight to the database, after validating the whole
    `ChangeSet` (§2.14 (a)).
  - The ledger seeded with each batch; carried summaries as `text stored, vector owed` (B3).
  - Content and carried-summary vectors written as each request lands, through the
    checkpoint-scoped vector op (§2.14 (b), (e)).
  - On exhaustion, Fatal or Spend: stop, drain, write, record, fail loud (§2.14 (c)).
  - Rerun while the **structure is incomplete**: rebuild the `ChangeSet`, check the digest, skip
    batches with a receipt (§2.14 (d), first case). Rerun with the structure complete, and the
    finish action, are **L1f**.
  - Finalize through L1s's completion flip.
  - The every-other-write-refused proof for the §2.14 (e) table.
  - Measure and record the shipped structural batch size (§2.10).
  - **The write counter** (below), as a shared test helper that L1f, L4b and L9 reuse.
- **Crates:** `hylla-ingest`, `hylla-storage`, `hylla-storage-sqlite`, `hylla-llm` (result path).
- **The write counter** — how "not rewritten" is proven, since rows carry no uuid (header):
  - Test-installed SQLite `AFTER INSERT`, `AFTER UPDATE` and `AFTER DELETE` triggers on `nodes`,
    `edges`, `node_embeddings`, the ledger and the receipts. Each adds one row to a counter table:
    (table, op, `node_id`, `version_start`, facet where the table has one).
  - Installed after the adapter opens and its schema exists. `node_embeddings` is created lazily
    (`vector.rs:72`), so the helper waits for it.
  - The triggers are **persistent, not `TEMP`**, on a file-backed adapter
    (`SqliteStorage::open_local`, `crates/hylla-storage-sqlite/src/lib.rs:1218`). A `TEMP` trigger
    lives in one connection's temp schema, so it counts only writes made on that connection.
  - It is real SQLite on the real adapter, not a stand-in. A rolled-back write rolls back its
    counter rows too, so the counter sees only committed writes.
  - Why triggers and not a hook: `rusqlite =0.40.2` is built with `bundled` and `functions` only
    (`Cargo.toml:50`), so there is no commit or update hook without a feature change.
  - An `INSERT OR REPLACE` or an upsert fires the insert or update trigger, so a rewrite at the
    same key is counted.
- **Oracle (red first):**
  - `structure_is_written_in_declared_batches`: batch size B over N rows writes ⌈N/B⌉ receipts,
    each recording at most B rows, summing to N; the write counter sees N node and edge inserts.
  - `a_structural_batch_failure_keeps_earlier_batches_and_a_rerun_writes_only_the_rest`: the test
    adds a real SQLite trigger that raises on one row in batch k (a real database error from the
    real adapter, no stand-in). Batches before k are present with receipts. Drop the trigger and
    rerun: the write counter sees **zero** writes to rows of batches before k, and inserts only for
    batches k onward; the earlier receipts are unchanged.
  - Replace `embedding_pipeline.rs:628` with
    `an_embedding_failure_keeps_every_structural_batch_and_landed_vector`. The endpoint answers M
    inputs, then 503s until retries run out. Rows read back: every node, M embedding rows
    (`count(node_id)`), ledger rows for the rest with their error, status `stopped`, head unmoved.
  - `a_late_duplicate_result_writes_nothing` (§2.7): land a result, then deliver the same result
    again; the write counter sees zero writes for the second.
  - `in_flight_results_are_written_when_the_run_stops`: arrival 3 gets a 400; arrivals 1, 2, 4
    and 5 are held 1 s and then succeed. Their vectors are in the database after the stop.
  - `failed_items_are_recorded_with_their_error`: ledger rows show attempts, class and text.
  - `a_hung_provider_keeps_the_structure_and_owes_vectors` (inverts `:333`): the typed
    `LlmError::Timeout` is still raised; the `ArtifactNotFound` assert becomes "every gated query
    is served at C and labelled with the owed vectors" (which L1q makes true).
  - `a_provider_over_cap_refusal_fails_loud_owes_and_keeps_everything` (inverts `:556`): the
    endpoint answers "too long" for one input, chosen by arrival order (DL-190). Under the default
    policy the run fails loud naming the node, the declared size and the cap. Every other vector
    landed. Status `stopped`, no abandon ran; queries are served, labelled, and the failure index
    lists the node with the provider's error. The notification and the `auto_split` policy are
    L13's.
  - `a_carried_summary_is_owed_not_enriched_until_its_vector_lands`: re-ingest a changed artifact
    with one unchanged summarised node; hold its embed. The row reads `text stored, vector owed`,
    its ledger row is present, status is not complete. Release it: the row flips, then finalize runs.
  - `every_other_write_is_refused_while_an_ingest_is_in_flight`: one case per "Refused" row of the
    §2.14 (e) table; refused while in flight, accepted after finalize.
  - `a_closed_row_owes_nothing`, at the storage seam.
  - `assert_complete_means_every_open_node_has_its_declared_facets` (§2.15), after every test
    here that reaches complete, in each declared mode L1 can run (structural, embeddings).
- **Red mutations:**
  1. Write the structure in one transaction again. The batch-failure test fires (batches before k
     are gone), and so does the receipt count.
  2. Roll back earlier batches on a batch failure. The batch-failure test fires.
  3. Move `guard_embed` back before the structural write. The embedding-failure test fires.
  4. Cancel in-flight requests on a stop (the Go-era behaviour). The in-flight test fires.
  5. A structure-incomplete rerun ignores receipts and rewrites every batch. The write counter
     sees writes to batches before k; the batch-failure test fires.
  6. Drop the CAS: write a result whether or not its ledger row is present. The late-duplicate test
     fires (the counter sees a second write).
  7. Write a carried summary as `Enriched`. The carried-summary test fires.
  8. Leave a closed row's ledger rows in place. `a_closed_row_owes_nothing` fires.
  9. Discard the candidate on a provider over-cap refusal. The over-cap test fires (rows gone,
     status not `stopped`).
  10. Seeding skips a carried summary's `summary_vector` row. Finalize flips to complete with the
      ledger empty; the row-level helper fires.
- **Moved to L1f:** the rerun-with-complete-structure mutations (revision 6's L1 mutations 5 and
  6), with oracles that can fire.
- **Depends on:** L1s; merges after L1q, and **only together with L1f** (below).
  **Runs beside:** L2h or L3.

### L1f `ingest-finish` (Rust) — new, split out of L1

- **Seam:** the rerun with the structure complete, and the explicit "finish the ingest" action
  (§2.14 (d)).
- **Change:**
  - The finish action on CLI and MCP. It drives only the ledger's rows: no walk, no parse, no
    language server. The app's button stays L1qf.
  - A plain ingest call resumes only when its declaration digest and the declared branch's commit
    equal the checkpoint's and the tree is clean; otherwise `IngestInProgress`, naming finish and
    abandon.
  - Every finish passes the spend-cap check once L7 lands.
- **Crates:** `hylla-ingest`, `hylla-cli`, `hylla-mcp`.
- **How a language-server start is counted:** the server is spawned from a declared candidate
  command (`crates/hylla-ingest/src/lsp/detect.rs:447`), resolved by the OS on `PATH` (`:13`). The
  test declares a logging wrapper that execs the **real** server, so every start is counted and the
  server stays real (the true boundary, DL-435).
- **Oracle (red first):**
  - `a_rerun_after_a_stop_sends_only_failed_items_and_starts_no_language_server`: after L1's
    embedding-failure stop, the rerun's server log holds exactly total − M inputs; the wrapper log
    holds zero starts; the write counter sees zero node, edge and receipt writes, and only
    total − M vector inserts with their ledger deletes.
  - `the_finish_action_completes_with_the_source_checkout_removed`: stop an ingest with the
    structure complete, delete the source checkout, run finish. It completes, and the row-level
    helper (§2.15) passes. Content is stored once (DL-348 item 7), so nothing needs the source.
  - `a_rerun_with_a_changed_source_is_refused_naming_finish_and_abandon`.
  - `the_finish_action_exists_on_cli_and_mcp`: the same stopped artifact finished through each.
  - A kill test against the real `hylla ingest` binary: SIGKILL after K responses; finish sends
    only the rest (server log), and the write counter sees no rewrite.
- **Red mutations** (revision 6's L1 mutations 5 and 6, now able to fire):
  1. **The rerun ignores the ledger and re-sends everything.** The server log holds `total`
     inputs, not `total − M`; the rerun test fires. The write counter alone would **not** fire:
     the CAS makes a re-sent result a no-op. That is why the server log is the assert.
  2. **Finish with complete structure re-walks the source.** The removed-checkout test fires (the
     walk fails on the missing tree), and the wrapper log shows a start.
  3. Finish re-applies structural batches without checking receipts. The write counter sees node
     and edge writes; the rerun test fires.
  4. A plain call resumes on a changed commit. The changed-source test fires.
- **Depends on:** L1 (cut from L1's branch). **L1 and L1f merge together**, L1 first, nothing
  between: a `main` with L1 and no L1f could not finish a stopped ingest, and DL-486 counts a rerun
  that redoes completed work as broken.

### L1e `enrich-in-flight` (Rust)

- **Seam:** the enrichment write and read doors in `hylla-enrich` and the storage ops under them
  (`submit.rs:128-211`; `apply_enrichment_submit`, `apply.rs:326`), and where the drive starts.
- **Change:**
  - The submit op and the vector op take the pin and accept the two cases of §2.14 (e).
  - The ready feed and context fetch read at `At(C)` while the ingest is in flight.
  - The drive starts as soon as the structure is written, with C as `version_pin`
    (`node_dispatch.rs:122`), beside the content embeds.
  - **Full mode is turned on** for the ingest: today it is refused on the CLI
    (`crates/hylla-cli/src/cmd/ingest.rs:373`) and MCP (`crates/hylla-mcp/src/tools/ingest.rs:1670`).
    How the shipped enrich definition (`crates/hylla-workflow/definitions/workflows/enrich.json`)
    is started from an ingest is not traced; L1e derives it.
  - Until L4b lands, the submit still carries its vector in the same transaction, as today.
- **Crates:** `hylla-enrich`, `hylla-storage-sqlite`, `hylla-runtime`, `hylla-cli`, `hylla-mcp`.
- **Oracle (red first):**
  - `a_summary_lands_before_the_last_content_vector`: hold every content vector; a stub agent at
    the harness boundary submits a summary for a candidate node; the summary row is there.
  - `a_summary_on_a_row_not_stamped_with_the_candidate_is_refused`.
  - `a_full_mode_ingest_completes_only_when_every_summary_and_vector_lands`.
  - `the_drive_needs_no_new_pin_after_finalize`.
- **Red mutations:**
  1. Restore `reject_applied_checkpoint` on the in-flight submit.
  2. Drop rule 2 (any target).
  3. Start the drive after the last content vector (a wave). The first test fails; it carries a
     short declared timeout, so it fails loud ("no summary before the last content vector") and
     never hangs.
- **Depends on:** L1. **Runs before L5, not beside it** (same seam: `node_dispatch.rs`, `ready.rs`).

### L2 `drive-rolling` (Rust)

- **Seam:** the enrichment drive loop in `node_dispatch.rs`, and the harness spawn semaphore.
- **Change:**
  - Replace `join_all` with a `JoinSet` and `join_next`. Claim the moment a slot frees.
  - Fetch each node's context concurrently; start each node when its own context arrives (`:382`).
  - The spawn cap becomes `Option<declared>` in code, read from `settings.db`.
  - **The shipped value stays 4 (B1).** L2 rolls within it.
  - Claim size follows free slots, not a fixed wave size (`lib.rs:404`).
- **Crates:** `hylla-runtime`, `hylla-harness`, `hylla-config`.
- **Oracle (red first):**
  - `a_slow_agent_does_not_hold_the_next_ready_node`: real feed, real storage, a stub agent
    binary. One agent sleeps 5 s. Other ready nodes start, and a node unblocked by a sibling's
    submit starts, before the slow one ends.
  - `a_declared_spawn_cap_is_filled_as_slots_free`: cap 4, 16 ready nodes with mixed sleeps; live
    agents stay at 4 until fewer remain, and never pass 4.
  - The asserts at `workflow_run.rs:178` and `crates/hylla-cli/src/cmd/common.rs:1851` stay.
- **Red mutations:** 1. Restore `join_all(spawns).await`. 2. Claim only when the pool is empty.
- **Depends on:** nothing. **Runs beside:** L1s.

### L3 `endpoint-control` (Rust)

- **Seam:** `OpenAiCompat`'s send path in `hylla-llm`.
- **Change:**
  - A non-2xx error carries parsed headers (a typed `RateLimited` / `Overloaded` / `Spend` class).
  - The `EndpointController` of §2, shared by embed and chat, with the AIMD core reusable by L2h.
  - Read path for the §2.10 endpoint settings, **through S-SC's resolver**. L3 registers them with
    S-SC and builds no scope of its own.
- **Crates:** `hylla-llm`, `hylla-test-support`, `hylla-config` / `hylla-settings`.
- **Test endpoint:** extend `crates/hylla-test-support/src/fixture_server.rs` (DL-190: the one
  fixture).
  - One thread per connection. Today it serves one at a time and cannot test concurrency.
  - Records live in-flight, peak, arrival and finish times, and a request log.
  - Faults: 400; 429 with `Retry-After` (seconds or date); 429 with only `x-ratelimit-*`; 503 with
    and without `Retry-After`; `x-should-retry`; delay; hang; reset; **refuse all connections for
    a window (the Wi-Fi outage)**.
  - **Capacity mode:** 429 whenever more than K are in flight; K can change or be removed mid-run.
  - Faults chosen by arrival order or time window, **never by request content** (DL-190).
- **Oracle (red first),** `crates/hylla-llm/tests/adaptive_endpoint.rs`, real reqwest:
  1. `a_healthy_endpoint_ramps_in_flight_past_any_small_number`: 500 items at 50 ms, peak ≥ 64.
  2. `a_429_retry_after_is_honoured`: no retry before its time; in-flight drops after the signal.
  3. `rate_limit_headers_alone_back_off`.
  4. `a_503_is_an_overload_signal`.
  5. `capacity_converges_then_recovers`: K = 16, peak settles near 16, 429s bounded; K raised,
     peak climbs past 16; every item completes.
  6. `no_backoff_without_a_signal`: slow but healthy endpoint; in-flight never drops early.
  7. `a_declared_user_cap_is_never_exceeded`: cap 3, peak exactly 3 (the positive control).
  8. Exhaustion, as Q4 is ruled (DL-490 item 4):
     - 8a `exhausted_transient_retries_fail_loud`: always-500; exactly `max_attempts` requests; a
       typed error names the item and the budget; the item is owed.
     - 8b `exhausted_overload_wait_time_fails_loud`: always-429 with a short `Retry-After`; a short
       declared total wait (seconds, not 30 min). The item fails once the spent wait reaches the
       declared total, and not before; the typed error names the item and the wait time; the item
       is owed. The test carries its own short timeout, so a missing bound fails loud, never hangs.
     - 8c `the_overload_budget_is_time_not_count`: the same endpoint answers 429 many more times than
       `max_attempts` within the declared wait; the item keeps retrying and then succeeds.
  9. `a_hung_request_times_out_and_others_continue`.
  10. `a_spend_signal_is_not_overload`: 402 stops and owes, no cut, no retry.
  11. `a_400_is_never_retried`: exactly 1 request; a typed fatal error; the limit is unchanged.
  12. `one_overload_episode_cuts_once`: 100 in flight, all answer 429; the limit is 50, not 1.
  13. `the_limit_returns_to_unbounded_after_a_quiet_period`.
  14. `x_should_retry_false_is_never_retried`; 15. `x_should_retry_true_retries`.
  16. `the_breaker_opens_only_on_endpoint_statuses`.
  17. `client_timeouts_and_resets_never_open_the_breaker`.
  18. `a_connection_outage_exhausts_the_transient_budget_and_fails_loud`: refused connections for
      longer than the budget; every item is owed with a client-transient class; no cut.
- **Red mutations:**
  1. Drop the header parse. 2. Remove the cut. 3. Hard-code a limit of 4. 4. Cut on latency.
  5. Cut once per 429 (test 12 fires). 6. Retry a 400 (test 11). 7. Never return to unbounded
  (test 13). 8. Ignore `x-should-retry` (tests 14, 15). 9. Count client timeouts toward the breaker
  (test 17). 10. Cut on a refused connection (test 18). 11. Bound overload by a retry count
  (test 8c fires). 12. Ignore the declared wait time (test 8b fires on its own timeout).
- **Dependencies (Q5, RULED, §5.2):** `httpdate =1.0.3` and `fastrand =2.5.0` in `hylla-llm`.
  The orchestrator runs `cargo add` and moves the lock (HYLLA §2).
- **Depends on:** **S-SC**. **Runs beside:** L1q.

### L5 `frontier-once` (Rust)

- **Seam:** the ready feed (`ready.rs:77`) as the drive uses it.
- **Change:** build the readiness plan once per pin; keep a ready queue with dependency counts,
  decremented when a node becomes **summarised** (§2.13). The durable summary stays the source of
  truth. Judge an attempt by reading its own node only.
- **The pin:** the queue is built at C while the ingest is in flight. Finalize makes C the head, so
  the pin does not change and the queue needs no rebuild.
- **Crates:** `hylla-enrich`, `hylla-mcp`, `hylla-runtime`.
- **Oracle (red first):**
  - `claim_cost_does_not_grow_with_the_graph`: rows read per claim, from a row counter on the real
    adapter. Doubling N does not double rows per claim.
  - `rebuilt_queue_matches_the_full_snapshot`: after a restart (also one inside an in-flight
    ingest), the queue equals today's full `enrichment_ready_snapshot` result.
- **Red mutation:** rebuild the snapshot on every claim (today's behaviour).
- **Depends on:** L2 and L1e. **Runs after L1e, never beside it.**

### L4a `embed-concurrent` (Rust)

- **Seam:** `guard_embed` in `crates/hylla-llm/src/guard.rs`.
- **Change:**
  - Sub-batches write disjoint index ranges and go out concurrently through the controller.
  - On failure, finished vectors are returned with the owed indices, never dropped.
  - Content and carried-summary embeds run together. The coalescer of §2.8.
  - Each finished request is written at once through L1's vector op, so concurrency never holds a
    finished vector in memory.
- **Crates:** `hylla-llm`, `hylla-ingest`.
- **Oracle (red first):** `sub_batches_are_in_flight_together` (10 planned, peak ≥ 10);
  `a_slow_sub_batch_does_not_hold_the_others`; `a_ready_item_waits_no_longer_than_the_declared_batch_wait`;
  `a_failed_sub_batch_keeps_finished_vectors`.
- **Red mutations:** 1. Restore the serial loop. 2. Drop partial vectors on `?`. 3. The coalescer
  ignores `max_wait`.
- **Depends on:** L1, L3.

### L2h `harness-overload-control` (Rust)

- **Seam:** the harness spawn controller (§2.12): the overload-line parser and the OS ceiling reader.
- **Change:**
  - `ClaudeJsonParser` (`claude_json.rs:54`) emits a typed event for `system/api_retry`.
  - An OS ceiling reader in `hylla-harness` over the existing `libc`. The macOS call for available
    memory is verified against the pinned `libc` and Apple's docs first; no new dependency.
  - The spawn controller uses L3's AIMD core with these signals.
  - **Removes the shipped `spawn_concurrency = 4`** in the same change (B1).
- **Crates:** `hylla-harness`, `hylla-runtime`, `hylla-config`.
- **Oracle (red first),** with a stub agent binary that prints real-shaped `system/api_retry` lines:
  - `an_api_retry_overload_line_cuts_the_spawn_limit_once_per_episode`: 20 live agents, each
    prints `overloaded` / 529; the limit becomes 10, not 1.
  - `a_server_error_or_no_response_retry_line_never_cuts`.
  - `a_billing_error_line_stops_spawns_and_owes_nodes`.
  - `the_process_ceiling_holds_spawns`: the real binary under a lowered `RLIMIT_NPROC` (set in the
    child, as `crates/hylla-sessions/tests/hardening.rs` does for `RLIMIT_NOFILE`).
  - `the_reported_ceiling_is_read_from_the_os`: two limits give two reported ceilings.
  - `no_compiled_spawn_cap`: 64 ready nodes, no declared cap; peak = min(64, the OS ceiling).
  - The asserts at `workflow_run.rs:178` and `common.rs:1851` are inverted here.
- **Red mutations:** 1. Ignore `api_retry` lines. 2. Cut on every line. 3. Cut on `server_error`.
  4. Hard-code the ceiling. 5. Restore a compiled cap of 4.
- **Tier 3:** a captured real `api_retry` line becomes the parser fixture. Method not yet tried.
- **Depends on:** L2, L3.

### L4b `summary-embed-owed` (Rust) — required (Q2)

- **Seam:** `submit.rs:184`.
- **Change:** write the summary text at once, with its vector owed as a ledger row; owed summary
  vectors coalesce into batched requests, with retry; the vector write flips the node to summarised
  and deletes the ledger row. Both halves use L1e's pinned doors, so they work during the ingest
  and after it.
- **Crates:** `hylla-enrich`, `hylla-storage-sqlite`.
- **Oracle (red first):**
  - Invert `summary_embedding.rs:368` into `a_failed_summary_embed_never_regenerates_the_summary`:
    the chat count for that node stays 1 across a rerun.
  - `a_node_is_not_summarised_until_its_vector_lands`: its parent is not ready; the frontier does
    not re-offer it; the completeness count includes it.
  - `an_owed_summary_vector_survives_a_kill_during_the_ingest`: kill after the text lands; the
    rerun sends the vector once, the chat count stays 1, then finalize runs.
  - `a_summary_submitted_after_finalize_owes_its_vector_on_the_published_row`.
  - Re-run L1's `a_closed_row_owes_nothing` end to end, from a real post-finalize submit.
- **Red mutations:** 1. Reject the submit on embed failure (today). 2. Mark summarised when the text
  is written. 3. Re-offer an owed-vector node. 4. Drop the owed summary row. 5. Finalize ignores
  `summary_vector` rows.
- **Depends on:** L4a, L5, L1e.

### Later lanes

| Lane | Seam | Crates | Kind | Depends on |
| --- | --- | --- | --- | --- |
| L1qf `query-gate-app` | the app shows "finish the ingest" with owed counts and a finish button; reads the status from `list_artifacts` | `app/` | FE | L1q, L1, L1f |
| L6 `direct-route-drive` | wire the direct route into `routes.rs:560` through the controller; its route declaration carries the provider allow-list (below) | `hylla-runtime`, `hylla-llm` | Rust | L2, L3; owned by the DL-478 plan |
| L6s `summary-batch` | below (Q9, DL-493 item 2): the direct-route model loop sends several ready nodes per request | `hylla-llm`, `hylla-enrich`, `hylla-config` | Rust | L6, L4b |
| L7 `spend-cap` | below | `hylla-settings`, `hylla-runtime`, `hylla-workflow` | Rust | L3, L1, L1f, S-SC |
| L7f `spend-cap-prompt` | raise-the-cap request shown in S-SC's one shared approval prompt (DL-480 items 6-7); builds no prompt | `app/` | FE | L7, S-SC |
| L8 `control-settings-surface` | below; exposes the remaining §2.10 settings; builds no scope and no approval | `hylla-mcp`, `hylla-fe-api`, `hylla-settings` | Rust | L3, S-SC |
| L8f `control-settings-panel` | below | `app/` | FE | L8, S-SC |
| L9 `reingest-reuse-vectors` | prove first: an unchanged second ingest sends 0 embed inputs; if red, reuse by (fingerprint, model, dimension) | `hylla-ingest` | Rust | L1 |
| L10 `verdicts-concurrent` | below | `hylla-concept` | Rust | L3 |
| L11 `workflow-engine-control` | below | `hylla-workflow` | Rust | L3, **L2h** |
| L12 `extract-per-subtree` | below (Q3, DL-490 item 3) | `hylla-concept`, `hylla-storage-sqlite` | Rust | L1e |
| L13 `over-cap-policy` | below (Q7, DL-490 item 6) | `hylla-ingest`, `hylla-settings`, `hylla-mcp`, `app/` | Rust (+ app) | L1, S-SC |
| L14 `scheduled-retry` | below (Q4, DL-490 item 4) | derived by the lane | Rust | L1f, L3, S-SC |

**L1qf oracle:** Playwright against the real backend, plus the real app, seen (Rule Zero): an
artifact with gaps shows its results, the gap label in plain words, a link to the failure index and
the finish button; a first-ever artifact still writing structure shows the refusal. The screenshot
is read. Red mutation: render the results without the gap label.

#### L6 `direct-route-drive` — the route declaration's provider allow-list (DL-493 item 3)

- **Change (added to L6):** the direct route's declaration carries an OpenRouter provider
  allow-list, registered with S-SC. The shipped definition lists only US-based providers hosting
  the model on US servers (e.g. Together AI). Every request sends it as provider routing with
  fallbacks off. Users may declare any provider.
- **Oracle (red first):**
  - `every_shipped_openrouter_route_sends_only_us_hosted_providers`: ranges over every shipped
    route definition; the scripted endpoint records each request body; every provider named is in
    the US-hosted list, and fallbacks are off.
  - `a_user_declared_allow_list_is_sent_as_declared`.
  - `a_response_from_an_unlisted_provider_fails_loud`: the scripted endpoint answers with a provider
    outside the list; the run stops with a typed error naming it.
- **Red mutations:** 1. Drop the allow-list from the request. 2. Leave fallbacks on. 3. Add one
  non-US host to the shipped list. 4. Ignore the user's declaration.

#### L6s `summary-batch` (Q9, RULED by DL-493 item 2)

- **Seam:** the direct-route model loop (L6) and the batch planner (`batch.rs`, `batch_budget.rs`).
- **Change:** ready nodes coalesce into one summary request up to the declared budget (§2.8, §2.9).
  Each node is its own fenced section with its node id; the response is one structured result per
  node id. Each valid result is submitted at once (DL-486 item 2); a missing, malformed or failed
  result owes only its node, which is retried (§2.5). A whole-request failure owes every node in it.
- **Quality comparison (before the shipped budget is fixed):** a bench step runs batched and
  one-node requests on the same fixtures (`fixtures/keys/` and the per-language fixture repos) and
  records both result sets under `docs/evidence/benchmarks/summary-batch/<date>/`. A quality drop
  goes to the developer; one-node stays a declarable budget of 1.
- **Oracle (red first), against the scripted endpoint and real storage:**
  - `n_ready_nodes_go_out_in_fewer_than_n_requests`: N = 12 ready nodes, budget 4; the server log
    shows fewer than 12 requests (3), and 12 summaries land.
  - `a_batched_summary_references_only_its_own_node`: each node's content carries a unique marker;
    the scripted endpoint echoes, per node id, the markers found in that node's own fenced section;
    every written summary carries only its own node's marker. A real-model tier repeats the check on
    the fixtures.
  - `one_bad_item_in_a_batch_fails_only_that_item`: a batch of 4; the endpoint returns one result
    malformed. Three summaries are written at once; the fourth node is owed, retried, and lands; the
    chat count for the three stays 1.
  - `a_failed_batch_request_owes_every_node_and_loses_nothing`.
- **Red mutations:** 1. Budget forced to 1 node per request (the count oracle fires). 2. Map results
  by position instead of node id (the own-content oracle fires on a shuffled response). 3. Put two
  nodes' content in one fenced section. 4. Fail the whole batch on one bad item (the bad-item oracle
  fires). 5. Re-send the good nodes on the retry.
- **Depends on:** L6, L4b.

#### L12 `extract-per-subtree` (Q3, RULED)

- **Change:** a container is extract-ready once its own subtree is summarised (SPEC INV-125
  narrowed, §5.1 item 13). Refine (phase 2) still runs once at the end. The concept door during an
  in-flight ingest follows §2.14 (e).
- **Keep comparing (DL-490 item 3):** a bench step runs both modes on the same artifact — per
  subtree, and wait-for-everything — and records the concept groups and verdicts of each under
  `docs/evidence/benchmarks/`. A drop in quality is reported to the developer; the wait-for-everything
  mode stays a declared option, so it can return without a rebuild.
- **Oracle (red first):** `a_subtree_extracts_before_its_sibling_is_summarised`: hold one sibling's
  summary; the other subtree's extraction runs. `the_comparison_records_both_modes`.
- **Red mutations:** 1. Restore the artifact-wide gate. 2. Remove the wait-for-everything mode.
- **Not this lane's:** the corpus-wide concept index and the GDD temporary concept rows (DL-490
  item 3) go on the prerelease card; the orchestrator confirms they are written there.

#### L13 `over-cap-policy` (Q7, RULED)

- **Change:** the over-cap policy setting (§2.10), registered with S-SC, default `fail_loud`. The
  default's error carries the reasoning of §2.14 (f), and the user is notified through the app's
  notification surface (the lane derives which exists). `auto_split` is chosen only with a
  confirmed warning: in the app directly, over MCP through S-SC's shared prompt. It re-splits only
  the refused unit at the user's declared size (§2.14 (f)).
- **Oracle (red first):** `the_default_fails_loud_with_reasoning_and_notifies`;
  `auto_split_is_refused_without_the_confirmed_warning`;
  `auto_split_resplits_only_the_refused_unit_and_keeps_every_other_node`, read back by the write
  counter and the row-level helper (§2.15); the app panel seen (Rule Zero).
- **Red mutations:** 1. Default to `auto_split`. 2. Accept `auto_split` with no confirmation.
  3. Pick a split size Hylla chose. 4. Drop the notification.

#### L14 `scheduled-retry` (Q4, RULED)

- **Change:** a declared time at which a stopped ingest's finish action runs (§2.5). First derive
  whether the workflow engine's suspend/resume with a declared timeout (DL-311 item 2) can carry
  it; prefer that over a new scheduler (HYLLA §3).
- **Oracle (red first):** `a_declared_retry_time_finishes_a_stopped_ingest_from_the_ledger`: the
  server log shows only owed items; `no_retry_runs_without_a_declaration`; a restart between the
  stop and the time still fires once.
- **Red mutations:** 1. Retry with no declaration. 2. Re-send completed items. 3. Fire twice after
  a restart.

#### L7 `spend-cap`

- **Change:** a declared cap per ingest (DL-480 item 7). Spend comes from each response's reported
  cost (OpenRouter returns `usage.cost`,
  [usage accounting](https://openrouter.ai/docs/use-cases/usage-accounting)). Hitting the cap sets
  the status to `suspended` (DL-311 item 2), keeping everything; raising it resumes from the ledger.
- **No cap declared → refused before it starts (DL-485 item 3):** before the walk and before any
  write; a typed error names the missing cap and where to declare it. Zero mutation, zero calls, no
  checkpoint. Every ingest surface and every test ingest; existing tests gain a declared cap.
- **Raising a hit cap needs the developer's approval** (DL-485 item 3): over MCP, through S-SC's
  one shared approval prompt (L7f shows it); in the app the user is the one acting. The cap is a
  setting registered with S-SC; L7 builds no scope and no approval.
- A route whose responses report no cost cannot enforce a cap. It fails loud before the first call,
  unless the lane brings a ruled source for prices.
- **Oracle (red first):**
  - `hitting_the_spend_cap_suspends_then_resumes_without_rework`: fixed cost per call; cap = K
    calls. In-flight calls finish and are written; the report states the overshoot. After the raise,
    the server log shows requests only for owed items.
  - `an_unenforceable_cap_fails_loud_before_any_call`.
  - `an_ingest_with_no_cap_is_refused_before_it_starts`: corpus rows, checkpoint, ledger and audit
    `model_calls` unchanged; zero requests.
  - `a_raised_cap_finishes_without_rework`: one request per completed item across the whole run.
  - `a_suspended_artifact_is_served_and_its_label_names_the_cap`: DL-490 item 2; the label and
    the failure index name the cap.
  - `a_reingest_keeps_history` (DL-485 item 5): a query at the first snapshot returns the old row;
    only the changed node and its dependants get new summary requests.
- **Red mutations:** 1. Ignore the cap. 2. On the cap, fail and discard. 3. Read a missing cost as
  zero. 4. Treat a missing cap as unlimited. 5. Delete a closed window's row on re-ingest.

#### L8 `control-settings-surface` and L8f `control-settings-panel`

**Revision 7 removes L8's duplicate.** Scopes, the self-revert, pending MCP changes, approval,
denial details and the shared prompt component are all S-SC's (§5.2). L8 and L8f only expose the
§2.10 settings that no other lane already registered. The over-cap policy is L13's and the retry
time L14's, through S-SC.

- **L8:** the remaining §2.10 settings over MCP and fe-api, each registered with S-SC. Reads go
  through S-SC's resolver; MCP writes go through S-SC's approval.
- **L8f:** the same settings in the app. MCP approvals show in S-SC's one shared prompt.
- **L8 oracle (red first),** ranging over the settings registry, not a hand list:
  - `every_section_2_10_setting_is_registered_with_the_shared_scopes`: each §2.10 row resolves
    under global, per-project and temporary scopes through S-SC.
  - `every_section_2_10_mcp_setter_goes_through_the_shared_approval`: each setter, called over
    MCP, leaves the value unchanged until the user approves.
- **L8 red mutations:** 1. One setting read straight from `settings.db`, bypassing the resolver
  (the registry test fires). 2. One MCP setter writes directly, skipping S-SC's approval (the
  approval test fires).
- **L8f oracle:** Playwright against the real backend plus the real app, seen. Red mutation: render
  the panel's own approve/deny buttons instead of S-SC's shared component.

#### L10 `verdicts-concurrent`

- **Change:** judge pairs concurrently through the controller; keep judged pairs; owe failures.
- **Oracle (red first):** `judged_pairs_survive_a_failed_verdict_and_run_together`: 12 pairs;
  arrival 4 gets a 400. Peak in-flight ≥ 12; 11 verdicts kept; the failed pair named as owed.
- **Red mutations:** 1. Restore the serial `for` loop. 2. Restore the `?` abort.

#### L11 `workflow-engine-control`

- **Change:** the step cap becomes optional, absent by default (inverts `workflow_run.rs:179` and
  `common.rs:1852`). What a step failure does to running siblings is **declared in the workflow
  definition** (cancel or let finish), never compiled (HYLLA §1, DL-311 item 3); the shipped ingest
  definition declares "let them finish", matching §2.14 (c). An overload error defers to the
  controller instead of the engine's signal-less backoff (`engine.rs:125-167`).
- **Oracle (red first):** `a_declared_finish_policy_lets_in_flight_siblings_finish_and_cache`; the
  positive control with policy `cancel`; `no_declared_step_cap_runs_every_ready_step` (32 steps,
  peak 32).
- **Red mutations:** 1. Always cancel (`engine.rs:1577`). 2. Restore a compiled step cap of 8.

**Schedule:**

- A = L1s + L2. **S-SC** (its card's lane) takes the first Rust slot that frees, or runs before A
  if a slot is free; it is one Rust slot, never a third (DL-431).
- B = L1q + L3. **B starts only after S-SC has merged** (L3 consumes it; L1q no longer does).
- C = L1, then L1f in the same slot; L2h in the other.
- D = L1e, then L5 (same seam). The second Rust slot takes L4a.
- E = L4b.
- Then L6-L14, two Rust lanes at a time, FE lanes beside them. L1qf after L1 and L1f. L7f and L8f
  after S-SC. L11 only after L2h. L13 after L1; L14 after L1f and L3. L6s after L6 and L4b.
- **Merge checks:** after every merge, `main` has the shipped spawn cap or L2h, and the shipped
  step cap or L11 (B1). L1 never merges before L1q. L1 and L1f merge together, L1 first. No lane
  merges a scope or approval mechanism of its own (S-SC is the only one).

---

## 4. Tests and the real-model speed run

### 4.1 The suite

- **Tier 1, fast:** every oracle in §3, against the scripted endpoint and real storage. Runs in the
  gate on every non-docs change.
- **Tier 2, real binary:** the L1f kill test, the L1q CLI test, the L2 drive test, the L2h
  process-ceiling test and the L4b kill test, against the real `hylla` binary. The L1q Tauri test
  runs in the app crate's own suite.
- **Tier 3, real endpoint:** the existing `#[ignore]` live tests
  (`crates/hylla-llm/tests/openrouter_live.rs`, `crates/hylla-concept/tests/analogy_llm.rs`,
  `analogy_queue_live.rs`, `crates/hylla-bench/tests/golden_fusion.rs`) plus the speed run.
  - **No gate runs these today.** That breaks DL-435.
  - Add an xtask step that runs them when the key is present and reports **SKIP** when it is not,
    never PASS.

### 4.2 The real-model speed run

- **Where:** a bin in `hylla-bench`, run by the xtask step above.
- **Artifact:** Hylla itself at a pinned SHA. `fixtures/foundation/` (16 files) is too small to show
  ramp-up. Per DL-484 item 4, the per-language fixture repos prove versioning first.
- **Models:** OpenRouter `openai/text-embedding-3-small` (HYLLA §8), plus chat model
  `openai/gpt-oss-120b` via OpenRouter on a US host (DL-493 item 1, the shipped US-only allow-list).
- **Spend cap:** $5 per run (DL-493 item 1), declared through L7's cap.
- **Runs:** at least twice (DL-478 item 5). Lane 0's baseline uses the same SHA.
- **Recorded:** items, wall time per phase, structural batches and their time, items/s for
  embeddings and for summaries, peak in-flight, the limit over time, 429 count, retries, owed,
  spend, and the time from structure written to complete.
- **Output:** raw JSON under `docs/evidence/benchmarks/ingest-speed/<date>/`, with rows read back.
- **Proving backoff on a real endpoint:** run once against a rate-limited free OpenRouter model to
  force 429s. Confirm the limit is cut and the run finishes. Then remove the header parse and watch
  it fail. (Method not yet tried.)
- **Proving no lost work on a real endpoint:** cut the network mid-run (the Wi-Fi case DL-486
  names). The run stops loudly; rows read back hold every landed vector; the finish action sends
  only the rest. (Method not yet tried.)
- **Acceptance is observables, not a number** (DL-111):
  - Peak in-flight goes well past 4 on a healthy endpoint.
  - The 429 ratio stays bounded.
  - Zero lost work in the kill run and the network-cut run.
  - The first summary lands before the last content vector, read from row timestamps.
  - No query reads a version before its structure is written; from then on every query answers,
    labelled until the status reads complete.
  - Wall time is reported against Lane 0.

---

## 5. Conflicts and rulings

### 5.1 Conflicts with written text (orchestrator resolves and records)

1. **DL-161 vs a failed embed.** **Resolved:** `latest_version` moves only at completion (§2.15).
   Serving moves earlier; see item 12.
2. **HYLLA §1 crash recovery says "ingest journal wipe+redo".** DL-481 item 4 and DL-486 item 2
   make every phase keep what succeeded. §1 needs an edit citing DL-486.
3. **HYLLA §1 says summaries never use `ChatModel` (DL-193)**, and DL-351 item 3 says the same.
   DL-478 amends both for ingest work. §1 needs an edit citing DL-478.
4. **HYLLA §1 has no "structure is go/no-go; enrichment gaps never block queries and are always
   labelled" clause.** DL-490 items 1-2 rule it (amending DL-486 item 3). §1 needs an edit citing
   DL-490.
5. **Tests that lock forbidden behaviour** are inverted, not deleted:
   - `crates/hylla-ingest/tests/embedding_pipeline.rs:628`, `:333`, `:556` (L1);
   - `crates/hylla-enrich/tests/summary_embedding.rs:368` (L4b);
   - `workflow_run.rs:178`, `common.rs:1851` (L2h); `workflow_run.rs:179`, `common.rs:1852` (L11).
   - **Kept:** `embedding_pipeline.rs:270` and `:414` (local preflight refusals stay before any
     write); `engine.rs:2791` (the declared-cap positive control).
   - **Extended, not inverted:** tests expecting `ArtifactMutationBlockedByIngest` while `Applied`
     (for example `ingest_checkpoint.rs:3692`, `:3928`); L1 adds the rest of the §2.14 (e) table.
6. **DL-190: the fixture never branches on content.** Kept.
7. **DL-320 item 2 and a provider over-cap after the structure is written.** The pre-write split
   already cuts at the declared size, so a later split at that size is unreachable. **Resolved:**
   fail loud, owe, keep everything (§2.14 (f)). What follows is the user's setting (Q7, DL-490
   item 6); `auto_split` is a user opt-in that DL-490 item 6 rules, so DL-320 item 1's "never
   clamps" holds for every default path.
8. **The applied-checkpoint lock vs DL-481 item 3.** **Resolved by B2:** checkpoint-scoped ops let
   only the candidate's own writes through (§2.14 (e)).
9. **Unpinned reads vs DL-161 and DL-490 item 1** (§1 item 16). **Resolved by the serve check**
   (§2.15), not by hiding rows. Revision 5's L1a is withdrawn.
10. **Carried summaries vs DL-161 and DL-320 item 3** (§1 item 17). **Resolved by B3** (§2.16).
11. **The Go-era structural write was one mutation; DL-486 item 1 rules batches.** The ruling wins
    (§0). Recorded so nobody "restores" the Go behaviour from the reference.
12. **DL-161 ("an ingest with eligible content never publishes vector-less") vs DL-490 item 1
    (queryable once the structure is written).** DL-490 names DL-486 item 3, not DL-161. **Not the
    orchestrator's to rule** (it touches a ruled requirement's scope, DL-348 item 11). This plan's
    reading, for the orchestrator to put to the developer: serving is not publishing.
    `structural_head` (served, labelled) moves at the structure; `latest_version` and the
    snapshot-version mapping (the published release) move only at finalize. If he reads
    "queryable" as "published", DL-161 needs his amendment, and only §2.15's finalize line changes.
13. **SPEC INV-125 ("every summary done" before extraction) vs DL-490 item 3 (per subtree).** The
    ruling wins; INV-125 needs an edit citing DL-490 item 3 (L12).

### 5.2 Orchestrator rulings (recorded, not the developer's)

- **Q1, RULED: no fixed harness cap** (DL-481 item 1). Adaptive control fed by `system/api_retry`
  and an OS ceiling (§2.12). Lane L2h. Timing set by B1.
- **Q2, RULED: text at once, "summarised" only with its vector** (§2.13). L4b is required.
- **B1, RULED: the shipped spawn cap stays until L2h merges.** L11 follows L2h.
- **B2, RULED, re-checked: enrichment does not wait for the last content vector or for finalize**
  (DL-481 item 3). Write doors in §2.14 (e), lane L1e. The read half (old L1a) is withdrawn; the
  serve check replaces it (§2.16).
- **B3, RULED, re-checked: carried summaries owe their vectors, and finalize waits for the whole
  ledger** (DL-161, DL-320 item 3). Lane L1.
- **No degraded state.** An item is done or owed. The Go era let `degraded` tasks pass activation;
  DL-486 item 3 ("every single embedding and summary") does not. This closes the study's third fork.
- **Superseded by DL-490:** "a first-ever partial ingest is not queryable" (the study's second
  fork). It is now refused only until its structure is written, and served labelled after.
- **Write rows at the candidate in batches; serving moves at the structure, `latest_version` at
  completion** (DL-490 item 1; §5.1 item 12). Abandon stays exact because it is keyed on the stamp
  (§2.14 (a)).
- **One exhausted item stops the run** (DL-486 item 2). In-flight calls are drained and written
  first (§2.14 (c)).
- **Every answer that touches a gap is labelled, through one helper** (DL-490 item 2; §2.15). The
  opt-in is gone.
- **A rerun with complete structure reads no source;** the cheap-resume key is withdrawn
  (§2.14 (d)).
- **Start unbounded, not with a probe request.** Cost: Anthropic's **acceleration limits** ("You
  might also encounter 429 errors because of acceleration limits on the API if your organization
  has a sharp increase in usage",
  [Anthropic rate limits](https://platform.claude.com/docs/en/api/rate-limits)). Each early 429 is
  an endpoint signal, absorbed by the cut and the `retry-after` gate. A probe would wait with no
  endpoint signal, which DL-481 item 2 forbids.
- **A client timeout is a transient retry with no cut,** and never counts toward the breaker.
- **The OS memory ceiling ramps by slow start only until the first measurement** (§2.12).
- **Language-server pipelining** is a separate bage card (DL-307), not a DL-481 lane.
- **DL-483 is ONE lane, S-SC** (revision 7): the global, per-project and temporary scopes with the
  self-revert, and the one shared approval prompt. Owned by board card "Build DL-483: every setting
  gets global / per-project / temporary scopes…" (`3836e5c2`). It lands before slot B. L3, L7,
  L8, L13 and L14 consume it and build no scope or approval of their own; L8's duplicate is removed.
- **The owed key is the natural key** (revision 7): (artifact, branch, `node_id`, the target row's
  `version_start` (C during an ingest), facet, content fingerprint). Node rows carry no uuid (`schema.rs:144-166`),
  and this plan does not wait for DL-217 or DL-321. "Not rewritten" is proven by L1's write counter.
- **The finish action is its own lane, L1f,** merged together with L1 (revision 7).
- **`uuid` in `hylla-storage-sqlite` is not a new dependency** (revision 8): adding the workspace's
  existing `uuid =1.26.1` pin (`Cargo.toml:56`), already in `Cargo.lock`, to that crate does not
  need approval under DL-382. L1s uses it for the ledger and receipt row uuids.
- **Q5, judged under DL-490 item 5 (revision 9): YES to `httpdate =1.0.3`; YES to `fastrand`, at
  `=2.5.0`, not `=2.4.1`.** Checked 2026-10-04:

  | | `httpdate` | `fastrand` |
  | --- | --- | --- |
  | Latest stable | **1.0.3**, 2023-08-13 — over 72 h | **2.5.0**, 2026-07-19 — over 72 h. 2.4.1 (2026-04-07) is the version in `Cargo.lock`, not the latest |
  | Yanked | no version yanked | 2.5.0 and 2.4.1 not yanked; **2.4.0 is yanked** (2.4.1 fixed a build failure with the `js` feature) |
  | RustSec | no `crates/httpdate` directory in advisory-db (HEAD `ef6173cb`, 2026-10-03); positive control: `crates/hyper` lists advisories | no `crates/fastrand` directory, same HEAD |
  | Activity | **low**: last release 2023-08, last push 2024-12 (OSS-Fuzz fuzzers); not archived, 1 open issue | **active**: smol-rs org; commits 2026-04 to 2026-07; not archived |
  | Licence | MIT OR Apache-2.0 | Apache-2.0 OR MIT |
  | Runtime deps | none (dev: criterion) | none on native targets; `getrandom ^0.4` only on `wasm32/64-unknown`, optional |
  | Already in `Cargo.lock` | 1.0.3, via `hyper 1.10.1` | 2.4.1, via `tempfile 3.27.0` (`^2.1.1`), `gix-fs 0.21.2` (`^2.1.0`), `gix-utils 0.3.3` (`^2.0.0`) |

  Sources: crates.io API (`/api/v1/crates/httpdate`, `/api/v1/crates/fastrand`, each version's
  `/dependencies`); `github.com/rustsec/advisory-db` `crates/`; `github.com/pyfisch/httpdate` and
  `github.com/smol-rs/fastrand` commits and `CHANGELOG.md`; httpdate `src/date.rs`.
  - **`httpdate` is the best fit despite low activity.** RFC 9110 §5.6.7 says a recipient MUST
    accept all three HTTP-date forms. `httpdate` parses IMF-fixdate, RFC 850 and asctime
    (`parse_imf_fixdate`, `parse_rfc850_date`, `parse_asctime`), is `#![forbid(unsafe_code)]`,
    fuzzed, has no runtime deps, and is what `hyper` already uses here. Alternatives checked:
    `time =0.3.53` (already a workspace dep) and `jiff 0.2.32` (transitive) parse RFC 2822 only,
    so the two obsolete forms would be hand-written. The format is fixed by the RFC, so a finished
    crate is expected; "active" is the one criterion it meets weakly.
  - **`fastrand` at `=2.5.0`** under HYLLA §2 ("latest STABLE older than 72h"). Its three
    dependants accept `^2`, so one version remains in the lock (DL-401 item 2); the orchestrator
    moves the lock with the `cargo add`. `rand` (0.9.4 and 0.10.2, transitive) is heavier and not
    needed for jitter.
  - **Differs from the revision 8 recommendation in one way:** the `fastrand` version (2.5.0, not
    2.4.1), and `httpdate`'s activity is low. Under DL-490 item 5 the orchestrator decides whether
    either counts as "different" and asks again.
  - Context7 was not consulted for this check; the crates.io and RustSec data are primary sources.

### 5.3 Questions only the developer can answer (DL-471 form)

**Q3, Q4, Q5 and Q7 are RULED by DL-490;** each keeps its question below for the record. **Q8 is
RULED by DL-487. Q6 and Q9 are RULED by DL-493;** each keeps its question below for the record.

#### Q3 — Should concept extraction start before the whole artifact is summarised? — RULED (DL-490 item 3)

**RULED: A, per subtree, and keep comparing.** If quality drops, the wait-for-everything mode or a
new design returns. The prerelease checklist carries a corpus-wide concept index; under GDD, concept
mappings to nodes being edited are temporary rows (kept if the node ends byte-unchanged, re-checked
after enrichment if it changed). Built by L12; the index and GDD rows go on the prerelease card.

- **What is asked:** SPEC INV-125 holds all concept extraction until **every** summary in the
  artifact is done.
- **Why it matters:** DL-481 item 3 says nothing waits for the slowest sibling. Under INV-125,
  concept work cannot overlap with summaries.
- **Also:** this plan reads DL-486's "complete" as every embedding and summary, **not** concepts.
  So queries open before concept work ends. Say if concepts should count too.
- **Options:**
  - **A. Per subtree.** A container is ready once its own subtree is summarised. Faster. Concepts
    from one part may later need refining when the rest arrives.
  - **B. Keep INV-125.** Simpler and proven. Concepts start only at the end.
- **Recommendation:** A, with refine (phase 2) still running once at the end.

#### Q4 — When does waiting on an overloaded endpoint become a failure? — RULED (DL-490 item 4)

**RULED: B, a declared total wait time** (shipped 30 min, §2.10), with a count for transient
errors. Users may also declare an automatic retry at a set time (§2.5, L14). Built by L3 (tests
8b, 8c) and L14.

- **What is asked:** DL-481 says the run fails loud "when declared retries run out". A busy provider
  can return 429 for many minutes. Is the overload limit a **count** of retries or a **time**?
- **Why it matters:** a count can run out in a long busy spell while the provider is fine. OpenAI's
  guide says to "Limit both the number of attempts and the total time spent retrying"
  ([OpenAI rate limits](https://developers.openai.com/api/docs/guides/rate-limits)).
- **Options:**
  - **A. A count** (for example 6 tries). Simple. May stop a run during a long busy spell.
  - **B. A total wait time** (for example 30 minutes). Survives busy spells. A run may sit waiting
    that long before it stops.
  - **C. Both, declared; whichever comes first.**
- **Recommendation:** B for overload, a count for transient errors. Either way, a stop keeps
  everything and the finish action sends only what is owed.
- **Blocked:** L3 test 8b (now unblocked).

#### Q5 — Approve two small direct dependencies? (DL-382) — RULED (DL-490 item 5)

**RULED: A, if confirmed best, stable and active; the orchestrator judges.** The check is in §5.2:
yes to both, `fastrand` at `=2.5.0`.

- **What is asked:** add `httpdate =1.0.3` (reads the date form of `Retry-After`) and
  `fastrand =2.4.1` (random jitter) to `hylla-llm`.
- **Why it matters:** both are already in `Cargo.lock` as transitive dependencies. A new direct
  dependency needs your approval.
- **Options:** **A.** Approve both. **B.** Approve neither: jitter from the standard library's
  hasher, and a hand-written HTTP-date parser (reinventing a standard one). **C.** `httpdate` only.
- **Recommendation:** A.

#### Q6 — Which chat model and spend cap for the speed run? — RULED (DL-493 item 1)

**RULED: A, the recommendation, for now.** `openai/gpt-oss-120b` through OpenRouter on a US host,
$5 spend cap per run (Lane 0, §4.2).

- **What is asked:** the speed run (Lane 0 and §4.2) needs a chat model and a spend cap. DL-480
  item 4 says Hylla picks no model.
- **Why it matters:** the run spends real money on your OpenRouter key, at least twice per build.
- **Options:** **A.** You name the model and a cap per run. **B.** Use the model in your settings;
  the orchestrator never reads your real data dir, so you would tell us which.
- **Recommendation:** A, with an open model stronger than the flash class (DL-478 item 4).

#### Q7 — The provider refuses a unit the declared split size cannot shrink. The artifact can then never be complete. What then? — RULED (DL-490 item 6)

**RULED: the user's setting.** Default: fail loud with a clear error and reasoning, and notify the
user so they can fix the provider setting. Automatic splitting is an opt-in the user confirms after
a warning that it is likely not best practice for their results. None of the options below was
adopted as written; `auto_split` is closest to B. Queries are not blocked meanwhile (DL-490 item
2). Built by L13 (§2.14 (f)). The question as asked is kept below for the record.

- **What happens now:** the pre-write split already cut every unit longer than the declared size.
  So when the provider refuses a unit, the declared size cannot help. The run stops loudly, that
  vector stays owed with the provider's error, and everything else stays written (§2.14 (f)).
- **The new consequence:** under a declared mode that needs that vector, the candidate **never
  becomes complete**. A first-ever ingest **can never be queried** by default (DL-486 item 3); a
  re-ingest keeps serving its last complete version, which never advances (DL-487).
- **When it happens:**
  1. the model's real cap is below the declared size, or its tokenizer counts more tokens per
     character than the local check assumes (`split.rs:50-64`); or
  2. no split size is declared (`pipeline.rs:876-880`).
  Also: a declared `reject` content fallback (`embedding.rs:466-471`, `:975-983`). DL-320 item 2
  calls rejecting an oversized unit a defect, but it is the user's declaration.
- **Why a new size is hard today:** a new size changes the declaration and so the request digest.
  The same candidate refuses it (`IngestDigestConflict`). The only way out today is abandon.
- **Options:**
  - **A. The user abandons and re-ingests with a smaller size.** Simple. **Breaks DL-480 item 7**
    ("never discarded"): it throws away the structure, the landed vectors and every summary.
  - **B. The user amends the size for the refused units only;** they re-split inside the candidate.
    Keeps everything. Other units stay at the old size, so the graph differs from a fresh ingest.
  - **C. The user amends the size; Hylla re-splits the candidate in place, keeping every unchanged
    node's work.** The graph equals a fresh ingest at the new size. The largest change.
  - **D (for `reject`).** Split anyway (DL-320 item 2 wins).
  - **E (for `reject`).** Keep the rejection the user declared, and count that unit as complete
    with a labelled gap.
  - Not a fix, but available: the DL-486 opt-in lets the user query the partial artifact meanwhile,
    labelled. (Removed by DL-490: queries are always served, labelled.)
- **Recommendation: C, and D for `reject`.** C keeps DL-480 item 7 and DL-320 item 1 (the user picks
  the size), and the artifact can become complete. D follows DL-320 item 2.
- **Blocks:** what the loud failure offers next, and any re-split op. L1's fail-loud, owe,
  keep-everything behaviour does not wait for it.

#### Q8 — While a re-ingest runs, can the last complete version be queried? — RULED (DL-487)

**RULED by DL-487** (this plan's option B; option a on board card `9872636b`): during a re-ingest, queries are served from the last complete
version; the new version becomes queryable the moment it is complete; a first-ever ingest refuses
queries until complete. **DL-490 item 1 narrows "complete" here to "structurally complete":** the
new version is served once its structure is written, labelled. Built by L1q (§2.15). The question
as asked is kept below for the record.

- **What is asked:** an artifact was complete. A re-ingest starts (DL-485 item 5 makes this the
  normal case). Its new rows land in batches, over minutes or hours. Is the artifact refused until
  the re-ingest completes?
- **Why it matters:** re-ingests will be frequent. Refusing means no queries during every one.
  The Go era served the last complete snapshot (§0).
- **Options:**
  - **A. Refuse until the re-ingest completes.** Strictest reading of DL-486 item 3. Simplest. No
    queries during any re-ingest.
  - **B. Serve the last complete snapshot, and say so in every response** ("a newer ingest is
    running; served snapshot N"). The Go-era model. Nothing partial is ever served. Cost: each gated
    surface reads at `At(completed_head)`, and MCP's `@LATEST` must resolve to the head, not to the
    rows' `max_snapshot` (`authority_gate.rs:279-294`).
  - **C. Refuse unpinned queries; serve a query pinned at or before the last complete snapshot.**
    The refusal names that snapshot. Explicit, but every caller must re-ask with a pin, and fe-api
    has no pins today.
- **Recommendation was B.** It never serves partial data, keeps Hylla usable while it re-ingests,
  and follows the reference DL-486 item 5 names.
- **Ruled:** B (DL-487). L1q's re-ingest axis and red mutations 10-11 prove it.

#### Q9 — Should one summary request carry more than one node? — RULED (DL-493 item 2)

**RULED: B, batched — the recommendation (A) was rejected for speed.** Several ready nodes per
request, sized by a declared budget. Each node keeps its own fenced context and its own structured
result; a bad result fails only that node, which is retried; the rest are written at once (DL-486
item 2). Quality is compared with one-node requests on the fixtures before the default is fixed.
Built by L6s (§2.9). The question as asked is kept below for the record.

**The developer's.** It touches the scope of DL-486 item 4 and DL-480 item 1.

- **What is asked:** DL-486 item 4 says calls go out in batches, never thousands of single calls.
  Embeddings already batch many inputs per request (§2.8). A summary request today is one node.
  For a repo of thousands of nodes, that is thousands of calls.
- **Why it matters:** several ready nodes per request means fewer calls. But each model then sees
  other nodes' content, and a bad answer can cost several summaries at once.
- **Options:**
  - **A. One node per summary request.** The adaptive control (§2.4, §2.12) keeps the endpoint from
    being flooded: in-flight drops when the endpoint signals overload.
  - **B. Several ready nodes per request,** sized by a declared budget. Fewer calls. Changes the
    prompt set and what each model sees.
- **Recommendation: A for MVP.** It keeps DL-480 item 1 ("only what we give them") simple. Revisit
  with the speed run's numbers (§4.2).
- **Blocks:** nothing now; B would add a lane.

---

## 6. What this plan did not cover

- The app's TypeScript ingest screens, beyond L1qf.
- `hylla-enrich` `gate.rs`, `plan.rs`, `scc.rs`; `hylla-concept` `link.rs`, `refine.rs`, `submit.rs`.
- The cost of the storage apply itself, LSP pool startup, and retraction.
- OpenRouter's embedding batch maximum, and whether it sends `x-ratelimit-*` on success.
- **Context7 was not reachable in the earlier revisions' sessions.** Best-practice claims were
  checked against the primary sources linked above. Each lane must still cite Context7 at the
  pinned version before coding (HYLLA §8).
- **Go-era study gaps:** `O:internal/cli/mcp_ingest.go` lines 1-540; the rest of
  `O:.../structural/service.go`; `O:internal/ingest/embeddings/service.go` beyond its retry code;
  whether `O:.../dgraph/enrichment.go` `WriteEnrichment` was atomic; the later Go-era workflow
  scripts.
- **Serve-and-label gaps:**
  - The entry-point table (§2.15) comes from tool and route registries plus `rg`. L1q's
    classification test is the proof; until it runs, the table is a claim.
  - The MCP tool-to-line mapping in `tools/analytics.rs` (which `resolve_authority` call belongs to
    which tool) was not read.
  - Whether the GDD, shadow and graph-edit tools need the serve check is left to L1q, with a reason
    each.
  - Each surface's response shape for the label (MCP JSON, fe-api types, Tauri, CLI `--json` and
    text) is not read; L1q designs it per surface around the one `EnrichmentGaps` type.
  - `mobile/src-tauri` was checked by `rg` only.
- **Revision 9 gaps:**
  - Which app notification surface L13 uses is not derived.
  - How `auto_split` re-splits inside the candidate without tripping the request-digest check
    (`IngestDigestConflict`, `ingest_checkpoint.rs:139-147`) is not designed; L13 derives it.
  - Whether concept rows carry a version stamp abandon can undo is not read (L12, §2.14 (e)).
  - Whether the workflow engine's suspend/resume can carry a scheduled retry is not read (L14).
  - §5.1 item 12 (DL-161 vs serving before finalize) is open for the developer.
- **Batched-write gaps:**
  - Whether the schema has foreign keys that force nodes before edges is not read; §2.14 (a) orders
    them that way regardless.
  - How full mode starts the enrich workflow from an ingest is not traced (L1e).
  - Whether the summary vector row written by `apply_enrichment_submit` is stamped with the
    target's `version_start` (so abandon removes it) is inferred from `apply.rs:315-318`, not read.
  - Whether a candidate re-opens an unsummarised node carried from the base is not read. If it does
    not, that node cannot be summarised during the ingest (rule 2). L1 measures how many such nodes
    a real re-ingest has.
  - `graph_stats` with corpus scope counts rows; under DL-490 it counts at each artifact's
    `structural_head`, and names an artifact with none. Whether the whole-store dashboard should
    also count a candidate still writing structure is not ruled.
- The macOS call for available memory at the pinned `libc =0.2.186` is not verified (L2h).
- The board's R-L5 lane text is not in the tree; this plan assumes R-L5 means "the direct route's
  limiter".
- The shared approval component's absence is by search only, not refuted by a second agent.
- **Revision 7 gaps:**
  - **The S-SC card was not read.** `hylla_card_get` on `3836e5c2` was refused: "this serve is not
    pinned to a card" (reported under DL-455; not retried another way). Its title and id are the
    orchestrator's. What S-SC builds is the card's; §3 names only what this plan consumes.
  - Whether S-SC's resolver carries a setting's narrower key (per route, per ingest, per artifact)
    is not known; a gap goes to the card (§2.10).
  - The write counter's triggers are planned, not yet run. The rows they record, and that an
    `INSERT OR REPLACE` fires the insert trigger on this SQLite build, are L1's first red check.
  - The logging-wrapper count of language-server starts (L1f) assumes a test can declare the
    server command (`detect.rs:447`, "declare another server" at `:326`); L1f confirms.

---

## Changelog

### Revision 10 (2026-10-04)

- **DL-493 applied.** No developer question stands.
- **Q9 RULED (DL-493 item 2):** summary requests batch several ready nodes, sized by a declared
  budget; per-node fenced context and per-node structured result; a bad result fails only its node
  (retried), the rest are written at once (DL-486). §2.8 and §2.9 rewritten. New lane **L6s
  `summary-batch`** on the direct-route model loop, with a quality comparison against one-node
  requests on the fixtures (`fixtures/keys/`) before the shipped budget is fixed. Oracle: N ready
  nodes go out in fewer than N requests; each summary references only its own node; one bad item
  fails only itself. Five red mutations.
- **Q6 RULED (DL-493 item 1):** speed run on `openai/gpt-oss-120b` via OpenRouter on a US host,
  $5 cap per run (Lane 0, §4.2).
- **Shipped default (DL-493 item 3):** OpenRouter provider allow-list = US-hosted providers only, a
  user setting. Added to §2.10 with the summary batch budget, and to L6's route declaration with an
  oracle and four red mutations.

### Revision 9 (2026-10-04)

- **DL-490 applied: structure is go/no-go per version; enrichment gaps never block queries.**
  Replaces revision 8's completeness gate ("refuse until complete", the opt-in).
- **`completed_head` → `structural_head`**, moved by the last structural batch (§2.14 (a)); abandon
  moves it back. Finalize stays the enrichment-completion flip and moves `latest_version` only.
- **§2.15 rewritten:** one shared helper, `serve_with_gaps`, at every query entry. It serves at
  `structural_head`; its only refusal is a first-ever ingest whose structure is not written. Every
  response that touches incomplete enrichment carries `EnrichmentGaps`: per-facet owed and failed
  counts, status, and a pointer to the **failure index** (the owed ledger, read by `list_owed`,
  ungated on MCP, fe-api and CLI).
- **The opt-in is removed** (§2.10 row, L1q change, oracle and red mutations 6, 9). L1q no longer
  consumes S-SC.
- **L1q rewritten as `serve-and-label`:** serve axis, re-ingest axis (served at N only while C's
  structure is written), a per-surface label oracle whose pointer is followed and read back, and a
  graph-nav and keyword oracle on an artifact with every vector failed. Red mutations: a response
  hides the gap; the helper refuses on missing enrichment; the helper drops one count and every
  surface must fire; serve only at finalize.
- **Q3 RULED (DL-490 item 3):** per subtree, keep comparing both modes; L12 specified, with a
  concept door during an in-flight ingest (§2.14 (e)). Corpus-wide concept index and GDD temporary
  concept rows go on the prerelease card.
- **Q4 RULED (DL-490 item 4):** overload budget is a declared total wait time (30 min shipped);
  L3 tests 8b and 8c and red mutations 11-12. Optional scheduled auto-retry: new lane L14.
- **Q5 RULED (DL-490 item 5):** orchestrator's dependency check in §5.2 — yes to `httpdate =1.0.3`
  and to `fastrand` at `=2.5.0` (the latest stable; 2.4.1 is not). Flagged: `httpdate`'s activity
  is low.
- **Q7 RULED (DL-490 item 6):** an over-cap policy setting, default fail loud with reasoning and a
  notification; `auto_split` only after a confirmed warning, at the user's declared size. §2.14 (f)
  rewritten; new lane L13.
- L1 over-cap and hung-provider tests, L7's suspended test and §4.2's acceptance now assert served
  and labelled, not refused.
- §5.1: item 4 now cites DL-490; new item 12 (DL-161 vs serving before finalize — the developer's)
  and item 13 (SPEC INV-125 vs DL-490 item 3). §5.2: the "first-ever partial ingest is not
  queryable" ruling marked superseded.

### Revision 8 (2026-10-04)

- **APPROVED FOR BUILD.** Remaining oracle completeness is enforced per lane by each lane's
  independent check. Open developer questions listed at the top: Q3, Q4, Q5, Q7.
- **Q8 RULED by DL-487:** a re-ingest is served from the last complete version. `require_queryable`
  decides on status AND `completed_head`: with a `completed_head`, every status is served at
  `At(completed_head)`; with none (a first-ever ingest), every status but `complete` refuses. The
  opt-in applies to first-ever ingests and to an explicit read of a re-ingest's candidate (§2.15).
- **L1q owns the read pin:** every gated surface reads at `completed_head`; MCP `@LATEST` resolves
  to `completed_head`, not to the rows' `max_snapshot` (§1 item 16, `authority_gate.rs:279-294`).
  New re-ingest axis and oracle (no row stamped C returned; the previous version keeps answering);
  red mutations 10 (read at `max_snapshot`) and 11 (ignore `completed_head`).
- L1s: migrated artifacts take their published head as `completed_head`.
- The owed key reads "the target row's `version_start` (C during an ingest)" (§2.7, §2.14 (a),
  §5.2).
- L1's write-counter triggers are persistent, not `TEMP`, on a file-backed adapter
  (`SqliteStorage::open_local`, `lib.rs:1218`).
- **Orchestrator ruling:** the workspace's existing `uuid =1.26.1` pin added to
  `hylla-storage-sqlite` is not a new dependency under DL-382 (§5.2); the §6 open item is removed.
- Over-cap (§2.14 (f), §2.16, Q7) re-stated under DL-487: only a first-ever ingest stays
  unqueryable.

### Revision 7 (2026-10-04)

- **No row uuid exists.** Node rows are keyed on
  `(scope_kind, artifact_id, branch, node_id, version_start)` (`schema.rs:144-166`); DL-217 and
  DL-321 are unbuilt. The owed ledger and the CAS now key on (artifact, branch, `node_id`,
  `version_start` = C, facet, content fingerprint) (§2.7, §2.14 (a)). New ledger and receipt rows
  carry their own uuid; nothing keys on it.
- **"Not rewritten" is proven by L1's write counter** (test-installed SQLite triggers on the real
  adapter), not by comparing uuids. Every "`uuid`s unchanged" assert is replaced.
- **Revision 6's L1 red mutations 5 and 6 can now fire.** They move to L1f: 5 fires on the server
  log (`total`, not `total − M`), since the CAS hides a re-send from the counter; 6 fires on a
  finish run with the source checkout removed, and on a counted language-server start.
- **New lane L1f `ingest-finish`**, split out of L1: the finish action on CLI and MCP and the
  complete-structure rerun. L1 and L1f merge together.
- **S-SC (orchestrator's ruling):** DL-483's scopes and the one shared approval prompt are one
  lane, owned by board card `3836e5c2`, landing before slot B. L1q, L3, L7 and L8 consume it.
  L8's own scopes, revert, approval and their tests and mutations are removed; L8 now only exposes
  the remaining settings. L1q's "refused over MCP until L8" is gone.
- **L1q's refusal oracle ranges over every status:** `writing_structure`, `enriching`, `stopped`,
  `suspended` refused, `complete` served as the positive control, by an exhaustive match. New red
  mutation 1: `require_queryable` refuses only `enriching`. New red mutations 8 (gate
  `graph_head` or `enrichment_coverage`) and 9 (bypass S-SC's approval).
- **`graph_head` and `enrichment_coverage` stay ungated**, said in §2.15 and proven in L1q.
- **New row-level oracle:** complete ⇒ every open node has its declared facets (§2.15), a shared
  helper run wherever a test reaches complete; red mutation L1 10.
- L1s gains a storage op per status, `owed_key_includes_the_candidate_stamp` and its red mutation.
- Schedule: S-SC before B; C = L1 then L1f, beside L2h.
- Gaps: the S-SC card read was refused (DL-455, reported); a `uuid` dependency question for L1s.

### Revision 6 (2026-10-04)

- **Rebuilt around DL-486.** New §0 (the Go-era reference, from a study of `5adf9245b^` and
  `06b64cd8b^`): what it did, what is copied (the task ledger, activation gated on completion,
  per-item persistence, rerun skips structure), what is not (cancelled in-flight results, a
  queryable partial ingest, `degraded` passing activation, compiled pools). Correction recorded: the
  Go structural write was one mutation, not batches.
- **New §2.14:** structure written straight to the database in declared batches, each its own
  transaction with a receipt; the owed ledger seeded per batch; enrichment written as each request
  lands; on failure, drain in-flight calls, write every success, record failures, stop loudly; a
  rerun reads no source once the structure is complete; an explicit finish action.
- **New §2.15:** artifact-level completeness per declared mode; finalize is the completion flip;
  one shared check, `require_queryable`, at every query entry, with the entry points named; the
  opt-in (default no, DL-483 scopes, MCP only with approval), and every partial answer labelled.
- **New §2.16:** carried-summary (B3) and finalize findings re-checked. B3 still holds, now for
  the completeness count; finalize waits for the whole ledger; the read half of B2 is withdrawn.
- **Withdrawn:** lane L1a and the "hide the applied window's rows in every read" design; the
  candidate-only read path; the cheap-resume key and its two digest tests and red mutations 4-5.
- **New lanes:** L1s (status and ledger), L1q (the query gate, with an oracle per surface ranging
  over the real MCP tool registry and the existing fe-api read-path table), L1qf (the app's finish
  panel). L1 is rewritten as `ingest-batched-write`; L1e becomes `enrich-in-flight` and turns full
  mode on. Schedule: A = L1s + L2; B = L1q + L3; C = L1 + L2h; D = L1e then L5, with L4a; E = L4b.
- **New findings:** §1 item 3 (one structural transaction), item 4 (no completeness or query
  refusal), item 16 (MCP `@LATEST` resolves from the rows' `max_snapshot`, so it reads an
  unfinished candidate; read from code, not probed).
- **Orchestrator rulings added:** no degraded state; no queryable first-ever partial ingest; rows
  written at the candidate with the head moved only at completion; one exhausted item stops the
  run; partial answers labelled.
- **Questions:** Q7 re-worded (an over-cap unit now leaves the artifact unqueryable). New Q8 (what
  is queryable during a re-ingest; recommend B, serve the last complete snapshot, labelled) and Q9
  (several nodes per summary request; recommend A). Q3 now also asks whether concepts count
  toward completeness. Q3, Q4, Q5 and Q6 are otherwise unchanged.
- L3 gains a connection-outage fault and test 18. L7 gains `a_suspended_artifact_is_not_queryable`.
  L8 carries the opt-in over MCP.

### Revision 5 (2026-10-04)

- **DL-485 item 3 built in:** an ingest with no declared spend cap is refused before it starts;
  raising a hit cap needs the developer's approval and finishes from the owed set (L7).
- **DL-485 item 5 built in:** re-ingest is always incremental and history is never thrown away
  (§2.7). L7 gains `a_reingest_keeps_history`.

### Revision 4 (2026-10-04)

- L1a's hidden set defined by the `Applied` checkpoint (withdrawn in revision 6).
- **B3 ruled:** carried summaries are `text stored, vector owed`; finalize waits for every owed
  vector, content and summary.
- **B2 (c) restated:** fail loud, owe, keep everything. **Q7** posted to the developer.
- L1 red mutations 11-12 (closed rows owe nothing; abandon clears owed rows). L1e and L5 in
  sequence.

### Revision 3 (2026-10-04)

- **B1 ruled:** the shipped spawn cap stays until L2h merges. **B2 ruled:** enrichment does not
  wait for finalize. New lanes L1a (withdrawn in revision 6) and L1e. New question Q7. Corrected:
  the `_N` split is built.

### Revision 2 (2026-10-04)

- **Q1 ruled:** both compiled caps go; new lane L2h. **Q2 ruled:** text stored at once, summarised
  only with its vector; L4b required.
- Review blockers 1-9 answered: resume key (withdrawn in revision 6), `:556` and `:333` ruled,
  breaker on endpoint statuses only, L3 tests 11-17, temporary scope and shared approval prompt,
  failing tests for L7/L10/L11, corrected backoff values with URLs.
