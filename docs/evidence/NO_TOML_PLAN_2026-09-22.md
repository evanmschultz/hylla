# No TOML settings: removal plan (DL-361 item 2, as narrowed by DL-362)

Plan only. No code changed. Code measured on `work/notoml` at `75affbd4`. Rulings read from main
at `1d5fe2b9`, which adds DL-362 (`docs/MVP_DECISIONS_LOG.md:14103-14130` on main).

## TLDR

1. TOML is still read at runtime: 3 files and 2 MCP parameters (section 3).
2. The phone link comes first and does NOT wait on this plan. The `phone-settings` lane already
   builds its typed `phone_link` row. U4a only switches the desktop to read it.
3. DL-362 changes the shape. The phone gets its own settings.db. Every setting declares its
   owner (host or phone) and which child apps may see it. U1 carries both fields; U10 builds the
   phone's db.
4. Defaults stay shipped definitions (JSON, not TOML). Rows hold only what a user changed.
   So a fresh install still starts, and a new release's defaults still reach old installs (O6).
5. Eight open points (section 2). O6 and O7 block units; the rest do not.
6. U1 comes after `usettings` and `phone-settings`. Then U2a-U2e, U3, U4b and U6 fan out, each
   waiting only for the running lane it shares a file with.

---

## 1. Premise check

| claim | verdict | evidence |
| --- | --- | --- |
| DL-361 item 2 exists | TRUE | `docs/MVP_DECISIONS_LOG.md:14081-14089` |
| it supersedes DL-337 item 1's process-config clause and INV-010's TOML layer | TRUE | `:14066-14067` |
| DL-362 narrows it | TRUE (main only) | main `:14105-14107`: supersedes "a change on either side changes the other, theme included"; keeps "every setting lives in a settings.db, and TOML is removed" |
| TOML is still read | TRUE | inventory A |
| work already done | FALSE | `SPEC.md:41` still says "defaults < TOML < env"; `crates/hylla-cli/src/cmd/mod.rs:51-54` still takes `--config` |

What DL-362 requires of this plan (main `:14114-14130`):
- The phone has its own settings.db (item 1).
- Core logic is owned by the connected host; the phone never overrides it (item 2).
- Child apps get only the settings declared for them; reading outside that set is refused
  (item 3 and the same-turn clarification).
- Phone-local vs host-owned is a DECLARED split, never guessed at runtime (item 4). A phone
  write to a host-owned setting goes to the host, and the host's answer is final.

---

## 2. Open points: named, not decided

