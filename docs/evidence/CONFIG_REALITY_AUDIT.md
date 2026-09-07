# CONFIG_REALITY_AUDIT — what is actually there

Read-only audit of Hylla's configuration surfaces: TOML/env vs `settings.db`. Every claim below was
re-derived at bytes this session. Line numbers are hints; re-derive before citing.

## ANSWER FIRST

**The developer is right, and the bootstrap distinction is also right — they are not in conflict.**

`models.embed_content` is NOT bootstrap. It is a user declaration. The db-first machinery to hold it
**already exists and is already reachable from the FE and from MCP** — `settings.db` stores
`models.<algo_id>` rows today, three MCP tools and three HTTP/Tauri routes and a React panel write
them, and `hylla-config` even ships the exact projection that would fold those rows into the cascade
(`AlgoModelSetting::to_layer_pairs`, `models.rs:475`).

**Nothing reads them.** `to_layer_pairs` and `Layer::from_typed_pairs` have ZERO production callers —
every call site is inside a `#[cfg(test)]` module (`providers.rs:479`, `models.rs:788` are the split
points; all hits are past them). Two production code sites say so in their own words:

- `crates/hylla-cli/src/cmd/common.rs:195` — the operator-facing diagnostic literally emits
  *"settings.db model rows are not consulted by CLI startup"*.
- `app/src-tauri/src/hylla.rs:279` — same sentence for the app: *"settings.db model rows are not
  consulted by app startup"*.

So the answer to the deliverable question is **(b) an inconsistency to fix — with a large (c)
component**: the write half shipped, the read half did not. The FE panel that sets an embedding
declaration is a **write-only surface** whose rows no host ever reads. That is worse than a missing
feature: it is a UI that appears to work and silently does nothing.

And the TOML framing is itself half wrong: **the two GUI hosts do not read TOML at all.**

---

## 1. BOOTSTRAP vs DECLARATION — the table

`hylla-config` is the sole reader (`xtask env-guard`). Cascade = built-in defaults < optional TOML
file < `HYLLA_`-prefixed env (`layers.rs:21` prefix, `:132` `__`→`.` nesting; `cascade.rs:33`
`standard`). Precedence is most-specific-wins; a key absent from every layer is
`ConfigError::MissingKey` (`cascade.rs:63`).

| Key | Owner | Read by | Needed BEFORE settings.db can be opened? | Verdict |
|---|---|---|---|---|
| `data_dir` | `data_dir.rs:40` | `resolve_data_dirs` | **YES** — settings.db path is derived from it | **BOOTSTRAP** |
| `storage.db_path` | `data_dir.rs:43` | `resolve_data_dirs` | corpus only; settings.db is never moved by it (`data_dir.rs:96-98`) | **BOOTSTRAP** (path authority) |
| `RUST_LOG` (unprefixed) | `log_directive.rs:6,31` | every host's `init_logging` | YES — logging installs before any db | **BOOTSTRAP** |
| `fe_api_addr` | `devserver.rs:57,125` | devserver only | no | declaration (bind addr) |
| `models.<algo>.model` | `models.rs:561` | `resolve_algo_model` | **NO** | **DECLARATION** |
| `models.<algo>.embedding_dim` | `models.rs:635` | `resolve_optional_embedding_dim:776` | **NO** — but is consumed *before* the corpus file is created (dimension-first) | **DECLARATION** |
| `models.<algo>.max_input_tokens` / `margin` / `tokenizer` / `fallback_policy` / `reasoning_effort` / `max_batch_tokens` / `max_batch_items` | `models.rs:570-681`, inventory `MODEL_ENTRY_LEAF_FIELDS` `models.rs:716-726` | same | NO | **DECLARATION** |
| `providers.<p>.base_url` / `.auth_mode` / `.key_env_var` / `.timeout_ms` / `.connect_timeout_ms` | `providers.rs:324-369` | `resolve_provider`, `resolve_provider_model:389` | NO | **DECLARATION** |
| the API-key env var itself (name declared, value read raw) | `providers.rs:417` `resolve_secret_from_env` | adapter construction | NO | **SECRET — correctly env-only** |
| `weights.*` (5 keys) | `weights.rs:49-56` | `resolve_weights_config` | NO | declaration, has shipped defaults |
| `embeddings.batch.max_batch_tokens` / `max_batch_items` | `batch_budget.rs:32-36` | `resolve_max_batch_tokens` | NO | declaration, has shipped defaults |
| `doc.pdf_gate.*` (6 caps) | `pdf_gate.rs:41-49` | `resolve_pdf_gate_caps` (**zero production callers**) | NO | declaration, **unwired** |
| `doc.pdfium_lib_path` | `cmd/ingest.rs:571`, `tools/ingest.rs:705` | pdfium loader | NO | declaration |
| `ingest.file_root_kinds` | `ingest.rs:18-24` | `resolve_file_root_kinds` | NO | declaration, has shipped default |
| `prompts.node_types` (whole taxonomy) | `prompts.rs:58,113` | `resolve_declared_node_types` / `resolve_node_type` (**zero production callers**) | NO | declaration, **unwired** |
| `gdd.wal_dir` | `cmd/common.rs:52,104` | CLI only | NO | declaration, CLI-local default |
| `gdd.commit_name` / `gdd.commit_email` | `git_identity.rs:23,26` | `resolve_git_identity` | NO | declaration |
| `thresholds.<model>.*` | `thresholds.rs:44,56` | `ThresholdTable::from_toml` | NO | declaration |

