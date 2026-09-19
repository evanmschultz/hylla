# The phone runs the full Hylla app, controlling the desktop (plan, 2026-09-18)

Developer requirement: "it is supposed to be the hylla app, not just one terminal instance. It is supposed to connect to hylla desktop and allow you to run and control everything from the phone" — sidebar, hide/reveal panels, settings, "all the normal app shit and the stuff we have on the desktop app".

Planner output (Opus, read-only). Items marked INFERENCE were not verified.

## Architecture

The phone runs the SAME desktop React app with a compact layout. A remote transport carries Tauri `invoke`, `listen` and `Channel` over the paired WebSocket; every command runs on the desktop.

- Seam: a mobile-mode Vite `resolveId` plugin redirects `@tauri-apps/api/core` (bare and relative `./core.js`) to `src/mobile/ipc/core.ts`. A runtime swap is impossible: the real iOS runtime defines `__TAURI_INTERNALS__` and its `invoke` non-writable (tauri 2.11.5 `scripts/core.js:81-113`, `manager/webview.rs:172-178`).
- Local-only commands on the phone: `plugin:store|*`, `plugin:resources|close`, `plugin:window|*`, `plugin:webview|*`, `plugin:app|*`, `plugin:os|*`, `plugin:clipboard-manager|*`, `plugin:opener|open_url`, `plugin:event|emit*`. Everything else goes to the desktop.
- Desktop: a `/rpc` WebSocket endpoint beside `/ws` (`server.rs:236-240` already routes a 501 stub), same Origin + AUTH handshake and epoch revocation. Binary frames: CALL, CALL_RAW, OK_JSON, OK_RAW, ERR, CH_JSON/CH_RAW/CH_END, EVENT.
- Dispatcher `remote/rpc/`: name → typed args → direct call of the `#[tauri::command]` function. Commands injecting `Request` (`pty_write`) or `WebviewWindow` (`fs_watch_*`) get a callable core.
- Declared allowlist `remote_terminal.commands`, required once `bind` is declared. Recommended: everything the desktop UI uses except `secrets_*`, `pty_close_all`, `open_settings_window`, `remote_pairing_*`, updater, autostart, window-state, process. Pairing already grants a shell, so this guards against accidents and secret leakage over plaintext; it is not a privilege boundary.
- PTY channels: a remote `Channel` never errors on disconnect (closes hazard: `pty/session.rs:347-352` — a failing primary channel stops the fanout for everyone). Attached desktop sessions keep the one-typist lease, input absorption, and never resize the desktop.
- Events: `listen_any` on the desktop forwarded as EVENT frames; cleanup on disconnect.
- Hazards: `main.tsx:23` runs `pty_close_all` at boot (would kill every desktop terminal); a desktop reload kills phone PTYs (LIVE is process-wide); AI keys travel in frontend headers (`net.rs:312-366`).
- Security: plaintext LAN with the Insecure banner; a record layer at the frame boundary is where DL-348 item 14's end-to-end encryption slots in.

Rejected: growing the mini UI; serving the UI over HTTP (DL-348 item 13: never a typed URL); pixel streaming; building the desktop crate for iOS; the D5a/D5b fe-api router (covers `hylla_*` only).

