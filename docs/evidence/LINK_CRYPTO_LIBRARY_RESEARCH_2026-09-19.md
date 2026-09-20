# Link crypto library research (2026-09-19)

Question: replace `snow` 0.10.0 (Noise, self-described unaudited) with a better-proven library? Scope: `crates/hylla-remote-link`, `docs/evidence/PHONE_LINK_ENCRYPTION_PLAN_2026-09-18.md`, DL-349. Research only; no code touched. All sources accessed 2026-09-19. INFERENCE marks reasoning not backed by a fetched source.

Evidence calls: graphify 1 (`query_graph` "hylla-remote-link noise snow handshake pairing"); Context7 5 (`/rustls` resolve; `/websites/rs_rustls_rustls` x3: RFC 7250 verifier, FIPS provider, `export_keying_material`; `/mcginty/snow` resolve + 1 query: TransportState nonce/rekey). Registry facts from the crates.io API and OSV API, executed via `scratchpad/crates.py`, `osv.py`, `rev.py`.

## Verdict

**Keep snow. Do not switch libraries. Harden around it (units below).** No candidate is both better-audited AND fits mutual static-key auth + one-time pairing secret + pure-Rust on iOS without re-introducing custom-verifier code or a heavier stack. The one serious alternative, rustls 1.3 + RFC 7250 raw public keys, is listed as a FORK for the developer (section 4) — it buys an audit label (2020, and not of RPK) at the cost of a rewrite, a key-type change, and hand-built PSK binding.

Separate finding, act regardless: **both Cargo locks carry rustls inside RUSTSEC-2026-0285** (workspace `Cargo.lock` rustls 0.23.41; `app/src-tauri/Cargo.lock` rustls 0.23.42; affected `>=0.23.13, <0.23.45`; fix 0.23.45 released 2026-09-14, now past the 72 h window). Not the link's crypto (snow links no TLS), but it is in the shipped desktop.

## 1. Per-option evidence

### (a) snow 0.10.0 — current choice