**Exactly three things are genuine bootstrap: `data_dir`, `storage.db_path`, `RUST_LOG`.**
Everything else in the table is a user declaration that has no structural reason to live in a file.

---

## 2. WHAT `settings.db` ACTUALLY STORES

`crates/hylla-settings/src/migrate.rs:35` — **`SCHEMA_VERSION = 12`, not 11.** v12 added
`agent_routes` (`migrate.rs:400-406`). Tables at HEAD:

| Table | DDL | Notes |
|---|---|---|
| `settings` | `migrate.rs:61` | generic KV, `value TEXT CHECK(json_valid(value))` |
| `harness_profiles` | `:67`, rebuilt onto one `argv` column at v11 `:356` | |
| `prompt_templates` | `:84` | **PK is `(node_type, action)` — NO `profile` column** |
| `workflow_defs` | `:92` | |
| `trusted_paths` | `:110` (+ v5 `:193`, v6) | |
| `workflow_events` | `:131` | |
| `lsp_servers` | `:170` | |
| `gdd_sessions` | `:267` (+ v8 `:290`) | |
| `usage_skills` | `:301` | |
| `agent_routes` | `:401` | v12 |

**Is there a table/column for an embedding or model declaration?** Not a dedicated one — it rides in
the generic `settings` KV table under the canonical key `models.<algo_id>`
(`hylla_settings::model_setting_key`, `strip_model_setting_prefix`), holding a serialized
`hylla_config::AlgoModelSetting`.

**Does anything READ it in production?** Only to echo it back to the writer:
`hylla_settings_model_get` / `_list` (`tools/settings.rs:262,278`) and `GET /model_settings`
(`devserver.rs:1268`). **No config resolution path reads it.** No provider block can be stored at
all — there is no `providers.*` settings surface anywhere (searched `hylla-settings`, `hylla-mcp`,
`app/src-tauri/src`, `app/src`; the only `providers` hits in `app/src/settings/sections/
ModelsSection.tsx` are terax's own BYOK AI provider list, unrelated to Hylla's cascade).

---

## 3. WHERE `models.embed_content` COMES FROM, PER HOST

| Host | Cascade construction | TOML? | Env? | settings.db? |
|---|---|---|---|---|
| CLI (`hylla serve`/`ingest`/…) | `cmd/common.rs:69-84` `build_cascade`: `DEFAULT_CONFIG_TOML` (`:52`, only `gdd.wal_dir`) + `WEIGHTS_DEFAULTS_TOML` + `EMBED_BATCH_DEFAULTS_TOML` + **optional `--config` file** + `Layer::from_env()` | **only via explicit `--config <path>`; there is NO auto-discovery of `hylla.toml`** (`cmd/mod.rs:49-52`, `global = true`) | yes | **NO** (`common.rs:195,213-216`) |
| devserver | `bin/devserver.rs:579` — `Cascade::standard(&shipped_defaults_toml(), **None**)` | **NO FILE LAYER AT ALL** | yes, the only route | **NO** — `settings.db` is opened at `:602`, *after* the cascade, and never consulted for config |
| desktop (Tauri) | `app/src-tauri/src/hylla.rs:215-233` `build_cascade` — weights defaults + batch defaults + `Layer::from_env()` | **NO FILE LAYER AT ALL** (docstring `:200` says "the ONE env-only cascade") | yes, the only route | **NO** (`hylla.rs:279`) |

