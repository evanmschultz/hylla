# Fast ingest plan (DL-481) — revision 5

**What this is:** the plan to make ingest as fast as the endpoint allows, with no lost work.
**Rulings it applies:** DL-481 (all items), DL-483, DL-480 items 5-7, **DL-485 items 3 and 5**,
DL-320 items 1-3, DL-161, DL-351 item 2, DL-478, DL-382, HYLLA §1 and §3.
- **DL-485 item 3:** an ingest with no declared spend cap is refused before it starts. A hit cap,
  raised with the developer's approval, finishes the run without redoing completed work (L7).
- **DL-485 item 5:** re-ingest is always incremental; only what changed is re-done; history is
  never thrown away (§2.7, L1).
**Sources:** three read-only sweeps (pipeline, tests, published practice), one review (9 blockers),
key cites re-read for this revision. Every best-practice claim carries a URL.
**Line numbers are hints.** Re-derive each one before editing (HYLLA §12).

**Status of the open questions:**

- Q1 and Q2 are **RULED** by the orchestrator (§5.2). Both follow from ruled text.
- **B1 and B2 are RULED** by the orchestrator (§5.2). B1 amends Q1's timing. B2 lets enrichment run
  before finalize (§2.14).
- **B3 is RULED** by the orchestrator (§5.2): a carried summary whose vector has not landed is
  "text stored, vector owed", and finalize waits for every owed vector, content and summary.
- Q3, Q4 and Q5 are the developer's. They are posted on the board.
- Q6 is still open.
- **Q7 is the developer's** (§5.3), posted on the board: what happens when the provider refuses a
  unit the declared split size cannot shrink. Until it is answered, that case fails loud, stays
  owed and keeps everything.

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
     `apply_ingest_candidate` at `:2514`.
   - Any provider error returns `EmbeddingAfterReconcile` with nothing written.
   - A rerun repeats the walk, both parses per file, all five LSP passes and every embedding.
   - Tests lock this in: `crates/hylla-ingest/tests/embedding_pipeline.rs:333` (hang),
     `:556` (provider over-cap refusal), `:628` (provider failure).
   - Breaks DL-481 item 4 and DL-480 item 7.

3. **The frontier is rebuilt from the whole graph, twice per wave.**
   - `node_dispatch.rs:147` (judge) and `:195` (claim) both reach
     `enrichment_ready_snapshot` (`crates/hylla-enrich/src/handlers/ready.rs:77`).
   - Each call streams every node and edge and rebuilds the SCC plan.
   - Cost grows with the square of the repo: about N/4 waves × 2 × (N+E) reads.
   - Breaks DL-481 ("fast, fast") and HYLLA §3 performance.

4. **Overload signals are thrown away, and nothing retries them.**
   - `crates/hylla-llm/src/openai_compat.rs:436` (embed) and `:515` (chat) keep only status and body.
   - `Retry-After`, `retry-after-ms`, `x-ratelimit-*` and `anthropic-ratelimit-*` are unreadable.
   - `crates/hylla-llm/src/guard.rs` treats any non-length error as fatal and drops finished
     sub-batch vectors on `?`.
   - The harness parser reads only `system/init` (`crates/hylla-harness/src/parse/claude_json.rs:63`).
     Claude Code's `system/api_retry` overload lines are dropped.
   - Breaks DL-481 items 2 and 4.

5. **Embedding sub-batches go out one at a time.**
   - `guard.rs:117` ("STRICTLY SERIALLY") and `:168` ("Serial by construction").
   - Content embeds (`pipeline.rs:2379`) and carried-summary embeds (`:2426`) also run in sequence.
   - Breaks DL-481 item 5 ("sent concurrently").

6. **A failed summary embed throws away the summary text.**
   - `crates/hylla-enrich/src/handlers/submit.rs:184` embeds before the write.
   - On error the node goes back to the frontier and the model is paid again.
   - `crates/hylla-enrich/src/summary_embed.rs:198` sends one request per summary.
   - Locked in by `crates/hylla-enrich/tests/summary_embedding.rs:368`.
   - Breaks DL-481 items 4 and 5.

7. **Context fetches inside a wave are serial.** `node_dispatch.rs:382` calls one session in turn.

8. **Concept verdicts are serial, and one error loses every verdict.**
   - `crates/hylla-concept/src/analogy/verdict.rs:116-117` (a `for` loop with `?`).
   - Breaks DL-481 items 3 and 4.

9. **One failing step cancels siblings mid-call.**
   - `crates/hylla-workflow/src/engine.rs:1577`, `:1585` (`ctx.cancel.cancel()`).
   - The engine's step backoff sleeps with no endpoint signal (`engine.rs:125-167`).

10. **No spend cap exists.** `rg 'spend_cap|SpendCap|max_spend' crates` finds nothing.
    DL-480 item 7 cannot be met. (Absence by search only; not yet refuted by a second agent.)
    - So today an ingest with no cap starts and runs. DL-485 item 3 requires it refused before it
      starts. Breaks DL-480 item 7 and DL-485 item 3. Fixed by L7.

11. **The direct API route is not wired into runtime routes.**
    `crates/hylla-runtime/src/routes.rs:560` accepts `claude`, `codex`, `omp` only (DL-478 item 1).

12. **Re-ingest probably re-embeds every unit and carried summary.** Not proven.
    `pipeline.rs:2295` collects every carried summary. Prove it first (lane L9).

13. **An applied candidate locks every write until finalize, so enrichment must wait for it.**
    - `reject_applied_checkpoint` (`crates/hylla-storage-sqlite/src/artifact_mutation.rs:28-55`)
      refuses any mutation while an `Applied` checkpoint owns the artifact.
    - It guards the ordinary vector write (`vector.rs:1317`), the test-only vector upsert
      (`vector.rs:1813`) and `apply_cas` (`apply.rs:857`), which the summary submit uses
      (`apply_enrichment_submit`, `apply.rs:326`).
    - A second ingest of the same artifact is refused too (`pipeline.rs:1405-1416`,
      `IngestInProgress`).
    - Once L1 applies structure first, this lock would hold every summary until the last content
      vector lands. That is a wave, which DL-481 item 3 forbids. Fixed by B2 (§2.14).

14. **Default reads do not stop at the published head.** Read from the SQL; not yet probed.
    - With no version, a read filters only `version_end IS NULL`
      (`crates/hylla-storage-sqlite/src/reads.rs:991`; `get_node` at `reads.rs:125-129`).
    - So the rows an applied candidate opens are visible, and the base rows it closes are hidden,
      before finalize moves the head.
    - Today that window is two back-to-back transactions. Under L1 and B2 it lasts the whole
      embedding run. Content without vectors would then be readable: DL-161 forbids it.
    - Fixed by lane L1a.

15. **A carried summary is marked `Enriched` before its vector exists.**
    - `carry_summaries` copies the previous `enrichment` onto the new node row
      (`crates/hylla-ingest/src/carryover.rs:88-97`). `carried_summaries` picks those rows by
      `status == Enriched` (`carryover.rs:133-134`).
    - The carry runs at `pipeline.rs:2283`; the owed carried vectors are collected at `:2292-2305`.
    - Today the carried vectors are embedded before the one write (`pipeline.rs:2426`), so the
      `Enriched` row and its vector land together.
    - Under L1 the structure is written first. The candidate would then hold an `Enriched` row with
      no summary vector, and finalize could publish it. DL-161 and DL-320 item 3 forbid that.
    - Fixed by B3 (§2.14 (a)), in lane L1.

**Outside the ruling's text, still slow:**

- Language-server queries are serial per server, and the five passes run in sequence
  (`crates/hylla-ingest/src/lsp/calls.rs`, `imports.rs`, `implements.rs`, `bodies.rs`;
  passes at `pipeline.rs:2105-2256`). Fix belongs in bage (DL-307). Filed as a separate card.
- Concept extraction waits for every summary in the artifact (SPEC INV-125). See Q3.

**Not a defect:** parse workers sized from the core count (`pipeline.rs:98`). That is CPU work,
not an endpoint call.

---

## 2. The control design

**One rule:** the algorithm is compiled. Every number is declared, or reported by the OS at runtime.

### 2.1 Where it lives

