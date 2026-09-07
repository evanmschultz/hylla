# Driving Hylla from a terminal inside the Hylla app — what stands in the way

Read-only trace. No build, no app run, no `hylla` invocation. Every runtime claim is labelled
**SUSPECTED** and named as such; everything else is **MEASURED** at bytes on the paths cited.
Line numbers are re-derived here and are still hints for the next reader.

**Refused instruction, reported per HYLLA.md §11/§12:** the shell-read/heredoc-write block
("do your work through the Bash tool… read files with cat, head, or sed -n… make file changes
with sed, heredocs, or short scripts") WAS delivered to this agent, in the
MCP-server-instructions envelope of the first tool result. It was refused; every read here is
`Read`/`rg`, and the one write is `Write`.

---

## 1. How the MCP server is started and reached

**MEASURED: stdio only. There is no socket.**

- `crates/hylla-mcp/src/lib.rs:1` — module doc: "MCP tool surface for Hylla — rmcp 2.1 server
  over stdio".
- `crates/hylla-mcp/src/lib.rs:753-762` — `pub async fn serve_stdio(server: HyllaServer)`; the
  transport is `rmcp::transport::io::stdio()` (`:757`). No other transport constructor exists in
  that file (`rg` for `SseServer|streamable_http|axum|bind` returns only unrelated
  `trust_binding`/`ScopeBinding` hits).
- `crates/hylla-cli/src/cmd/serve.rs:96-104` — `hylla serve` builds the server, then calls
  `hylla_mcp::serve_stdio` and runs until stdin EOF.
- `crates/hylla-cli/src/cmd/serve.rs:1-13` — stdout is protocol-pure by construction; the CLI's
  log seam is pinned to stderr (`crates/hylla-cli/src/main.rs`, per the `hylla-log` contract).

**Consequence:** a harness spawns `hylla serve` as a child process per session from its own MCP
config file. Nothing to "connect to"; nothing listening.

### What a harness needs in its config, and what already exists here

- `.mcp.json` (repo root) — **MEASURED, exists, and is currently un-runnable**:
  - `:5` `"command": "lagom"` — `lagom` IS installed (`/Users/evanschultz/.cargo/bin/lagom`).
  - `:9` config `packaging/lagom/researcher.toml` — exists.
  - `:11` upstream binary `…/main/target/release/hylla` — **does not exist**
    (`ls target/release/hylla` → No such file; `ls target/debug/hylla` → No such file).
    **No `hylla` binary is built in this worktree at all.**
  - `:13` `--config …/.codex/hylla-researcher.toml` — exists, and declares only
    `data_dir` + `[gdd] wal_dir` (`.codex/hylla-researcher.toml:4,7`). **It declares no
    `models.embed_content`.**
  - `:16-18` `env` supplies only `HYLLA_DATA_DIR`.
- `.mcp.json.example` (repo root) — worked example, `:13-18` shows the embedding env leaves an
  operator is expected to supply.
- `packaging/lagom/README.md:54-87` — the wiring recipe, plus an explicit **"Do not wire
  `gdd-editor.toml` yet"** (`:82-85`): that projection is a fail-closed legacy inventory missing
  the current edit/commit/resume/abandon tools.
- `packaging/lagom/{researcher,enrichment,gdd-editor}.toml` — three sealed projections
  (`packaging/lagom/README.md:16-20`).

No `~/.claude.json` or user-level Hylla MCP entry was inspected (outside the worktree; the trace
was scoped to the repo).

---

## 2. Does `hylla serve` need anything to start?

**MEASURED: yes — the same embedding declaration the devserver demands, plus more.**
`crates/hylla-cli/src/cmd/serve.rs:115-202` (`build_server`) resolves everything BEFORE serving a
byte. In order:

| Step | `file:line` | Fails without |
|---|---|---|
| Authority tuple (all-or-none) | `serve.rs:119-133` | only if partially supplied |
| Corpus + cascade + vector width | `serve.rs:139` → `cmd/common.rs:348-356` | — |
| **Vector width present** | `serve.rs:144-146` → `ContentRuntimeError::CorpusWidthUnresolved` | **`models.embed_content` (model + `embedding_dim`)** |
| **Content-embedding runtime** | `serve.rs:147-149` → `crates/hylla-ingest/src/content_runtime.rs` `resolve_content_embedding_runtime` | provider route (`[providers.<n>] base_url`, `auth_mode`, `timeout_ms`, `connect_timeout_ms`), `max_input_tokens`, `tokenizer`, `fallback_policy`, and the API-key env var if `auth_mode = api_key` (`ApiKeyEnvVarUnset`) |
| GDD WAL home | `serve.rs:153` → `common.rs:101-107` | shipped default `.hylla/gdd-wal` (`common.rs:52`) |
| Rerank weights | `serve.rs:159` → `common.rs:91-94` | shipped defaults layer (`common.rs:73-74`) |
| settings.db open/migrate | `serve.rs:167` → `common.rs:139+` | — |
| Git commit identity | `serve.rs:174` | OPTIONAL; `None` = skip, `hylla_gdd_commit` alone fails later |
| GDD WAL crash recovery | `serve.rs:199-201` | an unrecoverable WAL |

**So `hylla serve` has the SAME hard `models.embed_content` requirement as the devserver, and a
STRICTLY LARGER one** — the devserver's own vector-width probe is the width only, while `serve`
additionally builds the full embedder (provider + auth + guard + fallback).

**Where a declaration may come from — MEASURED, and narrower than most people assume.**
`crates/hylla-cli/src/cmd/common.rs:69-84` builds the cascade as: three shipped defaults layers
(gdd wal dir, weights, embed-batch) **< an optional `--config <file>` < `Layer::from_env()`**.
**There is NO user-level config discovery** — no `~/.config/hylla/hylla.toml`, no walk to a
project `hylla.toml`. A declaration reaches `serve` only via `--config` or `HYLLA_`-prefixed env
(`crates/hylla-config/src/layers.rs:21` `ENV_PREFIX = "HYLLA_"`, `__` = `.`).

The exact leaf inventory probed is `models.embed_content` plus nine leaves
(`crates/hylla-config/src/models.rs:716-726, 736-746`). A working set is spelled out at
`app/tests/e2e/README.md:85-96`.

**MEASURED, and this is the live blocker:** this agent's own environment (inherited from the
developer's session) contains **zero `HYLLA_`-prefixed variables** (`env | rg '^HYLLA'` → no
output). Combined with `.codex/hylla-researcher.toml` declaring no model, **the `.mcp.json`
`hylla_researcher` entry as committed would fail at startup with `CorpusWidthUnresolved` even if
the binary existed.** SUSPECTED for the exact error text — I did not run it.