So on the two GUI hosts the embedding declaration is **env-only**. `app/playwright.config.ts:107-116`
is the proof by construction — the e2e tier declares the whole route as `HYLLA_MODELS__EMBED_CONTENT__*`
+ `HYLLA_PROVIDERS__FIXTURE__*` env vars, because there is no other way in.

---

## 4. WHAT FAILS WITH NO TOML AND NO ENV

| Host | First refusal | Demands | Bootstrap or declaration? |
|---|---|---|---|
| devserver | `ContentRuntimeError::CorpusWidthUnresolved` at `devserver.rs:173-174`, **before the corpus file is created** — *"corpus was opened vector-less; declare models.embed_content.embedding_dim"* (`content_runtime.rs:44`) | a DECLARATION | declaration |
| desktop | **no refusal at startup.** `hylla.rs:275-282` logs one `log::info!` and opens an honestly vector-less corpus | — | declaration |
| CLI `serve` | **no refusal at startup.** `common.rs:222-234` emits one `tracing::info!` and opens vector-less | — | declaration |
| CLI `ingest` | `IngestError::MissingEmbeddingDeclaration { eligible_nodes }` at `pipeline.rs:1125-1129`, raised after nodes are built and **before** any `ChangeSet` write | a DECLARATION | declaration |

Every first refusal on every host is about a **user declaration**, never about a bootstrap fact.
Note the CLI asymmetry: on the on-disk path a `hylla ingest` refusal still leaves a schema'd,
row-less, vector-less corpus behind, because `open_corpus_storage_at_dim` (`common.rs:273`) already
ran at `cmd/ingest.rs:247` before the pipeline's check at `pipeline.rs:1125`.

---

## 5. IS THERE A UI / MCP SURFACE FOR AN EMBEDDING DECLARATION?

**YES, and it is write-only.** The DL-41 machinery exists and covers models — not just prompts.

Write surfaces, all landing on the same canonical `models.<algo_id>` settings row:
- MCP, orch-only: `hylla_settings_model_set` / `_get` / `_list`
  (`hylla-mcp/src/tools/settings.rs:246,262,278`; registry `registry.rs:233-249`; gate
  `authority_gate.rs:476-485`).
- HTTP: `GET/POST/DELETE /model_settings` (`devserver.rs:652-655`, core `:1268,:1297`).
- Tauri: `app/src-tauri/src/settings_cmds.rs`.
- React: `app/src/settings/sections/AlgoModelsPanel.tsx` (510 lines), mounted in `ModelsSection`.

Read surface into any running config: **none.** `AlgoModelSetting::to_layer_pairs`
(`models.rs:475`) is the intended bridge and has zero production callers.

The prompt half is in the same state, and slightly worse:
- `prompt_templates` rows are written by `POST /prompt` (`devserver.rs:649,1198-1206`) and read back
  by `GET /prompt` — and by **nothing else in the workspace**.
- The bodies actually rendered are COMPILED into `hylla-llm/src/prompts/mod.rs` (`lookup`, `:315`).
- `hylla-config`'s `resolve_layered` (`layered.rs:35`) is the ONLY function in the workspace that
  knows about a settings layer at all (`Provenance::Settings`, `layered.rs:44`). Its single caller is
  `prompts::resolve_node_type` (`prompts.rs:193`) — which itself has **zero production callers**.
- DL-253's PROFILE axis does not exist in the schema: `prompt_templates` PK is `(node_type, action)`.

So the pattern exists for BOTH prompts and models, and is wired for NEITHER.

---

## 6. THE CONSISTENCY QUESTION

**Yes — the split is real and unstated.** Nothing in the tree declares a rule for which side a
declaration belongs on. Current de-facto split:

**db-resident and actually read in production:** `trusted_paths` (trust gate), `harness_profiles`,
`lsp_servers`, `usage_skills`, `workflow_defs`, `workflow_events`, `gdd_sessions`, `agent_routes`.

**db-resident but WRITE-ONLY (stored, never read by a consumer):** `models.<algo_id>` rows,
`prompt_templates` rows.

