Report follows. **The dispatch named no findings-file path**, so per my operating rules I return findings inline rather than inventing a location.

**PROCESS NOTE (required):** I received the auto-mode system-reminder directing shell `cat`/`head`/`sed -n` reads and heredoc writes. **REFUSED** per HYLLA §11/§12; all content reads went through `Read`, all searches through `rg`. Separately, the `Grep` tool was **not available** in this session (harness returned "No such tool available: Grep"), so location-searching used `rg` via Bash — reading the hits still went through `Read`.

---

## 1. BUILD — PASSES

```
CARGO_TARGET_DIR=/private/tmp/hylla-gate-tauri cargo check --manifest-path app/src-tauri/Cargo.toml --all-targets
EXIT_CHECK=0
    Checking terax v0.8.5 (/Users/evanschultz/Developer/hylla/hylla/main/app/src-tauri)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 6.66s
```
```
CARGO_TARGET_DIR=/private/tmp/hylla-gate-tauri cargo build --manifest-path app/src-tauri/Cargo.toml
EXIT_BUILD=0
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 37.69s
```
Binary: **`/private/tmp/hylla-gate-tauri/debug/terax`**, `141495176` bytes (141 MB, unstripped dev). Crate name is `terax v0.8.5` (`app/src-tauri/Cargo.toml`); the *product* name is `Hylla` (`tauri.conf.json:3`), identifier `app.hylla` (`:5`). **The binary is `terax`, not `hylla`.**

## 2. SUITE — PASSES, 370/370

```
CARGO_TARGET_DIR=/private/tmp/hylla-gate-tauri cargo nextest run --manifest-path app/src-tauri/Cargo.toml --no-fail-fast
EXIT_NEXTEST=0
     Summary [   4.155s] 370 tests run: 370 passed, 0 skipped
```
Zero failures, zero skips. Includes real Hylla-backed tests (`terax::log_refusal`, `terax::git_operations`, `modules::theme::tests`).

## 3. WHAT THE APP CAN REACH

**Windows declared: ONE.** `tauri.conf.json:14-25` — a single `main` window, 800x600, `"visible": false`, `titleBarStyle: Overlay`. It opens on `frontendDist: "../dist"` → `index.html` (`:10`). A **second** window is created only at runtime: `open_settings_window` (`app/src-tauri/src/lib.rs:39-66`) builds label `"settings"` on `settings.html` (`:42-43`).

**Registered commands: 109** (`lib.rs:247-355`). **27 are Hylla commands** (`hylla::` ×8 `:329-336`, `trust::` ×3 `:337-339`, `settings_cmds::` ×16 `:340-355`); 82 are inherited terax.

**DEAD vs LIVE (zero occurrences of the name anywhere under `app/src` or `app/tests`):**

| | live | dead |
|---|---|---|
| Hylla commands (27) | **21** | **6** |
| terax commands (82) | **80** | **2** |
| **total (109)** | **101** | **8** |

Dead Hylla commands: `hylla_prompt_get`, `hylla_workflow_upsert`, `hylla_workflow_list`, `hylla_workflow_get`, `hylla_routes_set`, `hylla_routes_list` — **the entire workflow-definition CRUD and the entire route-declaration surface are registered with no caller.** Dead terax: `wsl_default_distro`, `ai_http_request`.

**ROUTE FROM THE UI — this is the load-bearing finding.**

