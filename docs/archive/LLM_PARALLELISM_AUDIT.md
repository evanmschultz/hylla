> **HISTORICAL — NOT AUTHORITATIVE — DO NOT CITE.** Archived 2026-08-09 (DL-203) for provenance
> only. Nothing here is current state. Authorities: `SPEC.md` (normative) ·
> `docs/MVP_DECISIONS_LOG.md` (ratified intent) · `docs/HANDOFF.md` (current state) ·
> `docs/CASCADE_METHODOLOGY.md` (process).

# LLM Parallelism & Resilience Audit

Read-only audit of the LLM, ingest, and doc paths, 2026-07-07. Every claim below was verified
against the actual file contents at the cited lines (workspace HEAD `516868b`).

---

## Q1 — Auth in `openai_compat.rs`: **NO, there is no API-key / Authorization support at all**

The adapter struct carries exactly three fields — no key, no header map, no auth of any kind:

```rust
// crates/hylla-llm/src/openai_compat.rs:20-26
pub struct OpenAiCompat {
    client: reqwest::Client,
    base_url: String,
    model: String,
}
```

The constructor is `OpenAiCompat::new(base_url, model)` with `reqwest::Client::new()`
(`openai_compat.rs:31-37`). Both request paths send bare JSON POSTs with no auth header:

- `embed`: `self.client.post(&url).json(&body).send()` — `openai_compat.rs:103-108`
- `generate`: identical shape — `openai_compat.rs:156-161`

A workspace-wide grep for `api_key`, `Authorization`, `Bearer`, `bearer_auth`, `OPENAI` across
`crates/**/*.rs` returns **zero hits**. `hylla-config` has no LLM section either — its modules are
`cascade.rs`, `layers.rs`, `provenance.rs`, `thresholds.rs` only; the sole LLM-adjacent config is
`ThresholdTable` (`crates/hylla-config/src/thresholds.rs`).

**Pointing it at api.openai.com would take:** the URL is already parameterizable (the MCP tool
passes `params.embed_base_url` / `params.judge_base_url` straight in —
`crates/hylla-mcp/src/tools/concepts.rs:264-265`), so the ONLY missing piece is the
`Authorization: Bearer <key>` header. Concretely: an `Option<String>` (or a
`secrecy::SecretString`) field on `OpenAiCompat`, a `with_api_key` constructor or builder,
`.bearer_auth(key)` on both `.post(...)` chains, and key sourcing through `hylla-config`
(the sole `std::env` reader per project rules — see the fix sketch below).

## Q2 — Concurrency of LLM calls: **NO, nothing is fanned out; judge calls are strictly sequential**

**Complete call-site inventory** (grep for `Embedder|ChatModel|AnalogyJudge` across all crates):
the only production users are `hylla-concept` (`analogy/prefilter.rs`, `analogy/verdict.rs`,
`handlers/link.rs`) and `hylla-mcp` (`tools/concepts.rs`). `hylla-enrich` makes **no LLM calls
at all** (agent-driven enrichment — no `Embedder`/`ChatModel` imports anywhere in
`crates/hylla-enrich/src/`), and neither do `hylla-cli` / `hylla-fe-api`. The single end-to-end
entry point is the MCP tool `hylla_link_corpus` → `run_link_corpus`
(`crates/hylla-mcp/src/tools/concepts.rs:245-290`) → `link_corpus`
(`crates/hylla-concept/src/handlers/link.rs:87-167`).

**Embeddings:** one single batched HTTP request for the whole concept set — all summaries in one
`embed` call (`prefilter.rs:157-158`: `let embeddings = embedder.embed(&summaries).await?;`).
Not parallelized, but it is one request, so latency is one round-trip. There is no chunking:
a 10k-concept corpus becomes one giant request body with no size cap.

**Judge calls: per-pair sequential await-in-a-loop.** The quoted loop:

```rust
// crates/hylla-concept/src/analogy/verdict.rs:103-128
pub async fn judge_pairs(
    judge: &dyn AnalogyJudge,
    pairs: &[(ConceptCard<'_>, ConceptCard<'_>)],
    judge_threshold: f64,
) -> Result<VerdictOutcome, LlmError> {
    let mut outcome = VerdictOutcome::default();
    for (a, b) in pairs {
        let verdict = judge.judge(a, b).await?;
        ...
    }
    Ok(outcome)
}
```

One LLM chat completion at a time; the `?` also means the **first** transient failure aborts the
entire batch and discards every verdict already obtained (documented as intentional at
`verdict.rs:98-102`, but combined with zero retry it makes long batches fragile).