| Claim | Verdict | Source (PRIMARY unless marked) | Quote / data |
|---|---|---|---|
| No formal audit | VERIFIED | README, https://raw.githubusercontent.com/mcginty/snow/main/README.md | "🔥 **Warning** 🔥 This library has not received any formal audit." |
| Any third-party audit since | none found — UNVERIFIED absence | WebSearch "snow rust noise protocol crate security audit" returned no audit report; README still carries the warning | — |
| Latest stable 0.10.0, 2025-07-19, Apache-2.0 OR MIT, not yanked; previous 0.9.6 2024-01-26 | VERIFIED | crates.io API `/api/v1/crates/snow` | registry output |
| RustSec history: one advisory, fixed 0.9.5 | VERIFIED | OSV `RUSTSEC-2024-0011` (alias CVE-2024-58265, GHSA-7g9j-g5jg-3vv3) | "unauthenticated payloads could still cause a nonce increment in snow's internal state ... could allow a denial-of-service attack"; range `introduced 0.0.0-0, fixed 0.9.5` |
| Maintenance | VERIFIED | GitHub API `repos/mcginty/snow` | pushed 2026-07-06; commits 2026-03-22..25 (BLAKE3 support, dep bumps); 1095 stars; 47 open issues; not archived; top contributors mcginty 450, trevp 84 |
| Unreleased work on main since 0.10.0 | VERIFIED | same commit list vs crates.io date | commits dated 2026-03 post-date the 2025-07-19 release |
| Users | VERIFIED | crates.io reverse deps | 103 reverse dependencies incl. `libp2p-noise`, `litep2p`, `zksync_consensus_network` |
| Spec coverage | VERIFIED | README | "Snow is tracking against Noise spec revision 34 ... All features are implemented with the exception of the `fallback` modifier" |
| Our suite = WireGuard's suite (same primitives, sibling pattern) | VERIFIED | https://www.wireguard.com/protocol/ | "`CONSTRUCTION`: the UTF-8 value `Noise_IKpsk2_25519_ChaChaPoly_BLAKE2s`" — ours is IKpsk1/IK over the same 25519/ChaChaPoly/BLAKE2s |
| Primitives underneath (default resolver) | VERIFIED (executed) | `cargo tree -p hylla-remote-link` | snow → chacha20poly1305 0.10.1, blake2 0.10.6, curve25519-dalek 4.1.3, aes-gcm 0.10.3, sha2 0.10.9, ring 0.17.14 (ring enabled via snow's `std` feature; aes-gcm via `default-resolver-crypto`) |
| chacha20poly1305 audited | VERIFIED | https://raw.githubusercontent.com/RustCrypto/AEADs/master/chacha20poly1305/README.md | "This crate has received one [security audit by NCC Group][5], with no significant findings." Report link: https://web.archive.org/web/20200606025324/https://research.nccgroup.com/2020/02/26/public-report-rustcrypto-aes-gcm-and-chacha20poly1305-implementation-review/ (2020; report itself not read) |
| curve25519-dalek audited | PARTIAL | https://blog.quarkslab.com/security-audit-of-dalek-libraries.html (report PDF not read) | "The Tari Labs mandated Quarkslab to perform a cryptographic and security assessment of the dalek libraries"; page keywords date it 2019. Scope detail (x25519-dalek "more marginal") is from SEARCH SNIPPET only — SECONDARY/UNVERIFIED |
| curve25519-dalek advisory fixed in our pin | VERIFIED | OSV `RUSTSEC-2024-0344` | fixed 4.1.3; lock resolves 4.1.3 |
| blake2 advisory history | VERIFIED | OSV `RUSTSEC-2019-0019` | "HMAC-BLAKE2 algorithms compute incorrect results", fixed 0.8.1 |
| blake2 audit | UNVERIFIED | RustCrypto/hashes blake2 README grep for "audit" returned no line | no audit claim found |

Fit: exact (IKpsk1 pins desktop key + one-time PSK; IK resume). iOS: already building (`mobile/src-tauri/Cargo.lock` has snow 0.10.0, ring 0.17.14). Migration cost: zero. snow is referenced only in `crates/hylla-remote-link/src/handshake.rs` (38 `snow` hits; `record.rs` goes through `Session`), so any later swap is contained.

### (b) Hand-roll Noise on audited primitives

| Claim | Verdict | Source | Quote / data |
|---|---|---|---|
| Latest primitives | VERIFIED | crates.io API | x25519-dalek 3.0.0 (2026-07-06, BSD-3-Clause); chacha20poly1305 0.11.0 (2026-06-28); blake2 0.11.0 (2026-08-26) — all >72 h |
| x25519-dalek / chacha20poly1305 advisories | VERIFIED zero | OSV (positive control: snow and curve25519-dalek queries returned hits, so a zero is a real zero) | 0 each |

Assessment (INFERENCE): the audits cover primitives, which snow already uses. Hand-rolling replaces the one unaudited component (the ~symmetric-state/handshake-state machine) with a NEWER unaudited one written by us, with no users and no test-vector history. Strictly worse. Rejected.

### (c) Other Noise crates

| Crate | Verdict | Source | Data |
|---|---|---|---|
| noise-protocol 0.2.1 (2026-03-11) + noise-rust-crypto 0.6.2 (2023-11-14) | VERIFIED | crates.io API; https://raw.githubusercontent.com/sopium/noise-rust/master/README.md | licence **Unlicense**; 0 OSV advisories; README: "Revision 34 is implemented. Test vectors from cacophony and snow are successfully verified."; no audit statement; 73 stars |
| clatter 2.3.0 (2026-08-30), MIT | VERIFIED | https://raw.githubusercontent.com/jmlepisto/clatter/main/README.md | "This library has not received any formal audit" |
| clatter advisory | VERIFIED | OSV `GHSA-253q-9q78-63x4` (CVE-2026-24785, HIGH) | "The library allowed post-quantum handshake patterns that violated the PSK validity rule", fixed 2.2.0 |

Neither is audited; both have fewer users than snow. Rejected as replacements. **noise-protocol is useful as an independent second implementation for a differential test** (unit H1).

### (d) TLS 1.3 via rustls with raw public keys or pinned certs

| Claim | Verdict | Source | Quote / data |
|---|---|---|---|
| Only audit in the repo is Cure53 2020 | VERIFIED | GitHub API `repos/rustls/rustls/contents/audit` → `TLS-01-report.pdf`; commits 2020-06-13/15 | — |
| Audit who/when/scope | VERIFIED | https://jbp.io/2020/06/14/rustls-audit/ | "In May and June 2020, Cure53 completed an audit of" ... "(a part of the Linux Foundation) funded"; "incredibly impressed with the presented software" (scope ring/webpki/rustls per WebFetch summary — SECONDARY) |
| No later audit | PARTIAL | rustls blog `website/content/blog/2026-09-08-a-decade-of-rustls.md` | mentions only the 2020 "[third-party audit]... completed by Cure53"; Prossimo-funded robustness work, "FIPS certification" |
| RFC 7250 raw public keys supported | VERIFIED | rustls 0.23.45 manual `_04_features` (docs.rs) | "RFC7250 raw public keys for TLS1.3"; Context7 `/websites/rs_rustls_rustls` "requires_raw_public_keys": "Returns whether this verifier requires raw public keys as defined in RFC 7250" (on `client::danger::ServerCertVerifier` and `server::danger::ClientCertVerifier`) |
| External PSK NOT supported | PARTIAL | GitHub issue rustls/rustls#174 "Status of PSK Support?" — **open**; features list names only "TLS1.3 resumption via tickets or session storage" | pairing secret must be bound at app layer |
| Exporter available to bind the pairing secret | VERIFIED | Context7 `/websites/rs_rustls_rustls` `export_keying_material` | "It is compliant with RFC5705 and does not utilize early exporters for TLS 1.3 connections." |
| Self-signed pinning is a non-feature of the default verifier | VERIFIED | rustls manual Non-features | "Using CA certificates directly to authenticate a server/client (often called “self-signed certificates”)" |
| FIPS option | VERIFIED | Context7 rustls `CryptoProvider` | "The aws-lc-rs provider is enabled by default and supports FIPS 140-3-approved cryptography when the fips feature is enabled." aws-lc-rs README: AWS-LC-FIPS 3.x "has completed FIPS validation testing by an accredited lab and has been submitted to NIST for certification" |
| Latest | VERIFIED | crates.io | rustls 0.23.45 (2026-09-14, Apache-2.0 OR ISC OR MIT; now >72 h); rustls-platform-verifier 0.7.0; aws-lc-rs 1.18.1 (2026-09-01) |
| Advisory history | VERIFIED | OSV | 5 advisories incl. RUSTSEC-2024-0336 (infinite loop), RUSTSEC-2024-0399 (Acceptor panic), RUSTSEC-2026-0285: "Rustls accepted TLS 1.3 handshake messages sent at the wrong encryption level ... The handshake transcript is still authenticated" |
| aws-lc-sys advisory load | VERIFIED | OSV | 5 RUSTSECs in 2026 (RUSTSEC-2026-0044..0048: X.509 name constraints, AES-CCM timing, PKCS7, CRL); lock resolves aws-lc-sys 0.42.0, above every fixed version |

Re-evaluation of the prior rejection: the WKWebView objection is moot — the phone's socket is native Rust now (INFERENCE from the plan's "Phone native commands" line). What remains: (1) custom `danger` verifiers on both sides, which is where pinning bugs live; (2) no external PSK, so pairing = RPK handshake + a post-handshake HMAC(pairing secret, exporter) message, i.e. hand-built binding; (3) RPK keys are signature keys (rustls lists "ECDSA, Ed25519 or RSA" authentication), so X25519 statics in the Keychain become Ed25519 — new identity, every device re-pairs; (4) the audit is 2020 and predates RPK support (INFERENCE: RPK is not in the 2020 feature set; date of RPK landing not fetched — UNVERIFIED). Gain: a vastly larger deployment and an active security team. Fit: workable. Cost: rewrite of `handshake.rs`, key-type migration, new verifier + exporter-binding code.

