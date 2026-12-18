# Hylla

**A deterministic graph-context provider for coding agents.**

> Like evolution, perfection is the enemy of the "good enough".

Hylla is not perfect yet. We are sorry for the rough edges. We ship what is good enough to use, and we keep making it better.

Hylla parses code, documents and configuration into a versioned knowledge graph, lets an agent
submit grounded bottom-up summaries, and serves search, graph navigation and reusable graph pulls
(**skills**) over MCP.

Hylla does not reason and it does not decide. The agent harness above it does that. Hylla's job is
to supply grounded, bounded, provenance-tracked context — the current static truth of the graph,
its explicit *unknowns*, and the leads worth investigating next — so a coding agent can trace an
issue mechanically instead of hunting across code, docs, dependency manifests, lockfiles, CI, and
prose by hand. **The agent reasons; Hylla informs.**

> **Status:** in active development toward `v0.1.0`, with a Rust core. There is no published
> release or registry package yet — build from source (below). You bring your own agent harness
> and your own embedding endpoint. Claude Code is the only harness we test today; Codex support is planned for the MVP. Anything this README labels **designed** is not a working
> control yet. Licensed under Apache-2.0. Expect `0.x` churn.

## Why Hylla

Hard questions about a codebase or a corpus are simple to *ask* and brutal to *answer*, because the
answer is scattered:

- *Does this dependency's CVE actually reach our code?*
- *Do the versions we ship in Docker, CI, and the lockfile agree?*
- *What deep idea connects two papers that never cite each other?*

Hylla puts source, docs, config and the dependency graph into **one versioned graph**, so such a
question starts from a bounded query and continues by explicit traversal, rather than by a manual
hunt across files.

### The primitive: skills

A **skill** is Hylla's deterministic graph pull. You ask about one thing; you get back a small
connected starting set of nodes, the findings the graph already knows, `suggested_next` leads, and
the explicit UNKNOWNS. A skill is bounded by a **node count**, not by model tokens.

A skill **never renders a verdict** and never makes a decision. It reports what the graph knows and
shows the agent where to look next — the agent dispatches follow-up work (tests, sweeps, deeper
reads), then re-runs the skill and repeats.

### The goal: cross-domain concept groups

Hylla builds the structural graph **and** governs how things get hierarchical summaries, bottom-up:
lower-level summaries land first, and every higher-level summary must be **grounded in all of its
containment children**. Hylla enforces that ordering and completeness even when the summary is
written by an external agent over MCP.

Those grounded, layered summaries are meant to feed **concept groups** — the mechanism that connects
*disparate* sources which never reference each other. A biology paper and a knot-theory paper that
share a deep topological idea get an `analogous-to` edge; code, a paper, a dataset, and a config
that express the same concept are linked across domains. Cross-domain edges are **LLM-judged
analogy, not slug string-match**: an embeddings prefilter proposes candidates, an LLM pairwise judge
confirms them, and every edge carries provenance and a confidence tier. Making that linking real,
fast, and trustworthy is the north star; the complete harness-driven pipeline is still being built
(see *What works today*).

**Concept identity is an exact sense id.** The same slug can name different meanings: two concepts
that share a slug are distinct senses unless you select the same one. A request that cannot be
resolved to exactly one sense refuses and returns the candidates rather than guessing.

## What works today

| Capability | Current limit |
| --- | --- |
| CLI and MCP ingest of code, Markdown and PDF, with content embeddings | The default `full` mode refuses until harness summary generation lands; select `--mode embeddings` explicitly. |
| MCP keyword and vector search | Vector search needs an explicit neighbour count `k`, reads the current HEAD only, and refuses keyword filters, version ranges and cursors. |
| Bottom-up summary submission (context → ready units → submit) | Hylla checks child completeness; it does not yet generate summaries for you. |
| Concept sense submission and concept-group projection | The analogy-linking tool runs on the direct API route, with the limits described under *Concepts*. |
| Graph navigation, degree ranking, shortest path, graph stats, skills | Bounds are node counts; see *Search, navigation and skills*. |
| Trust-gated editing (GDD) tools | **They edit your live files today.** The copy-based workflow is designed, not built — read *Editing (GDD) today* before using them. |
| Desktop app: terminal, graph, settings, trust, ingest | Some stored settings do not yet have a runtime consumer or an MCP equivalent. |

## Build and connect

**Developer setup.** The steps below build a separate developer CLI and register its MCP server. They do not describe connecting from an installed app. Do not use the `hylla` command that the app installs as a stand-in for that connection: that route is not settled.

Build the CLI from the repository:

```sh
cargo build --locked -p hylla-cli
./target/debug/hylla --help
```

This builds the CLI, not the desktop app, which has its own Tauri manifest under `app/src-tauri`
and the Node/pnpm requirements in `app/package.json`. Every subcommand's `--help` describes its
actual arguments. `--json` selects structured CLI reports.

Point your harness's MCP configuration at the built binary. Name the data directory, so the
server reads the same settings your commands do:

```json
{
  "mcpServers": {
    "hylla": {
      "command": "/absolute/path/to/hylla/target/debug/hylla",
      "args": ["serve"],
      "env": { "HYLLA_DATA_DIR": "/absolute/path/to/hylla-data" }
    }
  }
}
```

MCP runs over stdio, so stdout is protocol traffic and logs go to stderr. Use the same data
directory for ingesting and serving.

An **unbound** `serve` is the operator surface: it can, for example, manage model settings. A
**bound** server takes `--artifact-id`, `--branch` and `--version-pin` together — all three or
none; a partial set is refused. `--version-range` narrows the readable window, and `--session-id` /
`--shadow-id` carry write-session identity; each of those needs the full bound set.

## Configuration — where every setting lives

