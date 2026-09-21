# Running the e2e specs

`pnpm test:e2e` runs with no operator setup: `playwright.config.ts`'s `webServer` array
starts THREE processes, one at a time, each ready before the next. Two specs need a corpus
it does not create and skip by name — see below.

1. A loopback openai-compat embeddings fixture on `127.0.0.1:4953` — arity only, so the
   tier needs no key and no network.
2. The Rust devserver on `127.0.0.1:4952`, run with `--seed-fixture`,
   `--seed-concepts fixtures/e2e-seed-concepts.json`, and a `--settings-db` and
   `--work-db` under Playwright's output dir. Readiness is
   `GET /graph_stats`, so ready means the seeding ingest LANDED rather than merely bound.
3. Vite on `localhost:1420` (`strictPort`, `vite.config.ts`), which the specs dial
   through `baseURL`.

The order is load-bearing. The devserver seeds through the real ingest path BEFORE it
binds, so the fixture must already answer by then; and Vite waited on first turns a cold
devserver build into a Vite timeout. A Vite bound to no backend serves an empty state
that reads as a silent false-PASS (HYLLA.md §9).

## The kanban board reads the work graph, so its runs must be projected

The board is a read of `work.db` with columns from the declaration in `settings.db`;
the event log supplies run status only. A run logged but never projected does not show.
`tests/global-setup.ts` seeds once, after the devserver is up, in two out-of-process steps:

```sh
cargo run -p hylla-workflow --example kanban_demo -- <settings.db>
cargo run -p hylla-fe-api --features devserver --bin devserver -- \
  --project-logged-runs --settings-db <settings.db> --work-db <work.db>
```

`kanban_demo` drives three real engine runs into the event log (`wf-complete`,
`wf-failed`, `wf-inflight`); `--project-logged-runs` projects every logged run the work
graph lacks through the runtime's own projection, then exits without serving. Both paths
reach the specs as `HYLLA_SETTINGS_DB` and `HYLLA_WORK_DB`; either unset skips the seed
and the live-update leg. That leg re-runs the same two steps mid-test, in the desktop
project only: `kanban_demo`'s event ids carry no entropy, so two seeders on one
`settings.db` in the same millisecond collide.

## The accessibility scan, and why it carries its own control

`a11y.spec.ts` runs axe over `/graph.html` at all three breakpoints, pinned to the seeded
fixture scope.

It ships with a **firing control**: a second test strips one real button's accessible name,
watches the same assertion go red naming `button-name`, restores it, and watches it go green.
A scanner nobody has watched fail might be checking nothing.

What axe can and cannot see:

- **Sees** — contrast, missing names and roles, broken markup. Roughly a quarter of WCAG.
- **Cannot see** — whether a name is meaningful, whether a flow completes by keyboard,
  anything inside the Cosmos canvas (one opaque node), or any dyslexia metric:
  line length, line height, font weight, progressive disclosure.

A green run means "no broken markup". It is never acceptance for a surface (RULE ZERO §3).

One violation is known and annotated `test.fail` at tablet and desktop: the artifact row's
muted text reads 4.13:1 over its own active background, against a 4.5:1 floor. The row is not
laid out at 375px, so mobile is genuinely clean. Fixing the token turns the run **red for
passing** — delete the annotation then.

## A failure leaves a trace, and the next run does not eat it

Every run gets its own `test-results/run-<timestamp>/`, and a test that FAILS leaves
`trace.zip` in its subdirectory there:

```sh
pnpm exec playwright show-trace test-results/run-<timestamp>/<test-dir>/trace.zip
```

Playwright empties `outputDir` before each run, so the per-run directory is what lets an
intermittent failure still be read after the next run has started. The five most recent
survive; older ones are pruned when a run starts. Tracing is not retry-gated, so nothing
retries to produce it and no intermittent red is turned green. Screenshots are off — the
trace carries DOM snapshots, network and sources, which is what a timeout is read from.

## Reuse is declared, never inferred from a socket

By default the harness starts all three. If one of those ports is already bound the run
ABORTS naming the port, rather than adopting a server nobody declared — a stale dogfood
devserver on `4952` holds a different corpus, and a tier that silently gates on it is the
same false-PASS as a binding-less Vite, one layer out.