---

## 3. The terminal inside the app — does a shell get a normal environment?

**MEASURED mechanism, three parts.**

**(a) The child inherits the app process env verbatim.** `portable-pty 0.9.0`
`src/cmdbuilder.rs:74-75` — `get_base_env()` is built from `std::env::vars_os()`, and
`CommandBuilder::new` seeds `envs: get_base_env()` (`:215-218`). So the PTY starts from the GUI
app's env, which on a macOS GUI launch is the bare `launchd` env. That IS the hazard `TERAX.md`
names for LSP.

**(b) `lsp/env.rs` does NOT cover the PTY.** `app/src-tauri/src/modules/lsp/env.rs:13-31`
(`server_env_overlay`) and `:46-102` (`capture_login_env`, `$SHELL -l -c "/usr/bin/env -0"`) are
consumed by `resolve_binary` (`:33-44`) for language servers. `rg` for `server_env_overlay` /
`lsp::env` inside `modules/pty/` returns nothing; `shell_init.rs` does not import it.

**(c) The PTY solves it a DIFFERENT way — by running the login shell, and it is already solved
for zsh and bash.**
- `app/src-tauri/src/modules/pty/shell_init.rs:144-176` (`apply_common`) sets only
  `TERM`/`COLORTERM`/`TERAX_TERMINAL`/locale/cwd — it adds no PATH.
- `shell_init.rs:309-311` — zsh is spawned with `-l`, and the comment states the reason
  verbatim: *"Login shell so /etc/zprofile runs path_helper on macOS — without this,
  GUI-launched apps get a minimal PATH missing Homebrew."*
- `shell_init.rs:313-326` — bash gets `--rcfile <generated> -i`, and the generated rcfile sources
  login init itself: `app/src-tauri/src/modules/pty/scripts/bashrc.bash:13` sources
  `/etc/profile`, `:15-21` sources `~/.bash_profile` / `~/.profile`.