Hylla chooses no provider, model or policy for you. You declare them; Hylla checks the declaration,
enforces it, and fails loudly — with the real error — when it cannot. **Every setting below is
yours to change.**

There are three places a setting can come from:

1. **`settings.db`.** Every setting is a row here. Change one in the desktop app's settings
   panes, through MCP, or with `hylla settings set <row> '<json>'`. A row holds only the fields
   you set; the rest come from what Hylla ships.
2. **Environment variables,** for one run. Names start with `HYLLA_`; two underscores separate
   nested keys, so `HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS` sets
   `models.embed_content.max_input_tokens`. Hylla does not load a `.env` file.
3. **Command-line flags,** per command.

**Hylla reads no settings file.** `--config` is refused, and names `settings.db` as the place to
look. The one thing a row cannot say is where `settings.db` is, so the data directory comes from
`HYLLA_DATA_DIR` or the platform default.

**Precedence:** what Hylla ships, then your `settings.db` rows, then the environment — a later
layer wins.

```sh
hylla settings list                  # every row, shipped or changed
hylla settings get storage           # one row
hylla settings set storage '{"db_path": "/path/corpus.db"}'
hylla settings reset storage         # back to what ships
```

`hylla config show` reports the resolved data directory, corpus database, settings database and
blob directory, and where each value came from. It is not a dump of every setting.

**Restart `hylla serve` after changing model or provider settings.** The server builds its
embedder once, at startup; saving a setting does not change a running server.

### Data locations

| Setting | Default | How to change it |
| --- | --- | --- |
| `data_dir` | Your platform's application-data directory under `io.hylla.app`. **Debug builds — including a plain `cargo build` — use `io.hylla.app-dev`.** | `HYLLA_DATA_DIR` (used exactly as given, no `-dev` suffix). |
| `storage.db_path` | `hylla.db` in the data directory | The `storage` row or `HYLLA_STORAGE__DB_PATH`. Changes only the corpus database. |
| `settings.db`, `audit.db`, `blobs/` | In the data directory | Follow `data_dir`. |
| `agent-runs/`, `step-cache/` | In the data directory | Follow `data_dir`. |
| MCP ingest `blob_root` | `blobs/` in the data directory, the same store `hylla ingest` uses | Pass `blob_root` on a `hylla_ingest` call. A server with no data directory refuses an ingest that names none. |
| `gdd.wal_dir` | `gdd-wal/` in the data directory | The `gdd` row or env. A declared path is used as written. |
| `RUST_LOG` | `info` | Environment. A blank value warns and uses `info`; an invalid value is an error. |

A `settings.db` from an older version upgrades automatically; a newer schema, or an ambiguous
legacy harness command, is refused rather than dropping your data.

### Agent tool limits

Each agent route names two limits, both kept in `settings.db`:

- a **lagom policy** (`lagom.policy.<name>`): which Hylla tools the agent sees, and how;
- a **deny set** (`deny_set.<name>`): which of the harness's own tools it loses.

Hylla ships defaults (`summary`, `concept`, `orchestrator`, `claude-summary`, …). A name with no
saved row uses the shipped default. No file is read.

```sh
hylla settings list                            # every name, default or changed
hylla settings get lagom.policy.summary        # the whole document
hylla settings set lagom.policy.summary '<JSON document>'
hylla settings reset lagom.policy.summary      # back to the shipped default
```

A policy is a lagom policy document: `{"lagom_policy": 1, "default_presence": "drop", "tools":
{…}}`. It must drop every tool it does not name. A spawn only ever narrows it.

lagom is built into `hylla`. There is nothing else to install: each agent's MCP entry runs
`hylla lagom-gate`, by absolute path.

### Embedding provider and model

Declare an OpenAI-compatible endpoint and a model. Local and remote endpoints use the same shape.
The `model` value is `provider/model_id`: the part before the first `/` picks the provider table,
and the rest is sent to that provider as the model id. The content-ingest and vector-query route
reads `models.embed_content`.

In the app: **Settings → Models → Embedding route**. It writes both halves —
the endpoint and the model — and takes the NAME of the environment variable
holding your key, never the key.

Or store the same two rows from a shell. These values are illustrations, not
defaults:

```sh
hylla settings set models.embed_content '{"model": "openrouter/openai/text-embedding-3-small",
  "embedding_dim": 1536, "max_input_tokens": 8191, "tokenizer": "cl100k_base",
  "fallback_policy": "reject"}'
hylla settings set providers.openrouter '{"base_url": "https://openrouter.ai/api/v1",
  "auth_mode": "api_key", "key_env_var": "OPENROUTER_API_KEY",
  "timeout_ms": 30000, "connect_timeout_ms": 5000}'
```

