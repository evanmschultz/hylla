# Shared terminal between phone and desktop — research (2026-09-17)

> **SUPERSEDED WHERE IT CONFLICTS with the rmux design study (DL-347).** The developer's design model
> is **RMUX** (https://github.com/helvesec/rmux), the Rust terminal multiplexer — used as INSPIRATION
> ONLY, never as a dependency. This report treated rmux as one example among tmux, zellij and ttyd; a
> dedicated deep study of rmux's own architecture, remote share and encryption follows, and its
> findings govern the connection, remote and security design. The local mechanics below (tap inside the
> Rust flusher, one reader, owner-sized resize) stand unless that study says otherwise.

Research subagent report, landed from its hand-back. Goal (developer): from the Hylla iOS app over the
LAN, attach to the SAME terminal sessions running in the Hylla desktop app, with immediate shared typing
both ways, "like rmux mobile to desktop". Accessed 2026-09-17; Context7 used for portable-pty, tokio,
axum and tauri facts.

## Verdict

Buildable with small changes, provided the output tap goes into the Rust flusher thread and the desktop
owns the terminal size.

## Prior art

- **rmux** (crate `rmux` 0.10.0, 2026-08-05, MIT OR Apache-2.0, repo Helvesec/rmux): "Share a pane or
  session in a browser while terminal execution remains local"; operator links send input, spectator
  links are read-only; closes slow viewers with code 4001 `viewer_backpressure`. A separate daemon that
  owns its own PTYs — adopting it would replace the terax PTY layer, not share it.
- **tmux**: clients attach to sessions; `window-size largest | smallest | manual | latest`.
- **zellij web client** (0.45.1, MIT): one web server per machine serving many sessions to many clients;
  a terminal WebSocket for bytes and a control WebSocket for resize; HTTPS required off loopback; token
  auth; a dedicated mobile UI with an on-screen keyboard for keys phones lack; moved away from
  "smallest client" sizing in 0.45.
- **ttyd**: one process per WebSocket (shares only when wrapped around `tmux attach`); binary frames
  with a one-byte tag; read-only by default; ships `--check-origin`.
- **Upstream terax** (latest v0.8.6): no remote, shared or mobile terminal feature; only SSH-out work.
  Nothing to adopt — a candidate to contribute upstream (HYLLA §2 terax rule).

## Architecture

- One PTY, many clients; fan out from the ONE existing reader. portable-pty: `take_writer` "It is
  invalid to call this method more than once"; do not add a second reader.
- Resize: **owner-sized** — the desktop owns cols/rows, the phone fits or pans, avoiding a resize fight
  with the desktop's own fit calls (`useTerminalSession.ts:382,391,558,700,763`).
- Framing: binary, one-byte tag (0 = bytes, 1 = size JSON, 2 = replay markers).
- Backpressure: `tokio::sync::broadcast`; a lagged receiver is closed and reconnects with replay, never
  pausing the shared PTY; set axum `max_write_buffer_size` (default unlimited). xterm.js: keep buffered
  writes under ~500K for snappy keystrokes.
- Replay hazard (TERAX.md): replaying raw TUI repaints can render wrong; after replay send the existing
  resize "kick" so full-screen programs repaint. Later: a server-side headless VT snapshot.

## Hooks in our code

- `PtyState` (`app/src-tauri/src/modules/pty/mod.rs:18-23`) and `mod session` are private, so the
  server is a submodule `pty/remote.rs`.
- `Session` (`session.rs:33-55`): writer and master behind mutexes. Input reuses
  `writer.lock().write_all` (`mod.rs:125-129`); resize reuses `master.lock().resize` (`mod.rs:155-164`).
- **Output tap:** the flusher sends `chunk` to the Tauri Channel (`session.rs:256-263`, tail
  `:297-303`). Add a `Fanout { ring (bounded, declared size), offset, broadcast tx }` to `Session`;
  append and send under one mutex BEFORE the Channel send (the flusher breaks when the desktop Channel
  closes). Attach snapshots the ring and subscribes under the same mutex: no gap, no duplicate.
- Server start: `.setup` at `lib.rs:208`, managed state at `lib.rs:227`.
- axum 0.8.9 is already in the app lockfile; its `ws` feature (tokio-tungstenite 0.29.0) is not
  enabled. No advisories for axum 0.8.9 or tungstenite 0.29.0. Enabling the feature is a manifest
  acquisition: the orchestrator's, not a builder's.
- Page: one static HTML embedding `@xterm/xterm` 6.0.0 from `app/node_modules` via `include_bytes!`,
  binary WebSocket, `term.onData` -> tagged frame, font sized to fit the desktop's cols.

## Hazards

1. `SPAWN_LOCK`, named in `app/TERAX.md`, does not exist in code; the real lock is Windows-only.
2. Two xterms answer terminal queries (CPR, DECRQM, OSC color) twice; the phone must drop auto-replies.
3. Webview reload (`pty_close_all`, `mod.rs:283`) kills sessions the phone is attached to; close sockets
   cleanly on broadcast `Closed`.
4. Concurrent typing interleaves per write chunk — acceptable.
5. Never call `try_clone_reader` again.

## iOS

- Apple TN3179: "Traffic originating from WKWebView, SFSafariViewController, and Safari doesn't require
  local network access"; the simulator does not model local network privacy — test on a device.
- ATS: iOS 17+ no longer allows IP-address connections by default under NSAllowsLocalNetworking;
  `NSAllowsArbitraryLoadsInWebContent` exempts WKWebView content. Whether ATS gates `ws://` from
  WKWebView is UNVERIFIED. Recommendation: set `NSAllowsArbitraryLoadsInWebContent` for the dev build.
- xterm.js on iOS: soft keyboard gives letters; Ctrl, Esc, Tab and arrows need our own key bar; expect
  IME duplicate-character bugs (zellij fixed one).

## Slices

- **Tonight:** one session, attach, shared typing, owner-sized, LAN. Rust Fanout + tap (~40 LOC),
  `pty/remote.rs` (~250-350 LOC), setup spawn, `ws` feature; page (~150 LOC) + key bar (~60 LOC); shell
  URL entry + ATS key. Tests: a real PTY with two receivers both seeing `echo x`; a lagged-receiver close.
- **Later:** TLS, remote/tunnel, session picker with cwd/title, reconnect offsets, headless-VT replay,
  declared resize policy, IME hardening.

## Forks raised

- F1 auth tonight: an unauthenticated shell on 0.0.0.0 gives any LAN host a shell, and any web page on
  the Mac can open a WebSocket to it; an Origin check plus a random URL token is ~20 LOC.
- F2: port and bind must be declared (HYLLA §1), server off when undeclared.
- F3: owner-sized resize tonight; tmux-style policies later as a declared option.