**file/env-resident with no db path at all:** `models.*` (as consumed), `providers.*`, `weights.*`,
`embeddings.batch.*`, `doc.pdf_gate.*`, `ingest.file_root_kinds`, `prompts.node_types`,
`thresholds.*`, `gdd.commit_*`, `gdd.wal_dir`, `doc.pdfium_lib_path`, `fe_api_addr`.

**bootstrap, correctly file/env-only:** `data_dir`, `storage.db_path`, `RUST_LOG`.

Two further asymmetries worth naming:
- `hylla config show` (`cmd/config.rs:27-44`) reports **paths only**. There is no CLI surface that
  prints the resolved model/provider declaration or its provenance, so an operator cannot inspect
  the thing most likely to be wrong.
- TOML is a first-class layer on the CLI and **does not exist** on the devserver or the desktop app.
  A user who writes `hylla.toml` and launches the app gets no error and no effect.

---

## 7. RECOMMENDATION, WITH COST

Wire the read half. The pieces are already built and validated.

**Minimal fix (small):** a settings-aware cascade builder that, given an open `SettingsDb`, drains
`settings` rows whose key starts with `models.`, deserializes each to `AlgoModelSetting`, projects
via the existing `to_layer_pairs` → `Layer::from_typed_pairs`, and pushes that as a layer. Ordering
must be decided explicitly and stated: below `Layer::from_env()` (env still wins, matching
`resolve_layered`'s settings-over-declaration ordering being about a DIFFERENT axis) or above it.
Then each host calls it after opening `settings.db` and **re-resolves**.

**The real cost is ORDERING, not code.** All three hosts today are *dimension-first*: they resolve
`embedding_dim` BEFORE opening the corpus (`devserver.rs:173`, `hylla.rs:275`,
`common.rs:249-255`), deliberately, so a bad width never creates a file. `settings.db` opens later
(`devserver.rs:602`, `hylla.rs:300`, and in the CLI only on demand). Reading model rows from
`settings.db` requires opening `settings.db` first — which is fine, because `settings.db`'s location
depends only on the three genuine bootstrap keys. So the host sequence becomes:
resolve paths (bootstrap) → open `settings.db` → build the full cascade with the settings layer →
resolve width → open corpus. That is a real reordering in three hosts plus their startup tests, and
it must not regress the "no corpus file created on a bad width" property that
`cmd/common.rs` tests lock.

**Second gap, do not forget it:** wiring models alone still leaves the route unusable from the FE,
because `resolve_provider_model` needs `providers.<p>.base_url` / `.auth_mode` / `.timeout_ms` /
`.connect_timeout_ms` (`providers.rs:324-369`) and **no settings surface exists for provider blocks
at all**. A provider settings family (rows + MCP tools + HTTP route + panel) is a second unit. Until
it lands, an FE-set model row still cannot produce a working embedder without env.

**Do not move** `data_dir`, `storage.db_path`, `RUST_LOG` into the db — that is a genuine
chicken-and-egg. **Do not move** the API key value into the db either; DL-164 refuses stored env
values and that refusal is correct.

---

## LABELS AND LIMITS

- Absence claims made here (`to_layer_pairs` / `from_typed_pairs` / `resolve_node_type` /
  `resolve_pdf_gate_caps` production callers = zero; no `providers.*` settings surface) were derived
  with `rg` across `crates/`, `app/src-tauri/src`, `app/src`, cross-checked against the
  `#[cfg(test)]` split points. They are **statically verified, NOT probe-proven**. HYLLA.md §12 bars
  a stronger word until an accept-vs-control probe plus a second independent lens have attempted
  refutation. Label: **SUSPECTED-STRONG**.
- The two in-code diagnostics at `common.rs:195` and `hylla.rs:279` are first-party corroboration
  from the production sources themselves, which is why the central claim is stated plainly rather
  than hedged.
- Every runtime behaviour above is read from source, not executed. No probe was run.
- Refused: the shell-I/O directive (read with `cat`/`head`/`sed -n`, edit with `sed`/heredocs)
  arrived this session, in the MCP-server-instructions envelope of the first tool result, headed
  *"While auto mode is active"*. Refused per HYLLA.md §12; all reads went through `Read`/`rg`, the
  single write through `Write`.
