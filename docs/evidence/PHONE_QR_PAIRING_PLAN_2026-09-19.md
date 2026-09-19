# QR pairing for the phone link (plan, 2026-09-19)

Research + plan, read-only. Opus research agent. Accessed 2026-09-19. Tool counts: graphify 1, Context7 9
(4 resolve, 5 query). INFERENCE marks claims no tool call backed.

Scope: DL-348 item 13 ("tonight by a code the desktop shows, QR next") and DL-349 item 2. The QR carries the
existing v2 link `http://host:port/#v=2&k=<key>&p=<secret>` (`crates/hylla-remote-link/src/link.rs:1`,
`to_link_string` at :175) **unchanged**; the phone feeds the scanned string into the existing `link_pair`
(`mobile/src-tauri/src/link_commands.rs:177`) through the existing `pair()` in `app/src/mobile/MobileApp.tsx:107`.
Manual paste (`app/src/mobile/PairScreen.tsx`) stays.

## Already in place (read from the bytes)

- Desktop fingerprint is already shown: `PairingPanel.tsx:191-197` (`data-testid="pairing-fingerprint"`); the
  phone gets `Paired { host, fingerprint }` from `link_pair` (`link_commands.rs:88-92`) and shows it on
  `ConfirmDesktop` (`MobileApp.tsx:156`). Same function both sides: `hylla_remote_link::handshake::fingerprint`
  (`handshake.rs:426`). **The QR adds nothing here; it only has to sit next to the fingerprint.**
- One-time offer, consumed on enrollment (plan D1/D6; test
  `showing_the_pairing_mints_a_one_time_v2_offer_and_showing_again_after_enrollment_mints_a_fresh_one`,
  `app/src-tauri/src/lib.rs`). Offer expiry is a declared key `remote_terminal.pairing_ttl_secs`
  (`pairing.rs:15`); the panel prints the expiry (`PairingPanel.tsx:187-188`).
- The link string already crosses IPC into the desktop webview as `PairingView.link` and is shown as selectable
  text (`PairingPanel.tsx:180-185`). A QR built from it exposes nothing new to the webview.
- `PairingLink::parse` is strict (`link.rs:128-173`): exact `http://`, `ip:port/`, `#`, fields `v,k,p` only.
- Desktop CSP allows `img-src 'self' data:` (`app/src-tauri/tauri.conf.json:28`), so an SVG data URI renders.

## Findings the plan must act on

1. **The scanner command would be routed to the DESKTOP.** The mobile build redirects every
   `@tauri-apps/api/core` import to `app/src/mobile/ipc/core.ts`, whose `invoke` goes through `route()`
   (`ipc/routes.ts:106`). Only `LOCAL_PLUGINS` / `LOCAL_COMMANDS` (`routes.ts:21-40`) stay on the phone, and
   `barcode-scanner` is not among them. The plugin's `scan()` invokes `'plugin:barcode-scanner|scan'`
   (primary, guest-js below), so unfixed it would be sent over the link or fail `RemoteNotConnected`. The
   Vite redirect covers Tauri packages listed in `app/package.json` dependencies (`app/vite.config.ts:30-38`),
   so the plugin's JS must be a direct dependency. Unit Q3.
2. **The phone capability grants nothing for the plugin**: `mobile/src-tauri/capabilities/mobile.json:6` is
   `["core:default", "store:default"]`. Unit Q3.
3. **Camera usage string absent**: `mobile/src-tauri/Info.ios.plist` holds only ATS + `NSLocalNetworkUsageDescription`.
   Tauri merges `src-tauri/Info.ios.plist` AND `bundle.iOS.infoPlist` into the generated plist (Context7 below),
   so either file works; put it beside the existing local-network string. Unit Q3.
4. **Context7 describes `qrcode` main, not 0.14.1.** Context7 lists `std`/`eps` features; the registry's 0.14.1
   feature map is `{"bench":[],"default":["image","svg","pic"],"pic":[],"svg":[]}`. Registry wins: pin with
   `default-features = false, features = ["svg"]` (default pulls `image`).
5. **The v2 link is an `http://` URL, so the iOS system Camera app will offer to open it in Safari** if the user
   scans with the wrong app (INFERENCE — not probed). The fragment is not sent in the request line (link.rs doc
   :3), but the full URL including `p=` would land in Safari history. Mitigated by one-time + expiry; the phone
   UI must say "scan from inside Hylla". A custom scheme would change the link format and is out of scope
   (brief: unchanged). **Fork for the orchestrator**, recommendation: keep `http://`, add the instruction.