| Key | What it does | Default |
| --- | --- | --- |
| `models.<algo>.model` | `provider/model_id` | none — required |
| `models.<algo>.embedding_dim` | The vector width your model returns; must match the model | none — required |
| `models.<algo>.max_input_tokens` | Per-input token cap, checked before anything is sent | none — required |
| `models.<algo>.tokenizer` | Token counter for that cap. Only `cl100k_base` is supported; any other name is refused. | none — required |
| `models.<algo>.margin` | Tokens held back below the cap | `0` |
| `models.<algo>.fallback_policy` | What happens to an input over the cap: `reject`, `split` or `resummarize`. For raw content today, `reject` omits the item and reports it, `split` refuses as not yet available, and `resummarize` is invalid. | none — required |
| `models.<algo>.reasoning_effort` | `low`, `medium`, `high`, `xhigh` or `max`. Recorded on the entry; see the note under this table for where it is read. | none |
| `models.<algo>.max_batch_tokens` | Per-algorithm token budget per request | inherits `embeddings.batch.max_batch_tokens` |
| `models.<algo>.max_batch_items` | Per-algorithm input count per request. The `models.<algo>` row or the environment; the app's panes do not show it. | inherits `embeddings.batch.max_batch_items` |
| `embeddings.batch.max_batch_tokens` | Token budget per embedding request | `300000` |
| `embeddings.batch.max_batch_items` | Inputs per embedding request | `2048` |
| `providers.<p>.base_url` | Your endpoint URL | none — required |
| `providers.<p>.auth_mode` | `none` or `api_key` | none — required |
| `providers.<p>.key_env_var` | The **name** of the environment variable holding your key. Required for `api_key`, forbidden for `none`. A missing or blank key fails. | none |
| `providers.<p>.timeout_ms` | Total request timeout, milliseconds | none — required |
| `providers.<p>.connect_timeout_ms` | Connection timeout, milliseconds | none — required |
| `providers.<p>.response_format` | Your structured-output constraint as JSON text. Hylla picks no schema; a value that is not a JSON object is refused when the client is built, and one that carries a key is refused where it is written and resolved. See the note under this table for where it is read. | none — the request carries no schema |
| `providers.<p>.request_extra` | Extra JSON fields for a chat request body, such as OpenRouter's `provider` pin. Must be a JSON object and may not set a key Hylla sets itself. See the note under this table. | none — the body carries nothing extra |

Algorithm ids use lowercase ASCII letters, digits and single underscores. The desktop app's model
settings and the operator-only MCP tools `hylla_settings_model_set` / `_get` / `_list` edit every
model key above except `max_batch_items`. A saved model row does not by itself mean some part of
Hylla uses that algorithm.

**`reasoning_effort` and `response_format` are chat-only keys.** They ride the body of the one chat
request Hylla makes — the pairwise judge inside `hylla_link_corpus` — which reads the judge's
`models.<algo>` row and its `providers.<id>` row on every call. A value saved in the desktop app or
through `hylla_settings_model_set` reaches the next judge request. Where a declared tier should
reach a spawned CLI agent is still open (`docs/DEFERRED.md` AF59).

**`request_extra` is validated but not yet sent by `hylla_link_corpus`.** A declared value is parsed
and checked, and the judge's request goes out without it.

**The chat route Hylla's own dev and live test tiers declare** is GLM 5.3 Flash through OpenRouter,
pinned to Together AI. It is our choice for our own runs, never a default Hylla picks for you:

```json
{
  "models.analogy_judge": { "model": "openrouter/z-ai/glm-5.3-flash" },
  "providers.openrouter": {
    "base_url": "https://openrouter.ai/api/v1",
    "auth_mode": "api_key",
    "key_env_var": "OPENROUTER_API_KEY",
    "timeout_ms": 30000,
    "connect_timeout_ms": 5000,
    "request_extra": "{\"provider\":{\"only\":[\"together\"],\"allow_fallbacks\":false,\"require_parameters\":true}}"
  }
}
```

The live chat tiers read the same values from `hylla_test_support::dev_route`. They are ignored by
default and spend money; run them with `OPENROUTER_API_KEY` set:

```sh
cargo nextest run -p hylla-llm -p hylla-concept --run-ignored ignored-only declared_dev_route
```

**A provider failure stops the run.** A provider that errors or times out fails the ingest or query
loudly. The one case that does not stop is an input over the model's cap with `fallback_policy`
`reject`: that item is left unembedded and reported, and the rest continue. Put your key in the environment, never in a
row: `key_env_var` holds a variable name, not a key, and a row carrying a key's value is refused.

### Phone alerts for questions

When the orchestrator asks you a question, Hylla can push an alert to your phone. Off by default.

Two sinks. Declare one or both; every alert goes to each one you declare.

- **`apns` — Apple push, straight from your desktop.** It says only "A card needs you" and the
  link that opens the question, so Apple never sees your text. Tap it: the phone opens the card
  and reads it over the link.
- **`ntfy` — Deprecated.** It still works, and stays on beside `apns` until Apple push is proven
  on the phone. Then it is removed. Do not set it up.

The CLI commands here and in [`docs/BOARD_SETUP.md`](docs/BOARD_SETUP.md) are for contributors who run agents on the board. Installing Hylla does not require the CLI.

This command sets the `notify` row, which says where alerts go. Settings > General > Notices chooses which notices reach each device. It does not set that row.

```sh
hylla settings set notify '{"enabled":true,"kind":"apns","apns_topic":"io.hylla.mobile","apns_team_id_env_var":"APPLE_DEVELOPMENT_TEAM","apns_key_id_env_var":"APNS_KEY_ID","apns_key_path_env_var":"APNS_KEY_PATH","timeout_ms":5000,"connect_timeout_ms":2000}'
```

- Both sinks: `"kind":"ntfy,apns"`, plus the ntfy keys below.
- A wrong value is refused and nothing is saved.

| Key | What it does | Default |
| --- | --- | --- |
| `notify.enabled` | Send an alert per question | `false` |
| `notify.kind` | `apns`, `ntfy` (deprecated), or both: `ntfy,apns` | none — required when enabled |
| `notify.timeout_ms` | Total request timeout, milliseconds | none — required when enabled |
| `notify.connect_timeout_ms` | Connection timeout, milliseconds | none — required when enabled |
| `notify.apns_topic` | The phone app's bundle id | none — required for `apns` |
| `notify.apns_team_id_env_var` | The **name** of the env var holding your Apple team id | none — required for `apns` |
| `notify.apns_key_id_env_var` | The **name** of the env var holding the push key's id | none — required for `apns` |
| `notify.apns_key_path_env_var` | The **name** of the env var holding the path of the `.p8` push key | none — required for `apns` |
| `notify.url` | ntfy (deprecated): topic URL. No user, password or query. | none — required for `ntfy` |
| `notify.token_env_var` | ntfy (deprecated): the **name** of the env var holding a bearer token | none |