### (e) WireGuard userspace / Tailscale embed

| Claim | Verdict | Source | Quote / data |
|---|---|---|---|
| boringtun 0.7.1 (2026-05-01), BSD-3-Clause, 0 OSV advisories | VERIFIED | crates.io, OSV | — |
| boringtun is restructuring | VERIFIED | https://raw.githubusercontent.com/cloudflare/boringtun/master/README.md | "Boringtun is currently undergoing a restructuring. You should probably not rely on or link to the master branch right now." |
| boringtun is protocol-only, iOS-deployed | VERIFIED | same | "It implements the underlying WireGuard protocol, without the network or tunnel stacks"; "successfully deployed on millions of iOS and Android consumer devices" |
| boringtun audit | UNVERIFIED | no audit statement in README grep | — |
| tailscale-rs is experimental | VERIFIED | https://raw.githubusercontent.com/tailscale/tailscale-rs/main/README.md (BSD-3-Clause) | "This software is still a work-in-progress!"; "There are no compatibility guarantees at the moment." |
| tailscale-rs does not support iOS | VERIFIED | same, "Unsupported features" list | "- Platforms ... - iOS" |

Assessment: WireGuard needs an IP stack (userspace TCP over the tunnel) or an iOS NetworkExtension — a transport, not a record layer (INFERENCE). tailscale-rs: iOS unsupported. Rejected as the crypto layer. Tailscale stays a user-declared TRANSPORT (bind to the tailnet address, section 3).