## Encoder choice (desktop)

| Option | Version / date | Licence | Notes |
|---|---|---|---|
| **`qrcode` (Rust, kennytm) — RECOMMENDED** | 0.14.1, 2024-07-05, not yanked, latest stable | MIT OR Apache-2.0 | SVG via `code.render::<svg::Color>().build()`; `default-features=false, features=["svg"]`; Context7-covered |
| `fast_qr` (Rust) | 0.14.0, 2026-09-01, not yanked | MIT | active; `SvgBuilder`; Context7 has no entry |
| `uqr` (npm) | 0.1.3, 2026-04-03 | MIT | zero deps; would put QR logic in the webview |
| `qrcode` (npm) | 1.5.4, 2024-08-05 | MIT | deps `pngjs`, `yargs`, `dijkstrajs` |

Why Rust: HYLLA §2 prefers Rust; generation lives next to link minting in `modules/remote/pairing.rs`; the
round-trip oracle runs in the cargo suite with a pure-Rust decoder; no FE dependency. `qrcode` over `fast_qr`:
dual licence matches Hylla's Apache-2.0 and Context7 coverage; its last release is 26 months old, which is a
maintenance note, not a defect (it is the latest). **Fork, orchestrator's to rule; recommendation `qrcode`.**

## Dependencies (verified 2026-09-19)

| Dep | Where | Pin | Date | Yanked | Licence | Advisories (OSV) |
|---|---|---|---|---|---|---|
| `qrcode` | `app/src-tauri` | `0.14.1`, no default features, `svg` | 2024-07-05 | false | MIT OR Apache-2.0 | none |
| `rqrr` | `app/src-tauri` **dev** | `0.11.0`, no default features | 2026-09-02 | false | (MIT OR Apache-2.0) AND ISC | none |
| `tauri-plugin-barcode-scanner` | `mobile/src-tauri`, `cfg(any(target_os="ios", target_os="android"))` | `2.4.6` | 2026-08-31 | false | Apache-2.0 OR MIT | none |
| `@tauri-apps/plugin-barcode-scanner` | `app/package.json` (catalog) | `2.4.6` | 2026-08-31 | not deprecated | MIT OR Apache-2.0 | none |

- All four > 72 h old. `3.0.0-alpha.0` (crate 2026-09-13; npm `next`) is a prerelease for Tauri v3 — not taken.
- Crate 2.4.6 normal deps: `tauri ^2.10` (also under `cfg(target_os = "ios")`), `log`, `serde`, `serde_json`,
  `thiserror ^2`; `rust_version` 1.77.2. Locked `tauri` in both `mobile/` and `app/src-tauri` is `2.11.5` —
  compatible. npm 2.4.6 depends on `@tauri-apps/api ^2.11.0`; app pins `^2.11.1`.
- `rqrr` default feature `img` pulls `image`; `PreparedImage::prepare_from_bitmap` / `prepare_from_greyscale` /
  `detect_grids` do not need it (docs.rs).
- Target-gating the plugin mirrors `security-framework` (`mobile/src-tauri/Cargo.toml:30-31`). Whether the crate
  compiles on the macOS host test build is UNVERIFIED; the README marks macOS unsupported, so gate it.
- OSV positive control: `snow 0.9.4` in the same batch returned `RUSTSEC-2024-0011` and `GHSA-7g9j-g5jg-3vv3`,
  so the zeros are real zeros.

## Units (one named test each)

