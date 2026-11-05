# Running the e2e specs

`pnpm test:e2e` runs with no operator setup: `playwright.config.ts`'s `webServer` array
starts THREE processes, one at a time, each ready before the next. Two specs need a corpus
it does not create and skip by name — see below. Ports below are the main checkout's; other
worktrees shift them (see "Many worktrees").

1. A loopback openai-compat embeddings fixture on `127.0.0.1:4953` — arity only, so the
   tier needs no key and no network.
2. The Rust devserver on `127.0.0.1:4952`, run with `--seed-fixture`,
   `--seed-concepts fixtures/e2e-seed-concepts.json`,
   `--seed-board fixtures/e2e-seed-board.json`, and a `--settings-db` and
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

## New attachments are saved only inside the devserver's open folder

The desktop saves a new file only inside a folder the person opened. The devserver has no
file browser, so it is told its folders with `--open-folder <dir>`, repeatable; with none,
every new attachment is refused. `playwright.config.ts` declares one per run, in the
system's temporary folder (never this checkout, so a project made there is in no git
repository unless the spec makes it one), and exports it as `HYLLA_E2E_OPEN_DIR`. A spec
that adds files makes its projects there.

Each checkout has its own parent for these folders, `hylla-e2e-open/<checkout>-<hash>`
in the temporary folder (`tests/e2e-open-root.ts`). A run keeps its checkout's newest
five and deletes the rest, so it never deletes a folder another lane's run is using.

## The accessibility scan, and why it carries its own control

`a11y.spec.ts` runs over the app window `/` and the dev-only graph route `/graph.html` at all three
breakpoints, pinned to the seeded fixture scope.

**Every test states its scope, and the scope is the claim.** Two kinds, and the difference
is the whole design:

- **Region scope** narrows the SURFACE — the welcome pane, asserted clean on the full
  WCAG A/AA tag set.
- **Rule scope** narrows the PROPERTY and then holds for the WHOLE window — every control
  has an accessible name and a valid role; no contrast violation anywhere.

A whole-window scan on every rule at once is what a previous attempt asserted, never ran,
and left red on violations it did not own. Shrink the claim, not the surface.

It ships with a **firing control**: a test strips one real button's accessible name, watches
the same assertion go red naming `button-name`, restores it, and watches it go green. A
scanner nobody has watched fail might be checking nothing.

`a11y-settings.spec.ts` and `a11y-phone.spec.ts` hold the other surfaces to the whole-page
claim — every WCAG A/AA rule plus 2.2 target size, in light AND dark:

- **Settings**: every tab, every pairing state, the Allow/Deny prompt, and a Tab walk.
- **Phone**: pair, refused, connecting, locked, link lost and unreadable, at 375 and 430
  wide. The spec starts its own `vite --mode mobile`, so the phone build is what is judged.
- Native answers no devserver route serves (the phone link, the lock) come from typed
  fixtures in `a11y-ipc.ts`: these judge RENDERING, never native behaviour.

**Axe judges contrast only on screen.** Below the fold it says "incomplete" and passes. So
`judgePage` (`a11y-scan.ts`) grows the viewport to the whole page first and fails on any
contrast axe could not judge. A control plants a grey line below the fold and watches the
verdict miss it unrevealed and catch it revealed. Lone symbol glyphs (ⓘ, ⌘) are the one
thing axe never judges; they are listed, not passed.

A page taller than one 16,000px pass is judged in overlapping slices. A control pads a tab
past that height, plants a grey line at its bottom, and watches the first pass miss it and
the slices catch it. A region nobody can see, such as a closed licence list, is left out.

Hosted CI runs none of this. It runs the jsdom tier through `frontend-unit`, on every push,
and so does the local gate:

- `src/a11y-surfaces.test.tsx`: the settings shell, every pairing state, the phone screens.
- `src/settings/a11y-sections.test.tsx`: every settings section, and each form it opens.
- Names, roles and ARIA wiring only. It also fails a field named only by its placeholder
  or title, which axe accepts.

What axe can and cannot see:

- **Sees** — contrast, missing names and roles, broken markup. Roughly a quarter of WCAG.
- **Cannot see** — whether a name is meaningful, anything inside the Cosmos canvas (one
  opaque node), or any dyslexia metric: line length, line height, font weight,
  progressive disclosure.

**Covered here by real key presses, because axe cannot see them:** Tab reachability from the
top of the document, focus ORDER against DOM order, and a rendered focus indicator at every
stop. Focus arrives by `Tab`, never `.focus()` — `:focus-visible` keys on HOW focus was
given, so a programmatic focus can leave the indicator unrendered and the check green on a
broken default. `target-size` is WCAG 2.2, invisible to the 2.1 tag set, so it is named as a
rule.

A green run is never acceptance for a surface (RULE ZERO §3). The main-window screenshot
each run writes to `main-window.png` is there to be opened.