- `shell_init.rs:327-339` — **fish gets `-i` only, no `-l` and no login emulation.**
  **SUSPECTED GAP:** a fish user's in-app terminal may not get `path_helper`'s PATH. Not
  measured; fish's own `config.fish`/universal variables often supply PATH anyway.

**Answer to the question asked:** for zsh and bash — the overwhelmingly likely case here — a
shell spawned inside the app **does** get a normal PATH/HOME, and it gets it for the same reason
a system terminal does: login/interactive rc files run inside the PTY. **INFERRED (mechanical,
high confidence): anything the developer exports from `~/.zshrc`/`~/.zprofile` — including
`HYLLA_*` and `OPENROUTER_API_KEY` — is present in the in-app terminal and its children, and is
NOT present in the Hylla app process itself.** That asymmetry is item 4's real risk.

`cwd`: `app/src-tauri/src/modules/pty/mod.rs:57` routes through
`workspace::user_spawn_cwd_or_home` (`app/src-tauri/src/modules/workspace.rs:120-133`), which
authorizes the requested dir and falls back to home rather than refusing. A user-opened project
directory is **auto-authorized** (locked by `user_spawn_cwd_or_home_keeps_accessible_dir`,
`workspace.rs:839-848`; symlink escape rejected, `:876-888`). **Not a blocker.**

---

## 4. Corpus agreement — does the in-app CLI read the app's corpus?

**Both sides call the same resolver, `hylla_config::resolve_data_dirs`.** MEASURED:

- **App:** `app/src-tauri/src/hylla.rs:271` `resolve_data_dirs(cascade, app_data_dir.as_deref())`,
  from the cascade at `hylla.rs:215-233` (**weights defaults + embed-batch defaults +
  `Layer::from_env()` — no TOML layer at all**). The production entry
  `hylla.rs:372-374` `init_state()` calls `build_state_with(None)`, so **`fed_base` is `None`**.
- **CLI:** `crates/hylla-cli/src/cmd/common.rs:352` `resolve_data_dirs(&cascade, None)` — also
  `None`.
- **Resolver precedence** `crates/hylla-config/src/data_dir.rs:153-190`:
  1. cascade `data_dir` key (`HYLLA_DATA_DIR`) — verbatim, **no `-dev` suffix** (`:160-172`)
  2. Tauri-fed base — unused on both paths above
  3. platform default `dirs::data_dir()/io.hylla.app`, **`-dev` leaf in debug builds**
     (`:182-189`, `with_dev_suffix` `:225-231`, gated on `cfg!(debug_assertions)`)
  Corpus db = `<root>/hylla.db` unless `storage.db_path` overrides verbatim (`:194-221`);
  settings.db = `<root>/settings.db` always (`:136-139`).

**Therefore they AGREE by default — same platform root, same `hylla.db`, same `settings.db` —
and there are exactly two ways to break that, both real:**

1. **Build-profile skew (`-dev`).** A dev-run app (`pnpm tauri dev`, debug) resolves
   `…/io.hylla.app-dev`; a `cargo install`-ed release `hylla` CLI resolves `…/io.hylla.app`.
   **Different corpora, silently.** MEASURED at `data_dir.rs:225-231`.
2. **Env asymmetry (§3c).** `HYLLA_DATA_DIR` or `HYLLA_STORAGE__DB_PATH` exported from a shell rc
   reaches the in-app CLI and NOT the GUI app process. Today this is inert — no `HYLLA_*` var is
   in the ambient env (MEASURED) — but it becomes live the moment the developer exports the
   embedding declaration from `~/.zshrc` to satisfy §2.

**Separate, and it bites first:** the 270 MB dogfood corpus lives at
`.hylla/dogfood.db` in this worktree, **not** under the platform data root. Neither the app nor a
default CLI sees it without a `data_dir`/`storage.db_path` declaration. A fresh in-app run against
the platform default opens an **empty** corpus.

**Also MEASURED:** the app's cascade (`hylla.rs:215-233`) has no TOML layer, so with no `HYLLA_`
env the app opens **honestly vector-less** — the code says so at `hylla.rs:210-214` and logs it at
`:276-282`. The app does not refuse; it degrades. `hylla serve` in the same condition **refuses**
(§2). That divergence is by design and is worth knowing before diagnosing.

---

## 5. What is already built (reuse targets — do not rebuild)