### (f) libsignal

| Claim | Verdict | Source | Quote |
|---|---|---|---|
| AGPL | VERIFIED | GitHub API licence `AGPL-3.0`; README | "Licensed under the GNU AGPLv3" |
| Unsupported outside Signal | VERIFIED | README | "Use outside of Signal is unsupported." |

Rejected on HYLLA §2 (no strong copyleft) alone. Also the wrong shape (messaging ratchet, not a link handshake — INFERENCE).

### (g) iroh / quinn

| Claim | Verdict | Source | Data |
|---|---|---|---|
| iroh 1.2.0 (2026-09-09), MIT OR Apache-2.0 | VERIFIED | crates.io | — |
| iroh uses TLS 1.3 raw public keys | PARTIAL | SEARCH SNIPPET of https://www.iroh.computer/blog/iroh-0-34-0-raw-public-keys (SECONDARY; page not fetched) | "iroh v0.34 - Raw Public Keys in TLS" |
| iroh falls back to public relays | VERIFIED | https://raw.githubusercontent.com/n0-computer/iroh/main/README.md | "it can fall back to an open ecosystem of public relay servers" |
| iroh audit | UNVERIFIED | search found none | — |
| quinn-proto advisory load | VERIFIED | OSV | 8 advisories, incl. RUSTSEC-2026-0037 (DoS, fixed 0.11.14) and RUSTSEC-2026-0185 (memory exhaustion, fixed 0.11.15); lock has 0.11.16 |

Rejected: same rustls verifier/PSK problem as (d), plus QUIC and a relay ecosystem the LAN/VPN link does not need; quinn-proto's 2026 DoS advisories add exposure on exactly the open-port axis (section 3).

## 2. Leak 1 — record sizes and keystroke timing

Evidence:
- Song, Wagner, Tian, "Timing Analysis of Keystrokes and Timing Attacks on SSH", 10th USENIX Security 2001, https://www.usenix.org/conference/10th-usenix-security-symposium/timing-analysis-keystrokes-and-timing-attacks-ssh (abstract read, PRIMARY): "every individual keystroke that a user types is sent to the remote machine in a separate IP packet immediately after the key is pressed, which leaks the interkeystroke timing information of users' typing"; "even very simple statistical techniques suffice to reveal sensitive information such as the length of users' passwords".
- OpenSSH 9.5 release notes, https://www.openssh.com/txt/release-9.5 (PRIMARY): "add keystroke timing obfuscation to the client. This attempts to hide inter-keystroke timings by sending interactive traffic at fixed intervals (default: every 20ms) when there is only a small amount of data being sent. It also sends fake "chaff" keystrokes for a random interval after the last real keystroke. These are controlled by a new ssh_config ObscureKeystrokeTiming keyword."
- ssh_config(5), https://man.openbsd.org/ssh_config.5: "send keystrokes at fixed intervals of a few tens of milliseconds and will send fake keystroke packets for some time after typing ceases" ... "an interval specifier of the form `interval:milliseconds`".
- Noise spec rev 34, https://noiseprotocol.org/noise.html §"Application responsibilities": "Applications are recommended to use a data format for the payloads of all encrypted messages that allows padding. This allows implementations to avoid leaking information about message sizes."