`HYLLA_E2E_REUSE_SERVER=1` opts in, and the config prints a `DECLARED REUSE` line naming
the ports it will adopt. That is the inner loop for re-running one spec against a warm
devserver, and the only way to run the two fixture-pinned specs below. Any other spelling,
including unset and the `0` that `test:e2e:graph-scale` pins, refuses reuse.

## The harness supplies a backend, not the dogfood corpus

`--seed-fixture` ingests `fixtures/e2e-seed` as `hylla-fixture/e2e-seed@main`, and
`--seed-concepts` writes the concept groups `fixtures/e2e-seed-concepts.json` declares over it
(`concept-groups.spec.ts`). Specs
that deep-link `/graph.html` with no scope take the largest artifact and run against that.

That fixture is a committed, dependency-free crate carrying its own `[workspace]`, and it has
to be. Ingest is language-server-first and the server reads a COPY of the ingest root alone,
so a real workspace member seeds a copy whose manifest inherits keys no workspace supplies and
names dependencies no network can fetch — the server never loads a project and the seed runs
out its deadline instead. The same rule binds every spec that provisions its own artifact: a
synthesised tmp tree needs a standalone manifest written into it.

It is deliberately NOT `fixtures/foundation`. That tree is ruled a moving target (DL-348 item
10), so a browser tier pinned to it would go red on work meant to move it.

`search.spec.ts` and `graph-scale.spec.ts` pin `hylla@main` — the DL-104 fixture
(`docs/fixtures/FE3B_E4C0_FIXTURE.json`), 283 MB, gitignored, not reproducible by the harness.
`corpus-scope.ts` asks `GET /artifacts` and SKIPS those specs naming the absent scope, so the
tier stays runnable on a clean machine and a default green run is not read as evidence for
them. An unreachable backend throws instead of skipping.

To actually run them, serve the fixture and reuse it — never with `--seed-fixture`, which would
ingest into the SHA-pinned fixture and destroy the identity `graph-scale.spec.ts` asserts:

```sh
cargo run -p hylla-fe-api --features devserver --bin devserver -- \
  --db .hylla/dogfood-fe3b-e4c0.db --settings-db <isolated-settings.db>
HYLLA_E2E_REUSE_SERVER=1 pnpm test:e2e
```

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

export HYLLA_DATA_DIR=/tmp/hylla-e2e-data

cargo run -p hylla-fe-api --features devserver --bin devserver -- --seed-fixture
```

`HYLLA_DATA_DIR` is not optional for `--seed-fixture`. Ingest is language-server-first and a
server is rooted at a COPY under that dir, never at the checkout it reads — a server writes into
the tree it is rooted at. Undeclared, the devserver holds no root and `--seed-fixture` refuses.

Any openai-compat route works (a local Ollama at `http://127.0.0.1:11434/v1` with
`auth_mode = "none"` needs no key). `EMBEDDING_DIM` must match the model's real
output width: it renders the corpus vector index, and a reopened corpus at a
different width fails loud.

## Choosing the cap

`fallback_policy = "split"` defers rather than splitting, so one over-cap node aborts
the whole ingest — `max_input_tokens - margin` must clear the largest node in whatever
tree is seeded. The shipped `fixtures/e2e-seed` tree clears the harness cap with room
to spare; a spec that points an ingest at something bigger owes its own check.
`fallback_policy = "reject"` completes
instead, at the cost of persisting the over-cap node with a reported rejection and
no vector, which leaves a seeded corpus the vector-search specs assert against
missing its largest node.

`--db <path>`, `--settings-db <path>` and `--work-db <path>` persist the corpus, settings
and work graph across restarts; without them each is in-memory and every restart needs
re-seeding.

`settings-models.spec.ts` is the one spec that does not use the harness devserver: it
builds and spawns its own backend per worker, against its own loopback fixture, so it
declares its own route with its own width and cap. Rust-side tests get theirs from
`hylla_test_support::embed_content_declaration`, which emits TOML rather than `HYLLA_`
env leaves and never reaches this harness.