Upstream: crynta/terax-ai has no phone-controls-desktop work (SSH remote workspaces in #1276/#700, different direction). rcarmo/ios-terax-ai runs Terax on-device (opposite model); its `ios_keycommands.mm` hardware-keyboard mapping is reusable later.

## Phone layout

Compact mode below 768 px. Sidebar = left drawer (existing Explorer, Source Control, plus Desktop sessions, Graph, Kanban). Sidebar and workspace exclusive, not resizable. Tabs = scrolling strip + bottom-sheet switcher. Graph and kanban are in-app tabs. Settings open as a full-height sheet, never `open_settings_window`. The terminal key bar appears only on an active terminal tab. Insecure banner and a reconnect banner.

## Units (one seam, one oracle each)

| Unit | Seam | Oracle | Blocked by |
|---|---|---|---|
| R0 | manifests: tauri `test` feature dev-dep; clipboard plugin in mobile/ | — | — |
| U1 | Rust RPC frame codec + golden vectors | `every_frame_matches_the_golden_vectors_and_a_truncated_frame_is_refused` | — |
| U2 | TS RPC codec | "encodes and decodes every golden vector byte-for-byte" | U1 |
| U3 | `/rpc` endpoint, dispatcher skeleton, declared allowlist | `an_undeclared_command_is_refused_naming_remote_terminal_commands_and_a_declared_pty_shell_name_answers` | R0, U1 |
| U4 | remote Channel + `pty_open` | `pty_open_over_rpc_streams_output_in_index_order_and_a_dropped_phone_leaves_the_fanout_fed` | U3 |
| U5 | attach + raw input for desktop sessions | `an_attached_desktop_session_over_rpc_is_sanitized_absorbed_and_single_typist` | U4 |
| U5b | the one-typist lock is visible and transferable: a refused typist sees which device holds the session and a Take over action moves the lease (developer hit a silent refusal 2026-09-18 when a simulator held the lease) | `a_refused_typist_is_told_who_holds_the_session_and_take_over_moves_the_lease` | U5 |
| U6 | events | `a_listened_desktop_emit_reaches_the_phone_and_stops_after_unlisten_and_after_disconnect` | U3 |
| U7a-d | command groups fs, git, hylla/settings, misc | `<group>_over_rpc_equals_the_direct_call`; guard `every_command_in_the_example_allowlist_has_a_dispatch_arm` | U3 |
| U7w | fs_watch authority core | `a_remote_authority_label_acquires_and_releases_its_own_lease` | U7a |
| U8 | desktop reload keeps phone PTYs | `pty_close_all_reaps_desktop_sessions_but_not_remote_owned_ones` | U4 |
| S1 | record layer seam | `every_frame_passes_through_the_record_layer_both_ways` | U3 |
| P1 | IPC redirect (replaces the mini-UI bundle allowlist test) | "redirects both @tauri-apps/api/core and api/event.js's ./core.js to the shim" | — |
| P2 | routed invoke client | "pty_open with two Channels delivers CH frames in index order ..." | U2, P1 |
| P3 | phone bootstrap mounts the real App | "a paired boot mounts App; its first remote calls include get_launch_dir and never pty_close_all" | P2 |
| P4 | attached terminal tab | "an attached tab never invokes pty_resize and writes through pty_write with its desktop id" | P2, U5 |
| L1 | compact layout (drawer, tab strip) | "compact: the sidebar is a closed Sheet; the header toggle opens it; opening a file closes it" | P3 |
| L2 | in-app settings sheet | "compact opens the in-app settings sheet and never invokes open_settings_window" | P3 |
| L3 | key bar in terminal tabs only, built to `PHONE_TERMINAL_INPUT_RESEARCH_2026-09-18.md` recommendations 1-10 (row, one-shot/locked modifiers, repeat, swipe alternates, pinch font, long-press select, drag scroll, Compose field, hide with hardware keyboard) | "shown for an active terminal tab in compact only; Ctrl then c sends \x03 via pty_write" | P3 |
| L4 | graph + kanban tabs, Desktop sessions list | "compact: open graph adds a graph tab and never constructs a WebviewWindow" | L1, P4 |
| HV | acceptance in the iOS Simulator with the REAL software keyboard (idb taps on keys, never `idb ui text`), every step screenshotted and read | full walk: pair, drawer, file edit+save, commit, new terminal, echo, Ctrl-C, attach desktop session, settings, graph, kanban, landscape, desktop restart + reconnect | all |

Widest start: R0 ∥ U1 ∥ P1; then U2 ∥ U3; then U4 ∥ U6 ∥ S1 ∥ U7a-d ∥ P2; then U5, U7w, U8, P3; then L1 ∥ L2 ∥ L3 ∥ P4; then L4; then HV.

## Open questions (planner recommendations)

1. Phone tabs mirror desktop tabs? Rec: no for this slice; independent client of the same backend plus a Desktop sessions attach list.
2. Phone settings own or desktop's? Rec: own local store.
3. AI composer on the phone: keys travel in frontend headers, so the phone would need desktop secrets over plaintext. Rec: hide until end-to-end encryption, then move key injection into a desktop-side proxy. (Narrows scope temporarily: developer's call.)
4. Default allowlist contents: as above.
5. `remote_terminal.commands` required once `bind` is declared: yes.
6. Retire `/ws` and the mini-UI files after HV passes: yes.
7. Phone-opened PTYs listed on the desktop: follow-up.
8. Reconnect: user-triggered plus on return to foreground; no compiled timer.
9. Tablet: desktop layout at 768 px and up.