What each option does: none of (a)–(g) fixes this by default. Noise and TLS 1.3 both allow padding inside the encrypted payload; the scheduling is always the application's job (INFERENCE; whether rustls exposes a record-padding API was not checked — UNVERIFIED). WireGuard/Tailscale hide the inner TCP port but not packet timing (INFERENCE).

Concrete mitigation (library-independent; lives in `record.rs`):
1. **Padded plaintext.** Record plaintext becomes `[kind][u16 BE body_len][body][zero pad]`, padded to the smallest declared bucket ≥ body. Buckets are a DECLARED setting (HARDCODES-NOTHING); suggested seed `64, 256, 1024, 4096, 16384, 65519`. Receiver rejects non-zero pad bytes and a `body_len` beyond the plaintext.
2. **Input quantization + chaff (phone → desktop).** While an input burst is active, the phone emits exactly one sealed 64-byte-bucket record per tick (declared interval; seed 20 ms, OpenSSH's default), carrying 0..N real bytes; an empty one is chaff (`KIND_PAD`). After the last real keystroke it continues chaff for a random duration drawn from a declared range (OpenSSH-style "random interval after the last real keystroke"). Keystrokes typed within one tick batch.
3. **Echo quantization (desktop → phone).** INFERENCE, load-bearing: the shell's echo reveals the keystroke rhythm even if input is hidden. While the phone's input burst is active (signalled in-band), the desktop coalesces PTY output onto the same tick and pads to bucket.
4. Costs, stated: bandwidth (≤ 64 B × 50/s ≈ 3.2 KB/s up during typing) and phone radio wake-ups; a declared `off` exists for users who choose it. Bulk output is bucketed but not time-quantized (throughput).

## 3. Leak 2 — LAN denial of service on the open port

Facts in the tree: the desktop binds whatever `remote_terminal.bind` declares (`app/src-tauri/src/modules/remote/server.rs:33`, `:366` `TcpListener::bind(requested)`). An `rg` of `server.rs` for `rate|semaphore|max_conn` found nothing — a HINT only, not a proven absence.

Cost asymmetry (INFERENCE from the IK pattern): the responder must run DH (es, then ss) to process message 1 before it can reject it, so an attacker spends a TCP connect + a WebSocket upgrade + ~100 random bytes per desktop DH pair. With a 5 s auth timeout, open handshakes also pin sockets.

WireGuard's answer, directly transferable, https://www.wireguard.com/protocol/ §"DoS Mitigation" (PRIMARY): "the server does not even *respond at all* to an unauthorized client; it is silent and invisible"; "all messages are required to have a MAC that combines the receiver's public key and optionally the PSK as the MAC key"; `msg.mac1 = MAC(HASH(LABEL_MAC1 || responder.static_public), msg[0:offsetof(msg.mac1)])`; "if the server is under load, it may choose to not process handshake messages, but instead respond with a cookie reply packet".

Mitigation (library-independent):
1. **mac1 before DH.** Hello = `[0x02][mode] ‖ noise_msg1 ‖ mac1`, `mac1 = BLAKE2s-MAC(key = BLAKE2s("hylla.mac1" ‖ desktop_static_pub), hello_without_mac1)`. The phone has the desktop key from the pairing link; IK message 1 does not transmit the responder static (INFERENCE from the pattern), so a sniffer cannot compute mac1 unless it saw the QR. Desktop checks mac1 in constant time before any DH and closes silently on mismatch.
2. **Declared caps:** max concurrent pre-admission handshakes and per-source-IP handshake rate, both settings, refusal reported in the log.
3. **Bind scope.** Tailscale addresses come "from the CGNAT range ... `100.64.0.0/10`" (https://tailscale.com/kb/1015/100.x-addresses, PRIMARY). Declaring `remote_terminal.bind` as the host's `100.x` address removes the port from the LAN interface (INFERENCE: a socket bound to one interface address is not reachable on another's). Exposure shrinks to tailnet devices, which Tailscale ACLs further restrict (ACL claim UNVERIFIED — not fetched). It does NOT remove DoS from a compromised tailnet peer, so items 1–2 stay.

## 4. Recommendation and the fork

**Recommend: keep `snow = "=0.10.0"`, harden it.** Reasons, each sourced above: (1) no candidate offers an audit of a Noise implementation — clatter and noise-rust are also unaudited; (2) snow's primitives are the audited RustCrypto/dalek crates; (3) its one advisory was a DoS, fixed in 2024; (4) it carries the widest Noise deployment in Rust (libp2p-noise, 103 dependants); (5) our suite is WireGuard's suite; (6) the unaudited surface is small and testable. Per HYLLA §3 "test the edge instead of designing around it": the answer to "unaudited" is an independent-implementation differential test plus fuzzing, not a rewrite.

**FORK for the developer, not the orchestrator's call:** if the requirement is literally "an audited library", only rustls qualifies (Cure53 2020, pre-RPK). The price: rewrite `handshake.rs` as rustls RPK mutual auth with custom `danger` verifiers, Ed25519 statics in place of X25519 (every phone re-pairs), and hand-built pairing-secret binding over `export_keying_material` because external PSK is unsupported (#174 open). Sketch if chosen: R1 `ed25519_rpk_mutual_handshake_refuses_a_foreign_key_on_either_side`; R2 `pairing_proof_over_the_exporter_fails_with_a_wrong_secret_and_is_unreplayable_on_a_second_connection`; R3 `a_resumed_phone_is_admitted_only_with_an_enrolled_unexpired_ed25519_key`; then the D/M/W units re-run unchanged against the new `Session`.

### Hardening units (each one seam, one named test)

| Unit | Seam | Oracle (named test) | Blocked by |
|---|---|---|---|
| H0 | manifests (orchestrator): bump rustls to 0.23.45 in both locks (RUSTSEC-2026-0285); snow `default-features = false` with only `std`, `default-resolver`, 25519/ChaChaPoly/BLAKE2s features — drops unused aes-gcm (and ring only if `std` does not require it; re-check with `cargo tree -e features`); add `noise-protocol` + `noise-rust-crypto` as DEV-dependencies (Unlicense; dev-only, never shipped) | `cargo tree -p hylla-remote-link -e normal` lists no aes-gcm; `cargo audit`/OSV clean for rustls | — |
| H1 | differential: our handshake vs an independent Noise impl | `our_pair_and_resume_handshakes_interoperate_with_noise_protocol_and_derive_the_same_handshake_hash` | H0 |
| H2 | fuzz the responder's message-1 and record parsers | `cargo fuzz` target `responder_hello` runs N declared iterations with zero panics (named test: `responder_hello_corpus_replays_without_panic`) | H0 |
| H3 | mac1 before DH | `a_hello_with_a_wrong_mac1_is_closed_before_any_dh_and_a_correct_one_proceeds` (DH count observed via a counting resolver) | — |
| H4 | declared handshake caps | `the_n_plus_first_concurrent_unadmitted_handshake_is_refused_and_logged` | — |
| H5 | padded record format | `every_sealed_record_length_is_a_declared_bucket_and_nonzero_padding_is_refused` | — |
| H6 | input tick + chaff (phone) | `while_typing_the_phone_emits_one_bucketed_record_per_tick_regardless_of_keystroke_timing` (virtual clock) | H5 |
| H7 | echo quantization (desktop) | `during_an_input_burst_desktop_output_records_leave_only_on_tick_boundaries` (virtual clock) | H5, H6 |
| H8 | DL entry amending DL-349 item 3 with this evidence + re-evaluation triggers (snow release/audit, RustSec on snow or its primitives) | orchestrator doc QA | H1 |

Parallelism: H0 first (manifest); then H1 ∥ H2 ∥ H3 ∥ H4 ∥ H5 (H3/H4/H5 all touch `handshake.rs`/`record.rs`/`server.rs` — serialize any two sharing a file); H6 ∥ H7 after H5.

## 5. SELF-AUDIT

| # | Claim | Backing call | Status |
|---|---|---|---|
| 1 | snow README says unaudited | curl snow README + Read | VERIFIED |
| 2 | no snow audit since | WebSearch (no hit) | UNVERIFIED absence — labelled |
| 3 | snow versions/licence/yank | crates.py | VERIFIED |
| 4 | snow RUSTSEC-2024-0011 text | OSV fetch + Read | VERIFIED |
| 5 | snow activity/contributors | gh api | VERIFIED |
| 6 | snow 103 dependants, libp2p-noise | rev.py | VERIFIED |
| 7 | snow feature → dep tree (ring via std, aes-gcm) | cargo tree (executed) | VERIFIED |
| 8 | snow only in handshake.rs | rg (38 hits) | VERIFIED for that file; other files not exhaustively searched — PARTIAL |
| 9 | WireGuard suite string | curl wireguard protocol + rg | VERIFIED |
| 10 | chacha20poly1305 NCC audit | README fetch + Read | VERIFIED (report not read) |
| 11 | dalek Quarkslab audit, Tari, 2019 | curl Quarkslab blog | PARTIAL (x25519 scope = search snippet) |
| 12 | blake2 no audit claim | README grep | UNVERIFIED |
| 13 | x25519-dalek/chacha20poly1305/blake2 latest versions | crates.py | VERIFIED |
| 14 | noise-protocol / clatter licence, audit wording, advisory | crates.py, README curls, OSV | VERIFIED |
| 15 | rustls Cure53 2020 only audit | gh api audit dir + decade blog + jbp.io | PARTIAL (absence of later audits = what the repo/blog show) |
| 16 | rustls RPK support | docs.rs manual + Context7 | VERIFIED |
| 17 | rustls no external PSK | gh issue #174 open + features list | PARTIAL |
| 18 | rustls exporter | Context7 | VERIFIED |
| 19 | rustls FIPS / aws-lc-fips status | Context7 + aws-lc-rs README | VERIFIED |
| 20 | RUSTSEC-2026-0285 + our lock versions | OSV + rg of both Cargo.lock | VERIFIED |
| 21 | aws-lc-sys, quinn-proto advisories + lock versions | OSV + rg lock | VERIFIED |
| 22 | boringtun restructuring/iOS/protocol-only | README curl | VERIFIED |
| 23 | boringtun audit | none found | UNVERIFIED |
| 24 | tailscale-rs WIP, iOS unsupported, BSD-3 | README curl + gh api | VERIFIED |
| 25 | libsignal AGPL + unsupported outside Signal | gh api + README | VERIFIED |
| 26 | iroh licence, relay fallback | crates.py + README | VERIFIED |
| 27 | iroh RPK | search snippet only | SECONDARY |
| 28 | iroh audit | none found | UNVERIFIED |
| 29 | Song/Wagner/Tian abstract | curl USENIX page | VERIFIED |
| 30 | OpenSSH 9.5 + ssh_config text | curl release notes + man page | VERIFIED |
| 31 | Noise spec padding recommendation | curl noise.html + rg | VERIFIED |
| 32 | WireGuard DoS mitigation text | curl + Read | VERIFIED |
| 33 | Tailscale 100.64.0.0/10 | WebFetch | VERIFIED (tailnet-only reachability = INFERENCE) |
| 34 | desktop bind is declared, server.rs:33/:366 | rg server.rs | VERIFIED; no rate limit = HINT only |
| 35 | Noise IKpsk1 formally verified | WebFetch noiseexplorer: no verification statement | UNVERIFIED — not claimed |
| 36 | rustls record-padding API | not checked | UNVERIFIED |
| 37 | Tailscale ACLs restrict peers | not fetched | UNVERIFIED |
| 38 | IK msg1 costs responder 2 DH; msg1 omits responder static; echo leaks rhythm; WireGuard needs an IP stack; phone socket native | reasoning from pattern/plan | INFERENCE — labelled |

Claims with no source: items 2, 12, 23, 28, 35, 36, 37 (UNVERIFIED) and 38 (INFERENCE). No mid-session instruction preferring shell tools was received.