- A new `endpoint` module in `hylla-llm`. It holds the one AIMD core (§2.4).
- One `EndpointController` per (base URL, model, key fingerprint).
  - Provider limits are per model per account, so this is the right key
    ([Anthropic rate limits](https://platform.claude.com/docs/en/api/rate-limits): "Rate limits are
    applied separately for each model").
- **Shared** by `OpenAiCompat::embed` and `OpenAiCompat::complete`.
  - This is the limiter the direct API route uses (DL-478; the board's R-L5 lane).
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
  - HTTP/1.1 (for example Ollama): one file descriptor per request.
    Ceiling = `RLIMIT_NOFILE` soft limit minus the descriptors already open
    ([getrlimit(2)](https://man7.org/linux/man-pages/man2/getrlimit.2.html)). Read at runtime and
    reported.
  - The reader lives in `hylla-harness`, which already has `libc =0.2.186` as a direct dependency.
    The runtime passes the value into the controller, so `hylla-llm` gains no dependency.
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
| 400, 401, 403, 404, 413 | Fatal | Fail loud now; never retried |
| Anthropic 429 `enforced_spend_limit_reached`, Anthropic 402 `billing_error`, OpenRouter 402, Anthropic 400 user spend limit | Spend | Not overload. Stop, owe the item, raise the DL-480 item 7 prompt |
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
  specified API usage limits"). It is parsed at the typed boundary into a `Spend` variant, with a
  captured real body as the fixture. A miss falls to Fatal 400, which fails loud and loses nothing.
- OpenRouter 402 and mid-stream errors:
  [OpenRouter errors](https://openrouter.ai/docs/api-reference/errors).

Reset formats parsed:

- OpenAI durations (`"1s"`, `"6m0s"`):
  [OpenAI rate limits](https://developers.openai.com/api/docs/guides/rate-limits).
- Anthropic RFC 3339 `anthropic-ratelimit-*-reset`: [Anthropic rate limits](https://platform.claude.com/docs/en/api/rate-limits).
- OpenRouter `X-RateLimit-Reset`.
- The IETF `RateLimit` / `RateLimit-Policy` draft fields, if present
  ([draft-ietf-httpapi-ratelimit-headers](https://datatracker.ietf.org/doc/draft-ietf-httpapi-ratelimit-headers/)).

### 2.4 AIMD (additive increase, multiplicative decrease)

- **Cut:** `limit = max(1, floor(in_flight_at_signal × β))`.
  β = 0.5 is TCP's value: `ssthresh = max(FlightSize / 2, 2*SMSS)`
  ([RFC 5681 §3.1, eq. 4](https://www.rfc-editor.org/rfc/rfc5681#section-3.1)).
- **One cut per overload episode.** A 429 from a request sent before the cut is ignored.
  With 100 in flight and all 100 answering 429, the limit becomes 50, not 1.
- **Grow:** `limit += 1/limit` per success, about +1 per round trip
  (RFC 5681 §3.1 eq. 3, `cwnd += SMSS*SMSS/cwnd`).
  Grow only while `in_flight × 2 ≥ limit`, so an idle client cannot inflate its limit.
- **Return to unbounded** after a declared quiet period with no overload signal.
- **No latency-based control** (Vegas, Gradient). Those cut with no endpoint signal,
  which DL-481 item 2 forbids.

### 2.5 Retry per item

- Delay: full jitter, `rand(0, min(cap, base × 2^n))`, raised to at least the `Retry-After` floor.
  - Full jitter: [AWS, "Exponential Backoff And Jitter"](https://aws.amazon.com/blogs/architecture/exponential-backoff-and-jitter/).
  - `Retry-After` as a floor plus a small random delay:
    [OpenAI rate limits](https://developers.openai.com/api/docs/guides/rate-limits)
    ("Treat this value as a minimum").
- Two budgets, both declared:
  - Transient: `max_attempts`, counting the first attempt.
  - Overload: a count or a total wait time. That is **Q4**, still the developer's.
- **Budget exhausted:** the item is persisted as owed, the run fails loud, and the report names it.
  Completed work is kept.

### 2.6 Circuit breaker (endpoint signals only)

- **Trips only on endpoint statuses:** a declared number of consecutive 429, 5xx or 529 responses.
- **A client timeout, connection reset or refused connection never counts** and never resets the
  count. DL-481 item 2: "It backs off only when the endpoint says so."
  - Common breakers trip on timeouts
    ([Fowler, CircuitBreaker](https://martinfowler.com/bliki/CircuitBreaker.html)); the same page
    says "not all errors should trip the circuit". The ruling decides which ones here.
  - A down endpoint that answers nothing is handled by each item's transient budget, then owed and
    reported. It never stalls silently.
- When open: stop sending, mark queued items owed.
- After the backoff, send one probe (the half-open state). Resume on success.
- Breaker state shows in the run report and the app.

### 2.7 No lost work

- Each result is written **the moment it arrives**, per item.
- The write is guarded by CAS on (node uuid, facet, content fingerprint). A late duplicate is a no-op.
- A restart offers only owed items.
- Provider calls change nothing on the provider, so a retry costs only spend.
- **A spend-cap suspension is the same as a restart** (DL-485 item 3, L7): raising the cap offers
  only owed items; nothing completed is re-sent.
- **Re-ingest is always incremental, and history is never thrown away (DL-485 item 5).**
  - Only what changed is re-done: a node whose own bytes and dependencies did not change keeps its
    summary and vectors (carry-over, DL-348 item 3; L9 proves vectors are reused).
  - A changed or removed node closes its window at the new version, git hash and snapshot. Its old
    row stays, queryable by a temporal query. No ingest path deletes a published node, edge,
    summary or vector.
  - Never ingest the whole repo again as if it were new: a resume or re-ingest that rebuilds from
    nothing and drops the old windows breaks this ruling.
  - Reading (orchestrator's, recorded): the owed-row table is a work queue, not history. Abandon
    clearing the owed rows of a candidate that never published (§2.14) does not break item 5.

### 2.8 Batching (DL-481 item 5)

- Keep the planner in `crates/hylla-llm/src/batch.rs` and the declared budgets in
  `crates/hylla-config/src/batch_budget.rs`.
- Add a **coalescer**: ready items join an open request until a budget fills or `max_wait` passes.
  `max_wait = 0` disables it.
- Batches go out **concurrently** through the controller.
- Shipped definitions take provider maxima:
  - OpenAI: 2,048 inputs, 300,000 tokens summed per request
    ([embeddings create](https://developers.openai.com/api/reference/resources/embeddings/methods/create)).
  - Voyage: 1,000 inputs ([Voyage embeddings](https://docs.voyageai.com/reference/embeddings-api)).
  - Cohere: 96 texts ([Cohere embed](https://docs.cohere.com/reference/embed)).

### 2.9 Summaries on the direct route

- One request per node (DL-480 item 1: prompt plus the submit tool only).
- Static template first, node content last, so provider prompt caching helps
  ([Anthropic prompt caching](https://platform.claude.com/docs/en/build-with-claude/prompt-caching);
  cached reads do not count toward ITPM on most models,
  [rate limits](https://platform.claude.com/docs/en/api/rate-limits)).
- Provider batch APIs (hours of latency) are a declared opt-in mode only
  ([Anthropic batch processing](https://platform.claude.com/docs/en/build-with-claude/batch-processing)).

### 2.10 Declared settings

**Where:** all in `settings.db`.

**Scopes (DL-483 item 2):**

- global, per project, and **temporary** (for a stated period);
- plus per route and per ingest, where the setting applies to one.
- A temporary value **reverts by itself** when its period ends, and the revert is recorded.

**Same power in the app and over MCP** (DL-483 item 2).

**Every change asked over MCP needs the user's approval first** (DL-483 item 3, DL-480 item 5):

- It goes through **the one shared approval prompt** (DL-480 item 6): approve, or deny with
  details that go back to the calling agent.
- That component is reused. No lane builds a near-copy of it (see L8f).
- None of these settings is the board channel shape, the one DL-483 item 1 exception.

| Setting | Shipped definition value | Why this value |
| --- | --- | --- |
| In-flight cap (endpoint) | none | DL-481 item 1 |
| Spawn cap (harness agents) | 4 until L2h merges; then none | DL-481 item 1; Q1 and B1 rulings (§2.12) |
| Workflow step cap | 8 until L11 merges; then none | DL-481 item 1; replaces `step_concurrency` (§2.12); L11 follows L2h (B1) |
| Cut factor β | 0.5 | TCP's value, [RFC 5681 §3.1](https://www.rfc-editor.org/rfc/rfc5681#section-3.1) |
| Quiet period before unbounded | declared | No published value; set from the L3 speed run |
| Backoff base | 0.5 s | `INITIAL_RETRY_DELAY = 0.5` in openai-python ([_constants.py](https://github.com/openai/openai-python/blob/main/src/openai/_constants.py)) and anthropic-sdk-python ([_constants.py](https://github.com/anthropics/anthropic-sdk-python/blob/main/src/anthropic/_constants.py)) |
| Backoff cap | 60 s | OpenAI cookbook `wait_random_exponential(min=1, max=60)` ([cookbook](https://developers.openai.com/cookbook/examples/how_to_handle_rate_limits)). Both SDKs cap at `MAX_RETRY_DELAY = 8.0` but retry only twice (`DEFAULT_MAX_RETRIES = 2`) |
| Transient `max_attempts` | 6 | OpenAI cookbook `stop=stop_after_attempt(6)` ([cookbook](https://developers.openai.com/cookbook/examples/how_to_handle_rate_limits)). GraphRAG's `max_retries` default is 7 ([GraphRAG config](https://microsoft.github.io/graphrag/config/yaml/)) |
| Overload budget | see Q4 | — |
| Longest `Retry-After` honoured | 120 s | openai-python `MAX_RETRY_AFTER_DELAY = 2 * 60`; beyond it the item is owed |
| Breaker threshold | declared | Endpoint statuses only (§2.6) |
| Coalesce `max_wait` | low tens of ms | Never delays a ready item for long (DL-481 item 5) |
| Per-model batch limits | existing | `batch_budget.rs` |

### 2.11 What is measured

- **Per call, to audit.db** (DL-480 item 3): endpoint key, status, latency, tokens, attempt,
  retry class, `Retry-After`, remaining/reset headers, limit and in-flight at send, time gated.
- **Per run, in the report:** items/s, tokens/s, 429 and 5xx rate, retry ratio, number of cuts,
  the limit over time, owed items, breaker openings, spend.
- **Harness runs add:** live agents over time, `api_retry` overload lines seen, and every OS
  ceiling reading (process limit, free memory, observed per-agent memory) with its time.

### 2.12 Harness agents and workflow steps (Q1, RULED)

**Ruling:** DL-481 item 1 already rules it. `spawn_concurrency = 4` and `step_concurrency = 8` go.

**When they go (B1, RULED):**

- The shipped `spawn_concurrency = 4` (`crates/hylla-config/src/workflow_run.rs:39`) **stays** until
  L2h merges. L2h brings the adaptive harness control, the OS memory and process ceiling, and the
  `api_retry` parser.
- Removing the 4 is **L2h's own change**, with its own red mutation (restore a compiled 4).
- `step_concurrency = 8` goes in L11, which runs after L2h.
- **No lane may leave `main` with neither the adaptive control nor a cap.** A lane that would is
  refused at review.

**Harness agents use the same adaptive control**, fed by two kinds of signal:

1. **The harness's overload output.** MVP is Claude Code only (DL-417). Claude Code emits a
   `system/api_retry` line before each retry, with `error_status` and an `error` category
   ([Claude Code headless, "Handle API retries"](https://code.claude.com/docs/en/headless)).
   - `error` = `rate_limit` or `overloaded`, or `error_status` = 429, 503 or 529: **overload**.
     One spawn-limit cut per episode.
   - `error` = `server_error`, or `error_status` = null (no response): **transient**. No cut.
   - `error` = `billing_error`: **spend**. Stop new spawns, owe the nodes, raise the DL-480 item 7
     prompt.
   - Claude Code retries inside itself. Hylla does not re-spawn on these lines; it only stops
     adding agents. A final failed `result` makes the node owed under its declared retry budget.
2. **An OS-reported runtime ceiling**, read before each spawn and shown in the report:
   - **Process limit:** `getrlimit(RLIMIT_NPROC)` soft limit minus the user's live processes.
     A spawn that fails with `EAGAIN` is itself an OS signal: one cut.
   - **Free memory:** the OS's own figure for available memory.
     A new agent starts only while that figure exceeds the resident size measured for this run's
     live agents (or, before the first measurement, the route's last recorded value in audit.db).
   - With no measurement at all, spawns double per started agent (TCP slow start,
     [RFC 5681 §3.1](https://www.rfc-editor.org/rfc/rfc5681#section-3.1)) until the first sample
     arrives. That ramp ends at the first measurement, never on a timer.
   - No number here is compiled. Every value is read from the OS or measured, then reported.

**What replaces `step_concurrency`:**

- The workflow engine's `max_concurrency: usize` (`engine.rs:1027`) becomes an optional
  user-declared step cap, absent by default.
- With no cap, every ready step starts at once. Agent leaves wait only on the harness spawn
  controller; API leaves wait only on the `EndpointController`.
- Steps still run in the engine's `JoinSet`: owned, drained and cancellable. With the adaptive
  control, that is HYLLA §3's "bounded concurrency" (DL-481 item 6).
- `ac1_fanout_is_bounded_by_max_concurrency` (`engine.rs:2791`) is kept as the positive control
  for a **declared** cap.

### 2.13 Summary state (Q2, RULED)

**Ruling:** the summary text is stored at once, but the node is not "summarised" until its vector
lands.

- This satisfies DL-320 item 3 ("a node that carries a summary carries that summary's embedding").
  A node is only *summarised* once both are written.
- It satisfies DL-481 item 4: a failed embed never re-buys the summary.
- **States:** `text stored, vector owed` → `summarised` (one write lands the vector and flips the
  persisted completion field, under the §2.7 CAS).
- **A carried summary enters the same state (B3).** Re-ingest carries an unchanged summary onto the
  new node row. Until that row's summary vector lands, it is `text stored, vector owed`, never
  `Enriched` (§2.14 (a)).
- **What sees an owed-vector node:**
  - Search: does not return it as summarised.
  - The ready feed: does not count it toward its parent's readiness. The parent waits only for the
    embed (about `max_wait` plus one round trip on a healthy endpoint).
  - The enrichment frontier: never re-offers it. A restart sends it to the embed queue only.
- **L4b is required, not droppable.** Option B ("keep today's rule") is withdrawn.

### 2.14 Enrichment during the applied window (B2, RULED)

**Ruling:** enrichment does **not** wait for finalize. DL-481 item 3 forbids waves, and waiting for
the last content vector is one. It follows the developer's rulings, so the orchestrator rules it.

**What "the applied window" is:** after `apply_ingest_candidate` writes the structure and before
`finalize_ingest_candidate` moves the head. During it the checkpoint is `Applied`.

**The rule for every write in the window:** a write is let through only by a
**checkpoint-scoped op**, and only when all of these hold, checked inside its own transaction:

1. The checkpoint is `Applied`, and its candidate equals the op's pin.
2. The target row is the candidate's own: it was opened at the candidate (`version_start =
   candidate`), or the op closes it at the candidate.
3. Every row the op writes is stamped with the candidate.

Rule 3 keeps `abandon_ingest_candidate` exact. Its inversion deletes rows started at the candidate
and reopens rows closed at it (`ingest_checkpoint.rs:603-651`, vectors included). So every node,
edge, summary and vector write in the window is undone by the same inversion. The one new piece is
the owed-rows table, which abandon must also clear (§2.14 (a)). Its exactness test
(`abandon_unwedges_stranded_applied_checkpoint_exactly`) gains window writes and owed rows.

**(a) Content and carried-summary vectors land per sub-batch while `Applied`.**

- A new op, `apply_candidate_embedding_outcomes`, writes one sub-batch of content vectors.
- TX1 stores the **owed set** as rows: (node, facet, content fingerprint), each stamped with the
  candidate. Each vector write deletes its owed row in the same transaction. A duplicate finds no
  owed row and is a no-op (§2.7).
- **Carried summaries are owed too (B3, ORCHESTRATOR RULED; DL-161, DL-320 item 3).**
  - TX1 writes a carried summary's text on its candidate row in the state `text stored, vector
    owed` (§2.13), never `Enriched`. Its summary vector is an owed row with the `Summary` facet,
    stamped with the candidate.
  - The vector op that lands it flips the row to summarised, in the same transaction, under the
    §2.7 CAS. That is the same flip L4b uses.
  - Content and carried-summary vectors go out together through the same op.
- **Finalize waits for every owed vector stamped with the candidate, content AND summary** (B3).
  That covers carried summaries and summaries submitted in the window (§2.14 (b)). Finalize reads
  the count inside its own transaction.
- Owed rows are keyed by the node row, not by the checkpoint row. So a summary submitted **after**
  finalize, on a published row, owes its vector the same way (§2.13, L4b).
- **Abandon deletes every owed row stamped with its candidate, in the same transaction as its
  inversion.** The
  inversion in `ingest_checkpoint.rs:603-651` does not know the new table, so this is new code in
  abandon; L1 adds it and tests it (the abandon dump test, §3 L1).
- A later ingest that closes a node row also drops that row's owed entries in the same
  transaction; nothing is owed for a row no read can reach. A later ingest cannot start while a
  candidate is `Applied` (`pipeline.rs:1405-1416`), so the rows this reaches are summary vectors
  owed on published rows. (L1 tests it, with a red mutation.)
- The ordinary `apply_embedding_outcomes` (`vector.rs:1296-1327`) keeps its guard unchanged.

**(b) The candidate's own enrichment writes go through, and nothing else.**

| Write | In the window | Door |
| --- | --- | --- |
| Content vector, per sub-batch | **Allowed** | (a) |
| Summary submit (text) on a candidate-stamped row | **Allowed** | the enrichment-submit op, given the candidate pin |
| Summary vector on a candidate-stamped row (submitted or carried) | **Allowed** | the (a) op, `Summary` facet |
| Re-split of a provider-refused unit | Not built | waits on Q7 (§2.14 (c)) |
| Summary submit on a row **not** stamped with the candidate | Refused | rule 2: abandon could not undo it |
| `apply` (`apply.rs:177`) | Refused | as today |
| `apply_concept_refine` (`apply.rs:503`) | Refused | as today; concept work starts after finalize (see Q3) |
| `apply_cas`, every intent but the candidate's enrichment submit (`apply.rs:857`) | Refused | as today |
| `seed_raw` (`apply.rs:1037`) | Refused | as today |
| `apply_embedding_outcomes`, ordinary (`vector.rs:1317`) | Refused | as today |
| `upsert_node_embedding`, test-only (`vector.rs:1813`) | Refused | as today |
| `advance_working_set` (`advance.rs:1442`) | Refused | as today |
| `promote_working` (`promote.rs:136`) | Refused | as today |
| `reconcile_working_band`, `abandon_working_band` (`reconcile.rs:251`, `:474`) | Refused | as today |
| `record_snapshot_version` (`mapping.rs:69`) | Refused | as today |
| `upsert_artifact`, `advance_artifact_latest_version`, `delete_artifact` (`artifact.rs:49`, `:134`, `:241`) | Refused | as today |
| A second ingest at another candidate (`pipeline.rs:1405-1416`) | Refused | as today, `IngestInProgress` |
| `abandon_ingest_candidate` | Allowed | the user's explicit choice only |

- The enrichment-submit and vector ops take the pin. Inside the transaction they accept either a
  published head equal to the pin with no `Applied` checkpoint (the ordinary case), or an `Applied`
  checkpoint whose candidate is the pin (rules 1-3). Every other combination is refused.
- So the drive does not switch doors at finalize. The candidate becomes the head, and the same pin
  stays valid. L5's queue, built per pin, stays valid too.
- Each window op bumps the mutation epoch, like every other mutation (`artifact_mutation.rs:3-4`).
  Finalize checks the head, not the epoch (`ingest_checkpoint.rs:336-344`), so this costs nothing.

**(c) A provider over-cap refusal after apply: fail loud, owe, keep everything.**

- **Why no split after apply.** The existing split (`split_oversized_units`,
  `crates/hylla-ingest/src/split.rs:224`) already runs at the declared size before the `ChangeSet`
  (`pipeline.rs:1970`). So every unit longer than the declared size that the splitter can read is
  already in pieces when the provider sees it. A unit the provider refuses is therefore at or under
  the declared size, or no size is declared (`pipeline.rs:876-880`). A second split at the declared
  size can never make a smaller piece, so no such op is built.
  - One edge L1 checks: `split_oversized_units` leaves a unit whole when its region text cannot be
    read (`split.rs:215-217`). L1 states whether such a unit can reach the provider over the size.
- **What happens instead:**
  - The refused vector **stays owed**. Every other vector keeps landing.
  - The structure, every landed vector and every summary **stay applied**. The head stays put.
  - The run **fails loud**, naming the node, the declared size and the provider's cap. DL-320
    item 1: never a smaller size picked by Hylla (a clamp).
  - Nothing is discarded. DL-480 item 7: "an ingest that fails after its structural pass is never
    discarded".
- **What the user does next is Q7, the developer's** (§5.3). Hylla builds no re-split until Q7 is
  answered. The declared `split` and `reject` content fallbacks are both part of Q7.
- `abandon_ingest_candidate` stays the user's choice only. Hylla never calls it.
  - Before the user confirms, the abandon surface states how many summaries and vectors it will
    destroy, since summaries written in the window are paid model work.

**(d) Nothing is published before finalize.**

- The graph head does not move until finalize.
- Finalize runs, in one transaction, only when the owed set holds **no vector stamped with the
  candidate, content or summary** (B3; DL-161, DL-320 item 3). Finalize reads that count inside its
  own transaction.
- So no summary is published without its vector. A summary submitted **after** finalize, on a
  published row, follows §2.13: not "summarised" until its vector lands.
- **No ordinary read may see the window's rows** (§1 item 14):
  - **The hidden set is defined by the `Applied` checkpoint itself.** While an `Applied` checkpoint
    holds candidate C for an artifact, an unpinned read of that artifact hides every row with
    `version_start = C`, and treats every row with `version_end = C` as still open. With no
    `Applied` checkpoint, the filter is today's `version_end IS NULL`, unchanged.
  - That is exactly the published head: the rows C opens are hidden, and the rows C closes are
    seen as they were before apply.
  - **Working-band reads are untouched.** Working rows and an `Applied` checkpoint cannot coexist:
    `begin` refuses a candidate while a working band exists (`IngestWorkingStateDrift`,
    `ingest_checkpoint.rs:176-182`). So a working-pinned read (`v % SCALE != 0`, `reads.rs:943`,
    `:969-970`) never meets the new filter and keeps today's half-open window.
  - **`graph_stats` keeps today's behaviour.** It reads `At(i64::MAX)`, "exactly the open-window
    rows" (`crates/hylla-fe-api/src/api.rs:1541-1550`); `i64::MAX` is not a committed point, so it
    takes the working path. It still counts the window's open rows, as today. It returns counts,
    not rows. Changing it is out of this plan's scope (named in §6).
  - a read pinned at a **committed** point above the published head is refused on every ordinary
    surface. Only committed pins: a working pin (`working(N, k)`) and `At(i64::MAX)` are both above
    a committed head numerically, and both keep today's behaviour;
  - only the checkpoint-scoped enrichment reads (the ready feed, the context fetch, the submit's own
    reads) accept the candidate pin, and only while the `Applied` checkpoint holds that candidate.
  - That is lane L1a. L1 cannot merge before it.

**What starts enrichment early:** the drive starts once the structure is applied, with the
candidate as its pin (`version_pin`, `node_dispatch.rs:122`). Content embeds and finalize run beside
it. How the shipped enrich definition (`crates/hylla-workflow/definitions/workflows/enrich.json`)
is started from an applied ingest was not traced; L1 derives it.

---

## 3. Lanes

**Rules for every lane:**

- One seam per lane.
- The oracle test is written first and **seen failing** on today's code. The red output is pasted.
- A separate verify agent applies the **named red mutation** to the code and confirms the oracle fires
  (HYLLA §4).
- Stand-ins only at the true boundary: the provider endpoint and the harness binary.
  Hylla's own feed, storage and handlers stay real (DL-435).
- **At most two Rust lanes at once** (DL-431). FE-only lanes may run beside them.
- Each lane cites Context7 at the pinned version before coding (HYLLA §8).

### Lane 0 — baseline speed capture (measurement, no code)

- Run section 4.2's speed run on today's `main` **before any lane lands**.
- Without this, no later speedup can be shown.
- Needs Q6 answered.

### Storage and drive lanes (L1a and L2 in Phase A, L1 in Phase B, L1e in Phase C)

#### L1a `reads-honour-head` (Rust) — new (B2 (d))

- **Seam:** the read predicate builder in `crates/hylla-storage-sqlite/src/reads.rs`
  (`push_snapshot_predicate`, `:984`) and `get_node` (`:125`).
- **Change:**
  - **The hidden set is the `Applied` checkpoint's** (§2.14 (d)). While an `Applied` checkpoint
    holds candidate C for the artifact, a read with no version hides rows with `version_start = C`
    and treats rows with `version_end = C` as open. With no `Applied` checkpoint, the filter is
    today's `version_end IS NULL`. The filter is per artifact: one artifact's checkpoint never
    hides another's rows.
  - A read pinned at a **committed** point above the published head is refused with a typed error
    on every ordinary surface.
  - **Unchanged, and proven unchanged:** working-pinned reads (`reads.rs:943`, `:969-970`) and
    `graph_stats`' `At(i64::MAX)` (`crates/hylla-fe-api/src/api.rs:1541-1550`). Neither is
    refused, and neither result changes. The argument rests on working rows and an `Applied`
    checkpoint never coexisting (`ingest_checkpoint.rs:176-182`), so a test pins that too.
  - One named read path accepts the candidate pin, and only while an `Applied` checkpoint holds that
    candidate. The enrichment ready feed, context fetch and submit reads use it.
- **Crates:** `hylla-storage-sqlite`, `hylla-storage`, `hylla-enrich`, `hylla-fe-api` (test only).
- **Oracle (red first),** real SQLite adapter:
  - `an_applied_candidate_is_invisible_to_every_unpinned_read`: apply a candidate that adds node B,
    changes node A and removes node C; do not finalize. `get_node` and a `nodes_page` with no
    version return A's base row and C, and never B or A's candidate row.
  - `the_hidden_set_follows_the_applied_checkpoint`: after finalize, the same unpinned reads return
    B and A's candidate row, and not C. An `Applied` checkpoint on a second artifact hides nothing
    in the first.
  - `a_committed_read_pinned_above_the_head_is_refused`: `At(candidate)` on an ordinary read is a
    typed error.
  - `the_candidate_read_path_sees_the_candidate_only_while_applied`: the positive control. It sees
    B while `Applied`. It refuses a committed pin that is not the `Applied` candidate. After
    finalize the ordinary read sees B. After abandon the candidate path refuses the old candidate.
  - `working_band_reads_are_unchanged`: with a working band open and no checkpoint, a working pin
    (`At(working(N, 1))`) returns today's rows, is not refused, and the existing suite
    (`crates/hylla-storage-sqlite/tests/working_edge_lifecycle.rs`, e.g. the `working(2, 1)` read
    at `:210`) passes unchanged. The same test asserts `begin` still refuses a candidate with
    `IngestWorkingStateDrift` while that band exists.
  - `graph_stats_is_unchanged_while_applied`: the real fe-api `graph_stats` over a store holding an
    `Applied` candidate returns the same counts as today's code on the same store (taken from the
    red run), and is not refused.
- **Red mutations:**
  1. Restore the bare `version_end IS NULL` filter (the first test fires).
  2. Hide rows with `version_start = C` but leave rows with `version_end = C` closed (the first
     test fires: A's base row and C are missing).
  3. Let an ordinary read take a committed pin above the head (the refusal test fires).
  4. **Candidate read path:** drop the "only while `Applied` holds that candidate" guard, so the
     path serves any committed pin (`the_candidate_read_path_sees_the_candidate_only_while_applied`
     fires: the non-candidate pin and the post-abandon pin are served, not refused).
  5. Refuse every pin above the head, working pins and `At(i64::MAX)` included (the working-band and
     `graph_stats` tests fire).
- **Depends on:** nothing. **Runs beside:** L2. **L1 cannot merge before it.**
- **Not yet known:** whether the MCP enrichment tools and the lagom seal accept a pin above the head
  today. L1a reads both and states it.

#### L1 `ingest-structure-first` (Rust)

- **Seam:** the ingest checkpoint, between `apply_ingest_candidate` and `finalize_ingest_candidate`
  (`pipeline.rs:2514`, `:2621`), and the checkpoint-scoped ops of §2.14.
- **Change:**
  - Apply the structural candidate **before** any provider call, with every vector recorded as owed
    (the owed set, §2.14 (a)).
  - Local preflight refusals stay **before** apply. They cost no provider call and refuse the
    declaration itself: `embedding_pipeline.rs:270` (split deferred) and `:414` (local over-cap
    under reject) keep their asserts unchanged.
  - Write content vectors per sub-batch as they arrive, through the checkpoint-scoped vector op
    (§2.14 (a)), under the CAS in §2.7.
  - Keep every other write refused exactly as today, and prove it (§2.14 (b), the table). The
    enrichment door itself is lane L1e.
  - **Carried summaries (B3):** TX1 writes each carried summary as `text stored, vector owed`, never
    `Enriched`, with an owed `Summary` row (§2.14 (a)). Today `carry_summaries`
    (`carryover.rs:88-97`) copies `Enriched` onto the new row, and `carried_summaries`
    (`carryover.rs:133-134`) selects by `Enriched`; both change with the state. The carried vectors
    collected at `pipeline.rs:2292-2305` become owed rows instead of a pre-apply embed.
  - A provider over-cap refusal after apply fails loud, stays owed and keeps everything
    (§2.14 (c)). What the user does next waits on Q7.
  - Finalize (move the head) only when the owed set holds **no vector stamped with the candidate,
    content or summary**, read inside finalize's own transaction. This keeps DL-161 and DL-320
    item 3: an ingest never publishes vector-less, and never publishes a summary without its vector.
  - **Abandon also deletes every owed row stamped with its candidate**, in its own transaction, and
    its surface states what it will destroy (§2.14 (a), (c)). This is new code in abandon; the
    abandon dump test covers it.
- **Resume never throws history away (DL-485 item 5):** a resume continues the same candidate from
  its checkpoint and owed rows; it never re-ingests from nothing, and it never deletes a closed
  window. A resume after a cap raise is the same path (L7).
- **Resume must skip the walk, parse and LSP passes, without losing digest protection:**
  - Today the request digest is computed from a full rebuild (`pipeline.rs:2319`). It covers the
    built `ChangeSet`, so it catches any input change. `IngestDigestConflict` (`:2343`) refuses a
    same-candidate retry whose digest differs.
  - The checkpoint gains a **resume key**, computed before the walk:
    (artifact, candidate, declaration digest, language-server identities, source identity).
  - **Source identity depends on the source:**
    - Clean git tree: the declared branch's commit (`source.rs:334`).
    - `allow_dirty` with untracked files present: the commit **plus a content digest of every
      untracked, non-ignored file (path and bytes)**. Ingest reads the branch's blobs, but language
      servers read the disk (`pipeline.rs:455-458`, `:1060-1070`), so untracked files can change
      edges.
    - Non-git root (`SourceTree::Dir`, `source.rs:232`, admitted at `pipeline.rs:1323`): **a
      content digest of every walked path and its bytes.** There is no tree id.
    - The digest costs one walk and one hash pass. It never parses and never starts a language
      server.
  - **A resume-key mismatch on the same candidate raises `IngestDigestConflict`, exactly as
    today.** The full request digest stays stored in the checkpoint.
  - If the lane cannot make a key sound for some source, that source **refuses cheap resume**:
    it takes the full rebuild and the full digest compare, and embeddings still resume from owed
    rows.
  - Not yet covered: bytes a language server reads from git-ignored paths (`node_modules`,
    `target`). L1 tests whether the built edges change when such a file changes. If they do,
    cheap resume is limited further; it is never assumed.
- **Provider-isolated over-cap after apply (`embedding_pipeline.rs:556`), RULED (B2 (c), DL-320
  item 1, DL-480 item 7, DL-481 item 4): fail loud, owe, keep everything.**
  - The refused unit is at or under the declared size, because the pre-apply split already cut
    every longer unit (§2.14 (c)). A re-split at the declared size cannot help, so L1 builds none.
  - The refused vector stays owed. Every other vector lands meanwhile. The structure, every landed
    vector and every summary stay applied. The head stays put.
  - The run fails loud naming the node, the declared size and the provider's cap. No smaller size
    is picked (DL-320 item 1).
  - `abandon_ingest_candidate` (`crates/hylla-storage/src/traits.rs:1654`) stays the user's
    explicit choice. Hylla never calls it.
  - **What comes next waits on Q7, the developer's** (§5.3): how the user amends the size, and what
    the declared `split` (`ContentFallback::Split`, `embedding.rs:466-471`) and `reject`
    (`RejectedOverCap`, `embedding.rs:975-983`) fallbacks do here. L1 can merge without it; the
    loud failure is complete on its own.
- **Hang after apply (`embedding_pipeline.rs:333`):** the timeout is transient and retries under
  its budget. On exhaustion: structure applied, head unmoved, vectors owed, the typed
  `LlmError::Timeout` still raised. The `ArtifactNotFound` assert becomes "no committed read sees
  the artifact" (which L1a makes true).
- **Crates:** `hylla-ingest`, `hylla-storage`, `hylla-storage-sqlite`.
- **Oracle (red first):**
  - Replace `embedding_pipeline.rs:628` with
    `an_embedding_failure_keeps_the_structural_pass_and_owes_only_vectors`.
    The endpoint answers M inputs, then 503s until retries run out.
    Rows read back: nodes present, M embedding rows (`count(node_id)`), head unmoved.
    A rerun against a healthy endpoint sends exactly total − M inputs (server log)
    and **starts no language server**. Node uuids unchanged.
  - `a_hung_provider_keeps_the_structural_pass_and_owes_vectors` (inverts `:333`).
  - `a_changed_untracked_file_refuses_cheap_resume_under_allow_dirty`: change one untracked file
    between attempts; `IngestDigestConflict` is raised; no vector row is written.
  - `a_changed_file_in_a_non_git_root_refuses_cheap_resume`: same, for `SourceTree::Dir`.
  - A kill test against the real `hylla ingest` binary: SIGKILL after K responses,
    restart, only the rest is sent.
  - **B2 (a):** `content_vectors_land_per_sub_batch_while_applied`. The endpoint holds the last
    sub-batch. Rows read back while the checkpoint is `Applied`: the earlier sub-batches' vectors
    are present, their owed rows are gone, the head is unmoved.
  - **B2 (b), the guard did not loosen:** `every_other_write_is_refused_while_applied`. One case per
    "Refused" row of the §2.14 table: refused with `ArtifactMutationBlockedByIngest` while
    `Applied`, accepted after finalize (both ways, so the test is not passing on a broken setup).
  - **B2 (c):** `a_provider_over_cap_refusal_fails_loud_owes_and_keeps_everything` (inverts `:556`).
    The endpoint answers "too long" for one input, chosen by arrival order (DL-190). The run fails
    loud naming the node, the declared size and the cap. Read back: the checkpoint is still
    `Applied`, every node and edge is present, every other vector landed, the refused vector's owed
    row is present, the head is unmoved, and no abandon ran.
  - **B2 (a), abandon:** extend `abandon_unwedges_stranded_applied_checkpoint_exactly`: after window
    vector writes, a carried summary and owed rows of both facets, abandon restores the database
    dump exactly. The owed-rows table holds no row stamped with the candidate afterwards.
  - **B2 (d):** `finalize_refuses_while_a_content_vector_is_owed`, at the storage seam, with the
    owed row present and then removed.
  - **B3:** `finalize_refuses_while_a_summary_vector_is_owed`: the same, with only an owed
    `Summary` row (carried or submitted in the window) present, then removed.
  - **B3:** `a_carried_summary_is_owed_not_enriched_until_its_vector_lands`. Re-ingest a changed
    artifact with one unchanged summarised node; the endpoint holds the carried summary's embed.
    Read back while `Applied`: the candidate row holds the summary text, its state is `text stored,
    vector owed` (not `Enriched`), its owed `Summary` row is present, and finalize has not run.
    Release the embed: the vector lands, the row flips to summarised, then finalize runs.
  - `a_closed_row_owes_nothing`, at the storage seam: a published node row holds an owed `Summary`
    entry, written through the owed-set op. A second candidate closes that row. The entry is gone
    in the same transaction, and the second candidate's finalize is not held by it.
    - Under L1 alone no real flow leaves an owed row past finalize (B3 makes finalize wait for
      all of them), so the entry is written directly. L4b re-runs the test end to end, with a
      summary submitted after finalize and its embed held.
- **Red mutations:**
  1. Move `guard_embed` back before the apply.
  2. Resume ignores owed rows and re-sends everything.
  3. Finalize while owed > 0.
  4. Drop the untracked-file digest from the resume key.
  5. Drop the content digest for `SourceTree::Dir`.
  6. Discard the applied candidate on a provider over-cap refusal.
  7. **B2 (a):** the checkpoint-scoped vector op calls `reject_applied_checkpoint` like the ordinary
     one. `content_vectors_land_per_sub_batch_while_applied` fails.
  8. **B2 (b):** drop the guard from the ordinary `apply_embedding_outcomes` (`vector.rs:1317`).
     The refused-writes test fails.
  9. **B3:** TX1 writes a carried summary as `Enriched` (today's `carry_summaries`). The
     carried-summary test fails: the row reads `Enriched` with no vector.
  10. **B3:** finalize counts only `Content` owed rows. `finalize_refuses_while_a_summary_vector_is_owed`
      fails, and the carried-summary test sees finalize run before the vector lands.
  11. **Owed rows on close:** the closing write of a later ingest leaves the closed row's owed
      entries in place. `a_closed_row_owes_nothing` fails: the entry is still there after the
      close.
  12. **Abandon:** abandon skips the owed-rows table. The abandon dump test fails on the leftover
      owed rows.
- **Depends on:** L1a. **Runs beside:** L3.

#### L1e `enrich-in-window` (Rust) — new (B2 (b))

- **Seam:** the enrichment write and read doors in `hylla-enrich` and the storage ops under them
  (`submit.rs:128-211`; `apply_enrichment_submit`, `apply.rs:326`), and where the drive starts.
- **Change:**
  - The enrichment-submit op and the vector op take the pin and accept the two cases of §2.14 (b):
    the published head with no `Applied` checkpoint, or an `Applied` checkpoint whose candidate is
    the pin, with a candidate-stamped target.
  - The ready feed and context fetch read at the candidate pin through L1a's candidate path.
  - The drive starts once the structure is applied, with the candidate as `version_pin`, beside the
    content embeds and finalize.
  - Until L4b lands, the submit still carries its vector in the same transaction, as today.
- **Crates:** `hylla-enrich`, `hylla-storage-sqlite`, `hylla-runtime`.
- **Oracle (red first):**
  - `a_summary_lands_before_finalize`: the endpoint holds every content vector. A stub agent at the
    harness boundary submits a summary for a candidate node. Read back: the summary row is there,
    the head is unmoved, and an unpinned read does not see it.
  - `a_summary_on_a_row_not_stamped_with_the_candidate_is_refused`: a base row the candidate did not
    touch; refused while `Applied`; accepted after finalize.
  - `the_drive_needs_no_new_pin_after_finalize`: a run that spans finalize submits every summary
    with one pin, and none is refused.
- **Red mutations:**
  1. Restore `reject_applied_checkpoint` on the window submit. `a_summary_lands_before_finalize`
     fails.
  2. Drop rule 2 (any target). The base-row test fails.
  3. Start the drive after finalize (a wave). `a_summary_lands_before_finalize` fails, because the
     held vectors block finalize, so no summary ever arrives.
     - **That test carries its own timeout.** Under this mutation it would otherwise wait forever.
       It waits for the summary row with a short declared bound and, past it, fails loud naming
       "no summary before finalize", never hangs (HYLLA §1: a hang is the worst case).
- **Depends on:** L1a, L1. **Runs in sequence with L5, not beside it:** both change how the drive
  reads the ready feed at the pin (`node_dispatch.rs`, `ready.rs`), so they share a seam. L1e goes
  first; L5 builds its queue on L1e's candidate pin.

#### L2 `drive-rolling` (Rust)

- **Seam:** the enrichment drive loop in `node_dispatch.rs`, and the harness spawn semaphore.
- **Change:**
  - Replace `join_all` with a `JoinSet` and `join_next`. Claim the moment a slot frees.
  - Fetch each node's context concurrently; start each node when its own context arrives
    (fixes `:382`).
  - The spawn cap becomes `Option<declared>` in code, read from settings.db.
  - **The shipped value stays 4 (B1).** `spawn_concurrency = 4` (`workflow_run.rs:39`) is not
    removed here; L2h removes it. L2 rolls within it: a slot that frees is filled at once.
  - Claim size follows free slots, not a fixed wave size (`lib.rs:404`).
- **Crates:** `hylla-runtime`, `hylla-harness`, `hylla-config`.
- **Oracle (red first):**
  - `a_slow_agent_does_not_hold_the_next_ready_node`.
    Real feed, real storage, a stub agent binary at the harness boundary.
    One agent sleeps 5 s. Other ready nodes start, and a node unblocked by a sibling's submit
    starts, before the slow one ends.
  - `a_declared_spawn_cap_is_filled_as_slots_free`: cap 4, 16 ready nodes with mixed sleeps; live
    agents stay at 4 until fewer than 4 remain, and never pass 4.
  - The asserts at `workflow_run.rs:178` and `crates/hylla-cli/src/cmd/common.rs:1851` stay as they
    are (the shipped 4 holds until L2h).
- **Red mutations:**
  1. Restore `join_all(spawns).await`.
  2. Claim only when the pool is empty.
- **Depends on:** nothing. **Runs beside:** L1a.

### Endpoint and frontier lanes (L3 in Phase B, L5 in Phase C after L1e)

#### L3 `endpoint-control` (Rust)

- **Seam:** `OpenAiCompat`'s send path in `hylla-llm`.
- **Change:**
  - A non-2xx error carries parsed headers (a typed `RateLimited` / `Overloaded` / `Spend` class).
  - The `EndpointController` of §2, shared by embed and chat, with the AIMD core reusable by L2h.
  - Read path for the §2.10 settings.
- **Crates:** `hylla-llm`, `hylla-test-support`, `hylla-config` / `hylla-settings`.
- **Test endpoint:** extend `crates/hylla-test-support/src/fixture_server.rs` (DL-190: the one fixture).
  - One thread per connection. Today it serves one at a time and cannot test concurrency.
  - Records live in-flight, peak, arrival and finish times, and a request log.
  - Faults: 400; 429 with `Retry-After` (seconds or date); 429 with only `x-ratelimit-*`;
    503 with and without `Retry-After`; `x-should-retry`; delay; hang; reset.
  - **Capacity mode:** 429 whenever more than K are in flight; K can change or be removed mid-run.
  - Faults chosen by arrival order or time window, **never by request content** (keeps DL-190).
- **Oracle (red first),** `crates/hylla-llm/tests/adaptive_endpoint.rs`, real reqwest:
  1. `a_healthy_endpoint_ramps_in_flight_past_any_small_number`: 500 items at 50 ms, peak ≥ 64.
  2. `a_429_retry_after_is_honoured`: no retry before its time; in-flight drops after the signal.
  3. `rate_limit_headers_alone_back_off`.
  4. `a_503_is_an_overload_signal`.
  5. `capacity_converges_then_recovers`: K = 16, peak settles near 16, 429s bounded;
     K raised, peak climbs past 16; every item completes.
  6. `no_backoff_without_a_signal`: slow but healthy endpoint, in-flight never drops early.
  7. `a_declared_user_cap_is_never_exceeded`: cap 3, peak exactly 3 (the positive control).
  8. Exhaustion, consistent with Q4:
     - 8a `exhausted_transient_retries_fail_loud`: always-500; exactly `max_attempts` requests;
       a typed error names the item and the budget; the item is owed.
     - 8b `exhausted_overload_budget_fails_loud`: always-429. Asserted in the form Q4 rules:
       a count (exactly N+1 requests) or a total wait (no request after the declared wait has
       passed; the error names the wait). If Q4 rules both, both asserts run.
       **The lane cannot close until Q4 is answered.**
  9. `a_hung_request_times_out_and_others_continue`.
  10. `a_spend_signal_is_not_overload`: 402 stops and owes, no cut, no retry.
  11. `a_400_is_never_retried`: exactly 1 request; a typed fatal error; the limit is unchanged.
  12. `one_overload_episode_cuts_once`: 100 in flight, all answer 429. The reported limit is 50,
      not 1. This tells "cut on every 429" apart from AIMD.
  13. `the_limit_returns_to_unbounded_after_a_quiet_period`: capacity K = 8 forces a cut; then K
      is removed. After the declared quiet period (short in the test) with no overload signal, the
      reported limit is unbounded, and the next burst's peak passes 8 at once, not by +1 per trip.
  14. `x_should_retry_false_is_never_retried`: a 429 with `x-should-retry: false` gets 1 request;
      the item is owed.
  15. `x_should_retry_true_retries`: a 500 with `x-should-retry: true` is retried.
  16. `the_breaker_opens_only_on_endpoint_statuses`: N consecutive 503s open it; one probe;
      a success closes it.
  17. `client_timeouts_and_resets_never_open_the_breaker`: N + 5 consecutive timeouts and resets;
      the breaker stays closed; each item follows its transient budget.
- **Red mutations:**
  1. Drop the header parse.
  2. Remove the cut.
  3. Hard-code a limit of 4.
  4. Cut on latency with no signal.
  5. Cut once per 429 instead of once per episode (test 12 fires).
  6. Retry a 400 (test 11 fires).
  7. Never return to unbounded (test 13 fires).
  8. Ignore `x-should-retry` (tests 14 and 15 fire).
  9. Count client timeouts toward the breaker (test 17 fires).
- **Depends on:** Q4 (test 8b), Q5 (or the no-new-dependency fallback). **Runs beside:** L1.

#### L5 `frontier-once` (Rust)

- **Seam:** the ready feed (`ready.rs:77`) as the drive uses it.
- **Change:**
  - Build the readiness plan once per pin.
  - Keep a ready queue with dependency counts, decremented when a node becomes **summarised**
    (§2.13: text and vector both written).
  - The durable summary on the node stays the source of truth.
  - Judge an attempt by reading its own node only.
- **Crates:** `hylla-enrich`, `hylla-mcp`, `hylla-runtime`.
- **Oracle (red first):**
  - `claim_cost_does_not_grow_with_the_graph`: rows read per claim, from a row counter on the real
    SQLite adapter. Doubling N does not double rows per claim.
  - `rebuilt_queue_matches_the_full_snapshot`: after a restart, the queue equals today's full
    `enrichment_ready_snapshot` result.
- **Red mutation:** rebuild the snapshot on every claim (today's behaviour).
- **The pin under B2:** the queue is built at the candidate pin while `Applied`. Finalize makes the
  candidate the head, so the pin value does not change and the queue needs no rebuild (§2.14 (b)).
  `rebuilt_queue_matches_the_full_snapshot` also runs with a restart inside the applied window.
- **Depends on:** L2 (same file, `node_dispatch.rs`) and L1e (same seam). **Runs after L1e, never
  beside it.**

### Phase D (L2h, and L4a if Phase C did not take it; then L4b)

#### L4a `embed-concurrent` (Rust)

- **Seam:** `guard_embed` in `crates/hylla-llm/src/guard.rs`.
- **Change:**
  - Sub-batches write disjoint index ranges and go out concurrently through the controller.
  - On failure, finished vectors are returned with the owed indices, never dropped.
  - Content and carried-summary embeds run together.
  - The coalescer of §2.8.
  - Each finished sub-batch is written at once through L1's checkpoint-scoped vector op while the
    checkpoint is `Applied` (§2.14 (a)), so concurrency never holds a finished vector in memory.
- **Crates:** `hylla-llm`, `hylla-ingest`.
- **Oracle (red first):**
  - `sub_batches_are_in_flight_together`: 10 planned sub-batches, peak ≥ 10.
  - `a_slow_sub_batch_does_not_hold_the_others`: the first arrival is held 2 s;
    the rest finish in about 200 ms.
  - `a_ready_item_waits_no_longer_than_the_declared_batch_wait`.
  - `a_failed_sub_batch_keeps_finished_vectors`.
- **Red mutations:**
  1. Restore the serial loop.
  2. Drop partial vectors on `?`.
  3. Coalescer ignores `max_wait`.
- **Depends on:** L1 (owed rows), L3 (controller). **Runs beside:** L1e or L5 (Phase C), or L2h.

#### L2h `harness-overload-control` (Rust)

- **Seam:** the harness spawn controller (§2.12): the overload-line parser and the OS ceiling reader.
- **Change:**
  - `ClaudeJsonParser` (`claude_json.rs:54`) emits a typed event for `system/api_retry`, classed
    as in §2.12.
  - An OS ceiling reader in `hylla-harness` (process limit, available memory, measured per-agent
    resident size) over the existing `libc` dependency. The exact call for available memory on
    macOS is verified against the pinned `libc` and Apple's docs before coding; no new dependency.
  - The spawn controller uses L3's AIMD core with these signals.
  - **Removes the shipped `spawn_concurrency = 4`** (`workflow_run.rs:39`) in the same change (B1).
    The spawn cap is then absent by default, and a declared cap still holds.
- **Crates:** `hylla-harness`, `hylla-runtime`, `hylla-config`.
- **Oracle (red first),** with a stub agent binary at the harness boundary that prints real-shaped
  `system/api_retry` lines:
  - `an_api_retry_overload_line_cuts_the_spawn_limit_once_per_episode`: 20 live agents each print
    an `overloaded` / 529 line; the spawn limit becomes 10, not 1.
  - `a_server_error_or_no_response_retry_line_never_cuts`: `server_error` and `error_status: null`
    lines; the limit is unchanged.
  - `a_billing_error_line_stops_spawns_and_owes_nodes`.
  - `the_process_ceiling_holds_spawns`: the real binary run under a lowered `RLIMIT_NPROC`
    (set in the child, as `crates/hylla-sessions/tests/hardening.rs` already does for
    `RLIMIT_NOFILE`); peak live agents never pass the reported ceiling, and the report names it.
  - `the_reported_ceiling_is_read_from_the_os`: the positive control; two different limits give
    two different reported ceilings.
  - `no_compiled_spawn_cap` (moved from L2 by B1): 64 ready nodes, no declared cap; peak live
    agents = min(64, the reported OS ceiling).
  - The asserts at `workflow_run.rs:178` and `crates/hylla-cli/src/cmd/common.rs:1851` are inverted
    here: the shipped spawn cap is absent.
- **Red mutations:**
  1. Ignore `api_retry` lines.
  2. Cut on every line instead of once per episode.
  3. Cut on `server_error`.
  4. Hard-code the ceiling.
  5. Restore a compiled spawn cap of 4 (B1). `no_compiled_spawn_cap` fails.
- **Tier 3 (real harness):** a captured real `api_retry` line from Claude Code becomes the parser
  fixture. Method to force one is not yet tried.
- **Depends on:** L2, L3.

#### L4b `summary-embed-owed` (Rust) — required (Q2 ruling)

- **Seam:** `submit.rs:184`.
- **Change:**
  - Write the summary text at once, with its vector owed. The node is not summarised yet (§2.13).
  - Owed summary vectors coalesce into batched requests, with retry.
  - The vector write flips the node to summarised.
- **Re-checked under B2 (§2.14):**
  - Today the text and vector land in one transaction (`apply_enrichment_submit`,
    `apply.rs:309-326`), so a failed embed leaves nothing. L4b splits them in two. Both halves use
    the pinned doors of L1e, so both work inside the applied window and after it.
  - The text write in the window lands in place on a candidate-stamped row; the summary vector row
    is stamped with the candidate. Abandon removes both. The owed summary vector is an owed-set row,
    so a restart inside the window finds it.
  - Finalize waits for every owed vector stamped with the candidate, summary vectors included (B3,
    §2.14 (d)). So a window summary is never published without its vector.
  - A summary submitted **after** finalize lands on a published row; its vector is owed there, and
    §2.13 keeps it "not summarised" until the vector lands.
  - The flip to "summarised" happens in the vector op on both sides of finalize, under the §2.7
    CAS. L5's queue decrements on that flip. It is the same flip L1 uses for carried summaries.
- **Crates:** `hylla-enrich`, `hylla-storage-sqlite`.
- **Oracle (red first):**
  - Invert `summary_embedding.rs:368` into `a_failed_summary_embed_never_regenerates_the_summary`.
    The chat request count for that node stays 1 across a resume.
  - `a_node_is_not_summarised_until_its_vector_lands`: with the vector owed, search does not return
    it as summarised, its parent is not ready, and the frontier does not re-offer it.
  - `an_owed_summary_vector_survives_a_restart_inside_the_applied_window`: kill after the text lands
    and before finalize; on restart the vector is sent once, the chat count stays 1, then finalize
    runs.
  - `finalize_waits_for_an_owed_window_summary_vector`: hold one window summary's embed. Finalize
    does not run; release it; the vector lands, the node flips to summarised, then finalize runs.
  - `a_summary_submitted_after_finalize_owes_its_vector_on_the_published_row`: submit after
    finalize with the embed held; the text is stored, the node is not summarised; release it; the
    vector lands through the same pinned door and the node flips to summarised.
  - Re-run L1's `a_closed_row_owes_nothing` end to end: the owed row comes from a real post-finalize
    submit with its embed held, and a second ingest closes the node.
- **Red mutations:**
  1. Reject the submit on embed failure (today's behaviour).
  2. Mark the node summarised when the text is written.
  3. Re-offer an owed-vector node to the enrichment frontier.
  4. Drop the owed summary row from the owed set (the restart test sends no vector and fails).
  5. Let finalize ignore owed `Summary` rows (the window-summary finalize test fails).
- **Depends on:** L4a, L5, L1e.

### Later lanes (after Phase D)

| Lane | Seam | Crates | Kind | Depends on |
| --- | --- | --- | --- | --- |
| L6 `direct-route-drive` | wire the direct route into `routes.rs:560` through the controller | `hylla-runtime`, `hylla-llm` | Rust | L2, L3; owned by the DL-478 plan |
| L7 `spend-cap` | below | `hylla-settings`, `hylla-runtime`, `hylla-workflow` | Rust | L3 |
| L7f `spend-cap-prompt` | raise-the-cap prompt, through the shared approval prompt (DL-480 items 6-7) | `app/` | FE | L7, L8f |
| L8 `control-settings-surface` | below | `hylla-mcp`, `hylla-fe-api`, `hylla-settings` | Rust | L3 |
| L8f `control-settings-panel` | below | `app/` | FE | L8 |
| L9 `reingest-reuse-vectors` | prove first: an unchanged second ingest sends 0 embed inputs; if red, reuse by (fingerprint, model, dimension) | `hylla-ingest` | Rust | L1 |
| L10 `verdicts-concurrent` | below | `hylla-concept` | Rust | L3 |
| L11 `workflow-engine-control` | below | `hylla-workflow` | Rust | L3, **L2h** (B1: the step cap goes only once the adaptive spawn control is on `main`) |
| L12 `extract-per-subtree` | a container is extract-ready once its own subtree is summarised; concept writes stay refused in the applied window (§2.14 (b)), so it starts at finalize unless it brings its own window door | `hylla-concept` | Rust | **Q3**, L1e |

#### L7 `spend-cap`

- **Change:** a declared cap per ingest (DL-480 item 7). Spend comes from each response's reported
  cost (OpenRouter returns `usage.cost` in every response,
  [usage accounting](https://openrouter.ai/docs/use-cases/usage-accounting)). Hitting the cap
  suspends the run (DL-311 item 2); raising it resumes.
- **No cap declared → the ingest is refused before it starts (DL-485 item 3).** Checked before the
  walk and before any write: a typed error names the missing cap and where to declare it. Zero
  mutation, zero model calls, no checkpoint. This covers every ingest surface (MCP, CLI, app) and
  every test ingest; existing tests that ingest gain a declared cap in this lane.
- **Raising a hit cap needs the developer's approval** (DL-485 item 3): through the shared approval
  prompt (DL-480 item 6, L7f) when asked over MCP; in the app the user is the one acting. The run
  then finishes from the owed set, redoing nothing (§2.7).
- "Caps are built, proven and hardened" (DL-485 item 3): every oracle below is red first, and each
  red mutation is watched to fail.
- **In the applied window (B2):** a suspension keeps the checkpoint `Applied`, the structure, every
  landed vector and summary, and the owed set. Resume continues from the owed set. The head moves
  only at finalize, as in §2.14 (d).
- A route whose responses report no cost cannot enforce a cap. It fails loud before the first call,
  unless the lane's plan brings a ruled source for prices.
- **Oracle (red first):**
  - `hitting_the_spend_cap_suspends_then_resumes_without_rework`: the fixture reports a fixed cost
    per call; the cap equals K calls. The run is suspended after the call that reaches the cap.
    Calls already in flight finish and are kept; the report states the overshoot. After the cap is
    raised, the server log shows requests only for owed items.
  - `an_unenforceable_cap_fails_loud_before_any_call`: a response with no cost field; zero
    requests after the first; a typed error names the route.
  - `an_ingest_with_no_cap_is_refused_before_it_starts` (DL-485 item 3): no cap at any scope; the
    typed refusal names the cap; read back: corpus rows, checkpoint, owed rows and audit
    `model_calls` are unchanged, and the server log shows zero requests.
  - `a_raised_cap_finishes_without_rework` (DL-485 item 3): after the suspension, the raise is
    approved; per completed item the server log shows exactly one request across the whole run,
    and every summary and vector written before the cap reads back unchanged.
  - `a_reingest_keeps_history` (DL-485 item 5): ingest, change one function, re-ingest; a query at
    the first snapshot returns the old row; only the changed node and what depends on it got new
    summary requests.
- **Red mutations:**
  1. Ignore the cap.
  2. On the cap, fail and discard; the resume re-sends completed items.
  3. Read a missing cost as zero.
  4. Treat a missing cap as unlimited (or start the ingest and refuse only the model calls); the
     no-cap test sees rows written or requests sent.
  5. Delete the closed window's row on re-ingest; `a_reingest_keeps_history` finds no old row.

#### L8 `control-settings-surface` and L8f `control-settings-panel`

- **L8 change:** the §2.10 settings over MCP and fe-api, with global, project and **temporary**
  scopes (DL-483 item 2). An MCP write creates a pending change; it takes effect only after the
  user approves it in the app (DL-483 item 3).
- **L8f change:** the same settings in the app, and the approval of MCP changes **through the one
  shared approval prompt component** (DL-480 item 6).
  - No such component is found today:
    `rg -i 'ApprovalPrompt|McpApproval|SettingApproval|approval_request|ApprovalRequest' app/src crates`
    returns nothing. Absence by search only.
  - Two approval surfaces exist: `app/src/modules/ai/components/AiToolApproval.tsx` and
    `app/src/features/pairing/PairApproval.tsx`.
  - L8f first reads both. If one fits the pattern (approve, or deny with details sent back), it is
    generalised and reused. If not, L8f builds the one shared component, and every later approval
    (L7f, the DL-480 lanes) reuses it.
  - The verify agent checks that no second approval component was added.
- **L8 oracle (red first):**
  - `an_mcp_setting_change_takes_no_effect_until_approved`: read the setting before and after the
    MCP call; unchanged until the approval.
  - `a_denial_returns_its_details_to_the_calling_agent`.
  - `a_temporary_setting_reverts_when_its_period_ends`: set for a short period; after it ends, the
    previous value is read back and the revert is recorded.
- **L8 red mutations:**
  1. Apply an MCP change before approval.
  2. Skip the revert.
  3. Drop the denial details.
- **L8f oracle:** a Playwright run against the real backend plus the real app, seen (Rule Zero):
  approve and deny an MCP change, and set a temporary value. Red mutation: render the panel's own
  approve/deny buttons instead of the shared component (the a11y and behaviour asserts on the
  shared component fail).

#### L10 `verdicts-concurrent`

- **Change:** judge pairs concurrently through the controller; keep judged pairs; owe failures.
  The typed outcome names judged and owed pairs, which answers the reason the abort exists today
  (`verdict.rs:106-109`).
- **Oracle (red first):** `judged_pairs_survive_a_failed_verdict_and_run_together`. The real judge
  over the real `OpenAiCompat`, against the fixture endpoint. 12 pairs; arrival 4 gets a 400 (by
  arrival order, DL-190). Peak in-flight ≥ 12; 11 verdicts kept; the failed pair is named as owed.
- **Red mutations:**
  1. Restore the serial `for` loop (peak 1).
  2. Restore the `?` abort (verdicts lost).

#### L11 `workflow-engine-control`

- **Change:**
  - The step cap becomes optional, absent by default (§2.12). The step-cap asserts
    `crates/hylla-config/src/workflow_run.rs:179` and `crates/hylla-cli/src/cmd/common.rs:1852`
    (`step_concurrency == 8`) are inverted here: the shipped step cap is absent.
  - What a step failure does to running siblings is **declared in the workflow definition** (cancel
    or let them finish), never compiled (HYLLA §1, DL-311 item 3). The shipped ingest definition
    declares "let them finish".
  - An overload error defers to the controller's gate and budget instead of the engine's own
    signal-less backoff (`engine.rs:125-167`).
- **Oracle (red first):**
  - `a_declared_finish_policy_lets_in_flight_siblings_finish_and_cache`: three sibling stub
    agents; one fails at once; the others sleep 1 s and succeed. Both finish, and both are in the
    resume cache.
  - The positive control: the same run with the policy `cancel` cancels them (today's behaviour).
  - `no_declared_step_cap_runs_every_ready_step`: 32 independent steps; peak 32.
- **Red mutations:**
  1. Ignore the declared policy and always cancel (`engine.rs:1577`).
  2. Restore a compiled step cap of 8.

Each later lane follows the same rule: oracle red first, a named red mutation, a verify agent.

**Schedule:**

- A = L1a + L2.
- B = L1 + L3.
- C = L1e, then L5 (same seam, so in sequence). The second Rust slot may take L4a meanwhile; its
  dependencies (L1, L3) are done by then, and its seam (`guard.rs`, ingest) is separate.
- D = L2h, plus L4a if Phase C did not take it; then L4b.
- Then L6–L12, two Rust lanes at a time, FE lanes beside them. L8f lands before L7f. L11 only
  after L2h (B1).
- **B1 check at every merge:** after the merge, `main` has the shipped spawn cap or the adaptive
  spawn control (L2h), and the shipped step cap or L11's replacement. Never neither.

---

## 4. Tests and the real-model speed run

### 4.1 The suite

- **Tier 1, fast:** every oracle in section 3, against the scripted endpoint and real storage.
  Runs in the gate on every non-docs change.
- **Tier 2, real binary:** the L1 kill test, the L2 drive test, the L2h process-ceiling test and
  the L4b restart-inside-the-window test against the real `hylla` binary.
- **Tier 3, real endpoint:** the existing `#[ignore]` live tests
  (`crates/hylla-llm/tests/openrouter_live.rs`, `crates/hylla-concept/tests/analogy_llm.rs`,
  `analogy_queue_live.rs`, `crates/hylla-bench/tests/golden_fusion.rs`) plus the speed run.
  - **No gate runs these today.** That breaks DL-435.
  - Add an xtask step that runs them when the key is present and reports **SKIP** when it is not,
    never PASS.

### 4.2 The real-model speed run

- **Where:** a bin in `hylla-bench`, run by the xtask step above.
- **Artifact:** Hylla itself at a pinned SHA. `fixtures/foundation/` (16 files) is too small to
  show ramp-up.
- **Models:** OpenRouter `openai/text-embedding-3-small` (HYLLA §8), plus a chat model (Q6).
- **Runs:** at least twice (DL-478 item 5). Lane 0's baseline uses the same SHA.
- **Recorded:** items, wall time per phase, items/s for embeddings and for summaries, peak in-flight,
  the limit over time, 429 count, retries, owed, spend.
- **Output:** raw JSON under `docs/evidence/benchmarks/ingest-speed/<date>/`, with rows read back.
- **Proving backoff on a real endpoint:** run once against a rate-limited free OpenRouter model to
  force 429s. Confirm the limit is cut and the run finishes. Then remove the header parse and watch it
  fail. (Method not yet tried.)
- **Acceptance is observables, not a number** (DL-111):
  - Peak in-flight goes well past 4 on a healthy endpoint.
  - The 429 ratio stays bounded.
  - Zero lost work in the kill run.
  - The first summary lands before finalize (B2), read from the rows' timestamps against the
    checkpoint's.
  - Wall time is reported against Lane 0.

---

## 5. Conflicts and rulings

### 5.1 Conflicts with written text (orchestrator resolves and records)

1. **DL-161 vs a test sketch.** One sweep said "the graph head has advanced" after a failed embed.
   DL-161 forbids publishing vector-less. **Resolved:** the head stays put; structure is durable in the
   applied checkpoint (L1).
2. **HYLLA §1 crash recovery says "ingest journal wipe+redo".** DL-481 item 4 makes the embedding
   phase resume, not redo. §1 needs an edit citing DL-481 item 4.
3. **HYLLA §1 still says summaries never use `ChatModel` (DL-193), and DL-351 item 3 says the same.**
   DL-478 amends both for ingest work. §1 needs an edit citing DL-478.
4. **Tests that lock forbidden behaviour** are inverted, not deleted:
   - `crates/hylla-ingest/tests/embedding_pipeline.rs:628`
     (`provider_failure_returns_typed_error_after_clean_reconcile_without_candidate_state`);
   - `embedding_pipeline.rs:333` (`hung_provider_times_out_and_aborts_ingest_with_typed_timeout`):
     the `ArtifactNotFound` assert after a hang;
   - `embedding_pipeline.rs:556` (`reject_refuses_provider_isolated_over_cap_content_before_apply`):
     "refusal must precede structural apply" and "no checkpoint" (L1, B2 (c): fail loud, owe, keep
     everything);
   - `crates/hylla-enrich/tests/summary_embedding.rs:368` (L4b);
   - the spawn-cap asserts `crates/hylla-config/src/workflow_run.rs:178` and
     `crates/hylla-cli/src/cmd/common.rs:1851` (`spawn_concurrency == 4`): **L2h** (B1);
   - the step-cap asserts `workflow_run.rs:179` and `common.rs:1852` (`step_concurrency == 8`):
     **L11**, which removes the step cap. L2h leaves them as they are.
   - **Kept as they are:** `embedding_pipeline.rs:270` and `:414` (local preflight refusals stay
     before apply, L1), and `engine.rs:2791` (the declared-cap positive control).
   - **Not inverted, extended:** the existing tests that expect `ArtifactMutationBlockedByIngest`
     while `Applied` (for example `ingest_checkpoint.rs:3692`, `:3928`) stay; L1's refused-writes
     test adds the rest of the §2.14 table.
5. **DL-190: the fixture never branches on content.** Kept: faults are chosen by arrival order or
   time, never by input text.
6. **DL-320 item 2 and the provider over-cap at `:556`.** The character-size split exists
   (`crates/hylla-ingest/src/split.rs:224`, called at `pipeline.rs:1970`) and runs at the declared
   size before the `ChangeSet`. So a unit the provider refuses after apply is one the declared size
   cannot shrink, and a split after apply at that size is unreachable. **Resolved:** fail loud, owe,
   keep everything (§2.14 (c), L1). What the user does next is Q7, the developer's.
7. **The applied-checkpoint lock vs DL-481 item 3** (§1 item 13). Today the lock is right: it
   keeps every writer off an unpublished candidate. Under structure-first it would turn into a wave.
   **Resolved by B2:** the lock stays for every ordinary write, and checkpoint-scoped ops let only
   the candidate's own writes through (§2.14).
8. **Unpinned reads vs DL-161** (§1 item 14). **Resolved:** L1a makes every ordinary read stop at
   the published head, and L1 cannot merge before it. The hidden set is defined by the `Applied`
   checkpoint; working-pinned reads and `graph_stats` keep today's behaviour (§2.14 (d)).
9. **Carried summaries vs DL-161 and DL-320 item 3** (§1 item 15). **Resolved by B3:** a carried
   summary is `text stored, vector owed` until its vector lands, and finalize waits for it.

### 5.2 Orchestrator rulings (recorded, not the developer's)

- **Q1, RULED: no fixed harness cap.** DL-481 item 1 already rules it: "No fixed concurrency
  default for model and embedding calls". `spawn_concurrency = 4` and `step_concurrency = 8` go.
  Harness agents use the same adaptive control, fed by Claude Code's `system/api_retry` output and
  an OS-reported ceiling, shown in the report (§2.12). Lane L2h carries it. **When they go is set
  by B1.**
- **Q2, RULED: text at once, "summarised" only with its vector.** It satisfies DL-320 item 3 and
  DL-481 item 4 (§2.13). L4b is required. Option B is withdrawn.
- **B1, RULED: the shipped spawn cap stays until L2h merges.**
  - `spawn_concurrency = 4` stays until L2h (adaptive harness control, OS memory and process
    ceiling, `api_retry` parser) merges.
  - Removing it is L2h's own change, with its red mutation (restore a compiled 4).
  - No lane may leave `main` with neither the adaptive control nor a cap. So L11 (the step cap)
    follows L2h.
- **B2, RULED: enrichment does not wait for finalize** (DL-481 item 3, "no waves"; consistent
  with the developer's rulings, so the orchestrator rules it). Design in §2.14, lanes L1a, L1, L1e:
  - (a) A checkpoint-owned vector op lands content vectors per sub-batch while `Applied`. Oracle and
    red mutation: refuse it while `Applied`, and the test fails.
  - (b) In the window the candidate's own enrichment writes (summary submit, summary vectors) go
    through checkpoint-scoped ops. Every other mutation of the artifact stays refused as today.
    The ops are named in the §2.14 table, with tests both ways.
  - (c) A provider over-cap refusal after apply: **fail loud, owe, keep everything** (DL-320 item 1,
    DL-480 item 7). No split after apply: it could never make a smaller piece (§2.14 (c)).
    `abandon_ingest_candidate` stays the user's choice only. What comes next is Q7.
  - (d) The graph head does not move and nothing is published vector-less until finalize (DL-161).
    L1a makes ordinary reads honour that, with the hidden set defined by the `Applied` checkpoint.
- **B3, RULED: carried summaries owe their vectors, and finalize waits for every owed vector**
  (DL-161, DL-320 item 3). In TX1 a carried summary whose vector has not landed is `text stored,
  vector owed`, the same state as §2.13, never `Enriched`. Finalize waits for every owed vector
  stamped with the candidate, content AND summary. Lane L1; oracle
  `a_carried_summary_is_owed_not_enriched_until_its_vector_lands`; red mutations L1 9 and 10.
- **Start unbounded, not with a probe request.** It matches "send however much we can".
  - **The cost:** Anthropic documents **acceleration limits**: "You might also encounter 429 errors
    because of acceleration limits on the API if your organization has a sharp increase in usage.
    To avoid hitting acceleration limits, ramp up your traffic gradually"
    ([Anthropic rate limits](https://platform.claude.com/docs/en/api/rate-limits); also
    [Anthropic errors](https://platform.claude.com/docs/en/api/errors), under 529).
  - So a cold start on Anthropic will see early 429s. Each is an endpoint signal, so the AIMD cut
    and the `retry-after` gate absorb it, and no work is lost.
  - A probe would wait with no endpoint signal, which DL-481 item 2 forbids.
- **A client timeout is a transient retry with no cut,** and never counts toward the breaker.
  DL-481 item 2 names only endpoint signals.
- **The breaker trips only on endpoint statuses** (§2.6).
- **Cheap resume is keyed by source identity, with a content digest where there is no clean tree;
  `IngestDigestConflict` stays** (L1).
- **A provider over-cap refusal after apply fails loud, stays owed and keeps everything** (B2 (c),
  L1). Only the user may abandon the candidate. The next step is Q7, the developer's.
- **The OS memory ceiling ramps by slow start only until the first measurement** (§2.12).
- **Language-server pipelining** is a separate bage card (DL-307), not a DL-481 lane.

### 5.3 Questions only the developer can answer (DL-471 form)

Q3, Q4, Q5 and Q7 are posted on the board. Q6 is still open.

#### Q3 — Should concept extraction start before the whole artifact is summarised?

- **What is asked:** SPEC INV-125 holds all concept extraction until **every** summary in the artifact
  is done.
- **Why it matters:** DL-481 item 3 says nothing waits for the slowest sibling. Under INV-125,
  concept work cannot overlap with summaries.
- **Options:**
  - **A. Per subtree.** A container is ready once its own subtree is summarised. Faster. Concepts
    from one part may later need refining when the rest arrives.
  - **B. Keep INV-125.** Simpler and proven. Concepts start only at the end.
- **Recommendation:** A, with refine (phase 2) still running once at the end.

#### Q4 — When does waiting on an overloaded endpoint become a failure?

- **What is asked:** DL-481 says the run fails loud "when declared retries run out". A busy provider
  can return 429 for many minutes. Is the overload limit a **count** of retries or a **time**?
- **Why it matters:** a count can run out in a long busy period while the provider is fine.
  OpenAI's guide says to "Limit both the number of attempts and the total time spent retrying"
  ([OpenAI rate limits](https://developers.openai.com/api/docs/guides/rate-limits)).
- **Options:**
  - **A. A count** (for example 6 tries). Simple. May fail a run during a long busy spell.
  - **B. A total wait time** (for example 30 minutes). Survives busy spells. A run may sit waiting
    for that long before it fails.
  - **C. Both, declared; whichever comes first.** Most control, one more setting.
- **Recommendation:** B for overload, a count for transient errors. Owed items are kept either way.
- **Blocks:** L3 test 8b.

#### Q5 — Approve two small direct dependencies? (DL-382)

- **What is asked:** add `httpdate =1.0.3` (reads the date form of `Retry-After`) and
  `fastrand =2.4.1` (random jitter) to `hylla-llm`.
- **Why it matters:** both already sit in `Cargo.lock` as transitive dependencies. A new direct
  dependency needs your approval.
- **Options:**
  - **A. Approve both.** Standard, tested code.
  - **B. Approve neither.** Jitter comes from the standard library's hasher; the HTTP-date parser is
    written by hand, which is reinventing a standard parser.
  - **C. Approve `httpdate` only.**
- **Recommendation:** A.

#### Q6 — Which chat model and spend cap for the speed run?

- **What is asked:** the speed run (Lane 0 and section 4.2) needs a chat model and a spend cap.
  DL-480 item 4 says Hylla picks no model.
- **Why it matters:** the run spends real money on your OpenRouter key, at least twice per measured
  build.
- **Options:**
  - **A. You name the model and a cap per run.**
  - **B. Use the model already chosen in your settings.** The orchestrator never reads your real data
    dir, so you would need to tell us which one.
- **Recommendation:** A, with an open model stronger than the flash class (DL-478 item 4).

#### Q7 — The provider refuses a unit the declared split size cannot shrink. What then?

**The developer's.** It touches the scope of DL-320 items 1-2 and DL-480 item 7 (HYLLA §4, DL-348
item 11). Posted to him on the board by the orchestrator, recommending C (and D for `reject`).

- **What is asked:** the pre-apply split already cuts every unit longer than the declared size
  (`split.rs:224`, `pipeline.rs:1970`). So when the provider refuses a unit after apply, the
  declared size cannot help. That happens when:
  1. the model's real cap is below the declared size, or its tokenizer counts more tokens per
     character than the local check assumes (`split.rs:50-64`); or
  2. no split size is declared (`pipeline.rs:876-880` returns none).
  Also: a declared `reject` content fallback (`embedding.rs:466-471`, `:975-983`). DL-320 item 2
  calls rejecting an oversized unit a defect, but it is the user's declaration.
- **What happens until he answers:** the run fails loud, the vector stays owed, and the structure,
  every landed vector and every summary stay applied (§2.14 (c)).
- **Why it matters:** DL-320 item 1 forbids Hylla picking a smaller size (a clamp). A new size
  changes the declaration, and so the request digest, so today the same candidate refuses it
  (`IngestDigestConflict`). The only way out today is abandon.
- **Options:**
  - **A. Fail loud; the user abandons and re-ingests.** Simple. **It breaks DL-480 item 7:** "an
    ingest that fails after its structural pass is never discarded". It throws away the structure,
    the landed vectors and every summary in the window. Not recommended.
  - **B. Let the user amend the split size on the applied candidate, for owed offenders only.**
    Keeps everything. But other units stay split at the old size, so the graph differs from a fresh
    ingest at the new size.
  - **C. The user amends the split size; Hylla re-splits the candidate in place, keeping unchanged
    nodes' work.** The graph equals a fresh ingest at the new size. Every node whose bytes and
    dependencies did not change keeps its vector and summary. The largest change: the candidate's
    structure is re-planned inside the checkpoint, and the resume key accepts the amended size.
  - For `reject`: **D.** split anyway (DL-320 item 2 wins), or **E.** keep the terminal rejection
    the user declared.
- **Recommendation: C, and D for `reject`.** C keeps DL-480 item 7 and DL-320 item 1 (the user
  picks the size, never Hylla) and stays deterministic. D follows DL-320 item 2.
- **Blocks:** L1's over-cap outcome past the loud failure: what the failure offers next, and any
  re-split op. L1's fail-loud, owe, keep-everything behaviour does not wait for it.

---

## 6. What this plan did not cover

- The app's TypeScript ingest screens.
- `hylla-enrich` `gate.rs`, `plan.rs`, `scc.rs`; `hylla-concept` `link.rs`, `refine.rs`, `submit.rs`.
- The cost of the storage apply itself, LSP pool startup, and retraction.
- OpenRouter's embedding batch maximum, and whether it sends `x-ratelimit-*` on success.
- **Context7 was not reachable in this revision's session** (only its authenticate tools were
  exposed). Best-practice claims were checked against the primary sources linked above instead.
  Each lane must still cite Context7 at the pinned version before coding (HYLLA §8).
- Whether `get_artifact` reports an applied-but-unfinalized candidate is not read; L1 derives it.
- **B2 gaps, named:**
  - §1 item 14 (unpinned reads see the candidate) is read from the SQL only. No probe was run.
    L1a's first test is that probe.
  - Every ordinary read surface was **not** enumerated: only `get_node` and the shared predicate
    builder were read. L1a lists every read that skips `push_snapshot_predicate`.
  - Whether the MCP enrichment tools and the lagom seal accept a pin above the head is not read.
  - How the shipped enrich workflow is started from an ingest is not traced.
  - Whether the summary vector row written by `apply_enrichment_submit` is stamped with the
    target's `version_start` (so abandon removes it) is inferred from `apply.rs:315-318`, not
    read in the write itself.
  - Whether a candidate re-opens an unsummarised node carried from the base is not read. If it does
    not, that node cannot be summarised in the window (rule 2) and waits for finalize. L1 measures
    how many such nodes a real re-ingest has.
  - The exact owed-set table and the checkpoint's receipt counters under window writes are left to
    L1's design, inside §2.14's rules.
  - **`graph_stats` still counts the window's open rows** (§2.14 (d)), as today. It returns counts,
    not rows. Whether the whole-store dashboard should stop at the published head is not ruled here.
  - **Finalize may wait while enrichment streams (B3).** Finalize needs zero owed vectors stamped
    with the candidate, and window summaries keep adding owed `Summary` rows until their vectors
    land. No work is lost and nothing is published early, but the head may move later than the
    last content vector. L1 and the speed run (§4.2) measure the gap from last content vector to
    finalize; pausing the drive to let finalize run would be a wave (DL-481 item 3), so it is not
    an option.
  - Whether a unit whose region text cannot be read (`split.rs:215-217`, left whole) can reach the
    provider over the declared size is not traced. L1 states it.
- The macOS call for available memory at the pinned `libc =0.2.186` is not verified (L2h).
- The board's R-L5 lane text is not in the tree; this plan assumes R-L5 means "the direct route's
  limiter", as the brief states.
- The shared approval component's absence is by search only, not refuted by a second agent.

---

## Changelog

### Revision 5 (2026-10-04)

- **DL-485 item 3 built in:** an ingest with no declared spend cap is refused before it starts,
  zero mutation and zero calls (§1 item 10, L7). Raising a hit cap needs the developer's approval
  and finishes from the owed set without rework (§2.7, L7). L7 gains the oracles
  `an_ingest_with_no_cap_is_refused_before_it_starts` and `a_raised_cap_finishes_without_rework`,
  and red mutation 4; existing test ingests gain a declared cap in L7.
- **DL-485 item 5 built in:** re-ingest is always incremental and history is never thrown away
  (§2.7, L1 resume). L7 gains `a_reingest_keeps_history` and red mutation 5. Recorded reading:
  abandon clearing an unpublished candidate's owed rows does not break it.
- The developer's open questions are unchanged: Q3 (concepts timing), Q4 (count vs time), Q5
  (dependencies), Q7 (over-cap). This revision does not touch the simple-vs-complex staging choice
  either (it is not written in this file).

### Revision 4 (2026-10-04)

- **L1a hidden set** is now defined by the `Applied` checkpoint: an unpinned read hides rows with
  `version_start` = the candidate and treats rows with `version_end` = the candidate as open. Only
  a **committed** pin above the head is refused. Working-pinned reads and `graph_stats`'
  `At(i64::MAX)` keep today's behaviour, proven by two new tests; the argument rests on
  `ingest_checkpoint.rs:176-182`. New red mutations 2, 4 (the candidate read path's "only while
  `Applied` holds that candidate" guard) and 5 (§2.14 (d), L1a).
- **B3 ruled (orchestrator):** a carried summary whose vector has not landed is `text stored,
  vector owed`, never `Enriched`; finalize waits for every owed vector stamped with the candidate,
  content AND summary (DL-161, DL-320 item 3). New §1 item 15, §2.13 and §2.14 (a) text, L1
  oracle `a_carried_summary_is_owed_not_enriched_until_its_vector_lands` and
  `finalize_refuses_while_a_summary_vector_is_owed`, L1 red mutations 9-10. L4b's
  `an_owed_summary_vector_survives_finalize` is replaced by two tests that match B3, plus red
  mutation 5.
- **B2 (c) restated: fail loud, owe, keep everything.** The in-candidate split was unreachable (the
  pre-apply split already cuts every longer unit). Dropped: the split oracle, the table row, and
  revision 3's L1 mutations 9-10. The over-cap outcome past the loud failure waits on Q7.
- **Q7 is the developer's**, posted on the board. Recommendation changed from A to **C, and D for
  `reject`**; A is marked as breaking DL-480 item 7.
- **New L1 red mutation 11:** a later ingest's close leaves the closed row's owed entries;
  `a_closed_row_owes_nothing` fires. The test runs at the storage seam in L1 and end to end in L4b.
- **Abandon clears the owed-rows table** (new code; L1 red mutation 12; the abandon dump test
  checks it).
- **L1e and L5 run in sequence** (same seam), L1e first. Phase C's second Rust slot may take L4a.
- **L1e mutation 3's test has its own timeout**, so the mutation fails it instead of hanging it.
- **§5.1 item 4:** the step-cap asserts `workflow_run.rs:179` and `common.rs:1852` move to L11;
  L2h keeps `:178` and `:1851`.
- §6 names three new gaps: `graph_stats` counts window rows, finalize may wait while enrichment
  streams, and unreadable-region units in the pre-apply split.

### Revision 3 (2026-10-04)

- **B1 ruled:** the shipped `spawn_concurrency = 4` stays until L2h merges. Its removal, the
  `no_compiled_spawn_cap` oracle, the "restore a compiled 4" red mutation and the inverted asserts
  (`workflow_run.rs:178`, `common.rs:1851`) move from L2 to L2h. L2 now rolls within the shipped
  cap. L11 follows L2h. A merge check is added to the schedule (§2.10, §2.12, §3, §5.1, §5.2).
- **B2 ruled:** enrichment does not wait for finalize. New §2.14: checkpoint-scoped ops, the table
  of writes allowed and refused in the applied window, the owed set, the in-candidate `_N` split,
  and finalize gated on owed content vectors only.
- **New finding:** unpinned reads do not stop at the published head (§1 item 14, read from
  `reads.rs:991` and `:125-129`, not yet probed). New lane **L1a** fixes it before L1.
- **New lane L1e:** the pinned enrichment doors and the early drive start. L1 keeps the vector op,
  the split, the finalize gate and the refused-writes proof.
- **L1** gains B2 tests and red mutations 7-10, and now depends on L1a. **L4b** is re-checked under
  B2, gains two tests and a red mutation, and depends on L1e. **L4a**, **L5**, **L7** and **L12**
  each note how the applied window changes them.
- **Schedule:** A = L1a + L2; B = L1 + L3; C = L1e + L5; D = L4a + L2h, then L4b.
- **Corrected:** revision 2 said the `_N` split was not built. It is (`split.rs`, called at
  `pipeline.rs:1970`); only a split after apply is missing (§5.1 item 6).
- **New question Q7:** what to do when the declared split size cannot fit the provider, and
  whether a declared `reject` fallback also splits.

### Revision 2 (2026-10-04)

- **Q1 ruled** (DL-481 item 1): both compiled caps go; harness agents use adaptive control fed by
  Claude Code's `system/api_retry` lines and an OS ceiling (§2.12). New lane **L2h**.
  `step_concurrency` is replaced by an optional declared step cap (§2.12, L11).
- **Q2 ruled** (DL-320 item 3, DL-481 item 4): text stored at once, "summarised" only with its
  vector (§2.13). L4b is required; option B removed.
- **Blocker 1:** L1's resume key adds a content digest for `allow_dirty` with untracked files and
  for non-git roots, keeps `IngestDigestConflict`, and refuses cheap resume where the key is
  unsound.
- **Blocker 2:** L1 rules `:556` (owe; never discard applied structure) and `:333` (hang after
  apply); both join the §5.1 inversion list. `:270` and `:414` are kept, with the reason.
- **Blocker 5:** the breaker trips only on endpoint statuses (§2.6).
- **Blocker 6:** L3 adds tests 11-17 (a 400, one cut per episode at 100 in flight, return to
  unbounded, `x-should-retry` both ways, breaker both ways) and splits test 8 to match Q4.
- **Blocker 7:** §2.10, L8 and L8f add the TEMPORARY scope (DL-483) and route MCP changes through
  the one shared approval prompt (DL-480 item 6).
- **Blocker 8:** L7, L10 and L11 each have a named failing test and red mutations.
- **Blocker 9:** backoff values corrected. The SDKs use 0.5 s / 8.0 s with 2 retries; the cookbook
  uses a 60 s cap and `stop_after_attempt(6)`; `max_attempts` is now 6. GraphRAG's 7 is confirmed
  in its config docs. URLs are added for every best-practice claim, and Anthropic's acceleration
  limits are cited in §5.2 as the cost of starting unbounded.