**Contrast debt is a ratchet, not an allowlist.** `KNOWN_CONTRAST_DEBT` is empty at every
breakpoint, so the test currently asserts zero. It stays a list so that the honest move —
pin a violation WITH its measured ratio — is available to someone who cannot fix one, rather
than the dishonest one: deleting the test or shrinking its scope until it passes. Entries
only ever leave.

One node is **excluded and that exclusion is a finding**: sonner's toast body is #929293 on
#ffffff = 3.1:1. It is out because it RACES — the toast auto-dismisses, so it lands in the
scan at some viewports and not others. Owed a fix at the Toaster component, where it will be
deterministic to assert. The welcome screen itself no longer raises one, so on that surface
the exclusion is now DEFENSIVE rather than load-bearing.

## A failure leaves a trace, and the next run does not eat it

Every run gets its own `test-results/run-<timestamp>/`, and a test that FAILS leaves
`trace.zip` in its subdirectory there:

```sh
pnpm exec playwright show-trace test-results/run-<timestamp>/<test-dir>/trace.zip
```

Playwright empties `outputDir` before each run, so the per-run directory is what lets an
intermittent failure still be read after the next run has started. When a run starts it
keeps the five newest runs, plus the five newest older runs that hold a failed test's
`trace.zip` or `pw-protocol.log`, and deletes the rest. One `pnpm test:e2e` makes a run per
config, so a count of runs alone would delete a failure within a few runs. A lane's
`test-results` goes with its worktree when the lane is reaped: copy a failure you still
need to a `hylla-evidence-*` folder first. Tracing is not retry-gated, so nothing
retries to produce it and no intermittent red is turned green. Screenshots are off — the
trace carries DOM snapshots, network and sources, which is what a timeout is read from.

### The protocol capture: `E2E_PROTOCOL_CAPTURE=1`

Declared, a failed test also leaves `pw-protocol.log` beside its trace: the browser protocol
messages from just before it ended, and the input of any `JSON.parse` that failed with no
code to catch it, such as a message the browser pipe cut short.

```sh
E2E_PROTOCOL_CAPTURE=1 pnpm test:e2e
```

- **Off unless declared.** It costs wall time on every run, passing tests included, so a
  normal lane run and the gate's tiers leave it off. `1` is on; `0`, empty or unset is
  off; any other value fails the run at its start.
- **Not under `HYLLA_`**: the product reads every `HYLLA_` variable as its own
  configuration, and the gate's tooling sets this one.