**Storage lookups in the mint loop are also sequential:** `link.rs:131-153` awaits
`lookup_existing_edge(store, ...)` once per accepted pair inside a plain `for` loop
(`link.rs:143`).

**No `JoinSet`, `Semaphore`, `buffer_unordered`, or `join_all` exists anywhere in the LLM path.**
A workspace grep finds no concurrency primitives on the LLM/concept/mint paths at all.

## Q3 — Retry / backoff / timeouts: **NO retry, NO Retry-After, NO request timeout on the HTTP path**

- Workspace grep for `retry|backoff|Retry-After` (case-insensitive) finds **nothing** on the
  HTTP/LLM path — no retry, no backoff, no Retry-After handling. Nothing in `hylla-llm`,
  `hylla-concept`, or `hylla-mcp` retries anything.
- A 429/5xx maps directly to `LlmError::Status { status, body }` and propagates
  (`openai_compat.rs:116-121` and `:169-174`); no status is treated as retryable and the
  `Retry-After` header is never read (no header inspection exists at all — the response is
  consumed as `status` + `text` only).
- The client is `reqwest::Client::new()` (`openai_compat.rs:33`) — **no
  `ClientBuilder::timeout(...)` anywhere** (grep for `timeout` in `crates/hylla-llm/src` matches
  only a doc-comment word in `traits.rs:20`). reqwest's default has no total request timeout, so a
  hung Ollama/OpenAI connection stalls `link_corpus` (and the MCP tool call above it) indefinitely.

## Q4 — Ingest parallelism: **file-serial end to end; rayon is declared but never used; one ChangeSet per repo**

**rayon:** wired at `crates/hylla-ingest/Cargo.toml:18` (`rayon = { workspace = true }`, pinned at
root `Cargo.toml:45`), but `grep -rn rayon crates/hylla-ingest/` matches **only the Cargo.toml
line** — zero `.rs` uses. It is a dead dependency today.

**Parsing + building are strictly file-serial.** The pipeline loop:

```rust
// crates/hylla-ingest/src/pipeline.rs:165-185
for file in &walked {
    match runner::run_file(&self.parser, &reader, self.doc_loader.as_ref(),
                           &self.blobs, &artifact, version, file).await? {
        FileOutcome::Built(out) => { nodes.extend(out.nodes); edges.extend(out.edges); ... }
        FileOutcome::Skipped(skip) => skipped.push(skip),
    }
}
```

`run_file` does parse (`parser.parse_file`, synchronous CPU work on the async thread —
`crates/hylla-ingest/src/runner.rs:137-143`, no `spawn_blocking`) then build, one file at a time.
The `?` on `run_file` also aborts the whole repo ingest on the first failing file.

**Apply batching: exactly ONE `ChangeSet` per repo ingest**, accumulated across all files and
landed in a single `storage.apply(cs)` (`pipeline.rs:188-194`), followed by one
`upsert_artifact` (`pipeline.rs:196-205`). On the libsql adapter that apply is one
`TransactionBehavior::Immediate` libsql transaction
(`crates/hylla-storage-libsql/src/apply.rs:85-88`), with evictions ordered before inserts inside it
(`apply.rs:94-110`) — a true single-writer atomic batch.

**Ordering invariants (what must stay ordered vs. what could parallelize):**

- *Within one file — MUST stay ordered.* `CodeBuilder::build_file` is two sequential passes with
  hard parent-before-child data dependencies: pass 1 builds each block's content-anchor chain
  from its PARENT's already-computed chain ("`ids::nest` + source-order iteration guarantee a
  parent's index always precedes its children's" — `crates/hylla-ingest/src/builder/code.rs:156-160`,
  loop at `:169-201`), and pass 2 reads `resolved_segments[p]` / `resolved_ids[p]` for the parent
  (`code.rs:216-221`). The per-file `SlugDeduper` is explicitly order-sensitive
  ("`dedup.next` must run exactly once per block, in ascending source-index order" —
  `code.rs:207-212`).
- *Across files — independent, parallelizable.* Slug-registry reads go through
  `StorageNodeLookup` over the storage port (`pipeline.rs:77-90`) and only ever see
  **previously committed** graph state: the current run's nodes are not visible until the single
  end-of-run `apply`, so no file's build can observe another in-flight file's output. Anchor IDs
  are file-rooted (`code.rs:179-189` chains start at `file_segment`), so files never contend on
  a slot. The forward-only version guard runs once, before the walk (`pipeline.rs:139-148`).
