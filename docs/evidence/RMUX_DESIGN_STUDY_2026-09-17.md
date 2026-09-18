# rmux design study — the model for Hylla's shared terminal (2026-09-17)

> **rmux (https://github.com/Helvesec/rmux, MIT OR Apache-2.0) is INSPIRATION ONLY — never a
> dependency (DL-347).** Hylla adopts design ideas below; it copies no code, takes no rmux crate, and
> reuses no rmux wire labels. The rmux browser frontend (Helvesec/rmux-web-share) carries NO licence
> and none of its code may be copied. This study governs the connection, remote and security design of
> cascade 64 and supersedes `SHARED_TERMINAL_RESEARCH_2026-09-17.md` where they conflict.

Research subagent report (cas_research), landed verbatim from its hand-back. Access date for every
source: 2026-09-17.

VERDICT: rmux studied from primary source (gh api per-file reads of Helvesec/rmux @ main + Helvesec/rmux-web-share, crates.io API, OSV API). The rmux design worth copying is **E2EE over any untrusted relay, with the relay picked by the user in a config file**. It is NOT NAT traversal: rmux has no LAN mode and no peer-to-peer path. The current plan is wrong or thin in 9 places (§7).

DISPATCH NOTES: (1) The dispatch named no findings path, so the findings are here and no file was written. (2) `git clone` was denied by the subagent gate ("`git clone` is orchestrator-only"). A `gh api …/tarball > file` into scratchpad was also denied ("shell write into the repo denied"). I did not work around either: every source read below is a `gh api -H "Accept: application/vnd.github.raw" …/contents/<path>` to stdout. (3) No auto-mode / shell-I/O instruction was received this session (none seen, so none refused). Access date for everything: 2026-09-17.

SOURCES (PRIMARY unless marked)
- P1 https://github.com/Helvesec/rmux, main HEAD 1f4571e74f, 2026-08-08. Crate 0.10.0.
- P2 docs/specs/web-share-e2ee-protocol-v1.md. It self-describes as written against `release/0.6.5` commit 2ecd58a3, so its line citations are for that tree.
- P3 https://github.com/Helvesec/rmux-web-share: the browser frontend, a separate repo. **No LICENSE file**, and the API reports license=null.
- P4 crates.io API · P5 api.osv.dev · P6 https://rmux.io/docs/web-share/ (WebFetch summary; SECONDARY-grade quote fidelity).
- Context7 `/websites/rmux_io`, query "web-share mobile phone access QR code tunnel provider without tailscale": no match.

## 1. ARCHITECTURE
- **Daemon and local IPC.** P2 §4.3: "Local clients reach the daemon via owner-scoped Unix sockets / per-user Windows named pipes only". The socket root comes from `RMUX_TMPDIR`, else `TMUX_TMPDIR` (rmux-ipc/src/endpoint.rs:37,39,156-157).
- **PTYs.** rmux owns its PTY layer (crates/rmux-pty; backends linux.rs, macos.rs, windows/). VERIFIED via the repo tree.
- **Output fan-out.** Each pane has a sequenced ring: `DEFAULT_OUTPUT_RING_CAPACITY: usize = 2048` and `DEFAULT_RECENT_LIVE_BUFFER_CAPACITY: usize = 256 * 1024` (rmux-core/src/events/ring.rs:8,10).
  - Every subscriber holds its own `OutputCursor` and receives `OutputCursorItem::Gap` when it falls behind (cursor.rs:6-61).
  - Local attach batches output: `ATTACH_OUTPUT_BATCH_LIMIT: usize = 64`, `ATTACH_SUSTAINED_OUTPUT_BATCH_BYTES = 256 * 1024` (pane_io/attach_output_batch.rs:12-13).
- **Web viewers are ordinary attach clients.** `open_web_session_share` calls `pane_io::in_process_attach_pair()`; spectators get `flags.with_read_only()` (handler_web.rs:350-356).
- **Input from several clients.** Web input takes the same pane-input path as local clients: `web_send_text` → `handle_pane_input_ref(PaneInputRequest{…, literal: true})` (handler_web.rs:661-675). I found no per-client input lock, so writes interleave per message.
  - The daemon also decodes and absorbs terminal RESPONSES arriving in client input, rather than passing them to the program: `TerminalResponseDecode { NotResponse, Partial, PaneBound, PaletteResponse, ClipboardResponse, Matched }` (handler_pane/attached_input/terminal_response.rs:4-23).
- **Replay on attach is an emulator snapshot, not a raw byte replay.** It is built from `Screen`/`GridRenderOptions` and carries "Inner-program DEC private mode bitmap … re-asserted on (re)join so the late viewer is interactive", DECSCUSR cursor style, alt-screen state, DECSTBM, `history_rows_total/included` and a `recovery_keyframe` (handler_web_snapshot.rs:2-4,26-40). The first thing sent on connect is `queue_snapshot(...)` (web/server/streams.rs:49-55).
- **Resize policy.** tmux-compatible `AttachedWindowSizePolicy { Latest, Largest, Smallest, Manual }` plus `aggressive_resize` (handler_attach/resize_policy.rs:21-25,223).
  - The browser only drives size for a desktop operator: `if (role === 'operator' && !window.matchMedia(MOBILE_PANE_QUERY).matches)` (P3 terminal.ts:102), with `MOBILE_PANE_QUERY = '(max-width: 760px) and (pointer: coarse)'` (:32).
- **Backpressure (the plan gets this wrong).** The outbound queue has `VIEWER_CHANNEL_CAP: usize = 256` and `WEB_OUTBOUND_BYTES_MAX = 2 * 1024 * 1024` (web/outbound.rs:15-16), and the result type is `enum OutboundQueueResult { Queued, Backpressure, Closed, Full }` (:19-24).
  - On `Backpressure | Full` (`is_recoverable_session_queue_pressure`, streams.rs:823-828) it logs "web-share viewer backlog exceeded; resyncing", resets the sanitizer and schedules a fresh snapshot (streams.rs:95-103).
  - Only another result goes to `close_slow_viewer` → `write_close_code(SLOW_VIEWER_CLOSE_CODE, "viewer_backpressure")`, where `SLOW_VIEWER_CLOSE_CODE: u16 = 4001` (streams.rs:31,104-106,922-934).
  - A ring `Gap` also triggers a resync, not a close (streams.rs:110-118).
  - The snapshot is debounced at 50 ms, with a 200 ms max wait (streams.rs:32-33).
- **Keepalive.** Ping/pong; on timeout it closes with `KEEPALIVE_TIMEOUT_CLOSE_CODE: u16 = 4009` / "pong_timeout" (streams.rs:36-37,230-237). This fixed issue #80, "idle WebSocket disconnect", now closed.
- **Output sanitizer before the browser.** web/stream_sanitizer.rs:3-5: "Clipboard OSC 52, unknown OSC commands, and every APC/DCS/PM/SOS string (including Kitty graphics and SIXEL) are dropped". C1 code points are stripped and malformed UTF-8 is replaced (:7-10).
- **Operator rate limit.** "200 frames / rolling 1 s window / connection". Over-budget frames are dropped, not closed (P2 §11.0).

## 2. WEB SHARE / REMOTE
- **End-to-end flow.** Three steps, all on one WebSocket `GET /share` (P2 §5, §11.1):
  1. Text JSON `client_hello`.
  2. Text JSON `server_challenge`.
  3. Encrypted Binary `auth` frame, then encrypted `ready`.
- **Primitives (P2 §3).**
  - "X25519 (RFC 7748)".
  - "ML-KEM-768 (FIPS 203) via `libcrux-ml-kem`".
  - "ChaCha20-Poly1305 (IETF, RFC 8439)".
  - "HKDF-SHA256 (RFC 5869)", SHA-256.
  - In the browser, X25519 runs in WebCrypto as a non-extractable key and ML-KEM runs in WASM (P2 §4.4). P3 e2ee.ts:179 calls `crypto.subtle.generateKey({ name: 'X25519' }, false, ['deriveBits'…`.
- **Key schedule (P2 §7.4).**
  - "ikm = dh_shared_secret (32) || ml_kem_shared_secret (32) || psk"; "salt = transcript".
  - Four HKDF-Expand labels: `rmux web-share v1 key c2s|s2c` (32 B each) and `… nonce c2s|s2c` (4 B each).
  - Transcript = SHA256("rmux web-share v1 transcript" ‖ le_u64 len ‖ hello ‖ le_u64 len ‖ challenge) over the exact wire bytes (§8.3).
  - An all-zero X25519 output is rejected in constant time (§7.3).
- **Record layer.** `0xE0 ‖ be_u64(seq) ‖ AEAD`; nonce = `prefix(4) ‖ be_u64(seq)`; AAD = the 9-byte header; strict in-order `seq == next_seq`; the sequence never wraps (§9.1-9.7). Record errors collapse to "e2ee open failed" and the connection drops with no distinguishing close code (§9.10).
- **Keys: generation, exchange, verification.**
  - The share token is 32 random bytes, base64url (§10.1).
  - "psk = SHA256( ASCII bytes of the base64url token STRING )" (§10.2).
  - `token_id = base64url(SHA256("rmux-token-id-v1" ‖ psk)[0..16])` is the only token-derived value on the wire (§10.3).
  - The spectator token is HKDF-derived from the operator token with info "rmux read token v1" (§10.4).
  - Verification = "The first encrypted (auth) frame is proof-of-knowledge of the token" (§12.6).
  - Ephemeral X25519 and ML-KEM keypairs are made fresh per connection, which gives forward secrecy (§12.5).
- **Pairing.** The link carries both endpoint and token in the URL fragment: SDK test fixture `"https://share.rmux.io/#e=ws://127.0.0.1:9777/share&t=abc123&theme=dark"` (rmux-sdk/src/web_share.rs:167).
  - The CLI renders that link as a terminal QR with `QrCode::with_error_correction_level(data.as_bytes(), EcLevel::L)` (src/cli/web_share_display/qr.rs:47).
  - PIN: optional 6 digits, "never in the KDF", checked in constant time after token auth (§10.5-10.7). P6: "On by default: rmux prints a random 6-digit PIN per role next to each link."
- **Where keys live.** The daemon keeps only `SecretHash([u8;32])` per role in its in-memory registry (web/secrets.rs:49; web/record.rs:33,41).
  - I found no `fs::`/persist hits in registry.rs, record.rs or secrets.rs. That is PARTIAL evidence the token is not persisted, not a proof.
  - The browser keeps its parameters in sessionStorage for refresh (P3 fragment.ts:4,25-27).
- **Rotation and expiry.**
  - TTL is optional, between 1 s and 7 days (registry.rs:45,879-883).
  - **With no --ttl/--expires-at, the share never expires** (`else { None }` → `Ok(None)`, registry.rs:888-892).
  - There is no in-share token rotation; revoke = `web-share stop|off` (docs/web-share.md:178-188). Revoke closes with 1000 and reason `pane_gone|session_gone|stopped_by_owner|ttl_expired` (P2 §11.4).
- **Operator vs spectator.**
  - Defaults: `DEFAULT_MAX_OPERATORS: u16 = 1` and `DEFAULT_MAX_SPECTATORS: u16 = 12` (registry.rs:46-47).
  - Authorization order: connection permit → role-exists → PIN → per-role lease (P2 §10.8).
  - Enforced at two layers: a spectator Binary frame gets `write_close_code(4006, "spectator_no_binary")` (streams.rs:151-155), and the attach client is created read-only (handler_web.rs:353-356).
- **Anti-oracle design.**
  - Every pre-ready failure → `(4000,"handshake_rejected")` after 50 ms; the only exception is `(4008,"pin_required")` (P2 §11.2).
  - Backoff runs from 100 ms to 10 s. Locks start at 1 h (50 fails) and cap at 24 h. After 500 lifetime fails the lock is permanent (§10.9).
  - An Origin header is required and allow-listed (§11.6).
- **Transport, and how it works "without Tailscale".**
  - The listener host is compiled to `DEFAULT_HOST: &str = "127.0.0.1"` and `from_options_with_port_explicit` always sets `host: DEFAULT_HOST` (web/settings.rs:7-8,57-58). Port default is 9777. So there is no LAN bind; everything off-box goes through a tunnel.
  - Tunnels are user-declarable TOML presets `{name, program, args, url_pattern, ready_pattern, url_source, ready_timeout_secs, install_hint}`, loaded from `RMUX_TUNNEL_PRESET_DIR` (web/tunnel/preset.rs:12,16-32).
  - Shipped presets: localhost-run and serveo are `ssh -R 80:{host}:{port}` to a public relay; also sandhole, srv-us, tailscale-serve and tailscale-funnel (crates/rmux-server/tunnels/*.toml). There is also `--tunnel-url` for your own ingress (docs/web-share.md:157).
  - **I found no NAT traversal and no P2P.** "Without Tailscale" = a third-party SSH reverse-tunnel relay, or your own ingress.
- **What the relay sees.** "The relay sees only the two JSON handshake messages (which carry public ephemeral material) and opaque ciphertext records" (P2 §5). Residual: "Timing, packet sizes, and connection metadata may be visible" (§13.4).
- **DISCREPANCY to flag.**
  - rmux-web-crypto/SECURITY.md:7-8: "relayed through an **untrusted relay** (`share.rmux.io` behind a Cloudflare tunnel)".
  - P3 README.md:5: "connects directly to the daemon WebSocket endpoint from the browser. Terminal data does not transit through `share.rmux.io`."
  - The code (the endpoint is in the fragment, fragment.ts:41-49) supports the README.
- **Reconnect and resumption.** The client reconnects with backoff: `RECONNECT_BASE_DELAY_MS = 500`, `RECONNECT_MAX_DELAY_MS = 10_000`, `RECONNECT_JITTER_RATIO = 0.2` (P3 controller.ts:104-106). Each reconnect is a full new handshake followed by a fresh snapshot. I found no session resumption.

## 3. MOBILE
- **UNVERIFIED that any "RMUX Mobile" product exists.** Web search, P6 ("No mentions of mobile phones, iOS, Android, or RMUX Mobile app"), the README grep and the org repo list all turned up no native app.
- The mobile story is the browser frontend P3: xterm.js (`"@xterm/xterm": "5.5.0"`, package.json:18), a PWA manifest (`"display": "standalone"`, share.webmanifest:7; its description is stale: "Read-only browser terminal"), and a mobile control menu `splitHorizontal … stopProcess, clearScreen, reverseSearch, copyPane, copy, paste` (mobile-controls.ts:14-25). `stopProcess: () => this.sendOperatorData('')` (controller.ts:585).
- **Input.** `term.onData` (terminal.ts:547-549), so IME goes through xterm.js's own textarea. I found no dedicated IME code.
- **Rendering.** Touch scroll, pane focus and landscape handling (terminal.ts:32-49).
- **Pairing.** Scan the terminal QR, or paste a link/token (fragment.ts:52-75).
- **Browser support.** The unsupported-browser copy says "Open this link in an up-to-date Chrome, Edge, or Firefox" (browser-support.ts:8). Safari/WKWebView support for WebCrypto X25519 is UNVERIFIED.

## 4. SECURITY / LICENCE
- **Threat model.** In scope: passive observer, relay, active MitM, downgrade, harvest-now-decrypt-later. Out of scope: compromised host, browser or extension; a malicious frontend ("the loaded page is **trusted** (part of the TCB)"); DoS (P2 §4.1-4.2).
- **Audit.**
  - P2 line 3: "Normative specification for cryptographic audit (OSTIF / OTF)", i.e. prepared FOR an audit.
  - P2 Appendix B lists open browser-side auditor items.
  - P6 says "Use the audited share.rmux.io build".
  - **I found no published audit report**: the tree search found docs/assurance-case.md with no audit mention.
  - `gh api repos/helvesec/rmux/security-advisories` → 0, with no positive control available for that endpoint.
  - OSV returns [] for both `rmux` and `rmux-web-crypto`.
- **Open issues touching the share path.** #221 "fragmented attach data frame is completed with stale bytes … silently corrupting the payload"; #222 "attach input already buffered … is dropped"; #224 "`cargo check --all-targets --no-default-features` fails, two tests call `web`-gated functions". None are security advisories.
- **Licence.**
  - Root LICENSE is an 8-line pointer: "dual-licensed … MIT … Apache … SPDX-License-Identifier: MIT OR Apache-2.0", with LICENSE-MIT and LICENSE-APACHE present. rmux-web-crypto/Cargo.toml:5 says `license = "MIT OR Apache-2.0"`.
  - GitHub reports NOASSERTION, probably because the root file is a pointer rather than recognisable licence text. That reason is INFERENCE.
  - **The frontend repo P3 has no licence, so do not copy its code.**

## 5. MATURITY
- Created 2026-05-15. 2638 stars. Last push 2026-08-09; last main commit 2026-08-08.
- Releases v0.3.0 (2026-05-23) … v0.9.1 (2026-07-24), v0.10.0 (2026-08-04). crates.io: 0.10.0, 2026-08-05, yanked=false.
- 20 open issues+PRs. The newest PRs are dated 2026-09-17, so the project is active.
- Crypto tests: rmux-web-crypto/tests/{kat.rs, handshake.rs, channel.rs, fuzz_framing.rs} plus a CCTV ML-KEM vector file. Server: web/server_tests.rs (86 KB), web/tests.rs, listener_web_share_tests.rs, tests/web_share_wire_ledger.rs; fuzz target websocket_client_frame.rs.
- The WebSocket layer is hand-rolled: web/websocket.rs, and no tungstenite in Cargo.lock.
- Coverage % UNVERIFIED.

## 6. MAPPING TO HYLLA (adopt / adapt / reject)
**ADOPT**
- The ring + per-subscriber cursor, **resyncing in-band on lag rather than closing**, and 4001 only when the viewer is truly dead.
- Snapshot-first attach.
- Mobile does not drive resize (owner-sized = rmux `manual`/`latest` plus the mobile gate).
- Operator input through the same write path.
- Absorb client terminal responses on the server side (this solves plan hazard 2 at the server, not the phone).
- Output sanitizer (drop OSC 52/DCS/APC before the phone).
- Ping/pong keepalive.
- Operator frame rate limit.
- Uniform 4000 rejection, per-role backoff, max operators = 1 by default.
- The token-as-PSK construction, the role split, and the token being "never on the wire".

**ADAPT**
- Tunnel presets become a Hylla DECLARATION: program, argv, url_pattern — rmux already has exactly this shape (preset.rs:16-32). Ship them as downloadable definitions, not compiled ones, and **never start a tunnel without the developer's explicit approval** (outward action).
- Bind host and port are declared, and the server is OFF when undeclared. rmux compiles in 127.0.0.1:9777, so this deviation is Hylla's to own.
- TTL: declared, with a required bound. rmux's no-TTL default = never expires.
- Crypto location: do the handshake and record layer in **Rust in the iOS Tauri shell**, not WebCrypto in the WKWebView. This removes the frontend-TCB problem, the X25519-in-Safari unknown and the sessionStorage token.
- Pairing: rmux's QR encodes `#e=…&t=…`. Keep the payload shape, but the native app scans it and stores the token in the OS keychain (UNVERIFIED API).

**REJECT**
- The decoupled CDN frontend (share.rmux.io). Hylla's app bundle is the client.
- Hand-rolled WebSocket (axum `ws` is already the plan).
- Reusing rmux's v1 labels or wire format verbatim (label it Hylla's own protocol with its own version).
- Any dependency on rmux.

**CRATES rmux uses** (from its Cargo.lock; OSV via /v1/query). Positive control: curve25519-dalek 4.1.2 → `RUSTSEC-2024-0344`/`GHSA-x4gp-pqpj-f43q`, so the query works.

| Crate | Version in rmux lock | OSV | Newest stable on crates.io |
|---|---|---|---|
| libcrux-ml-kem | 0.0.10 (2026-07-15, Apache-2.0) | clean | 0.0.10 |
| libcrux-intrinsics / -platform / -secrets / -traits | 0.0.8 / 0.0.3 / 0.0.6 / 0.0.8 | all clean | — |
| chacha20poly1305 | 0.10.1 | clean | 0.11.0 (2026-06-28), clean |
| chacha20 | 0.9.1 | clean | — |
| poly1305 | 0.8.0 | clean | — |
| hkdf | 0.12.4 | clean | 0.13.0 (2026-03-30) |
| hmac | 0.12.1 | clean | — |
| x25519-dalek | 2.0.1 | clean | 3.0.0 (2026-07-06), clean |
| curve25519-dalek | 4.1.3 | clean | 5.0.0, clean |
| sha2 | 0.10.9 | clean | — |
| subtle | 2.6.1 | clean | — |
| zeroize | 1.9.0 | clean | — |
| wasm-bindgen | 0.2.123 | clean | — |
| tokio | 1.52.3 | clean | — |
| qrcode | 0.14.1 | clean | — |
| base64 | 0.22.1 | clean | — |

- A package-level query shows libcrux-ml-kem RUSTSEC-2025-0133 ("incorrectly calculates on aarch64", introduced 0.0.3, fixed 0.0.4). It does not affect 0.0.10, but it is relevant history for iOS/Apple Silicon.
- libcrux-sha3 has RUSTSEC-2026-0074/-0207/-0208. It is NOT in rmux's lock (the grep found only the four libcrux crates listed above). Re-check if Hylla's resolution pulls it in.
- None of the chacha20poly1305 / hkdf / x25519-dalek / tungstenite crates are in Hylla's app/src-tauri/Cargo.lock today. axum 0.8.9, ring 0.17.14 and rustls 0.23.42 are. Adding any of them is an orchestrator `cargo add`.
- Every newest version listed is older than 72h.

## 7. RECOMMENDATION
**(a) LAN tonight**
- The plan's Rust Fanout tap in the flusher stands. It is verified that session.rs:260 `on_data_flush.send(Response::new(chunk))` and :300 are the only flush sends, and there is a single `try_clone_reader` at :136.
- Make the Fanout a sequenced ring plus per-client cursor. On lag, resync in-band from ring replay plus the resize kick; do not close.
- Declared host/port, off by default.
- Auth minimum: 256-bit token delivered by QR/URL fragment and never logged; `token_id` lookup; Origin check; one operator; uniform 4000 close; per-role backoff; keepalive; OSC 52/DCS drop; server-side absorption of the phone's terminal responses.
- **FORK F-A (for the orchestrator/developer):** plaintext ws + token on the LAN tonight, labelled insecure (any LAN sniffer reads keystrokes), versus the rmux-style E2EE record layer from day one, done in Rust on both ends (+4 crates, all advisory-clean). I recommend E2EE from day one, but it widens tonight's scope.

**(b) Remote later**
- Hybrid X25519 + ML-KEM-768, token-as-PSK, transcript-salted HKDF, a directional seq-nonce AEAD record layer, over a DECLARED relay/tunnel definition (an SSH reverse-tunnel preset or own ingress). The relay stays blind to plaintext.
- Reconnect = new handshake + snapshot.
- Mandatory declared TTL and revoke.
- A server-side headless-VT snapshot (the rmux model) replaces raw replay.
- Whether to use an established framework (e.g. Noise-PSK) instead of a bespoke v1 is UNVERIFIED and not evaluated; it is a fork.

**What SHARED_TERMINAL_RESEARCH_2026-09-17.md gets wrong or should change**
1. Lines 23-24, "closes slow viewers with code 4001": incomplete. rmux resyncs on Backpressure/Full and closes 4001 only on other queue results (streams.rs:93-107, 823-828). P2 §11.4, written for 0.6.5, predates this.
2. Line 43, "a lagged receiver is closed and reconnects with replay": change to in-band resync (streams.rs:110-118).
3. Line 47, "Later: a server-side headless VT snapshot": this is rmux's core mechanism (handler_web_snapshot.rs:26-40, including DEC modes, alt-screen and cursor style). Mark raw-ring replay as a known-lossy interim.
4. Lines 95-96, F1 "Origin check plus a random URL token ~20 LOC": understated. Add fragment-only token, `token_id`, role split, uniform rejection, backoff and max-operators.
5. Hazard 2, "the phone must drop auto-replies": rmux absorbs responses at the server (terminal_response.rs:4-23). Do it server-side.
6. Missing: output sanitization (OSC 52 clipboard into the phone) and keepalive/pong-timeout (rmux issue #80).
7. Line 90, "TLS, remote/tunnel": TLS is insufficient for a relay model, because the relay terminates TLS (P2 §1.2, §4.1 item 2). E2EE is the requirement.
8. Line 22, "rmux (crate `rmux` 0.10.0, 2026-08-05…)": correct. Also note rmux has **no LAN bind** (settings.rs:7,58) and no NAT traversal, so "remote without Tailscale" means an E2EE-blind third-party relay, not direct connectivity.
9. iOS: if E2EE is ever done in the WebView, rmux's own frontend names only Chrome/Edge/Firefox (browser-support.ts:8). Put the crypto in the Rust shell.

## SELF-AUDIT

| Claim | Backing tool call(s) |
|---|---|
| Repo metadata, NOASSERTION, stars, dates | `gh api repos/helvesec/rmux` |
| Tree / file existence | `gh api git/trees?recursive` → scratchpad tree.txt, rg |
| web-share doc quotes | `gh api contents/docs/web-share.md` |
| Protocol spec quotes (§1-§14, App. A/B) | `gh api contents/docs/specs/web-share-e2ee-protocol-v1.md`, read via persisted files |
| Crypto Cargo.toml, SECURITY.md ×2, LICENSE | 4 `gh api` reads |
| Resolved Cargo.lock versions | `gh api contents/Cargo.lock` + rg |
| OSV results + positive control | 3 curl OSV runs (the first two were broken by zsh word splitting and have been discarded) + package-level query |
| crates.io versions / dates / yanked / licence | curl crates.io (rmux, libcrux-ml-kem, chacha20poly1305, x25519-dalek, hkdf, curve25519-dalek) |
| Commits, releases, issues | `gh api` commits, releases, issues, search |
| Frontend facts | `gh api` rmux-web-share tree, README, package.json, manifest, _headers, mobile-controls.ts, fragment.ts, terminal.ts grep, controller.ts grep, browser-support.ts, e2ee.ts grep |
| streams.rs / outbound.rs / sanitizer / handler_web / snapshot / resize_policy / ring / cursor / terminal_response / preset / tunnels / settings / registry / secrets / record / qr / sdk | individual `gh api` reads and greps, cited above |
| IPC env vars | endpoint.rs grep |
| Mobile app absence | WebSearch + WebFetch P6 + README grep + org repo list |
| Audit absence | tree rg + security-advisories API + assurance-case grep |
| Hylla session.rs / lockfiles | rg in repo |
| Plan text | Read of SHARED_TERMINAL_RESEARCH_2026-09-17.md |
| Items explicitly UNVERIFIED | Safari/WKWebView X25519 WebCrypto; iOS keychain API; test coverage %; Noise-framework suitability; "RMUX Mobile" existence; reason for GitHub's NOASSERTION (inference) |

Sources:
- https://github.com/Helvesec/rmux
- https://github.com/Helvesec/rmux-web-share
- https://rmux.io/docs/web-share/
- https://crates.io/crates/rmux
- https://api.osv.dev