- **Declared on** for the gate's flake re-runs (`cargo xtask gate-flakes` declares it on each
  Playwright re-run: `E2E_PROTOCOL_CAPTURE` in `xtask/src/gate_flakes.rs`) and for the
  nightly full set (the `Checks` step of `.github/workflows/e2e-full.yml`; `cargo xtask
  ci-job lint` holds it there, and off in `ci.yml`'s e2e job).
- **An armed run says so on its first line**: `[hylla-e2e] PROTOCOL CAPTURE ARMED
  (E2E_PROTOCOL_CAPTURE=1): …`.
- The config turns on Playwright's `DEBUG=pw:protocol` log for its workers
  (`armDeclaredCapture`, `tests/e2e-failure-evidence.ts`). Each worker takes those lines off
  stderr into a buffer for its current test, so a passing test prints and keeps none. Your
  own `DEBUG` namespaces stay; with the capture declared, `pw:protocol` lines go to the
  capture, not to stderr.
- **A worker whose arming misses its declaration fails to load its specs**: declared with no
  config arming it, armed with no declaration, or armed with no `pw:protocol` in `DEBUG`.
- **What is kept**: a failed test, its fixtures, its `beforeEach`/`afterEach`, a timeout, and a
  failed `beforeAll` or `afterAll` (a worker fixture keeps those, since a hook gets worker
  fixtures only).
- **Not kept: a worker that dies.** No teardown runs. A `process.exit` mid-test prints
  `[hylla-e2e] NO PROTOCOL CAPTURE: this worker exited (code N) while "<test>" ran …`. A worker
  killed outright (a signal, out of memory, a native crash) prints nothing; Playwright's
  "worker process exited unexpectedly" is then the only record.
- **Not kept: an `afterAll` that fails after a failing test.** That test's capture is
  written when the test ends, before the hook runs, so the hook's messages are not in it.
- Bound: the newest 4 MiB of characters, each line cut to its first and last 8 KiB, and
  the last 8 parse failures, each shown by its length, UTF-8 bytes, first and last 1 KiB.
- Every spec takes `test` from `./protocol-capture` (or `./strict-page`, built on it); a
  unit test fails any spec that takes it from `@playwright/test`.
- `protocol-capture.spec.ts` is the firing control. A nested run with the capture declared
  fails on purpose: on an assertion, on a message cut at 128 KiB, in a `beforeAll`, in an
  `afterAll`, and by a worker exit. Each failure but the exit must leave its capture, the exit
  must print its line, and a passing test must leave nothing. The same run undeclared must
  leave no capture and print no armed line.

## Reuse is declared, never inferred from a socket

By default the harness starts all three. If one of those ports is already bound the run
ABORTS naming the port, rather than adopting a server nobody declared — a stale dogfood
devserver on `4952` holds a different corpus, and a tier that silently gates on it is the
same false-PASS as a binding-less Vite, one layer out.

`HYLLA_E2E_REUSE_SERVER=1` opts in, and the config prints a `DECLARED REUSE` line naming
the ports it will adopt. That is the inner loop for re-running one spec against a warm
devserver, and the only way to run the two fixture-pinned specs below. Any other spelling,
including unset and the `0` that `test:e2e:graph-scale` pins, refuses reuse.

## Many worktrees can run this tier at once — nothing to set

Just run `pnpm test:e2e`. The first line says which ports and build dir it chose.

- **Main checkout** (`main/`, or any ordinary clone): the pinned ports, offset 0.
  Cargo builds go to the gate's `GATE_TARGET`, else `<scratch root>/hylla-gate`.
- **Any other worktree**: claims the first free slot — offset 10, 20, … 500.
- **Its cargo builds** go to `<scratch root>/hylla-gate-lane-<lane>`
  (`reap.py root`; a `wt-` prefix is dropped from the lane name).
- **Explicit wins**: a set `HYLLA_E2E_PORT_OFFSET` is used as is, and so is a set
  `CARGO_TARGET_DIR` inside the scratch root.
- **Never cargo's default `<checkout>/target`.** An undeclared scratch root, or a target
  dir outside it, fails the run before anything builds.

Why two runs cannot collide:

- A slot is held by binding its sentinel port (5461-5510) for the whole run. The kernel
  is the lock, so it frees itself when the run dies, even on SIGKILL.
- Slots are 10 apart, so no slot's ports can land on another slot's.
- A slot whose ports are already bound is skipped.
- No free slot, an unreadable checkout or an undeclared scratch root: the run stops and
  says which. It never shares a port.

Cargo builds BEFORE any server starts. The package-cache lock is machine-wide, so a
cold build can wait on another lane. That wait now shows as a build step, not as a
webServer timeout that looks like an FE failure.

To choose the offset yourself:

```sh
HYLLA_E2E_PORT_OFFSET=20 pnpm test:e2e     # devserver 4972, embeddings 4973, Vite 1440
```

**One knob for all three, because they are not independent.** The devserver dials
embeddings and the browser dials the devserver, so a per-port override would let a run bind
its own frontend against somebody ELSE'S corpus — the wrong-backend false-PASS above, with
no socket conflict to reveal it. A single offset cannot express that state.

Two things move with it and are easy to miss:

- The devserver's undeclared CORS allowlist is the pinned `:1420` pair, and it refuses only
  **mutating** methods. An offset run without `--allow-origin` therefore serves every GET
  and fails every POST — which presents as a broken FEATURE (the graph's `/graph_view`
  returning "Graph unavailable"), not as a CORS refusal. The config passes the flag.
- The browser's backend URL is baked at Vite start, so `VITE_HYLLA_FE_API_URL` is declared
  for the dev server rather than left to the compiled default.

Specs that hardcode `127.0.0.1:4952` in a `page.route` pattern are NOT offset-aware and will
not match under an offset. `a11y.spec.ts` reads `HYLLA_FE_API_ADDR`, which the config sets.

## The harness supplies a backend, not the dogfood corpus

`--seed-fixture` ingests `fixtures/e2e-seed` as `hylla-fixture/e2e-seed@main`, and
`--seed-concepts` writes the concept groups `fixtures/e2e-seed-concepts.json` declares over it
(`concept-groups.spec.ts`). `--seed-board` writes the board cards
`fixtures/e2e-seed-board.json` declares into `work.db` — one per viewport project, because a
question takes one answer and `board-card.spec.ts` answers it — plus one card per viewport size
holding a single long question, which specs such as `board-answer-header.spec.ts` read and never
answer. A typed draft follows the person across browsers, so each layout case that types gets
its own seeded card per project, in the seed's shape: `e2e-owned-long-<spec>-<case>-<project>`
for a long question (declared in `owned-long-card.ts`, `LONG_CARD_PROJECTS`), and
`e2e-measure-wrap-<project>` for the short question under a title that wraps.
`board-long-question.spec.ts` makes its own long question instead, sized from the window it runs
in, so the thread scrolls however tall the window is. Specs in the `webkit-*` projects, the
desktop app's engine, need Playwright's WebKit browser installed (`pnpm exec playwright install
webkit`). Specs that deep-link `/graph.html` with no scope take the largest artifact and run against that.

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
`hylla_test_support::embed_content_rows`, which returns `settings.db` rows rather than
`HYLLA_` env leaves and never reaches this harness.