- *bage parsing is parallel-safe as-is.* `bage::parser::Adapter` holds only an immutable
  `HashMap<Lang, ts::Language>` (`bage/main/src/parser.rs:289-291`) and constructs a **fresh
  `ts::Parser` per `parse` call** (`parser.rs:339-349`, `:352-364`, `&self` receiver), matching
  the one-parser-per-thread tree-sitter rule. `FileParser` is built once per pipeline
  (`pipeline.rs:104`, `:122`) and `parse_file(&self, ...)` (`parser.rs:121`) is shareable.
- *The apply MUST remain a single ordered writer.* libsql is a single-connection
  single-writer (`Immediate` transaction, one `self.conn`); parallelizing applies per-file would
  both break the repo-atomic ChangeSet ruling and serialize on the writer anyway. Parallel
  parse/build feeding ONE accumulated ChangeSet (or a few large sub-batches applied sequentially)
  is the correct shape.

## Q5 — Doc path: **YES, per-page pdfium render/text is serial — and pdfium cannot be page-parallelized in-process anyway**

The per-page loop is serial, deliberately synchronous while FFI handles are live:

```rust
// crates/hylla-doc/src/loader.rs:159-167
let document = self.pdfium.load_pdf_from_byte_vec(bytes, None)?;
let mut rendered = Vec::new();
for (index, page) in document.pages().iter().enumerate() {
    let png = render_page_to_png(&page, &config)?;
    let text = extract_page_text(&page)?;
    rendered.push((index, png, text));
}
drop(document);
```

followed by a second serial loop of per-page blob `put` awaits (`loader.rs:170-177`).

**Thread-safety check (pdfium-render 0.9.2 docs, read from the vendored crate source):** the
README's Multi-threading section states: "Pdfium makes no guarantees about thread safety and
should be assumed _not_ to be thread safe. The Pdfium authors specifically recommend that
parallel processing, not multi-threading, be used to process multiple documents simultaneously"
and, of the opt-in `thread_safe` feature, "locking access to Pdfium behind a mutex … has the
effect of sequencing all calls to Pdfium as if they were single-threaded … **This approach offers
no performance benefit**" (`pdfium-render-0.9.2/README.md:210-212`; feature listed at `:226`).
Hylla does **not** enable `thread_safe` (`grep thread_safe crates/hylla-doc/Cargo.toml Cargo.toml`
→ no matches), and the library binds into a process-global `OnceCell`
(`pdfium-render-0.9.2/src/pdfium.rs:49-53`; bind-once documented at
`crates/hylla-doc/src/loader.rs:122-126`).