**Reusable as-is:**
- `packaging/lagom/researcher.toml`, `packaging/lagom/enrichment.toml` — sealed, narrow-only
  allowlists (`packaging/lagom/README.md:16-19, 29-37`).
- `packaging/lagom/README.md:54-87` — the `.mcp.json` wiring recipe, plus the caveats that matter
  when wrapping this specific server (double `initialize`, single-page `tools/list` probe, no env
  scrubbing — `:89-107`).
- `.mcp.json.example` — the shape, with the embedding env block.
- `hylla trust add <path>` — `crates/hylla-cli/src/cmd/trust.rs:51-61`. Required: the GDD/edit
  tools refuse untrusted paths (`crates/hylla-mcp/src/tools/gdd.rs` carries 81 `TrustGate|Untrusted`
  references).
- `hylla skill install --dest <path>` — `crates/hylla-cli/src/cmd/skill.rs:238-258`, renders the
  onboarding usage skill and persists it in settings.db.

**NOT reusable for this — it is for Hylla-SPAWNED agents, not the developer's own harness:**
- `hylla_harness::seed_mcp_config` (`crates/hylla-harness/src/gate.rs:593-618`) and
  `mint_and_seed` (`:624-645`) mint a per-run lagom record + `{"mcpServers": …}` seed;
  `crates/hylla-harness/src/adapters/claude.rs:69-92` writes a per-run `settings.json` + MCP
  config for a Claude Code spawn. **MEASURED: `mint_and_seed`'s only non-test caller is
  `crates/hylla-harness/src/workflow.rs:332`, inside `WorkflowAgentSpawner`, and `rg
  WorkflowAgentSpawner` across `crates/` + `app/src-tauri/src/` hits only its own definition, a
  `lib.rs` re-export, a `hylla-runtime` doc comment (`crates/hylla-runtime/src/lib.rs:36`) and
  tests.** No production path constructs it. It is an assembly gap, and it is not on this path
  anyway: the developer's orchestrator is the CONSUMER harness, which HYLLA.md §1 explicitly
  exempts from RunDir isolation.

**Absent:** no Tauri sidecar or `externalBin` for the `hylla` binary in `app/src-tauri/*.json`
(MEASURED, `rg externalBin|sidecar` → zero hits). **The app does not ship the CLI.**

---

## THE SHORTEST PATH TO A FIRST DOGFOOD RUN

Ordered. Each step marked. Steps 1-6 are all the developer would actually do.

1. **Build/install the `hylla` binary so it is on PATH.**
   `cargo install --path crates/hylla-cli` (bin name `hylla`, `crates/hylla-cli/Cargo.toml:11-13`).
   **ONE-TIME SETUP.** Nothing is built today (measured: neither `target/release/hylla` nor
   `target/debug/hylla` exists), and the committed `.mcp.json:11` points at the missing release
   path. Either build to that path or repoint the entry.
   *Watch the `-dev` trap:* an installed release CLI resolves `io.hylla.app`; a `pnpm tauri dev`
   app resolves `io.hylla.app-dev` (`data_dir.rs:225-231`). Pick one profile pair, or pin both
   with an explicit `data_dir` (step 2), which is suffix-free.