**Apple push, what to know:**

- Names only. The key, its id and your team id stay in your environment. They never reach
  `settings.db` or git.
- A variable name may start with `HYLLA_`. Only `HYLLA_DATA_DIR`, which Hylla sets itself, is
  refused. Declare your names as they are.
- Export them in your shell's startup file, such as `~/.zshrc`.
  - The desktop app, opened from Finder or the Dock, does not get your shell's variables.
  - So when it lacks one, it asks a new terminal's shell for the three declared names, and no
    other variable.
  - A name missing there too fails the notice, naming the variable.
- Each paired phone's push token is stored with its Apple host: sandbox for a development
  build, production for TestFlight. The phone sends it each time it connects. The first time,
  iOS asks you to allow notifications.
- The phone needs `phone_push_register` in **Settings > Pairing > What the phone may start**.
  "Allow the whole app" includes it. Without it, `apns` reports that no phone has registered.
- A token Apple calls dead (`BadDeviceToken`, `Unregistered`, `ExpiredToken`) is forgotten. The
  phone must register again. Unpairing a phone forgets its token too.

**A failed alert is an error you see.** The question stays on the board. With both sinks, one
failing never stops the other, and the error says which one got through.

**ntfy (deprecated): pick where the text goes:**

- **Self-hosted over Tailscale — text stays yours.** Run ntfy on your machine and expose it with
  `tailscale serve`, which gives it HTTPS. Set `upstream-base-url: "https://ntfy.sh"` in ntfy's
  `server.yml` so iOS wakes promptly. ntfy.sh then sees only a message ID and a hash of the topic;
  the phone fetches the text from your server over Tailscale.
- **Public ntfy.sh — simplest.** Use `https://ntfy.sh/<long-random-topic>`. The text passes through
  ntfy.sh, and anyone who knows the topic can read it.

## Ingest

**Do not ingest untrusted code.** Hylla's design uses language servers during ingest, and language
servers can run build scripts, macros and plugins. Ingest assumes you trust what you point it at;
there is no ingest-side trust gate. Cross-file code edges come from the language server; a code
language whose server is not installed is refused, and the error names the server.

| Mode | What it does today |
| --- | --- |
| `full` — the default, also used when no mode is given | Refuses with an "enrichment unavailable" error before touching the corpus, because summary generation through your harness is not wired yet. |
| `embeddings` | Builds the graph and embeds content, without summaries. **This is the mode to use today.** |
| `structural` | Builds the graph without embeddings. Content that could be embedded is currently refused. |

```sh
./target/debug/hylla ingest repo /path/project \
  --artifact-id my-project --mode embeddings \
  --type code --prompt-profile default
```

- **`--type`** says what the artifact is: `code`, `docs`, `paper`, `ebook`, or a type you declared.
  Every kind of file found must be one the type covers. Required.
- **`--prompt-profile`** names the prompt set, which must serve that type. Required, every time.
- **Files Hylla cannot parse** refuse the whole ingest before anything is written. Each is named.
  Leave them out with **`--ignore PATTERN`** (gitignore syntax, repeatable, not saved).
