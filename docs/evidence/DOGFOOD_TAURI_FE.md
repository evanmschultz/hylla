VERDICT: **REFUTED** — the desktop app is not dogfood-ready. 3 BLOCKING, 4 MAJOR, 3 MINOR.

**LENS DECLARATION (DL-140):** I am **Opus** running the `qa-falsification` lens. Sol owns falsification. Treat every finding below as an Opus lens; a cross-family Sol pass on findings B1/B2 is still owed. No shell-I/O / auto-mode directive was received this session; nothing to refuse.

**METHOD:** graphify-first (`graph_stats` 20388/52563, `query_graph`), then bytes. No devserver, no Playwright, no socket, no writes. I hold neither `Write` nor `Edit` and was given no node id — reporting as text only, per brief.

---

## BLOCKING

**B1 — The graph window and the kanban window are UNREACHABLE from the desktop app. VERIFIED.**
`app/src-tauri/tauri.conf.json:14-26` declares exactly ONE window (`index.html`, the terminal). The only secondary-window opener is `open_settings_window` (`app/src-tauri/src/lib.rs:40-58`), hardcoded to `settings.html`. `rg "graph|kanban" app/src-tauri/src/` returns zero `WebviewUrl`/`WebviewWindowBuilder` hits for either. FE side: zero `new WebviewWindow`, no command-palette entry (`app/src/modules/command-palette/commands.ts` has only `git.graph` = terax's commit graph), no shortcut, no menu item. `app/src-tauri/capabilities/default.json:5-8` and `desktop.json:8-11` list windows `["main","settings"]` only — a `graph`/`kanban` label would additionally have **no IPC permission**.

Consequence: eight Tauri commands are dead-wired in the shipped app — `hylla_graph_view`, `hylla_search`, `hylla_node_detail`, `hylla_graph_stats`, `hylla_graph_head`, `hylla_ingest_start`, `hylla_enrichment_coverage` (`lib.rs:329-336`) plus `trust::hylla_trust_*` (`:337-339`). They are registered, have real bodies (`app/src-tauri/src/hylla.rs:81-198`, real `Arc<dyn FeApi>` over `LibsqlStorage`), and are unit-tested (`hylla.rs:959` `graph_head_command_advances_after_a_real_write`). **Nothing in the app can invoke them.** Every Playwright proof for these surfaces runs against `http://localhost:1420/graph.html` on the HTTP leg — HYLLA §9: *a devserver test proves nothing about the desktop app*. The Hylla knowledge-graph product is, today, a **devserver-only feature**.
Repro: launch the bundled app → no path to the graph. `rg "graph.html" app/src-tauri/src/` → 0.

**B2 — No production caller runs a workflow. The kanban board is a viewer over a log nothing writes. VERIFIED.**
`hylla_runtime::run_admitted` (`crates/hylla-runtime/src/lib.rs:328-351`) is THE assembly site and calls `engine.run(spec, cancel)` at `:350`. Its only callers are `crates/hylla-runtime/tests/production_compose.rs:462,604,605,686`. Zero production callers.
Its own docstring at `:312` reads *"This is the production caller the engine has never had"* — a false-guarantee docstring; the function is the site, but nothing calls it.
`hylla workflow run` does **not** run: `crates/hylla-cli/src/cmd/workflow.rs:93-132` admits the capability, opens settings.db, and returns `WorkflowDefinition::load(...)`. No engine, no spawner, no events. `cmd/mod.rs:117-119` describes it honestly ("Resolves the definition"), so the **subcommand name is the lie**, not the doc.
Devserver route table (`crates/hylla-fe-api/src/bin/devserver.rs:632-666`): `/workflow` GET+POST, `/workflow_def` GET, `/workflow_events` GET. **Your claim is confirmed — there is no POST that runs one.**
Therefore `settings.event_log` has no production writer. The e2e kanban proof is seeded by a hand-written example: `app/tests/global-setup.ts:36` runs `cargo run -p hylla-workflow --example kanban_demo`. In a real dogfood run the board is empty.
`app/src/features/kanban/KanbanPage.tsx` itself is correct and well built (pure `foldBoard`/`deriveRuns`, `[role="alert"][data-tone="error"]` banner, per-run scoping) — it is a good viewer over nothing.

**B3 — Prompt editor writes to the wrong profile. FE dropped the group axis the backend added. VERIFIED.**
Backend key is `(prompt_group, node_type, action)`: `crates/hylla-settings/src/prompt.rs:48-54,89-94,123-128,162-166`. Both hosts carry it — Tauri `app/src-tauri/src/settings_cmds.rs:96-99,279-311,331-333`, devserver `devserver.rs:1219-1290`. `wire_group(None)` resolves to the reserved default.
FE carries it nowhere: `rg "prompt_group|promptGroup" app/src/ app/tests/` → **exit 1, zero hits.**
- `app/src/lib/hylla/types.ts:378-387` — `PromptTemplate` has `node_type`, `action`, `template`, `updated_at`. No `prompt_group`, though `settings_cmds.rs:198` emits it.
- `client.ts:426-432` `promptList()` sends no group ⇒ backend spans **every** group. Two profiles' rows for one `(node_type, action)` render as **indistinguishable duplicates**.
- `client.ts:435-450` `promptUpsert` / `:452-464` `promptDelete` send no group ⇒ always hit the **default** group.

Repro: declare a `math-books` template; open Settings → Prompts; the row appears; edit and save → the write lands on the default profile, `math-books` is untouched, and the list now shows two identical-looking rows. This is exactly the silent cross-profile fallback DL-253 forbids, arriving through the FE instead of the resolver. `settings_cmds.rs:97-99` says the field is *"Carried so the FE can tell two groups' bodies apart"* — the FE does not.

---

## MAJOR

**M1 — `hylla_workflow_upsert/list/get` and `hylla_routes_set/list` are dead-wired.** Registered `lib.rs:351-355`; `rg "hylla_workflow_(upsert|list|get)|hylla_routes" app/src/` → zero non-test hits. `client.ts` exposes no method for them, `SettingsApp.tsx:56-118` has no Workflows or Routes section. HYLLA §1 requires the FE be *"a viewer/editor over definitions"* — **there is no workflow-definition editor.** Only `hylla_workflow_events` is consumed (`client.ts:528-531`, kanban).

**M2 — Concept groups: BUILT+UNWIRED end to end.** DTO exists (`crates/hylla-fe-api/src/dto.rs:256-262,348-349`), TS types exist (`app/src/lib/hylla/types.ts:170-206`). Every production call site hardcodes **false**: `app/src/features/graph/useGraphData.ts:119`, `app/src/features/graph/useArtifacts.ts:203`. No UI renders `ConceptGroup`. Concept mapping — the §1 differentiator — is invisible in the app.

**M3 — Ingest from the UI is code-only and hardcodes identity.** `GraphPage.tsx:59-63`: `artifact_id = basename(path)`, `branch: "main"`, `version: "0.0.0"` — literal, no input. Second ingest of the same repo re-presents `0.0.0` into the write-once snapshot↔version mapping (`crates/hylla-fe-api/src/dto.rs:373-382`); branch is unreachable from the UI, so the `(artifact_id, branch)` pair DL-257 makes the same-thing key cannot be varied. `hylla.rs:167-170` states the command runs a **code-only** ingest — **no papers, books, PDFs or Markdown-directory ingest from the app**, which is half the dogfood corpus.

**M4 — No enrichment/summary/concept surface beyond a read-only counter.** The `FeApi` trait is 8 ops (`crates/hylla-fe-api/src/api.rs:60-96`): list_artifacts, graph_view, search, node_detail, graph_stats, graph_head, ingest_start, enrichment_coverage. **No trigger, no `submit_summary`, no `enrichment_ready`, no concept action.** Summaries are *displayed* (`NodeDetailPanel.tsx:208-211`, `data-testid="node-detail-summary-state"`) and coverage is *counted* — nothing in the app can cause one to exist.

---

## MINOR

**m1 — GDD in the UI: ABSENT.** `rg -l "gdd|Gdd" app/src/ app/src-tauri/src/` → exit 1, zero files. GDD is MCP-only. Correct per current scope; recording it so it is not assumed.

**m2 — Your e2e SKIP claim is CONFIRMED at bytes.** `app/tests/e2e/corpus-scope.ts:40-76` — `skipUnlessDogfoodCorpus` skips unless `hylla@main` is in `GET /artifacts`. `playwright.config.ts:228-230` runs `--seed-fixture --settings-db …` with **no `--db`**, seeding only `hylla-fixture/hylla-model@main`. `rg -c` → `search.spec.ts:2`, `graph-scale.spec.ts:2` call sites; 5 `test(`/`describe` each. A default green `pnpm test:e2e` covers **neither FE2 search nor FE3b scale**. The guard is honest — it throws on a dead backend rather than laundering it into a skip (`:24-29`), and names the provisioning hint. Good design; the coverage gap is real.

**m3 — `include_concept_groups` rename hazard is documented but unguarded** (`dto.rs:234-235`: a pre-rename key hits `#[serde(default)]` → HTTP 200 with groups silently omitted). Inert today only because no caller ever sets it true (M2).

---

## WHAT IS CORRECT AND WIRED — cited, because a defects-only report is not credible

- **Dual transport.** `app/src/lib/hylla/transport.ts:109-113` (`__TAURI_INTERNALS__` probe), typed `HyllaClientError` with branchable `kind` (`:23-59`), two-phase HTTP deadline `:154-241`, and a hard `invoke` deadline `:260-289`. Both legs raise one error type. No swallowed errors on this seam.
- **Trust popup: BUILT+WIRED, real.** `app/src-tauri/src/trust.rs:150-215` delegates to `SettingsDb::trust_check/set/list` (re-implements nothing); `app/src/features/trust/TrustDialog.tsx:10,127-139` is a Radix modal (focus trap, `role="dialog"`, Esc), queue-head keyed, with an in-dialog persist-failure surface; `GraphPage.tsx:50-74` gates ingest behind `guardTrust` and renders `[data-tone="error"]` on deny (`:111-120`). This is the reference example of the standard the rest should meet.
- **Graph data layer.** `useGraphData.ts:98-160`: single `[]`-stable effect (no strict-mode double-poll), `inFlight` latch, `AbortController`, `graph_head`-driven refetch, **fail-loud on an unknown deep-linked scope** rather than a false "ingest first" (`:151-154`), malformed-link error surfaced (`:132-137`). **No client-side node cap** anywhere in `GraphCanvas.tsx` — drain is backend-side. Renderer is the RULED `@cosmos.gl/graph` pinned `3.3.0` (`app/package.json:59`), used imperatively over typed arrays (`GraphCanvas.tsx:149-155`).
- **Prompt group axis on the Rust side is not drifted** — Tauri and devserver both carry it (B3 is FE-only).
- **fe-api symbol surface is intact.** Every symbol `app/src-tauri/src/hylla.rs:19-23` imports is exported by `crates/hylla-fe-api/src/lib.rs:14-32`; `LiveFeApi::new(storage)` arity matches (`api.rs:346` vs `hylla.rs:377`); `test-doubles` is a **dev-**dependency only (`app/src-tauri/Cargo.toml:79-81`), satisfying `xtask test-doubles-guard`. **SUSPECTED-clean, not verified** — I did not run `cargo check --manifest-path app/src-tauri/Cargo.toml` (would take the build lock against concurrent lanes). That step is still owed.
- **Breakpoint + a11y specs EXIST** (not run, per brief). `playwright.config.ts:247-258` = three projects `mobile-375x667`, `tablet-768x1024`, `desktop-1280x800`. Viewport/breakpoint specs: `graph-nav-breakpoints`, `graph-canvas`, `graph-data`, `graph-scale`, `graph`, `artifacts`, `smoke`, `search`, `console-errors`, `trust-gate`, `kanban`, `settings-models`, `transport-timeout`. Role/keyboard/ARIA assertions: `graph-nav-breakpoints`, `graph`, `graph-canvas`, `kanban`, `search`, `artifacts`, `settings-prompts`, `settings-models`. **No spec exists for the desktop IPC leg of any of them** — the B1 blind spot.

---

## THE ONE ANSWER

For a real dogfood run: **ingest (code-only), search, graph view, node detail, summaries-if-they-existed, and kanban are all reachable ONLY through the devserver at `localhost:1420`, never through the Hylla desktop app.** Trust is the single Hylla capability wired end-to-end in the shipped binary — and it is only reachable from the graph window, which does not open. Workflows cannot be started from anywhere, in any host. Enrichment cannot be triggered from anywhere in the FE. The app that ships today is terax-plus-a-settings-pane.
