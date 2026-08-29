# Running the e2e specs

`pnpm test:e2e` needs no operator setup: `playwright.config.ts`'s `webServer` array
starts THREE processes, one at a time, each ready before the next.

1. A loopback openai-compat embeddings fixture on `127.0.0.1:4953` — arity only, so the
   tier needs no key and no network.
2. The Rust devserver on `127.0.0.1:4952`, run with `--seed-fixture` and a
   `settings-db` under Playwright's output dir. Readiness is `GET /graph_stats`, so
   ready means the seeding ingest LANDED rather than merely bound.
3. Vite on `localhost:1420` (`strictPort`, `vite.config.ts`), which the specs dial
   through `baseURL`.

The order is load-bearing. The devserver seeds through the real ingest path BEFORE it
binds, so the fixture must already answer by then; and Vite waited on first turns a cold
devserver build into a Vite timeout. A Vite bound to no backend serves an empty state
that reads as a silent false-PASS (HYLLA.md §9).

`127.0.0.1:4952` is a pinned cross-language contract (`SPEC.md` DES-154) because the Rust
bind default and the TypeScript client default are independently compiled constants with
no shared source. Both that default and its override variable `HYLLA_FE_API_ADDR` are
declared in `crates/hylla-fe-api/src/bin/devserver.rs`; the harness overrides neither.

## The devserver refuses to start without an embeddings declaration

The harness declaration is `embeddingsDeclarationEnv` in `app/playwright.config.ts`,
handed to the `webServer` entry that runs the devserver — the only place the harness
devserver's route is declared. The exports below are the equivalent for a devserver run
by hand against a real route.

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

`settings-models.spec.ts` is the one spec that does not use the harness devserver: it
builds and spawns its own backend per worker, against its own loopback fixture, so it
declares its own route with its own width and cap. Rust-side tests get theirs from
`hylla_test_support::embed_content_declaration`, which emits TOML rather than `HYLLA_`
env leaves and never reaches this harness.