**O1. Bootstrap: where settings.db lives.** (DL-361 item 2 names it; orchestrator's to rule.)
- Today the root comes from the `data_dir` key (env `HYLLA_DATA_DIR`, a TOML file, or the
  desktop file), then the Tauri base, then the platform default. Debug builds add `-dev`
  (`crates/hylla-config/src/data_dir.rs:305-344`, `:396-404`).
- With TOML gone, only env, the Tauri base and the platform default remain. The desktop file
  already refuses `data_dir` (`app/src-tauri/src/desktop_settings.rs:17-19`, `:159-168`).
- Recommendation: keep `HYLLA_DATA_DIR`, the fed base, the platform default and `-dev` as they are.
- Second bootstrap key: **`storage.write.*` is the budget that OPENS settings.db**
  (`app/src-tauri/src/hylla.rs:494`, `crates/hylla-cli/src/cmd/common.rs:161-169`). A row cannot
  declare the budget used to read it. Options: (a) open with the shipped definition and env only;
  (b) open with it, then use the row for every later open. Recommendation: (b).
- `storage.db_path` is NOT bootstrap: settings.db never depends on it (`data_dir.rs:261-264`).

**O2. Secret values.** (DL-361 item 2 names it.)
- Rows hold only the variable NAME (`key_env_var`). The value is read at call time
  (`hylla_config::resolve_secret_from_env`, `crates/hylla-config/src/lib.rs:477-486`).
- Recommendation: no change. Nothing in this plan stores a value.

**O3. Do `HYLLA_*` env overrides of ordinary settings survive?** New point, not in the ruling.
Blocks U9 only.
- Today's order is NOT the same everywhere:
  - The CLI and desktop cascades put env on top: shipped < `models.*`/`providers.*` rows <
    `--config` < env (`common.rs:253-263`, `:304-309`; `hylla.rs:467-476`).
  - The per-key helper puts ROWS on top: `resolve_layered` returns `settings` before
    `declaration` (`crates/hylla-config/src/layered.rs:41-48`), and env reaches it only inside
    `declaration`. The prompt taxonomy uses it (`prompts.rs:322`), so a row there already beats env.
  - Rows-only today: `enrichment.claim_policy`, `lsp.session_*` (no env layer at all).
- "Settings ONLY through the app" (DL-361 item 2) reads as removing env for ordinary keys.
- Env-dependent today: Playwright's embedding route (`app/playwright.config.ts:21,118,382`), the
  e2e README (`app/tests/e2e/README.md:216-226`), the refusal-dialog mode
  (`app/src-tauri/src/refusal.rs:31-56`).
- Options: (a) env above rows for every key; (b) env keeps only bootstrap keys, secret values,
  `RUST_LOG` and test guards; (c) env is a labelled per-launch override the app shows.
- Recommendation: (b), and it also settles the mismatch above: one order, `resolve_layered`'s.
  Owed to the developer: it narrows an escape hatch he may want.

**O4. Deny sets: a settings.db component or a packaging asset?**
- DL-304 item 1b put them at `packaging/lagom/deny/*.toml` (`crates/hylla-harness/src/deny.rs:52-58`),
  loaded at spawn (`crates/hylla-runtime/src/routes.rs:164-173`).
- DL-360 item 2 lists "deny sets and routes" as settings.db components
  (`docs/MVP_DECISIONS_LOG.md:13976-13977`). DL-360 supersedes nothing, so the two disagree.
- Recommendation: move them. A deny set is Hylla's own format. Developer confirms.
- Running lanes: `h1` has `crates/hylla-harness/src/deny.rs` dirty; `audit-denyjson` works in
  `crates/hylla-harness`. Whatever unit comes of this waits for both.

**O5. Skill definitions authored in TOML.**
- The CLI reads a user file (`crates/hylla-cli/src/cmd/skill.rs:195-197`). Builtin skills are
  compiled TOML strings (`crates/hylla-mcp/src/tools/skill.rs:980-986`).
- These are definitions, not settings. Recommendation: its own unit once the developer rules.

**O6. Defaults: seeded rows, or shipped definitions with sparse override rows?** Blocks U1.
The brief asked for "seeded default as an editable row". Measured, that breaks two things:
- **A fresh install stops starting.** Today a missing settings.db adds an empty layer and
  creates nothing: "resolving config must not mint state" (`common.rs:267-270`, `hylla.rs:482-484`).
  Every resolver then reads the shipped TOML layer (`common.rs:86-108`). Take that layer away and
  seed rows instead, and a first `hylla config show` or `hylla ingest` on a new data dir finds
  neither, so `weights`, `storage.write`, `embeddings.batch` and `workflow.run` fail `MissingKey`.
- **A new release's defaults never reach an existing install.** A seeded key "is never written
  again, whatever became of its row" (`crates/hylla-settings/src/seed.rs:1-5`). So a changed
  default or a new node kind stays at the first release's value. For the prompt taxonomy that
  also undoes per-kind layering: "Whole-table precedence would make redeclaring one kind silently
  delete every other" (`prompts.rs:278-281`); a missing kind is `MissingKey` (`prompts.rs:332`).
- Options:
  (a) seed every default as a row, and ship a migration per release that rewrites untouched rows;
  (b) keep defaults as shipped definitions (the TOML consts become JSON consts), and store only
      the fields a user changed. Resolve per field with `resolve_layered`: row > shipped.
      Nothing is created on read. The app lists every setting with its value and a
      "default" / "changed" label, plus Reset (deletes the row).
- Recommendation: (b). It keeps the no-mint rule, reuses `resolve_layered` (`layered.rs:35`), and
  keeps per-kind layering. Every value a user sets still lives in settings.db, and the shipped
  default is still overridable, so HYLLA §1 holds.
- Orchestrator's to rule. If "every setting lives in settings.db" is read as "every DEFAULT is a
  row", that is scope, and it goes to the developer.
- Knock-on for `phone-settings`: its `phone_link` row is a seeded whole struct with
  `deny_unknown_fields` (`lanes/wt-phone-settings/crates/hylla-settings/src/phone_link.rs:18-64`,
  `:257-260`). Under (b) a release that adds a tuning field reads an old row as corrupt
  (its own test `a_row_missing_a_bound_is_corrupt_never_completed`, `:447`). Do NOT hold the phone
  link for this. Land it as built; U1 converts it to the O6 rule afterwards.

**O7. The phone's own settings.db: which store?** Blocks U10. (DL-362 item 1.)
- Today the phone has none. Its preferences live in `tauri-plugin-store` JSON
  (`app/src/mobile/MobileApp.tsx:26-37`, `hylla-mobile.json`), and `mobile/src-tauri` depends on
  no Hylla crate but `hylla-remote-link` (`mobile/src-tauri/Cargo.toml:28`).
- Options: (a) `hylla-settings` on iOS (a workspace path dependency, so no external dependency
  question; libsql-ffi cross-compiling for iOS is UNMEASURED); (b) a phone-only store.
- Recommendation: (a), so both sides share one typed row format. Measure the iOS build first.
  Orchestrator's to rule; a new external dependency would stop and go to the orchestrator.

**O8. Which child apps exist, and what each may read?** (DL-362 item 3.)
- U1 gives every component a `children` list, EMPTY by default, so a child app sees nothing it
  was not given. Filling a list for a real child app is that app's unit, not this plan's.
- Named, not decided: which surfaces count as child apps (applets, graph/kanban windows).

**Lagom projections are NOT settings.** Recommendation, with reasons:
- `packaging/lagom/*.toml` is lagom's own format. The only reader is `lagom_config::load`
  (`crates/hylla-runtime/src/routes.rs:105-132`).
- A second reader re-opens the measured hazard where a sealed allowlist becomes passthrough
  (`routes.rs:108-116`). We own lagom (HYLLA §2); a format change lands in lagom.
- The POINTERS are settings and move: `lagom.policy_root` (`data_dir.rs:54`) and the route's
  `base_policy_ref` / `deny_set_ref` (already columns in `agent_routes`).
- Side note: `docs/DEFERRED.md:902` says lagom TOML has "zero production loader". Stale;
  `load_base_policy` is the loader. Not fixed here.

**Adjacent, and NOT TOML:** the desktop FE keeps preferences (theme included) in
`tauri-plugin-store` JSON (`app/src/modules/settings/store.ts:355`). Under DL-362 the desktop
theme is host-local and the phone's is phone-local. Moving those JSON stores into settings.db is
U10 (phone) and out of scope for the desktop.

---

## 3. Inventory A: every place TOML is read at runtime

`P` = production path; `T` = test only.

| # | reader | file:line | what | P/T | disposition |
| --- | --- | --- | --- | --- | --- |
| A1 | `Layer::from_file` | `crates/hylla-cli/src/cmd/common.rs:182-184` | global `--config <toml>` (`cmd/mod.rs:51-54`) | P | U3 removes the flag |
| A2 | `Layer::from_optional_file` | `app/src-tauri/src/desktop_settings.rs:148-170` | `<data root>/desktop-settings.toml`, seeded from `docs/examples/desktop-settings.toml` (`:28`, `:122-143`) | P | U4a (phone link), U4b (explorer) |
| A3 | `Layer::from_file` | `crates/hylla-bench/src/bin/hylla-bench-search.rs:92-95` | bench `--config` | P (dev tool) | U2e |
| A4 | writes `hylla.toml`, then `--config` | `crates/hylla-bench/src/headtohead/exec.rs:517-534`, `:570` | h2h `--hylla-embed-config` (`hylla-h2h.rs:55-57`) | P (dev tool) | U2e |
| A5 | `ThresholdTable::from_toml` | `crates/hylla-config/src/thresholds.rs:44`; called at `crates/hylla-mcp/src/tools/concepts.rs:969` | MCP param `thresholds_toml` (`:548`) | P | U6 |
| A6 | `Layer::defaults(&params.models_toml)` | `concepts.rs:956`, `:1155` | MCP param `models_toml` (`:557`) | P | U6 |
| A7 | `toml::from_str::<DenySetDocument>` | `crates/hylla-runtime/src/routes.rs:171` | `packaging/lagom/deny/*.toml` | P | O4 |
| A8 | `lagom_config::load` | `routes.rs:123` | `packaging/lagom/*.toml` | P | NOT a setting (section 2) |
| A9 | `SkillDef::from_toml` | `cmd/skill.rs:197`; `tools/skill.rs:986` | skill definitions | P | O5 |
| A10 | `Layer::defaults(<compiled TOML>)` | see B | shipped defaults as TOML strings | P | U1 converts them to JSON definitions; U7 deletes the TOML consts |
| A11 | `Cascade::standard(defaults, None)` | `crates/hylla-mcp/src/prompt_profile.rs:220`, `:250`; `crates/hylla-mcp/src/tools/ingest.rs:1105`; `crates/hylla-fe-api/src/bin/devserver.rs:579` | compiled defaults + env, no file | P | U2b, U2d |
| A12 | `Layer::from_file(&example)` | `app/src-tauri/src/lib.rs:2036`; `modules/remote/rpc.rs:722`; `rpc/cmd_hylla.rs:221`; `rpc/cmd_git.rs:646`; `rpc/cmd_fs.rs:1099`; `rpc/cmd_misc.rs:407` | tests parse the shipped example | T | U4a |
| A13 | shell `sed` on the file | `app/tests/self-pair/self-pair.sh:72-81` | uncomments `bind` | T | U4a |

Not settings (content or harness-native), and out of scope:
- `crates/hylla-deps/src/manifest.rs:138`, `:168`, `:199` parse the ingested repo's `Cargo.toml`/`Cargo.lock`.
- `crates/hylla-harness/src/adapters/codex.rs:137-165`, `:215` WRITE codex's own `$CODEX_HOME/config.toml`.
- `crates/hylla-harness/src/adapters/omp.rs:105` is omp's own `--config` argv.
- `.mcp.json.example:7-8` is the lagom proxy's `--config`, not Hylla's.
- The FE editor's TOML mode and file icons (`app/src/modules/editor/lib/languageDefinitions.ts:280-284`).
- xtask, `Cargo.toml`, `rust-toolchain.toml`, `rustfmt.toml`, `app/src-tauri/.cargo/config.toml`.
- Ingest fixture `crates/hylla-ingest/tests/fixtures/unit_kinds/sample.toml`.
- The mobile crate reads no TOML: `rg -c -i toml mobile/src-tauri/src` exits 1.

---

## 4. Inventory B: every TOML-backed setting

**Surfaces.** Host-owned: desktop Settings UI · MCP (orch-only admin tools) · call (a per-call
parameter, where the tool already takes one) · CLI `hylla settings` · the phone, which WRITES
THROUGH THE HOST: the host validates and its answer is final (DL-362 item 4). Phone-local: the
phone's own Settings, into the phone's own settings.db (U10). Nothing below is phone-local; every
key here runs on the host.

Existing surfaces today:
- models: MCP `hylla_settings_model_{set,get,list}` in `crates/hylla-mcp/src/tools/settings.rs`
  (`:169-230`; registry `crates/hylla-mcp/src/registry.rs:240-256`).
- models, providers, routes, harness, prompts: Tauri and fe-api
  (`app/src-tauri/src/settings_cmds.rs:519-711`, `crates/hylla-fe-api/src/router.rs:186-213`).

U1 builds one typed surface over every component below.

**Row shape (per O6 recommendation).** One row per COMPONENT, typed like the rows that already
exist (`lsp.session_bounds`, `enrichment.claim_policy`, and `phone-settings`'s `phone_link`). The
row holds only the fields the user changed. The shipped definition is a compiled JSON const,
resolved per field by `resolve_layered`. A write merges the row over the shipped definition and
runs the component's existing validator BEFORE it is stored; a refusal writes nothing.

| component (row key) | fields | reader file:line | shipped default today | owner | migration |
| --- | --- | --- | --- | --- | --- |
| `weights` | `veracity_weight,activation_weight,ucb_c,decay_half_life_snapshots,decay_floor` | `crates/hylla-config/src/weights.rs` (`resolve_weights_config`) | `weights.rs:49-56` | host | `--config`/desktop file |
| `embeddings.batch` | `max_batch_tokens,max_batch_items,max_batch_bytes` | `batch_budget.rs:43,63,120,131`; `models.rs:528-532,642,651` | `batch_budget.rs:35-40` | host | same |
| `doc.pdf_gate` | `max_file_bytes,max_object_count,max_nesting_depth,max_decompression_ratio,max_total_decompressed,max_pages` | `pdf_gate.rs:74` | `pdf_gate.rs:41-49` | host | same |
| `workflow.run` | `spawn_concurrency,step_concurrency,emitter_capacity,max_retries,base_backoff_ms,max_backoff_ms,upstream_probe_ms` | `workflow_run.rs:49-61` | `workflow_run.rs:37-46` | host | same |
| `storage.write` | `busy_timeout_ms,max_attempts,base_backoff_ms,max_backoff_ms` | `storage_write.rs:33-39` | `storage_write.rs:24-30` | host; first open uses shipped (O1) | same |
| `ingest.split` | `max_chars` | `split_size.rs:30,43` | `split_size.rs:24-27` | host | same |
| `ingest.file_root_kinds.<kind>` | one row per kind | `ingest.rs:24,35` | `ingest.rs:18-21` | host | same |
| `prompts.node_types.<raw>` | one row per RAW kind, fed into the existing `settings` map of `resolve_node_type` (`prompts.rs:297-301`; production callers pass an empty map today, `prompt_profile.rs:251`) | `prompts.rs:155,222`; builtin `:269-273` | `prompts.rs:69-152` | host | same |
| `search.vector` | `mode,candidates,search_l,insert_l,max_neighbors,alpha,compress_neighbors` | `vector_search.rs:18-29,77,106-107` | none (optional; absent = undeclared) | host | same |
| `thresholds.<model_id>` | `embed,judge` | `thresholds.rs:44-56` | none | host | U6: from the call's TOML text to JSON |
| `models.<algo>` | — | `models.rs`, `providers.rs:827` | none | host | ALREADY rows (`MODEL_SETTING_PREFIX`); file/env values imported |
| `providers.<id>` | `base_url,auth_mode,key_env_var,timeout_ms,connect_timeout_ms` | `providers.rs:462-507` | none | host | ALREADY rows |
| `gdd` | `wal_dir,commit_name,commit_email` | `common.rs:327-352`; `git_identity.rs:23-26,50-51` | `wal_dir = ".hylla/gdd-wal"` (`common.rs:53`) | host | same |
| `lagom.policy_root` | — | `data_dir.rs:54,287-303` | none | host | same |
| `doc.pdfium_lib_path` | — | `cmd/ingest.rs:725-728` (reads `--config`); `tools/ingest.rs:1104-1107` (env only) | none | host | same. **Defect found:** MCP ingest ignores `--config`, so the two paths disagree today |
| `storage.db_path` | — | `data_dir.rs:43,365-394` | none | host (O1) | same |
| `phone_link` | built by `phone-settings`: `enabled, listen, commands, tuning{23 fields}` (`lanes/wt-phone-settings/crates/hylla-settings/src/phone_link.rs:27-64`) | desktop today: `app/src-tauri/src/modules/remote/{server.rs:39-73,rpc.rs:51-57,share.rs:25-42,pairing.rs:19,link_store.rs:18}`, `modules/pty/fanout.rs:13-15` | `docs/examples/desktop-settings.toml:29-169` → `phone_link.json` in that lane | host | desktop file, U5 (key map below) |
| `explorer` | `protected_paths,protected_bundle_suffixes` | `modules/fs/protected.rs:16-17,94-117` | per-OS `SEED` `protected.rs:19-42` | host | desktop file |
| bootstrap (stays env) | `data_dir`, `desktop.refusal_dialog`, `desktop.refusal_dialog_record`, `RUST_LOG`, `HYLLA_TEST_NO_REAL_DATA_DIR`, `NEXTEST`, `fe_api_addr` (dev-only, e2e claims ports per worktree) | `data_dir.rs:40,313`; `refusal.rs:15-18`; `log_directive.rs:6,31`; `data_dir.rs:60-67`; `devserver.rs:74,305` | — | — | a `data_dir` in any file is refused today; unchanged |
| already rows | `enrichment.claim_policy`, `lsp.session_bounds`, `lsp.session_pool` | `hylla-settings/src/enrich_claim.rs:25`, `lsp_session.rs:17,116` | — | host | unchanged (O6 conversion only) |

**DL-361 guards the `phone_link` row must keep**, whatever lane writes it:
- Item 3, an empty command list means no shell. The shipped row has `commands: []`
  (`phone_link.json`), and the desktop must spawn nothing for an empty list.
- Item 4, a `0.0.0.0` listen address is refused. `PhoneLink::validate` refuses every
  unspecified host (`phone_link.rs:124`, `:133`, test `every_way_of_writing_every_network_is_refused` `:343`).
  A refused write leaves the row unchanged (test `:410`).
- U4a's observable re-proves both on the desktop path, not only in `hylla-settings`.

**The 25 `remote_terminal` file keys and where each lands in `phone_link`.**
`rg -o --no-filename '"remote_terminal\.[a-z_]+"' app/src-tauri/src | sort -u` returns 26 hits:
the 25 below, plus `remote_terminal.no_such_key` from the test at `desktop_settings.rs:205`.
- `bind` → `listen`, and `enabled = true` when the file set it.
- `commands` → `commands`.
- The other 23 → `tuning.<same name>`: `origins pairing_ttl_secs device_ttl_secs
  expiry_recheck_secs replay_ring_bytes broadcast_chunks osc_selectors osc_max_bytes
  reply_hold_max typing_hold_ms typing_wait_limit_ms typing_queue_max outbound_frames
  concurrent_calls pending_handshakes handshakes_per_source handshake_window_secs
  failed_auths_before_revoke record_buckets keystroke_tick_ms keystroke_chaff_min_ms
  keystroke_chaff_max_ms keystroke_record_bytes`.

**How existing values move (all migrations).** Read once, write rows, report.
- Only a value that differs from the shipped definition is written.
- An existing row with a DIFFERENT value is never overwritten. The import refuses and names the key.
- Every import writes a marker row, `migration.toml.<source>`: source path, source sha256, keys
  written. A second run finds the marker and does nothing.
- Nothing is deleted. The desktop file is renamed `desktop-settings.toml.imported`. The rename
  touches the user's disk, so the orchestrator confirms it before U5 dispatch.
- The report is one line: "Imported N settings from <path>". It goes to the log and the Settings panel.

---

## 5. Inventory C: docs that describe the TOML layer

| file:line | says | fix (U8) |
| --- | --- | --- |
| `SPEC.md:41` | INV-010 "defaults < TOML < env" | shipped definitions < rows (< env per O3); bootstrap per O1 |
| `HYLLA.md:1217` | hylla-config row "defaults < TOML < env" | same |
| `README.md:95` | MCP example passes `--config /absolute/path/to/hylla.toml` | drop the flag |
| `README.md:117-131`, `:170`, `:229`, `:278` | a TOML config file, `config show`, ingest examples | settings through app / MCP / `hylla settings` |
| `README.md:456-457` | roadmap: git-tracked `hylla.toml` + `hylla.local.toml` | contradicts DL-361; the developer decides what replaces project sharing |
| `CONTRIBUTING.md:137-138` | a new `remote_terminal` key goes in `docs/examples/desktop-settings.toml` | goes in the `phone_link` struct and its seed |
| `docs/MVP_EXECUTION_PLAN.md:28` | Em5C "defaults<TOML<settings.db<env" | superseded by DL-361 |
| `app/tests/e2e/README.md:260` | `embed_content_declaration` emits TOML | seeds rows |
| `app/tests/self-pair/README.md:31`, `:52-54` | edit `bind` in the file | set the row |
| `docs/examples/desktop-settings.toml` | the file itself | deleted in U4b, once both halves have moved (tracked file: orchestrator approves) |
| `crates/hylla-config/src/lib.rs:1-17`, `layers.rs:1-7`, `cascade.rs:1-2`, `data_dir.rs:11-12,38-39,49-50` | module docs name the TOML layer | rewritten in U7 |

---

## 6. Units

Proving observable for the whole plan: every row in inventories A and B maps to a unit, and the
section 7 oracles return only the listed residue.

**Running-lane collisions** (re-measured with `git -C <lane> status --short`, main at `1d5fe2b9`):
- `i3a`: `app/src-tauri/src/hylla.rs`, `crates/hylla-fe-api/src/bin/devserver.rs`,
  `crates/hylla-bench/src/bin/hylla-bench-search.rs`, `crates/hylla-ingest/src/{content_runtime,pipeline,split,embedding,lib}.rs`.
- `usettings`: `crates/hylla-settings/src/{lib.rs,migrate.rs}`. This plan adds NO DDL; U1 edits `lib.rs`.
- `phone-settings`: `crates/hylla-settings/src/lib.rs` (modified), new `phone_link.rs` (461 lines),
  `seed/phone_link.json`, `seed/phone_link_full_app.json`. It owns the `phone_link` row. It is
  still growing: a second read added `app/src-tauri/src/lib.rs` (modified) and a new
  `app/src-tauri/src/phone_link.rs`, so it is now reaching into the desktop half (U4a).
- `w1`: `app/src-tauri/src/settings_cmds.rs`, `crates/hylla-fe-api/src/router.rs`.
- `c1`: `crates/hylla-mcp/src/tools/concepts.rs`, `hylla-concept` link handlers, `README.md`.
- `kc`: `crates/hylla-cli/src/cmd/mod.rs`, `crates/hylla-cli/Cargo.toml`.
- `m1`: `crates/hylla-mcp/src/lib.rs`.
- `s1`: `crates/hylla-fe-api/src/api.rs`.
- `rv-appnames`: `app/src-tauri/src/lib.rs`.
- `phone-resize`: `app/src-tauri/src/modules/remote/{rpc.rs,share.rs,mod.rs}`, `pty/mod.rs`.
- `rv-phonelink`: `app/src-tauri/src/modules/remote/{server.rs,terminal.rs,testing.rs}`.
- `phone-reconnect`: `app/src/mobile/{MobileApp.tsx,PhoneDesktop.tsx}`, `mobile/src-tauri/gen/apple/*`.
- `h1`, `audit-denyjson`: `crates/hylla-harness` (O4 only).

### U4a: the desktop reads the `phone_link` row (dogfood-critical; FIRST)
Depends only on `phone-settings` merging. Does NOT wait on U1 or O6.
- Files: `app/src-tauri/src/lib.rs:564-576,723-734,802-804`; `modules/pty/session.rs:179-182`;
  `modules/remote/server.rs:151-163` (refusal says "Set the phone link in Settings > Phone",
  not "paste this TOML line"); `modules/remote/{rpc.rs,share.rs,pairing.rs,link_store.rs}`,
  `modules/pty/fanout.rs` (read `PhoneLink.tuning` instead of `remote_terminal.*`);
  `app/src/features/pairing/PairingPanel.tsx:193-207` (one line, "Phone link is off. Turn it on
  in Settings." plus a button, per Rule Zero); `app/tests/self-pair/self-pair.sh:72-81`; the A12
  tests; the `remote_terminal` half of `desktop_settings.rs`.
- Observables:
  - With `desktop-settings.toml` absent, setting `phone_link.enabled` + `listen` through the
    Settings UI starts the link with no relaunch (DL-361 item 5), and the phone pairs.
    Screenshots of the pairing panel before and after, read at three breakpoints.
  - An empty `commands` list: the phone connects, can type into a desktop-opened terminal, and
    a request to start a shell is refused (DL-361 item 3).
  - A `0.0.0.0` listen set through the desktop surface is refused, and the row is unchanged
    (DL-361 item 4).
  - Break check: a launch that still reads the file must fail a test that writes a conflicting
    `bind` into the file and expects the row to win.
- Order: after `phone-settings`, `rv-phonelink` (`server.rs`), `phone-resize` (`rpc.rs`,
  `share.rs`) and `rv-appnames` (`lib.rs`). `phone-settings` already edits
  `app/src-tauri/src/lib.rs` and adds `app/src-tauri/src/phone_link.rs`, so it is likely doing
  part of U4a now. Before dispatch, diff that lane: dispatch U4a only for what it leaves, and use
  this unit's observables as that lane's acceptance either way.

### U1: component registry, shipped JSON definitions, typed settings surfaces (blocked on O6)
- `crates/hylla-config`: new `settings_registry.rs`. One entry per component in B: row key, typed
  struct, shipped JSON definition (the value of today's `*_DEFAULTS_TOML` const, converted),
  validator (the one its resolver already calls), `owner: host|phone`, `children: []`
  (DL-362 item 3, empty = least privilege), `class: setting|bootstrap`. Resolution per field over
  `resolve_layered` (`layered.rs:35`): row > shipped. `crates/hylla-config/src/lib.rs` re-exports.
- `crates/hylla-settings`: new `settings_override.rs` — get / set (merge over shipped, validate,
  then store) / reset (delete the row) / list. `lib.rs` gains the module. Converts
  `lsp.session_*`, `enrichment.claim_policy` and `phone_link` to the O6 rule (their seeded rows
  stay readable: a stored full struct is simply a row that overrides every field).
- MCP: `hylla_settings_{get,set,list,reset}` (orch-only) added BESIDE the model tools in the
  EXISTING `crates/hylla-mcp/src/tools/settings.rs`; registered in `crates/hylla-mcp/src/registry.rs`.
  Every param struct `#[serde(deny_unknown_fields)]`.
- CLI: `hylla settings get|set|list|reset` in new `crates/hylla-cli/src/cmd/settings.rs`.
- Child-app gate: a read asked for on behalf of child app `X` returns only components whose
  `children` holds `X`; anything else is a typed refusal naming the component.
- Observables:
  - Fresh data dir, no settings.db: `hylla settings list --json` exits 0, every component shows
    provenance `shipped`, and settings.db still does not exist afterwards.
  - `hylla settings set weights ucb_c 2.0`: the row holds `{"ucb_c": 2.0}` and nothing else;
    `hylla settings get weights --json` reports `ucb_c` from `settings:weights.ucb_c` and the
    other four from `shipped`.
  - `hylla settings set weights decay_floor 2.0` refuses with `WeightOutOfDomain`; the row is
    byte-identical before and after.
  - A test changes the shipped `weights` definition and an old row with only `ucb_c` sees the new
    defaults for the other four (the O6 property).
  - A child-app read of `weights` with empty `children` is refused by name.
- Order: after `usettings` and `phone-settings` (all three edit `hylla-settings/src/lib.rs`).
  Generated tool docs regenerate.
- U1b (Tauri/fe-api/FE): `hylla_settings_*` Tauri commands, a `/settings` route, and a generated
  "All settings" section showing each value with a "default"/"changed" label and Reset. After
  `w1`. UI: run the app, screenshot, read at three breakpoints.

### U2: every host resolves from rows (one unit per host, all after U1)
Core, in U2a: a row layer built from U1's registry replaces the env-spelling projection
(`crates/hylla-config/src/layers.rs:152-184`), and the shipped JSON definitions replace
`push_shipped_defaults`' TOML consts one for one. A missing settings.db still contributes nothing
and creates nothing (`common.rs:267-270` keeps holding).
- **U2a CLI.** Files: `crates/hylla-cli/src/cmd/common.rs:77-310`; `cmd/ingest.rs:725-728` (pdfium
  path from rows); `crates/hylla-cli/src/cmd/config.rs:27-44` — `ConfigReport` gains a `settings`
  section: every registry component, resolved through the SAME resolver its consumer calls, each
  field with its provenance.
  Observables (real-binary tests, only `HYLLA_DATA_DIR` set):
  - fresh dir: `hylla config show --json` exits 0, reports `settings.weights.ucb_c` with provenance
    `shipped`, and no settings.db is created;
  - after `hylla settings set weights ucb_c 2.0`: the same field reads `2.0` from
    `settings:weights.ucb_c`.
  - `hylla ingest` on a fresh dir gets past config resolution (no `MissingKey`).
- **U2b devserver.** `devserver.rs:74-91`, `:579`. After `i3a`.
- **U2c desktop.** `app/src-tauri/src/hylla.rs:367-510`, `:813`, `:1600`. After `i3a` and U4a.
  Manifest-scoped `app/src-tauri` check and nextest.
- **U2d MCP internal cascades.** `prompt_profile.rs:220,250` (pass the `prompts.node_types.*`
  rows as the `settings` map); `tools/ingest.rs:1105` (closes the pdfium defect); `lib.rs:503-511`
  default weights. After `m1`. Also `crates/hylla-fe-api/src/api.rs:38`, after `s1`.
- **U2e bench.** `hylla-bench-search.rs:92-95`; `headtohead/exec.rs:517-570`. The bench declares a
  data dir whose settings.db holds the route, and hashes the rows into the run manifest. After `i3a`.

### U3: remove `--config`
- Files: `crates/hylla-cli/src/cmd/mod.rs:51-54` and every `config_path` parameter.
  `crates/hylla-test-support/src/fixtures.rs:142` (`embed_content_declaration`) becomes a helper
  that writes rows into a temp data dir.
- The 23 CLI and foundation test files passing `"--config"`: `rg -l '"--config"' crates` minus
  `omp.rs` and `headtohead/exec.rs`. Batched by file after the helper lands.
  `crates/hylla-foundation/tests/errors.rs:89` is on the known-red ratchet; it changes only with
  `cargo xtask foundation` green on its list.
- Observable: `hylla --config x serve` exits non-zero with clap's unknown-argument error, and
  every migrated test passes. Break check: re-add the flag and watch the rejection test go red.
- Order: after `kc` (`cmd/mod.rs`) and U2a.

### U4b: explorer settings leave `desktop-settings.toml`; the file goes
- Files: `modules/fs/protected.rs:93-103`; the rest of `desktop_settings.rs` (deleted, or reduced
  to calling U5's importer); `docs/examples/desktop-settings.toml` (deleted; orchestrator approves).
- Observable: with the file absent, an `explorer` row adding a protected path hides it in the
  explorer; with no row, the per-OS shipped list applies. Screenshot read.
- Order: after U1 and U4a.

### U5: one-shot import of existing TOML
- The ONE surviving TOML parser lives in `crates/hylla-config/src/import_toml.rs`. `hylla-config`
  keeps its existing `toml` entry (`crates/hylla-config/Cargo.toml:15`, workspace pin
  `Cargo.toml:31`), so no new dependency edge anywhere: `app/src-tauri` and `hylla-cli` already
  depend on `hylla-config` (`app/src-tauri/Cargo.toml:79`). `app/src-tauri` has no `toml` entry
  and gets none.
- Desktop: on launch, `<root>/desktop-settings.toml` present and no marker → import per section 4
  (with the `remote_terminal` → `phone_link` key map), then rename.
  CLI: `hylla data import-toml <path>` (`cmd/data.rs:43-48` gains an arm) for former `--config` users.
- Observable: a real file with a non-default `keystroke_tick_ms` and an uncommented `bind`. After
  launch, the `phone_link` row holds `tuning.keystroke_tick_ms` and `listen` with `enabled = true`,
  the marker row lists them, and the file is renamed. A second launch writes nothing. A
  pre-existing conflicting row refuses by key name and writes nothing. A file with
  `bind = "0.0.0.0:…"` is refused (DL-361 item 4) and nothing is written.
- Remove the importer on the developer's word.
- Order: after U4a, U4b and U3.

### U6: concept tools stop taking TOML text
- Files: `crates/hylla-mcp/src/tools/concepts.rs:517-557` (`LinkCorpusParams`), `:933-969`,
  `:1145-1155`; `crates/hylla-config/src/thresholds.rs` (`from_rows` / `from_json`).
- `LinkCorpusParams` gains `#[serde(deny_unknown_fields)]`. Today it has only
  `#[derive(Debug, Deserialize, JsonSchema)]` (`:517-518`), unlike its neighbours (`:435`,
  `:454`, `:635`, `:669`). Serde ignores unknown fields in JSON unless the container denies them
  (Context7 `/websites/serde_rs`, "deny_unknown_fields": "By default, unknown fields are ignored
  in self-describing formats like JSON"). Without it, removing `thresholds_toml` would silently
  DROP a caller's thresholds. The struct uses no `flatten` (`rg -n flatten` hits only comments),
  so the attribute is compatible.
- Thresholds and routes resolve from `thresholds.*`, `models.*` and `providers.*` rows. A call
  may pass a typed JSON override (the "call" surface, DL-360 item 2).
- Observables: `serve_concept_tools.rs` links a corpus with thresholds held only as rows; a call
  carrying `thresholds_toml` or `models_toml` fails deserialization naming the field. Break check:
  drop `deny_unknown_fields` and watch that test go red.
- Order: after `c1`. MCP contract change; generated docs regenerate.

### U7: hylla-config drops TOML from the cascade
- Delete `Layer::{from_file,from_optional_file,defaults}`, the `file_path` parameter of
  `Cascade::standard`, `ConfigError::{ReadFile,ParseToml}` (U5 gets its own typed error), and every
  `*_DEFAULTS_TOML` const. Change the internal value from `toml::Value` to `serde_json::Value`
  (`layers.rs:13,28`; `cascade.rs:5`).
- `toml` STAYS in `crates/hylla-config/Cargo.toml:15` for U5's importer only. No manifest changes.
- Observable: section 7 oracle O-A returns only A7, A8, A9 and `import_toml.rs`.
- Order: last among code units. It removes enum variants, so run
  `cargo check --workspace --all-targets --all-features`, the `app/src-tauri` check, and the
  `mobile/src-tauri` check.

### U8: docs
- Everything in section 5, landed with the code wave.
- Same-file rule: `README.md` is also dirty in `c1`.

### U9: env narrowing (blocked on O3)
- `layers.rs:103-150` and every `Layer::from_env()` composition site.
- Playwright moves to seeding rows (`app/playwright.config.ts`).

### U10: the phone's own settings.db (DL-362 item 1; blocked on O7)
- Files: `mobile/src-tauri/Cargo.toml` (a workspace path dependency on `hylla-settings` under O7(a);
  no external dependency), `mobile/src-tauri/src/lib.rs`, `app/src/mobile/MobileApp.tsx:26-37`
  (`hylla-mobile.json` preferences move to phone-local rows).
- Phone-local components (theme and the other phone preferences) are registry entries with
  `owner: phone`. A phone write to an `owner: host` component is sent to the host over the link
  and applied only if the host accepts; the phone never stores it.
- Observables: on the simulator (`cas-sim-notoml-<pid>`, deleted afterwards), changing the phone
  theme leaves the desktop theme unchanged; a phone attempt to set `weights` locally is refused,
  and the same request through the host is validated by the host. Screenshots read.
- Order: after O7, U1, and `phone-reconnect` (`MobileApp.tsx`).

### Parallel shape
```
phone-settings ── U4a (after rv-phonelink, phone-resize, rv-appnames) ── U2c (after i3a)
usettings + phone-settings ── U1 (after O6) ─┬─ U1b (after w1)
                                             ├─ U2a ── U3 (after kc)
                                             ├─ U2b, U2e (after i3a)
                                             ├─ U2d (after m1, s1)
                                             ├─ U4b (after U4a)
                                             ├─ U6 (after c1)
                                             └─ U10 (after O7, phone-reconnect)
U5 after U4a, U4b, U3.  U7 after U2*, U3, U4b, U5, U6.  U8 rides with the wave.  U9 after O3.
```
Named serializers: shared files (per unit), and U7 removing an API every other unit stops calling.

---

## 7. Oracles the reviewer runs

Run from the lane root. Always `rg`. Never `2>/dev/null`.

- **O-A, TOML file and string reads:**
  `rg -n 'Layer::from_file|Layer::from_optional_file|from_optional_file\(|Cascade::standard\(|Layer::defaults\(|ThresholdTable::from_toml|toml::from_str|lagom_config::load|SkillDef::from_toml' --type rust crates app/src-tauri/src mobile`
  - Today: every hit is either in A1-A12 or inside a `#[cfg(test)]` module.
  - First test-module line per file, measured: `prompts.rs:335`, `card.rs:551`,
    `work_projection.rs:363`, `docload.rs:303`, `evict_inventory.rs:239`, `search.rs:238`,
    `api.rs:1082`, `concepts.rs:1251`, `devserver.rs:690`, `hylla.rs:767`, `protected.rs:219`,
    `prompt_profile.rs:328`, `tools/ingest.rs:1134`, `app lib.rs:1039`, `common.rs:626`.
  - After U7: only A7, A8, A9 (O4, O5, lagom) plus `crates/hylla-config/src/import_toml.rs`.
- **O-B, the flag:** `rg -l '"--config"' crates app/src-tauri mobile`
  - Today: 25 files.
  - After U3 and U2e: only `crates/hylla-harness/src/adapters/omp.rs` (omp's own flag).
  - `crates/hylla-cli/tests/lagom_compat.rs:55-74` passes Hylla's `--config`; U3 migrates it.
- **O-C, the desktop file:** `rg -n 'desktop-settings|desktop_settings' --type rust --type ts app crates`
  - After U4b/U5: only the U5 importer and its tests.
- **O-D, every key has a component:** a U1 test enumerates every `*_KEY` const and every
  `"remote_terminal.` / `"explorer.` literal in production code, and asserts each is a registry
  component (with `owner` and `children` set) or classed bootstrap.
  - Positive control: add an unregistered key const and watch the test go red.
- **O-E, docs:**
  `rg -n -i 'toml' SPEC.md HYLLA.md README.md CONTRIBUTING.md docs/MVP_EXECUTION_PLAN.md app/tests/e2e/README.md app/tests/self-pair/README.md`
  - After U8: manifest, lagom and ingest-content mentions only.
- **O-F, no new dependency:** `git diff main -- '*Cargo.toml' app/package.json` after U1-U7 shows
  only workspace `path` entries (U10's `hylla-settings` in `mobile/src-tauri`), never a version.

---

## 8. Not verified

- `phone-settings` lane's brief. Its design is read from its uncommitted files only
  (`phone_link.rs`, two seed JSON files, one `lib.rs` hunk).
- libsql-ffi building for iOS (O7). Unmeasured.
- The common test shape sets `data_dir` plus `storage.db_path = ":memory:"` in one file (for
  example `lagom_compat.rs:60-64`). After U3 that becomes `HYLLA_DATA_DIR` plus a
  `storage.db_path` row, and the row must be written BEFORE `serve` opens the corpus. The U3
  helper owes a test proving that ordering.
- The Playwright env list (`app/playwright.config.ts`) beyond the three lines cited.
- No build or test was run. This unit is planning only.
- Context7 consulted once: serde `deny_unknown_fields` (U6). Lagom loader semantics come from our
  own code comment (`routes.rs:108-116`), not lagom's docs.