**Verdict:** in-process page-parallel *rendering* is NOT a viable fix — pdfium calls would just
serialize behind a mutex (or crash without one). What CAN legitimately overlap: (a) the PNG
*encoding* half of `render_page_to_png` (pure `image`-crate work) once the bitmap is copied out
of pdfium, (b) the per-page blob `put`s (`loader.rs:170-177`), and (c) whole-document parallelism
across OS *processes* (pdfium's own recommendation), which is out of scope for a single ingest
run today.

---

## What a fix would entail (design sketch only — no code changed by this audit)

### F1. `api_key` wiring through hylla-config env-name indirection

- `crates/hylla-llm/src/openai_compat.rs`: add `api_key: Option<String>` to `OpenAiCompat`,
  a `new_with_key` (or builder) constructor, and conditionally chain `.bearer_auth(k)` on both
  `.post(...)` sites (`:103-108`, `:156-161`). Never log or Debug-print the key.
- `crates/hylla-config/src/`: a small `llm.rs` layer entry — `embed_base_url`, `embed_model`,
  `judge_base_url`, `judge_model`, and `api_key_env: Option<String>` (env-NAME indirection: the
  config names the variable, e.g. `OPENAI_API_KEY`; `hylla-config`, the sole `std::env` reader,
  resolves it fail-loud with provenance). Secrets stay out of config files per the Safety rules.
- `crates/hylla-mcp/src/tools/concepts.rs:264-270`: thread the resolved key into the two
  `OpenAiCompat` constructions (params gain an optional `api_key_env`, or the server carries a
  pre-resolved LLM config).
- **Effort:** 3 files core (~60-90 LOC) + config layer/provenance tests (~100 LOC) + fixture-server
  tests asserting the header is/isn't sent (~40 LOC).

### F2. Bounded judge fan-out (tokio Semaphore + JoinSet)

- `crates/hylla-concept/src/analogy/verdict.rs`: rework `judge_pairs` — wrap the judge in an
  `Arc`, acquire an `Arc<Semaphore>` permit (concurrency from config, default ~4-8 for Ollama,
  higher for hosted APIs) per pair, spawn into a `JoinSet`, tag each task with its pair index so
  accepted/rejected ordering stays deterministic on collect. Keep abort-on-first-error semantics
  by `join_set.abort_all()` on the first `Err` — or better, return partial results + a typed
  "judged N of M" report (fits §1.1.22 explicit-reporting). Requires `AnalogyJudge` call sites to
  be `Send + 'static`-friendly (trait objects behind `Arc<dyn AnalogyJudge>` — signature change
  ripples to `link_corpus` and the MCP tool).
- Optionally parallelize the per-pair `lookup_existing_edge` loop in
  `crates/hylla-concept/src/handlers/link.rs:131-153` the same way (or batch it into one
  `EdgeQuery` with multiple pairs if the storage capability grows one).
- Chunk the single giant `embed` request (`prefilter.rs:157-158`) into config-sized batches
  (e.g. 64 summaries) fanned out under the same semaphore, with an explicit
  order-preserving reassembly.
- **Effort:** 2-3 files, ~120-180 LOC (+ ~80 LOC tests using the existing loopback fixture-server
  pattern with a concurrency-observing spy counter).

### F3. Retry/backoff with Retry-After, plus a client timeout

- `crates/hylla-llm/src/openai_compat.rs` (or a new `retry.rs` in `hylla-llm`): a small
  `send_with_retry` wrapper around both POST sites — retry on connect/transport errors, 408/429,
  and 5xx; **never** on 4xx-other or decode errors. Exponential backoff: ~200ms base, x2 per
  attempt, full jitter, cap ~5s, max ~4-5 attempts; if the response carries `Retry-After`
  (seconds or HTTP-date), honor it as the floor for that sleep. Surface the attempt count in the
  final `LlmError` so failures are diagnosable, not silent.
- Build the client with `reqwest::ClientBuilder::timeout(...)` (config-sourced, e.g. 120s for
  chat, 60s for embeddings) and a `connect_timeout` (~10s) at `openai_compat.rs:33`.
- **Effort:** 1-2 files, ~100-150 LOC + ~80 LOC of fixture-server tests (a multi-response
  fixture server variant: reply 429-with-Retry-After then 200).

### F4. Parallel parse/build with batched single-writer applies

- `crates/hylla-ingest/src/pipeline.rs:165-185`: replace the serial loop with bounded concurrency
  over files — either (a) `tokio::task::spawn_blocking` per file for the parse (CPU-bound
  tree-sitter work currently blocking the async thread) feeding the async build, under a
  `Semaphore` sized to `num_cpus`, collected via `JoinSet`; or (b) actually use the
  already-declared rayon for the pure parse stage (`FileParser::parse_file` is `&self` and bage's
  `Adapter::parse` makes a fresh `ts::Parser` per call — `bage/main/src/parser.rs:352-364` — so a
  shared `FileParser` across rayon workers is sound), bridging results back to the async build.
  Per-file `build_file` internals stay sequential (parent-before-children + `SlugDeduper` order,
  `code.rs:156-160`, `:207-212`) — parallelism is strictly ACROSS files, which is safe because
  registry lookups only see prior-committed state (`pipeline.rs:77-90`).
- Keep ONE repo-level `ChangeSet` + single `apply` (the atomicity ruling and the libsql
  single-writer both demand it). If peak memory on huge repos becomes a concern, the relaxation
  is a few large ordered sub-batches applied sequentially — never concurrent applies.
- Decide error policy explicitly: today the first bad file aborts the repo (`pipeline.rs:175`);
  a parallel version must either cancel all in-flight tasks on first error (preserving today's
  semantics) or collect per-file failures into the report (fail-loud, more useful — but a
  behavior change to rule on).
- **Effort:** mainly `pipeline.rs` (~80-120 LOC) + deterministic-output tests (~60 LOC); rayon
  either gets used here or should be dropped from `crates/hylla-ingest/Cargo.toml:18`.

### F5. Doc path (limited by pdfium)

- Do NOT page-parallelize pdfium render/text extraction in-process
  (README.md:210-212 — mutex-sequenced, "no performance benefit").
- Cheap wins only: overlap the per-page blob `put`s (`loader.rs:170-177`) with a small `JoinSet`
  (order restored by index), and if profiling shows PNG encode dominates, split
  `render_page_to_png` so the pdfium bitmap copy stays serial but `image` encoding runs on
  `spawn_blocking`/rayon. **Effort:** 1-2 files, ~40-80 LOC. Anything more means
  multi-process pdfium, a separate design.