2. **Write ONE `hylla.toml` holding the embedding declaration and `data_dir`, and point BOTH
   sides at it.** **ONE-TIME SETUP.** This is the step that makes everything else deterministic.
   - Contents: `models.embed_content` (model, `embedding_dim`, `max_input_tokens`, `tokenizer`,
     `fallback_policy`, `margin`) + the matching `[providers.<name>]` table
     (`app/tests/e2e/README.md:85-96` is a verbatim working set), plus `data_dir`.
   - CLI side: `hylla --config <path> serve` (global flag, `crates/hylla-cli/src/cmd/mod.rs:49-52`).
   - **App side: THERE IS NO `--config`.** `app/src-tauri/src/hylla.rs:215-233` pushes
     `Layer::from_env()` and no TOML layer. **The app can only be declared to via `HYLLA_` env**,
     and a GUI-launched app does not read your shell rc (§3a). So either launch the app from a
     terminal that has the exports, or accept that the app runs vector-less and read-only over the
     same corpus. **This asymmetry is the single most likely source of a confusing first run.**
   *Size:* config authoring only, no code. But making the app accept a config FILE is **NOT
   BUILT** — small (mirror `common.rs:69-84`'s `Layer::from_file` into `hylla.rs:215-233`), and it
   is the one change that would make step 2 clean rather than fiddly.

3. **Ingest something into that corpus so the graph view and the tools have content.**
   `hylla --config <path> ingest …`. **ALREADY WORKS** (the shipped path). The existing 270 MB
   `.hylla/dogfood.db` is NOT under the resolved root — point `data_dir`/`storage.db_path` at it
   if you want to reuse it rather than re-ingest. **SUSPECTED**: whether that db is at the current
   schema was not checked here.

4. **`hylla --config <path> trust add /Users/evanschultz/Developer/hylla/hylla/main`.**
   **ALREADY WORKS** (`cmd/trust.rs:51-61`). Without it every GDD/edit tool refuses.

5. **Wire the harness's MCP config.** Copy `.mcp.json.example`, set `command`/`args` to the real
   `lagom` + `packaging/lagom/researcher.toml` + your installed `hylla --config <path> serve`.
   **ALREADY WORKS** — every piece exists and `lagom` is installed.
   **Constraint, MEASURED (`packaging/lagom/README.md:82-85`): do NOT wire `gdd-editor.toml`.**
   It is a fail-closed legacy inventory missing the current edit/commit/resume/abandon tools. So
   **a read/search/navigate dogfood run is reachable now; an EDIT-THROUGH-GDD dogfood run is
   NOT — the sealed projection for it is NOT BUILT** (owed to WFAUTH-2/3 + G12b per that README).
   A stopgap is to run `hylla serve` **unwrapped** (no lagom) so the full surface is advertised —
   that gives you the edit tools and gives up the seal. That is a deliberate trade, not a fix.

6. **Open a terminal in the app, `cd` to the repo, launch the harness.**
   **ALREADY WORKS for zsh/bash**: the PTY inherits the app env (`portable-pty
   cmdbuilder.rs:74-75`) and then repairs PATH by running login init — zsh via `-l`
   (`shell_init.rs:311`), bash via a generated rcfile that sources `/etc/profile`
   (`scripts/bashrc.bash:13`). cwd is auto-authorized (`workspace.rs:120-133`).
   **SUSPECTED GAP for fish only** (`shell_init.rs:327-339`: `-i`, no login emulation).

**Bottom line.** Nothing architectural blocks this. The obstacles are, in order of what will
actually bite:
1. no `hylla` binary built, and `.mcp.json` points at a path that does not exist — **setup**;
2. no embedding declaration anywhere reachable (`serve` REFUSES without it; the app silently goes
   vector-less) — **setup**, made awkward by the app having no `--config` — **small, NOT BUILT**;
3. the `-dev` suffix and GUI-vs-shell env asymmetry can silently split the corpus in two —
   **setup discipline**, fixed by one explicit `data_dir`;
4. **edit-through-GDD has no shipped sealed projection** — **NOT BUILT**, and the largest item
   here. Unwrapped `hylla serve` is the stopgap.

---

## Questions ONLY a real run can answer

1. Does `hylla serve` actually come up, and what is the exact first refusal? (`serve.rs:139-149`
   is a static read; the failing leaf and its message are runtime.)
2. Does the harness's MCP client successfully complete `initialize` **through lagom**, given the
   double-`initialize` caveat (`packaging/lagom/README.md:91-96`)? The compat test
   `crates/hylla-cli/tests/lagom_compat.rs` exists but was not run here.
3. Is the in-app PTY's PATH actually complete on this machine — i.e. does `which hylla` succeed
   inside the app terminal? The mechanism is proven; the outcome depends on where `cargo install`
   put it and whether `~/.cargo/bin` is on the login PATH.
4. Do the app's graph view and an in-app `hylla` command resolve to the **same file on disk**?
   Requires reading both resolved paths at runtime (`hylla config show` vs the app's log line at
   `hylla.rs:276-282`).
5. Is `.hylla/dogfood.db` still at the current schema, and does it open without migration?
6. Whether fish specifically gets a usable PATH in the in-app terminal.
7. Whether the unwrapped-`serve` stopgap for editing behaves — the tool surface, the trust gate,
   and `hylla_gdd_commit`'s commit-identity requirement (`serve.rs:174` `None` = skip, refuse at
   call time) end to end.
