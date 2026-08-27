# Running the e2e specs against the live devserver

Playwright's `webServer` starts Vite only. The specs in this directory dial a Rust
devserver on `127.0.0.1:4952` (override with `HYLLA_FE_API_ADDR`), started
out-of-band by the operator. No devserver = `ECONNREFUSED`, not a product failure.

## The devserver refuses to start without an embeddings declaration

Hylla chooses no provider, model, dimension, cap, or fallback. `models.embed_content`
plus the `[providers.<name>]` table it routes to are resolved at startup; any absent
leaf is a typed reject before storage opens, because a corpus with no vector index
has nowhere for an embedding to land. Declare it in a config file or as `HYLLA_`
env leaves (`__` = `.`).

```sh
export HYLLA_MODELS__EMBED_CONTENT__MODEL=openrouter/openai/text-embedding-3-small
export HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM=1536
export HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS=32768
export HYLLA_MODELS__EMBED_CONTENT__MARGIN=0
export HYLLA_MODELS__EMBED_CONTENT__TOKENIZER=cl100k_base
export HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY=split
export HYLLA_PROVIDERS__OPENROUTER__BASE_URL=https://openrouter.ai/api/v1
export HYLLA_PROVIDERS__OPENROUTER__AUTH_MODE=api_key
export HYLLA_PROVIDERS__OPENROUTER__KEY_ENV_VAR=OPENROUTER_API_KEY
export HYLLA_PROVIDERS__OPENROUTER__TIMEOUT_MS=30000
export HYLLA_PROVIDERS__OPENROUTER__CONNECT_TIMEOUT_MS=5000

cargo run -p hylla-fe-api --features devserver --bin devserver -- --seed-fixture
```

Any openai-compat route works (a local Ollama at `http://127.0.0.1:11434/v1` with
`auth_mode = "none"` needs no key). `EMBEDDING_DIM` must match the model's real
output width: it renders the corpus vector index, and a reopened corpus at a
different width fails loud.

## Choosing the cap

`--seed-fixture` ingests `crates/hylla-model/src`, whose largest node measures
13884 cl100k tokens. `fallback_policy = "split"` defers rather than splitting, so
one over-cap node aborts the whole ingest — `max_input_tokens - margin` must clear
the largest node in whatever tree is seeded. `fallback_policy = "reject"` completes
instead, at the cost of persisting the over-cap node with a reported rejection and
no vector, which leaves a seeded corpus the vector-search specs assert against
missing its largest node.

`--db <path>` and `--settings-db <path>` persist the corpus and settings across
restarts; without them both are in-memory and every restart needs re-seeding.

The in-test declaration lives in `hylla_test_support::embed_content_declaration`,
routed to a loopback echo endpoint so nothing in CI needs a key or a network.