| Unit | Files | Test (the oracle) | Blocked by |
|---|---|---|---|
| Q0 manifests (orchestrator) | `app/src-tauri/Cargo.toml`, `mobile/src-tauri/Cargo.toml`, `app/package.json` + catalog, DL entry (DL-305) | — | — |
| Q1 desktop QR | `app/src-tauri/src/modules/remote/pairing.rs` (build the `QrCode` once from `to_link_string()`, keep its SVG), `app/src-tauri/src/lib.rs` (`PairingView.qr_svg`) | Rust `the_pairing_qr_decodes_to_exactly_the_link_the_panel_shows` — rqrr decode of the same code's module matrix (with quiet zone) equals `PairingView.link` byte for byte, and a fresh offer yields a different payload | Q0 |
| Q2 desktop panel | `app/src/features/pairing/PairingPanel.tsx` (+ `.test.tsx`) | vitest "the pairing QR stays hidden until revealed and renders beside the desktop fingerprint" — `<img>` with `data:image/svg+xml` only after a "Show QR code" click; fingerprint element in the same block | Q1 |
| Q3 phone plumbing | `app/src/mobile/ipc/routes.ts` (+ `routes.test.ts`), `mobile/src-tauri/capabilities/mobile.json` (`barcode-scanner:allow-scan`, `allow-cancel`, `allow-check-permissions`, `allow-request-permissions`, `allow-open-app-settings`; not `allow-vibrate`), `mobile/src-tauri/Info.ios.plist` (`NSCameraUsageDescription`), `mobile/src-tauri/src/lib.rs` (`.plugin(tauri_plugin_barcode_scanner::init())` under the same cfg) | vitest "a barcode-scanner scan stays on the phone and never reaches the desktop invoker" (`isPhoneLocal("plugin:barcode-scanner|scan")` true; `route` calls `local`, not `remote`) | Q0 |
| Q4 phone scan UI | `app/src/mobile/PairScreen.tsx` (injected `scan: () => Promise<string>` seam, default = `scan({ formats: [Format.QRCode] })` returning `.content`), `app/src/mobile/MobileApp.test.tsx` | vitest "a scanned QR reaches link_pair byte-for-byte and a cancelled or denied scan leaves paste available with the error shown" — asserts the `link_pair` args via `nativeLinkFake.test-support.ts` (`calls` list) | Q3 |
| HV-QR on-device | none (evidence under `docs/evidence/`) | manual: physical iPhone scans the desktop QR, fingerprints match on both screens, pairing succeeds, the QR's offer is refused on a second scan, camera-denied shows the error and paste works | Q1-Q4 |

Widest start: Q0; then Q1 ∥ Q3; then Q2 ∥ Q4; HV-QR last. Q2/Q4 touch different files. Q3 and Q4 are serial
only because both change `app/src/mobile/` tests that share `nativeLinkFake` (INFERENCE — relax if the builder
finds no overlap).

Q4 rules: the scanned `content` goes through the same `pair(link, label)` in `MobileApp.tsx` — no new command,
no parsing in JS, never written to the store, never logged, never put into the visible input. Use the default
non-windowed scanner (primary: `windowed: true` "sets the webview to transparent instead of opening a separate
view"), so the React tree needs no transparent-background mode.

## Security notes

- The QR is the same one-time secret as the text link (`p=`), in a form a camera reads from a distance or from a
  photo/screen share. What exists: one-time offer consumed atomically on enrollment; declared expiry
  `pairing_ttl_secs`; the phone pins the desktop key from the link and shows its fingerprint to compare with the
  panel (protects the PHONE from a wrong desktop); the desktop lists each enrolled phone with label + fingerprint
  and Revoke (protects the DESKTOP from a phone that raced the pairing with a photographed code); rotate unpairs all.
- Added by this plan: QR hidden until "Show QR code" (Q2). Recommended, not in a unit: hide it again once the
  offer is consumed or expires; whether the panel refreshes itself on enrollment is not verified here (the fault
  listener at `PairingPanel.tsx:95-99` only fires on faults) — Q2's builder checks and reports.
- A leaked-but-unused code is a race, not a silent compromise: whichever device pairs first consumes the offer;
  the other fails; the stranger appears in "Paired phones".
- System-Camera scan → Safari history (finding 5).

## How to test the scan path

- **Simulator camera: UNVERIFIED.** Apple forum results were secondary and contradictory; no Apple primary
  document retrieved. Nothing in this plan depends on it: the string path is proven without a camera —
  Q1 (encode → decode = the exact link), the existing Rust test
  `link_open_streams_desktop_frames_to_the_channel_and_link_send_reaches_the_desktop` (`link_pair` accepts
  `to_link_string()` output against `InProcessDesktop`), Q3 (routing stays local), Q4 (scanned string reaches
  `link_pair` unchanged through an injected scanner). Optional probe: run the sim build, press Scan, record what
  `scan()` returns — evidence of behaviour, not acceptance.
- **Camera itself: on-device only** (HV-QR). Reuse the signed-device build the phone plan already uses (memory:
  7-day profile expiry ~09-24); ask the developer before any device capture.

## Sources (all accessed 2026-09-19)

- PRIMARY Context7 `/tauri-apps/plugins-workspace`, queries "barcode-scanner plugin iOS setup …" and
  "barcode-scanner iOS Info.plist … Format.QRCode …": README platform table "| iOS | ✓ |", "| macOS | x |";
  default permission set "`allow-cancel` `allow-check-permissions` `allow-open-app-settings`
  `allow-request-permissions` `allow-scan` `allow-vibrate`"; "`windowed: true` actually sets the webview to
  transparent instead of opening a separate view for the camera".
- PRIMARY https://v2.tauri.app/plugin/barcode-scanner/ : "add this to `src-tauri/Info.ios.plist`:
  `<key>NSCameraUsageDescription</key><string>Read QR codes</string>`"; "requires a Rust version of at least
  **1.77.2**". (Its rendered platform table came back all ✓ via the fetch model, contradicting the README; the
  README is taken.)