- **`--artifact-id`** names the artifact (default: the repository's id from its origin address).
  A folder with no git origin, in git or not, needs it: without it the ingest is refused, since a
  place on this disk is never an id. The branch is always the one the checkout has checked out; there is no flag
  for it. So a worktree is ingested under its repository and its own branch, a folder outside git
  under `main`, and a detached HEAD is refused. The same source under a
  different artifact id gets its own history and its own embedding work.
- **Git history.** On a clean git checkout, Hylla records the first-parent commit number and the
  commit hash; a shallow clone is refused. `--release-version MAJOR.MINOR.PATCH` records a release
  instead, and `--release-label TEXT` adds a display label. Non-git sources get no guessed release.
- **Dirty trees** are refused before anything is written, and the refusal names each dirty file,
  or a dirty folder by its name. A path Hylla ignores (the branch's committed `.ignore` files or
  an `--ignore` pattern) does not count. No flag accepts a dirty tree: commit or remove the
  changes, then ingest again.
- **`--doi`** attaches a DOI to a single document root. A DOI error can be reported after the
  structural ingest committed, so read the whole report.
- **MCP ingest** (`hylla_ingest`) takes `repo`, `artifact_id`, a bare semver `version`,
  `artifact_type`, `prompt_profile`, an optional `ignore` list, an optional `mode` (`full`,
  `embeddings`, `structural`) and an optional `blob_root`. It has no dirty-tree or git-history
  option.

**What gets included.** A branch ingest reads the branch's committed files, whatever `.gitignore`
says, less what the branch's own committed `.hylla/ingest-ignore` leaves out. A directory ingest honours
`.gitignore`, your global git excludes and the `.hylla/ingest-ignore` on disk. Hylla reads that file
only at the root; its patterns use the `.gitignore` syntax, relative to the root. A `.ignore` file
leaves nothing out of an ingest. Both then skip a built-in list: `.DS_Store`,
`Thumbs.db`; the directories `node_modules`, `vendor`, `target`, `dist`, `build`, `.git`, `.cache`,
`__pycache__`, `graphify-out`, `.hylla`; and binary, archive and image extensions. Lockfiles are
dependency data, not skipped: each `Cargo.lock`, `package-lock.json`, `npm-shrinkwrap.json`,
`pnpm-lock.yaml`, `yarn.lock` (v1 and berry), `bun.lock`, `bun.lockb`, `go.sum`, `poetry.lock`,
`uv.lock`, `pdm.lock` and `Pipfile.lock` becomes a lockfile node, and a reader writes its packages
and the `depends_on` edges between them (`go.sum` and `Pipfile.lock` record no edges). A lockfile its
reader refuses, such as a binary `bun.lockb` with no `bun.lock` beside it, keeps its node, is logged at WARN and is listed with
the reader and the reason: under "Lock files not read" in the `hylla` program's ingest report, and in
`lockfile_dependencies` in its `--json` output, in the MCP ingest result and in the data the app
receives; no app screen shows it yet. The ingest goes on. A `package-lock.json` beside an `npm-shrinkwrap.json`, or a
`bun.lockb` beside a `bun.lock`, is not read either, as its package manager does not read it: that is logged at INFO and
listed only in `lockfile_dependencies`. To
exclude more today, commit a `.hylla/ingest-ignore`; an include/exclude setting in Hylla's settings is planned for
after MVP.

**Documents.** Code and Markdown are parsed from source. PDF loading keeps the original bytes, a PNG
of each page and the extracted text, and builds page-chunk nodes; document chunks currently use
fixed sizes (500 / 1000 / 100 characters minimum / soft maximum / overlap) that you cannot change yet.
Point Hylla at your PDF library with the `doc` row (`{"pdfium_lib_path": "/path/libpdfium.dylib"}`)
or `HYLLA_DOC__PDFIUM_LIB_PATH`; without it, PDFs are reported as having no loader and are not
loaded. The command line and MCP ingest read the same row. EPUB files are routed as documents but there is no
EPUB loader, and there is no document-format conversion. PDF safety limits are currently fixed:
256 MiB per file, 1,000,000 objects, nesting depth 32, decompression ratio 100, 1 GiB total
decompressed, 10,000 pages.

> **⚠ Before re-ingesting an artifact, finish or abandon every editing (GDD) session on it.** The
> current ingest deletes GDD working rows before it builds the new version — even if the ingest then
> fails. The designed behaviour is to refuse, with an explicit cleanup override; it is not built yet.

**A git commit is ingested once.** `hylla ingest repo` on a commit an earlier ingest already
recorded is refused before anything is written. Commit a change, then ingest again.

**Re-ingesting unchanged content is not otherwise detected.** A checkout that is not a git repo can
replace existing summaries and repeat embedding cost. Refusing an
unchanged re-ingest is planned for after MVP.

**Interrupted ingests.** If an ingest reports an unsupported retained checkpoint, it names the exact
candidate to abandon:

```sh
./target/debug/hylla ingest abandon \
  --artifact-id my-project --branch main --candidate CANDIDATE_FROM_ERROR
```

This clears that ingest checkpoint only; it is unrelated to GDD abandon. Ingest is forward-only:
older versions cannot be ingested after newer ones.

## Search, navigation and skills

Read tools take `artifact_id` and `branch`. Leave out `version_pin` to read the latest.
To read another point in time, pass a pin: `@LATEST`,
`snapshot:<integer>`, `release:<major.minor.patch>` or `git_hash:<hash>`. An optional
`version_range` (`<lower>..<upper>`) narrows the window and may not exceed the pin. Snapshot numbers
count ingests; release versions and commit numbers identify releases — they are different axes.

**`hylla_search`** runs keyword search by default over names and content. `kind` filters exactly,
and `imports` switches to a reverse import lookup. A search that names no `kind` leaves out the
background kinds: lock file and package nodes. They stay in the graph; name their kind to find
them. Results come in pages of up to 20, ranked within each page; pass the returned cursor to
continue. The `fields` parameter is accepted but not applied yet, and a `language` filter is
refused. `mode` is `keyword` (the default), `vector` or `mixed`, as on the board's search. For
vector search, pass `"mode": "vector", "k": 20` (or the older `"mode": {"k": 20}`); `k` is your
choice of hit count, and there is no default. `"mode": "mixed"` with `k` runs keyword and vector
side by side and fuses them into one ranked page; each hit's `reasons` says which half found it
(`via` `keyword` or `vector`). The CLI takes `hylla search --mode mixed --limit 20` with
`--artifact-id` and `--branch`. Vector and mixed search read the current HEAD only and refuse
`fields`, `imports`, `language`, `kind`, `version_range`, a cursor and historical pins. When
the meaning search cannot run, vector and mixed search answer with keyword hits for the same text,
with no cursor, and set `limited`. Its `kind` says why: `model-unreachable` (the model server is
down, refuses, or answers no vector), `declaration-broken` (no usable embedding declaration) or
`no-vectors` (the store serves none, checked before the model is asked; `not_embedded_yet` then
counts the nodes). `hylla_query` does the same with its vector part: it drops the part and sets
`limited`, and never fails whole for a model that is down.

By default a search records which nodes it returned, which feeds ranking; set `"reinforce": false`
to skip that. Ranking settings (the `weights` row or the environment):

| Setting | Default | Range |
| --- | --- | --- |
| `weights.veracity_weight` | `1.0` | 0–1 |
| `weights.activation_weight` | `0.5` | 0–1 |
| `weights.ucb_c` | `1.4142135623730951` | ≥ 0 |
| `weights.decay_half_life_snapshots` | `30.0` (snapshots, not days) | > 0 |
| `weights.decay_floor` | `0.1` | 0–1 |

Setting `veracity_weight` below 1 weakens how far a retracted node is pushed down.

**`hylla_query`** mixes parts in one call: `keyword`, `vector` and `graph`, any or all.
Every asked part comes back, including the graph part's nodes and edges.
`weights` (0 to 1 per part) set the ranking; each item also carries every part's own score.
Omitted weights, `k` and graph bounds use declared settings, listed in `declared`.
They are defaults, not tuned values. Change them with `hylla_settings_query_set` (orchestrator only).
No `version_pin` means latest. A vector part needs latest. Every cut is counted.

**`hylla_graph_nav`** returns a neighbourhood in one call: nodes and the edges between them.
`max_hops` is required. `direction` is `out` (default), `in` or `both`; `edge_kinds` filters.
No `version_pin` means latest. The hop limit, `max_nodes` and scope-hidden nodes are reported.

Other read tools: `hylla_node_full` (one node), `hylla_imports_find`, `hylla_shortest_path` (fewest hops, directed),
`hylla_god_nodes` (`limit` required), `hylla_graph_stats`, and `hylla_concept_group` (concept-sense
membership — not topological communities, which are not built yet).

**Skills.** MCP offers four: `trace-imports`, `trace-calls`, `trace-dependencies` and
`audit-resource-pairing`, each bounded to 50 nodes; findings stop at 256 and say so. From the CLI,
`hylla skill run FILE --artifact-id ID [--branch NAME] [--seed ID ...]` runs a skill you write in
TOML (`name`, `scope_key`, a positive `bound`, optional `edge_kinds` and `checks`). Loading your own
skills over MCP is not available yet.

## Editing (GDD) today

**Trust first.** Editing tools refuse any path you have not trusted. Use the desktop trust dialog or:

```sh
hylla trust add /path/project        # trust a repository
hylla trust add /path/dir --dir      # trust a directory
hylla trust add /path/x --deny       # record a denial
hylla trust revoke /path/project
hylla trust list [--limit N]
hylla trust repair                   # only with no live sessions or servers
```

Trust is yours to grant, through the CLI or the desktop dialog. A filesystem root can be neither trusted nor denied. Denials match more
broadly than grants (Unicode case-folded), so a denial can cover more than you typed.

**Language servers are yours to supply.** `hylla lsp add LANGUAGE --command BIN --arg ARG
--root-marker FILE` registers one (repeat `--arg`/`--root-marker`; write `--arg=--stdio` for a value
starting with a hyphen); `hylla lsp list` and `hylla lsp remove LANGUAGE` manage them. Hylla bundles
none. Editing code needs its grammar and a registered server; config files need only a grammar.

**MVP code languages: Rust, TypeScript/TSX, JavaScript, Python and Go.** Any other code refuses
the whole ingest, naming each file. To ingest the rest of such a repo, add those files to the
call's ignore list (`--ignore '*.<ext>'`). With no code language declared
at all, every code file refuses; `hylla settings reset unit_language_rules/rust` restores one.

**⚠ The current GDD tools edit your live files.** They support anchored region replacement and
whole-file create, delete and move, plus graph metadata edits. They are not the copy workspace
described below. `hylla_gdd_commit` commits through Hylla — declare `gdd.commit_name` and
`gdd.commit_email` together (a partial identity is refused); `allow_dirty` defaults to `false`.
`hylla_gdd_abandon` restores the files a session touched and discards its working state;
`force: true` overwrites files that changed underneath it. `hylla_gdd_resume` adopts a crashed
session.

## Prompts, concepts and retractions

**Summaries.** An agent pulls context with `hylla_enrichment_context`, asks which nodes are ready
with `hylla_enrichment_ready`, and submits with `hylla_submit_summary` (`node_id`, `summary`,
`algo_provenance`, `algo_version`). A parent's summary is accepted only once its containment
children have theirs; completion is saved, so a restart does not ask for finished summaries again.

**Prompt templates** can be stored per prompt group, node type and action in the desktop app.
Group names are trimmed, Unicode-normalized and case-sensitive; `default` is the default group. A
stored template is not yet used by any generation path.

**Concepts.** `hylla_submit_concepts` selects a sense per concept: automatic (only when exactly one
sense matches), an exact `sense_id`, or a new sense with a UUIDv4 `mint_key` you generate — reuse the
same key when you retry. `hylla_link_corpus` is the analogy-linking tool on the direct API route:
you supply the concept cards and the ids of the `models.<algo>` and `providers.<id>` settings rows
to use. The models, providers, per-model thresholds and candidate budget themselves come from your
settings, never from the call: the thresholds and budget are the `concepts.analogy_policy` row
(Settings > Models > Concept link thresholds, or the command line). On the command line, every
write names the row it read, so it never overwrites a change made elsewhere:

```
hylla settings get concepts.analogy_policy     # prints the row, or null when none is set
hylla settings set concepts.analogy_policy '<row>' --expected '<what get printed>'
hylla settings reset concepts.analogy_policy --expected '<what get printed>'
```

If the row changed since you read it, nothing is written; read it again. A row the call needs and
you never set is refused by name. Each provider row declares its `base_url`,
`auth_mode`, optional `key_env_var`, and a required `timeout_ms` and `connect_timeout_ms` — a missing
timeout is refused, and a provider that exceeds it fails the call with an `llm-timeout` error. Each
card names its sense: an exact `sense_id`, or a slug that only one live sense carries. A slug that
names several senses, or none, is refused.

**Retractions.** `hylla ingest retractions --artifact-id ID [--branch NAME] [--rw-csv FILE]` reads
a Retraction Watch CSV you supply (none is bundled). `--query-doi DOI` (repeatable) with `--live`
queries Crossref and OpenAlex; without `--live` the command is offline. Retracted maps to veracity
0.0, expression of concern and correction to 0.5, reinstated to "no external fact" — a fixed map you
cannot change yet. A retracted node is ranked down, not deleted. Hylla does not judge the truth of
the scientific literature.

## Harness profiles, workflows and audit

**Harness profiles** (desktop app, stored in `settings.db`) describe how to launch your own agent
CLI: a name, one `argv` list, working directory, config directory, MCP seed, output mode (`json`,
`jsonl` or `text`), timeout, and API settings. Seed profiles exist for Claude Code and Codex
(subscription) and omp (API key via OpenRouter); omp and Codex pass `--model={model}`, filled from
the agent route that uses the profile. **Claude Code is the only harness we test today. Codex
support is planned for the MVP and is not proven yet; the omp seed is an unproven example. Any other
harness is your choice, and we do not promise it works.** Edit or replace them. On upgrade, a seeded row you never
edited takes the new seed; a row you edited is kept and reported.
**Store environment-variable names, never secret values** — a declared value is refused. `argv` is
stored exactly as you write it, so a secret typed into `argv` is stored in plain text.

**Agent routes** (desktop app) pick the profile, model, policy assets and deny set for an agent
type; a missing route fails rather than choosing for you. A run directory gives each agent its own
working directory and generated config — it is **not** filesystem confinement; use your harness's
or your OS's sandbox for that.

**Workflows** are versioned JSON definitions in `settings.db`, built from `agent`, `parallel`,
`pipeline`, `conditional` and `loop` nodes; judge and fusion ship as definitions composed from
those. Loops need an explicit positive iteration cap, and definitions nest at most three deep.
`hylla capability mint WORKFLOW_ID --artifact-id --branch --snapshot` prints a secret run token, and
`hylla workflow run WORKFLOW_ID --artifact-id --branch --snapshot --capability --hook-seed` runs a
workflow. Today a run refuses once any agent route is saved, because the CLI cannot yet supply the
inputs an agent spawn needs — so a saved workflow and profile do not yet make a runnable agent
workflow.

| Run setting (the `workflow.run` row or environment) | Default |
| --- | --- |
| `workflow.run.spawn_concurrency` | `4` |
| `workflow.run.step_concurrency` | `8` |
| `workflow.run.emitter_capacity` | `1024` |
| `workflow.run.max_retries` | `0` |
| `workflow.run.base_backoff_ms` | `50` |
| `workflow.run.max_backoff_ms` | `5000` |

Workflow hooks run in a sandboxed JavaScript runtime with fixed limits you cannot change yet: 8 MiB
heap, 256 KiB stack, 5,000,000 interrupt ticks, 1 MiB GC threshold, 1,000 ms deadline.

**Audit.** `audit.db` records the tool calls of agents Hylla runs, separately from your corpus and
settings. Query it with `hylla_audit_query_workflow`, `_agent` or `_run`. The setting
`audit.retention_days` sets the retention window. The core timer reads the `audit` row of
`settings.db` or uses the shipped value of 7 days; it does not read `HYLLA_AUDIT__RETENTION_DAYS`.
The timer keeps open runs. For closed runs it counts from the end, and for stored model calls
it counts from the start. A model call's request and response go sooner: after 7 days, or a
day before the call itself when the setting is 7 or less (with 1, just before it). The word
`"forever"` keeps everything.
The core prunes when it starts and once a day, and writes each pass to `gc_log` in `audit.db`.

The desktop app is a terminal first: launch your orchestrating agent in an in-app terminal at your
project, and let it use Hylla over MCP. The graph, settings, trust and ingest views sit alongside.

## Designed and in development — settings you will be able to change

These are ratified designs, **not shipped behaviour**. They are listed so they are not lost and so
you know what you will be able to change. Do not store these keys in a row expecting them to work.

- **Development happens on a copy (GDD).** When agents edit through Hylla, they will work on a copy:
  a new branch of your project's graph paired with a git worktree in a temp directory for code, or a
  temp directory of file copies for other work. Your live graph and checkout are never edited
  directly. Finished work merges back files first — git merges, and a conflict fails loudly exactly
  as git does — then Hylla updates the graph by ingesting the merged files, keeping summaries for
  anything unchanged. For non-code work, a merge fails loudly if an original changed since the copy
  was made.
  - *You choose* what shares a copy — the grouping is your declaration, set in the desktop app or
    over MCP, never a built-in workflow.
  - *You choose* how long a copy's history is kept, in `settings.db` via the desktop app or MCP:
    **default 30 days**, "forever" allowed.
- **Content is split so search works and nothing is lost.** A unit too large to embed becomes new
  nodes that keep its path id with a `_N` suffix, and every byte of eligible content lands in a node.
  - *You choose* the split size, **in characters**, in `settings.db` via the desktop app or MCP —
    globally, and again for a single ingest. No default has been set yet. A size your embedding model
    cannot take fails loudly; it is never silently clamped. **We recommend a size smaller than your
    model's limit**, because very large chunks make vector search worse.
- **What gets embedded.** Code embeds its summary, never its raw text. Documents embed each chunk's
  content and its summary. **A summary is always embedded** — this one is deliberately fixed. How the
  `embeddings` mode (which makes no summaries) treats code is still to be decided.
- **Ingest modes.** `full` (structure, embeddings and summaries, generated by your harness) will be
  the working default. `embeddings` (no summaries) and `structural` (no embeddings or summaries)
  stay available when you ask for them. A `structural` ingest labels every node and the artifact
  `structural_only`, and its report warns that the graph has no embeddings or summaries. It is
  refused over a graph that already has them.
- **Prompt groups.** Shipped default templates for every code and document node type; your own named
  groups (as many as you want), per-node-type summary granularity, and full create/edit/delete in the
  desktop app **and** over MCP. Each ingest will record its artifact type and prompt group, and you
  will be able to filter searches by them.
- **Project declarations.** A git-tracked `.hylla/` folder of JSON declarations a teammate should
  share (workflows, agent definitions, prompt groups, taxonomies, lagom policies). They apply to that
  project only. Opening the project shows what would change in `settings.db` and asks before
  applying. Machine settings and secret values never go in the folder. Corpus and audit databases
  per project, rebuildable from those declarations and your source.
- **Agent launching.** Placeholders you write into `argv` for the run directory, settings and MCP
  config paths; declared tool inventories; separate editor and
  summarizer roles by default; command-based secret sources with a warning when you declare them.
- **Workflow autonomy.** Declared event subscribers with the causing event recorded, durable
  suspend/resume with a timeout, recipient and expiry action you declare, per-step retry with a
  declared destination when retries run out, spawn-depth and total-spawn budgets, and replaceable
  hook kinds, event names, board columns and audit failure taxonomies.
- **Every record has a uuid**, and code and content nodes also carry a deterministic path id.
- **Also designed:** configurable PDF safety limits, chunk sizes and parsing concurrency; token-aware
  skill pagination; a user-supplied browser for single-URL web ingest (Hylla will bundle and download
  none); topological community detection.

## After MVP

Settings translation between harnesses, built by you; detecting and refusing unchanged re-ingests; per-project include/exclude settings; per-project and
per-route credentials; richer retraction grading and a community process for refutation; following
dependencies and references into further ingests; automatic release detection and fuller version
ordering; ingesting older versions after newer ones; detecting commits made outside Hylla; document
format conversion; evaluated trust propagation; a sandboxed worker for PDF parsing; hosted, sync,
sharded and mobile setups.

## Honesty

- **Reducing attack surface is a cat-and-mouse game.** Hylla does not claim to solve vulnerability
  detection. Its value is JOINING findings across surfaces in the graph — representing SARIF output
  you supply from commodity scanners (OSV-Scanner, govulncheck, zizmor, hadolint, Trivy) and
  correlating it — not re-detecting what those tools already find. Hylla does not run those scanners
  for you. Coverage is partial and always catching up.
- **Prompt-injection is a tracked, first-class open question**, not a solved problem. Untrusted
  content is fenced in prompts, which reduces exposure and does not remove it.
- No model-quality, graph-scale or cost figure here is a benchmark; any number we publish will come
  with its method and data.
- Other open questions we want help on: re-examination (when to re-summarize as code and knowledge
  change), human-in-the-loop, cross-domain edge quality, and cheapest-model-first ingestion tiering.

## For contributors

```sh
cargo build              # compile the workspace
cargo xtask check-mine   # the checks a change reaches, before a pull request
cargo test               # fast-tier unit/integration tests
```

**You also need the GitHub CLI with the `act` extension, and a container runtime.** Workflow changes
are exercised locally against the real workflow files, not by pushing and watching:

```sh
gh extension install nektos/gh-act     # once; the invocation is `gh act`, not `act`
gh act --list -W .github/workflows/ci.yml   # lists the jobs; needs no running daemon
gh act -j fmt -W .github/workflows/ci.yml   # runs one job; needs the container runtime up
```

Hosted CI holds no merge. On a pull request it runs two light jobs, `format` and `dependencies`,
and builds nothing and runs no test, so a green hosted run proves nothing about the tiers it does
not run. Once a night, `.github/workflows/nightly.yml` runs the nightly jobs (`docs`,
`timing`, `real-app`, `mac-crates`, `mac-tauri`, and the whole browser suite
as six `browser` shards) on free standard runners; it is off while the repository is
private. Running the workflow locally is how a workflow change gets
reviewed before it lands. Where `act` substitutes its own service for a hosted one, or cannot reach a
path at all, that limit is stated where it matters: a local run is not evidence that hosted CI
passes, and a hosted pass is not evidence the local run does.

Storage tests run against a real embedded SQLite store on a temp path — no Docker. Some tests use
faithful test doubles and some provider tests are opt-in and need credentials; each covers a
different property. xtask reports a skipped tier (for example, `cargo xtask coverage` when
`cargo-llvm-cov` is absent) rather than passing it. The desktop app under `app/src-tauri` is
excluded from the Cargo workspace and is checked separately.

The workspace is organized as focused crates behind ports-and-adapters seams: a core model crate,
the storage port and its embedded SQLite adapter, ingest, enrichment, concept and search crates,
the MCP server, the CLI, the harness/workflow/audit layer, and an `xtask` automation crate; the
desktop app is a Tauri v2 + React + TypeScript fork of terax. Dependency pins live in `Cargo.toml`
and `Cargo.lock`.

## Reference

- `docs/constitution/` — the project constitution: architecture, quality bar, gate and process.
- `docs/DEFERRED.md` — what is postponed, and why.
- Superseded plans are not kept in the tree; git history holds them.

## Licensing

Hylla is **Apache-2.0**, end to end. Our own packages — [`bage`](https://github.com/hylla-io/bage)
(tree-sitter parsing and region-anchored edits) and [`lagom`](https://github.com/hylla-io/lagom)
(the MCP authority gate) — are Apache-2.0 and developed in the open alongside it.

A few dependencies are **MPL-2.0**, which is file-level copyleft: it obliges publishing changes to
*those libraries' own files* and reaches no code of ours. We do not modify them. With thanks to their
authors: [`nucleo-matcher`](https://github.com/helix-editor/nucleo) (fuzzy matching), and the Mozilla
CSS crates [`cssparser`](https://github.com/servo/rust-cssparser) and
[`selectors`](https://github.com/servo/stylo). The desktop app is a fork of
**[Terax](https://github.com/crynta/terax-ai) v0.8.5** by Crynta, Apache-2.0 — the terminal, its
shell integration, the editor and the surrounding app shell come from their work. Their attribution
and LICENSE are retained in full (`app/LICENSE`, `NOTICE`); Hylla is not affiliated
with or endorsed by Crynta.

Our dependency policy admits no GPL, LGPL-only, or AGPL code into any Hylla binary.

---

Hylla is built **in the open**, and we want the community building with us.
Apache-2.0.