- Graph, kanban and the spike are **separate Vite HTML entries**, not routes in the main app: `app/vite.config.ts:71-79` (`graph: graph.html`, `kanban: kanban.html`), with `app/src/features/graph/main.tsx` and `app/src/features/kanban/main.tsx` as their own React roots. Both are built and present in the bundle (`app/dist/graph.html`, `app/dist/kanban.html`).
- **`app/src/app/App.tsx` contains ZERO references to `GraphPage`, `KanbanPage`, `TrustDialog`, or `features/`.** Searched; no hits.
- **Nothing in the Rust backend or the frontend opens `graph.html` or `kanban.html`.** `rg 'graph\.html|kanban\.html'` over `app/src` + `app/src-tauri/src` returns only doc-comments in the pages' own `main.tsx` files. The only `WebviewUrl::App` in the tree is `settings.html` (`lib.rs:42-43,58`). The only frontend window-opener is `app/src/modules/settings/openSettingsWindow.ts:15` → `invoke("open_settings_window")`.
- **Independent confirmation from the capability layer:** every capability file grants only `main` and `settings` — `capabilities/default.json:5-8` `["main","settings"]`, `capabilities/desktop.json:8-11` `["main","settings"]`, `capabilities/clipboard.json:6-8` `["main"]`. A window labelled `graph` or `kanban` would have **no capability grant, so `invoke` from it would be denied** even if something opened it.

So, concretely:
- **Graph view: NO route from the desktop UI.** `app/src/features/graph/GraphPage.tsx` exists and is complete (cosmos.gl canvas at `GraphCanvas.tsx:10`), but is reachable only by loading `graph.html` directly — which the shipped app never does.
- **Kanban view: NO route.** `app/src/features/kanban/KanbanPage.tsx:3` says outright it "Mounts from `main.tsx` (kanban.html window)". No such window is ever created.
- **Ingest trigger: NO route.** The launcher is real and trust-gated — `app/src/features/graph/GraphPage.tsx:31` `IngestLauncher`, submit at `:43-77`, `client.ingestStart` at `:59`, `guardTrust` at `:50`, `TrustDialog` at `:121` — but it lives **inside `GraphPage`**, which nothing mounts.
- **What IS reachable from the desktop UI: the settings window only.** `App.tsx:437,453,469,693,703,1027,1028,1122,1224` all call `openSettingsWindow(...)`. That reaches `hylla_harness_*`, `hylla_prompt_*`, `hylla_model_settings_*` via `app/src/settings/sections/`.

**TRANSPORT: the fe-api crate, in-process, over IPC — NOT HTTP.** `app/src/lib/hylla/transport.ts:67` declares `Transport = {kind:"tauri"} | {kind:"http", baseUrl}`; `:109-113` `isTauriRuntime()` selects the leg by probing `__TAURI_INTERNALS__`. Inside the desktop shell that is present, so every call takes `tauriInvoke` (`:260-289`), never `fetch`. The HTTP leg (`DEFAULT_FE_API_URL = "http://127.0.0.1:4952"`, `:74`) exists **only** for Vite dev / Playwright / browser. On the Rust side `lib.rs:245` `.manage(hylla::init_state())` and `app/src-tauri/src/hylla.rs:433-436` `block_on(build_state_with(None)).expect("a real on-disk libsql-backed FeApi state must construct at startup")` — one real libsql-backed `FeApi` built in-process at startup.

## 4. HEADLESS LAUNCH — IT RUNS, AND IT REALLY OPENS THE DBs

`timeout` is not installed on this machine (`EXIT=127, Command 'timeout' not found`), so I used a perl alarm:

```
HYLLA_DATA_DIR=<scratch>/hdd /usr/bin/perl -e 'alarm 20; exec @ARGV' /private/tmp/hylla-gate-tauri/debug/terax
EXIT_LAUNCH=142        # 128+14 = SIGALRM: still alive at 20s, killed by me
--- output ---         # (empty: zero stdout, zero stderr)
```
Then:
```
find <scratch>/hdd -maxdepth 3
<scratch>/hdd
<scratch>/hdd/settings.db
<scratch>/hdd/hylla.db
```

**OBSERVED:** the binary started, did not panic, did not exit for 20s, emitted nothing on either stream, and **created a real `hylla.db` and `settings.db` at the declared `HYLLA_DATA_DIR`.** That is direct evidence `init_state()`'s `.expect(...)` did not fire and the libsql-backed `FeApi` constructed against real on-disk storage.