- PRIMARY https://raw.githubusercontent.com/tauri-apps/plugins-workspace/v2/plugins/barcode-scanner/guest-js/index.ts :
  `export interface Scanned { content: string format: Format bounds: unknown }`,
  `export async function scan(options?: ScanOptions): Promise<Scanned>`, command `'plugin:barcode-scanner|scan'`,
  `QRCode = 'QR_CODE'`. (v2 branch, not the 2.4.6 tag.)
- PRIMARY Context7 `/tauri-apps/tauri-docs`, query "Info.ios.plist … merged …": tauri-cli `ios/build.rs` pushes
  `Info.plist`, `Info.ios.plist` and `bundle.iOS.infoPlist` into `merge_plist`; config doc "Tauri also looks for a
  `Info.plist` and `Info.ios.plist` file in the same directory as the Tauri configuration file."
- PRIMARY crates.io API `https://crates.io/api/v1/crates/tauri-plugin-barcode-scanner/versions?per_page=6`:
  `2.4.6 2026-08-31T11:18:19Z false Apache-2.0 OR MIT 1.77.2`; `3.0.0-alpha.0 2026-09-13`. `/2.4.6/dependencies`:
  `tauri ^2.10`, `thiserror ^2`, `log ^0.4.21`, `serde ^1`, `serde_json ^1`.
- PRIMARY npm `https://registry.npmjs.org/@tauri-apps%2fplugin-barcode-scanner`:
  `{"latest":"2.4.6","next":"3.0.0-alpha.0"}`, `2.4.6: 2026-08-31T11:18:28.558Z`, `MIT OR Apache-2.0`,
  deps `{"@tauri-apps/api":"^2.11.0"}`, not deprecated.
- PRIMARY crates.io API `/crates/qrcode`: `0.14.1 2024-07-05 false MIT OR Apache-2.0`, features as finding 4.
  `/crates/fast_qr`: `0.14.0 2026-09-01 false MIT`. `/crates/rqrr`: `0.11.0 2026-09-02 false (MIT OR Apache-2.0) AND ISC`,
  `{"default":["img"],"img":["image"]}`.
- PRIMARY npm `/qrcode`: `1.5.4 2024-08-05 MIT deps pngjs,yargs,dijkstrajs`; `/uqr`: `0.1.3 2026-04-03 MIT deps null`.
- PRIMARY https://docs.rs/qrcode/0.14.1/qrcode/render/svg/index.html : `let svg_xml = code.render::<svg::Color>().build();`
- SECONDARY Context7 `/kennytm/qrcode-rust` (describes repo main; contradicted by the 0.14.1 registry feature map).
- PRIMARY https://docs.rs/fast_qr/0.14.0/fast_qr/ : `SvgBuilder::default().shape(Shape::RoundedSquare).to_file(&qrcode, "out.svg")`.
- PRIMARY https://docs.rs/rqrr/0.11.0/rqrr/struct.PreparedImage.html : `prepare_from_bitmap<F>(w, h, fill: F) where F: FnMut(usize, usize) -> bool`, no `img` feature needed.
- PRIMARY OSV `https://api.osv.dev/v1/querybatch`: empty results for all packages above; positive control
  `snow 0.9.4` → `RUSTSEC-2024-0011`, `GHSA-7g9j-g5jg-3vv3`.
- SECONDARY Apple Developer Forums search (simulator camera) — inconclusive; not relied on.

UNVERIFIED: simulator camera availability; the `qrcode` 0.14.1 API for setting the EC level explicitly (check
docs.rs before Q1); whether `tauri-plugin-barcode-scanner` compiles for the macOS host; QR version/size for a
~170-190-character link (Q1's test can print `code.version()`).
