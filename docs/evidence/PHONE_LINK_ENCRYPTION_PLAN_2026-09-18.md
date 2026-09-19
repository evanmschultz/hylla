# Encrypted, authenticated phone-desktop link (plan, 2026-09-18)

Developer requirement: "I don't want anyone on the network to be able to control my computer." Scope: the link only. The AI key relay is out (Hylla's AI is harness-based); unit A1 hides the terax API chat on the phone.

Planner output (Opus, read-only). INFERENCE marks unverified claims.

## Today

The first WebSocket frame is AUTH with the 64-hex pairing secret in the clear (`server.rs:341-352`, `auth.rs:63-84`); the link carries it as `#t=` (`pairing.rs:132-137`); the phone stores the whole link in plugin-store JSON (`MobileApp.tsx:50-54`). A Wi-Fi sniffer gets the secret and can type into the desktop shell.

## Choice: Noise via the `snow` crate, native on both ends; the webview never holds a key

- snow 0.10.0 (2025-07-19, Apache-2.0 OR MIT, not yanked; latest stable). RustSec: RUSTSEC-2024-0011 affects < 0.9.5 only. Accepted risk: snow is unaudited (its README says so); mitigated by an exact pin, the handshake/record tests below, and a DL entry.
- Rejected: TLS with a pinned self-signed cert (WKWebView cannot pin certs for WebSockets, so it needs native code anyway, plus custom verifiers — where pinning bugs live; rustls 0.23.45 is inside the 72 h window); Noise in JS/WASM (keys in the webview); PAKE (only pays off for short typed codes; the link carries 256 bits); QUIC/iroh (same verifier problem); WireGuard/Tailscale (outside infrastructure).

## Handshake

- First message `[0x02][mode] ++ noise_msg1`; prologue `"hylla.remote.v2\0" ‖ mode ‖ path` so a flipped mode or spliced endpoint fails.
- PAIR: `Noise_IKpsk1_25519_ChaChaPoly_BLAKE2s`; the phone pins the desktop's static public key from the link; psk = a one-time pairing secret; payload = device label (≤ 64 bytes, encrypted).
- RESUME: `Noise_IK_25519_ChaChaPoly_BLAKE2s`; the desktop checks the phone's static key against enrolled, unexpired devices.
- Key confirmation: the phone's first transport record is CONFIRM within the existing 5 s auth timeout; only then is the connection admitted (and, for PAIR, the offer consumed and the phone enrolled atomically). A replayed first message cannot produce CONFIRM.
- Every pre-admission failure (plaintext v1 AUTH included) gets the existing uniform `4000 "rejected"`. No negotiation, so nothing to downgrade to.
- Link v2: `http://host:port/#v=2&k=<desktop public key>&p=<one-time secret>`; v1 `t=` links refused. No long-term secret in the link.

## Keys

- Phone: X25519 static key in the iOS Keychain via `security-framework` 3.7.0 (2026-02-20, MIT/Apache), `AccessibleWhenUnlockedThisDeviceOnly`, not synchronized; service `io.hylla.mobile.link`, accounts `device-static` and `desktop` (pin). Rejected: tauri-plugin-stronghold (not the Keychain; deprecated for Tauri v3), `keyring` (no accessibility setting, INFERENCE), JS-exposed keychain plugins.
- Desktop: `remote-link.json`, mode 0600, atomic rename: static private key, the current offer `{secret, expires_at}`, enrolled devices `{id, public, label, enrolled_at, expires_at}`. New required key `remote_terminal.device_ttl_secs`.
- Revoke one device: bump the epoch; each connection re-checks its own key; only that device's sessions close. Rotate: new desktop key, all devices cleared, every phone pairs again. Phone "Forget" deletes both Keychain entries.

## Record layer

New workspace crate `crates/hylla-remote-link` (sans-IO handshake, record codec, link v2; `client` feature with a tokio-tungstenite 0.30.0 adapter) used by both `app/src-tauri` and `mobile/src-tauri`, so desktop tests drive the client code the phone ships. One WebSocket binary message = one Noise transport message (≤ 65535 bytes); plaintext `[kind][body]` with frame-last / frame-more / CLOSE / CONFIRM; reassembly capped at `MAX_WRITE_BUFFER`; after admission the WebSocket close is a bare 1000 and the real reason travels sealed. The existing terminal and RPC frame codecs ride inside unchanged. Desktop `SealedSocket` replaces `WebSocket` in `terminal.rs`; the phone-app plan's `/rpc` (U3) builds on it.

Phone native commands: `link_pair`, `link_open(channel)`, `link_send`, `link_close`, `link_forget`, `link_status`. The webview sees only plaintext app frames.

## Units

| Unit | Seam | Oracle | Blocked by |
|---|---|---|---|
| E0 | manifests (orchestrator): snow `=0.10.0` in the new crate; tokio-tungstenite 0.30.0 behind `client`; mobile gets the crate + security-framework 3.7.0; DL entry for the unaudited-snow risk | — | — |
| E1 | handshake | `a_flipped_mode_byte_wrong_psk_or_foreign_desktop_key_fails_and_the_genuine_pair_agrees_on_the_handshake_hash` | E0 |
| E2 | record codec | `a_4_mib_frame_round_trips_in_fragments_and_a_replayed_reordered_or_bit_flipped_record_is_refused` | E1 |
| E3 | link v2 | `a_v2_link_round_trips_and_a_v1_token_link_is_refused` | E0 |
| E4 | client adapter | `the_client_pairs_then_resumes_against_an_in_process_responder` | E1, E2 |
| D1 | desktop store | `enrolling_consumes_the_offer_and_revoking_one_device_keeps_the_other_across_a_reopen` | E3 |
| D2 | sealed admission + `SealedSocket`; v1 auth deleted | `a_plaintext_v1_auth_client_is_refused_with_the_uniform_close` | D1, E4 |
| D3 | recording proxy | `a_sniffed_session_transcript_holds_no_secret_and_replaying_it_is_refused` | D2 |
| D7 | active MITM proxy | `an_active_relay_with_its_own_keys_completes_neither_side` | D2 |
| D4 | revoke over a live link | `revoking_a_device_ends_its_live_session_and_refuses_its_next_handshake_while_the_other_device_stays` | D2 |
| D5 | rotation | `rotating_the_desktop_key_refuses_every_enrolled_phone_until_it_pairs_again` | D2 |
| D6 | desktop commands (show v2 link + devices, revoke, rotate, expiry) | `showing_the_pairing_mints_a_one_time_v2_offer_and_showing_again_after_enrollment_mints_a_fresh_one` | D1, D2 |
| M1 | phone Keychain identity — code merged; simulator proof OWED: an unsigned (`--no-sign`) sim build gets no Keychain entitlement (OSStatus -34018), so the relaunch + container-scan proof needs a locally signed simulator build (a `ios:build:sim:dev:signed` script), done in M1b before W2 | `the_device_key_survives_relaunch_and_never_appears_in_the_app_container_or_webview` (simulator) | E0 |
| M2 | phone `link_*` commands | `link_open_streams_desktop_frames_to_the_channel_and_link_send_reaches_the_desktop` | E4, M1 |
| W1 | `nativeLink.ts`; AUTH and the plaintext layer removed (replaces S1 of the phone-app plan) | "connecting over the native link sends no AUTH frame, reports insecure false, and surfaces a sealed CLOSE as its code and reason" | M2 |
| W2 | pairing through `link_pair` | "pairing hands the link to link_pair and persists no pairing secret in the store" | W1 |
| R1 | retire v1 frames, the Insecure banner, `remote-pairing.json`, CSP `ws: http:` | "the mobile CSP connect-src admits no ws: or http: source" | W2, D6 |
| A1 | hide the terax API chat on the phone | "the phone build mounts no AI chat surface and never invokes secrets_* or ai_http_*" | phone-plan P3 |
| HV+ | simulator acceptance: packet capture during pair + typed canary shows no canary, secret or key | — | all |

Widest start: E0; then E1 ∥ E3 ∥ M1; E2 ∥ D1; E4; D2; then D3 ∥ D7 ∥ D4 ∥ D5 ∥ D6 ∥ M2; W1; W2; R1. D2 and W2 land in the same wave: plaintext is refused from D2 on, no dual stack.

Not hidden: record sizes and timing (keystroke rhythm); LAN denial of service; the desktop key is protected by file permissions.