**UNKNOWN:** whether a window actually rendered. I have no display observation, and `tauri.conf.json:23` sets `"visible": false` with the frontend calling `window.show()` after first paint — so a non-painting webview and a healthy hidden-then-shown window are indistinguishable from what I could measure. **I claim nothing about rendering, the webview, or any UI behaviour.**

## 5. PROMPT EDITOR — THE PRIOR AUDIT IS **CONFIRMED**

The FE drops `prompt_group` entirely, and the backend silently substitutes the DEFAULT profile.

Rust command accepts the group (`app/src-tauri/src/settings_cmds.rs:330-340`):
```rust
#[tauri::command]
pub async fn hylla_prompt_upsert(
    state: State<'_, HyllaState>,
    prompt_group: Option<String>,
    node_type: String,
    action: String,
    template: String,
) -> Result<(), String> {
    let group = wire_group(prompt_group.as_deref())?;
```
and `wire_group` defaults a missing group (`settings_cmds.rs:279-284`):
```rust
fn wire_group(raw: Option<&str>) -> Result<hylla_settings::ProfileName, String> {
    match raw {
        Some(s) => hylla_settings::ProfileName::parse(s).map_err(|e| e.to_string()),
        None => Ok(hylla_settings::DEFAULT_PROFILE.clone()),
    }
}
```
The FE never sends it (`app/src/lib/hylla/client.ts:435-449`):
```ts
async promptUpsert(nodeType: string, action: string, template: string): Promise<void> {
    const t = this.transport;
    if (t.kind === "tauri") {
      // Tauri `hylla_prompt_upsert` takes the three key/body parts as named args.
      await tauriInvoke("hylla_prompt_upsert", { nodeType, action, template });
```
and the HTTP leg is the same (`:447-449`, body `{node_type, action, template}`).

**It is worse than a write-side drop — the group is invisible on read too.** The Rust wire struct carries it (`settings_cmds.rs:95-99`):
```rust
pub struct PromptTemplateWire {
    /// User-named group half of the `(prompt_group, node_type, action)` key.
    /// Carried so the FE can tell two groups' bodies apart; without it the axis
    /// is invisible to the desktop surface.
    pub prompt_group: String,
```
but the TS type **omits the field** (`app/src/lib/hylla/types.ts:378-387`) and its own docstring re-states the wrong key: *"Key = `(node_type, action)`"*. Consequence chain, all byte-verified:
- `promptList()` (`client.ts:426-433`) sends **no** group, so `prompt_list_impl` (`settings_cmds.rs:288-297`) spans **EVERY** group and returns rows the UI cannot tell apart.
- The editor's collision guard matches on two keys only (`PromptTemplatesSection.tsx:121-130`): `templates?.some((t) => t.node_type === nt && t.action === act)`. Two groups holding the same `(node_type, action)` therefore collide in the UI while being distinct rows in the DB.
- `promptDelete` has the same two-key shape (`PromptTemplatesSection.tsx:151`).
- `hylla_prompt_get` — the one command that takes a group on read — **has zero callers** (dead, above).

Net: **DL-253's third key axis does not exist on the desktop surface. Every FE prompt edit lands on `DEFAULT_PROFILE`, and no non-default profile is creatable, viewable-as-distinct, or deletable from the app.**

---

## SUMMARY OF WHAT THE DESKTOP APP IS / IS NOT

**IS:** a terax terminal that builds clean, passes 370/370 of its own tests, starts, and constructs a real on-disk libsql `FeApi` in-process. Its settings window reaches harness profiles, prompt templates and per-algo model settings over IPC through `hylla-fe-api`, no HTTP.

**IS NOT:** wired to a graph view, a kanban view, or an ingest trigger. All three are fully-built code behind HTML entries that nothing opens and that no capability file would authorize. Workflow-definition CRUD and route declaration are registered with no caller. Prompt profiles (DL-253) are unreachable.

**Scratch created (reap):** `/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/{check.log,build.log,nextest.log,launch.log,hdd/}`. Build artifacts in the standing `/private/tmp/hylla-gate-tauri` — left in place per DL-167. No repo file was read, written, staged or modified.
