# Phone Face ID lock — research + plan (2026-09-19)

Research only. No code edits, no git writes. Access date for every external source: 2026-09-19.
Evidence calls: graphify 2 · Context7 5 (3 resolve + 2 query) · executed probes on the local Xcode 27.0 /
iOS 26.4 runtime.

## 0. Verdict

**Recommend: the Keychain ACL IS the lock, and the lock screen's Unlock button is a native keychain read.**
One OS prompt, one mechanism, no new dependency. Lock state lives in Rust, where `link_open`/`link_send`
refuse while locked, so a webview path that skips the UI gate still cannot reach the desktop.
`tauri-plugin-biometric` 2.3.3 is VERIFIED usable (iOS, >72h, not yanked, no advisories), but it only
returns a boolean to JS: a UI gate the OS does not enforce. Recommend NOT adding it (§3 fork F1).

## 1. Current state (repo bytes)

| Fact | Evidence |
|---|---|
| Device key = X25519 private key, Keychain `io.hylla.mobile.link` / `device-static` | `mobile/src-tauri/src/link_identity.rs:7-8` |
| Written with `AccessibleWhenUnlockedThisDeviceOnly`, flags `0` (no biometry) | `link_identity.rs:132-135` `SecAccessControl::create_with_protection(Some(ProtectionMode::AccessibleWhenUnlockedThisDeviceOnly), 0)` |
| Key read on EVERY `link_pair` and `link_open` | `mobile/src-tauri/src/link_commands.rs:186`, `:216` `link_identity::load_or_create(store)` |
| `load_or_create` holds a `std::sync::Mutex` across the keychain read | `link_identity.rs:165-175` |
| Desktop pin (addr + desktop public key, no secret) under account `desktop` | `link_commands.rs:22` `PIN_ACCOUNT: &str = "desktop"`; read by `link_status` at every launch `:278-282` |
| Seam for host tests exists | `link_identity.rs:71` `pub trait SecretStore`; `MemoryStore` `:193` |
| Registered plugins: store only | `mobile/src-tauri/src/lib.rs:15` |
| Capabilities: `["core:default", "store:default"]` | `mobile/src-tauri/capabilities/mobile.json:6` |
| Info.plist has no `NSFaceIDUsageDescription` | `mobile/src-tauri/Info.ios.plist:1-15` |
| Pinned: tauri 2.11.5, security-framework 3.7.0 | `mobile/src-tauri/Cargo.lock:3080-3081`, `:3593-3594` |
| Routing: `LOCAL_PLUGINS` = store, window, webview, app, os, clipboard-manager | `app/src/mobile/ipc/routes.ts:21-28` |
| Link drop on desktop = detach a VIEW, not kill the PTY | `app/src-tauri/src/modules/remote/rpc/pty.rs:60` "A view ended; the lease goes only with this connection's last view." |

**FINDING (outside Face ID, same routing seam):** `tauri-plugin-barcode-scanner = "2.4.6"` is a dependency
(`mobile/src-tauri/Cargo.toml:33`) but is NOT in `LOCAL_PLUGINS` (`routes.ts:21-28`) and is not registered in
`lib.rs`. Once registered, `plugin:barcode-scanner|*` invokes route to the DESKTOP. Same for
`tauri-plugin-clipboard-manager` (`Cargo.toml:26`): in `LOCAL_PLUGINS`, never `.plugin(...)`-registered in
`lib.rs`. Owner of the scanner lane must add `"barcode-scanner"` plus a routes test row.

## 2. Claims

### C1 `tauri-plugin-biometric` supports iOS — VERIFIED
PRIMARY. README at tag `biometric-v2.3.3`,
https://raw.githubusercontent.com/tauri-apps/plugins-workspace/biometric-v2.3.3/plugins/biometric/README.md :
"Prompt the user for biometric authentication on Android and iOS." · table row "| iOS      | ✓         |".
Context7 `/tauri-apps/plugins-workspace`, query "biometric plugin authenticate options …": README snippet
`.plugin(tauri_plugin_biometric::init())`, JS `await authenticate('Open your wallet')`.

### C2 Version / date / yank / licence — VERIFIED
PRIMARY. crates.io API https://crates.io/api/v1/crates/tauri-plugin-biometric :
`"max_stable_version": "2.3.3"`, `"newest_version": "3.0.0-alpha.0"`; 2.3.3 `"created_at": "2026-08-31T11:18:31.280261Z"`,
`"yanked": false`, `"license": "Apache-2.0 OR MIT"`; 3.0.0-alpha.0 created `2026-09-13T18:59:18Z` (alpha → rejected).
2.3.3 deps (https://crates.io/api/v1/crates/tauri-plugin-biometric/2.3.3/dependencies): `tauri normal ^2.10` —
compatible with pinned 2.11.5.
PRIMARY. npm https://registry.npmjs.org/@tauri-apps/plugin-biometric : `dist-tags {'latest': '2.3.3', 'next': '3.0.0-alpha.0'}`;
`2.3.3 2026-08-31T11:18:40.460Z license= MIT OR Apache-2.0 deprecated= None`.
2.3.3 is 19 days old on 2026-09-19: satisfies the >72h rule; it is latest stable.

### C3 Advisories — VERIFIED zero, with positive control
PRIMARY. OSV API `POST https://api.osv.dev/v1/query`, executed:
```
crates.io tauri-plugin-biometric 2.3.3 0 []
crates.io tauri-plugin-biometric ANY 0 []
npm @tauri-apps/plugin-biometric 2.3.3 0 []
npm @tauri-apps/plugin-biometric ANY 0 []
crates.io security-framework 3.7.0 0 []
crates.io security-framework ANY 2 ['GHSA-jqqr-c2r2-9cvr', 'RUSTSEC-2017-0003']
crates.io time 0.1.43 2 ['GHSA-wcg3-cvx6-7396', 'RUSTSEC-2020-0071']      <- positive control
npm lodash 4.17.15 6 ['GHSA-29mw-wpgm-hmr9', ...]                            <- positive control
```
PRIMARY. RUSTSEC advisory-db dir, GitHub contents API: `tauri-plugin-biometric 404` · `time 200` (control) ·
`security-framework 200` (holds only the pre-3.x advisory; OSV shows 0 for 3.7.0).

### C4 Plugin is a UI gate only; OS does not bind it to any secret — VERIFIED
PRIMARY. `plugins/biometric/ios/Sources/BiometricPlugin.swift` at `biometric-v2.3.3`: `context.evaluatePolicy(
allowDeviceCredential ? .deviceOwnerAuthentication : .deviceOwnerAuthenticationWithBiometrics, …) { success, error in
if success { invoke.resolve() } …`. Result = a resolved JS promise; no keychain item is involved.
Also: availability is computed once in `load(webview:)` (`self.status = BiometricStatus(…)`), so enrolment
changed while the app runs is not reflected until relaunch. Face ID without the plist key is refused:
`reason = "NSFaceIDUsageDescription is not in the app Info.plist"`.

### C5 Plugin permissions — VERIFIED
PRIMARY via Context7 `/tauri-apps/plugins-workspace` (`permissions/autogenerated/reference.md`): default set
"includes the following: - `allow-authenticate` - `allow-status`"; identifiers `biometric:allow-authenticate`,
`biometric:allow-status`. If adopted: add `"biometric:default"` to `capabilities/mobile.json`.

### C6 `NSFaceIDUsageDescription` required for ANY Face ID use, including Keychain ACL — VERIFIED
PRIMARY. https://developer.apple.com/documentation/bundleresources/information-property-list/nsfaceidusagedescription :
"This key is required if your app uses APIs that access Face ID."
PRIMARY. https://developer.apple.com/documentation/localauthentication/accessing-keychain-items-with-face-id-or-touch-id :
"In any project that uses biometrics, include the [NSFaceIDUsageDescription] key in your app's `Info.plist` file.
Without this key, the system won't allow your app to use Face ID."

### C7 Keychain ACL makes the OS enforce the gate — VERIFIED
Same Apple article: "you can tell keychain services that every time it tries to read the item, it should first seek
the user's permission" · "The Secure Enclave passes back a pass/fail result that gates keychain item access." ·
the sample "uses the `userPresence` flag. This tells keychain services to request biometric authentication, or to
fall back on the device passcode, whenever the item is later read from the keychain." · on
`kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly`: "prevents items from being stored if the device has no passcode.
Further, any item already stored in the keychain with this level of accessibility becomes unavailable if the user
removes the passcode."

### C8 `.userPresence` vs `.biometryCurrentSet` — VERIFIED
PRIMARY. https://developer.apple.com/documentation/security/secaccesscontrolcreateflags/userpresence :
"Constraint to access an item with either biometry or passcode." · "Biometry doesn't have to be available or enrolled.
The item is still accessible by Touch ID even if fingers are added or removed, or by Face ID if the user is
re-enrolled." · "This option is equivalent to specifying biometryAny, or, and devicePasscode."
PRIMARY. …/secaccesscontrolcreateflags/biometrycurrentset : "The item is invalidated if fingers are added or removed
for Touch ID, or if the user re-enrolls for Face ID."
Consequence for Hylla (inference from the quote): `biometryCurrentSet` destroys the device key on Face ID re-enrol →
every desktop that enrolled the old public key is orphaned → forced re-pair. `userPresence` keeps it.

### C9 Passcode fallback + lockout (LAPolicy) — VERIFIED
PRIMARY. https://developer.apple.com/documentation/localauthentication/lapolicy/deviceownerauthentication :
"If biometry is available, enrolled, and not disabled, the system uses that first. … When these options aren't
available, the system prompts the user for the device passcode" · "In iOS, policy evaluation fails with the error
passcodeNotSet if the device passcode isn't enabled. The system disables passcode authentication after too many
unsuccessful attempts, with progressively increasing delays between attempts." · "When the user taps the cancel
button, the evaluation fails with the userCancel error."

### C10 security-framework 3.7.0 can express the ACL — VERIFIED (bytes of the pinned crate)
`security-framework-3.7.0/src/access_control.rs:56` `pub fn create_with_protection(protection: Option<ProtectionMode>, flags: CFOptionFlags)`;
`ProtectionMode::AccessibleWhenPasscodeSetThisDeviceOnly` exists (`:34`).
`src/passwords_options.rs:35-50` `AccessControlOptions`: `USER_PRESENCE`, `BIOMETRY_ANY`, `BIOMETRY_CURRENT_SET`,
`DEVICE_PASSCODE`, `OR`, `AND`. `security-framework-sys-2.17.0/src/access_control.rs:11` `kSecAccessControlUserPresence = 1 << 0`, `:13` `kSecAccessControlBiometryCurrentSet = 1 << 3`.
Context7 `/kornelski/rust-security-framework`, query "SecAccessControl create_with_protection biometry flags …":
Secure Enclave example `SecAccessControl::create_with_flags(kSecAttrAccessibleWhenUnlockedThisDeviceOnly, SecAccessControlCreateFlags::BIOMETRY_ANY)`.

### C11 Existing items are NOT upgraded by a re-write — VERIFIED (bytes)
`security-framework-3.7.0/src/passwords.rs:160-177` `set_password_internal`: on `errSecDuplicateItem` it splits the
query at the password: `let (query, pass) = options.query.split_at(query_without_password)` → `SecItemUpdate(params, update)`.
`kSecAttrAccessControl` is pushed before the password, so it lands in the MATCH half; the update carries data only.
Migration must therefore be read → delete → add, never a plain `write`.

### C12 Custom prompt text / LAContext reuse not reachable through `PasswordOptions` — VERIFIED (bytes) · PARTIAL
`passwords_options.rs:202` `pub(crate) unsafe fn push_query` (not public). `kSecUseOperationPrompt` is deprecated:
iOS SDK `SecItem.h:1047-1048` `API_DEPRECATED("Use kSecUseAuthenticationContext and set LAContext.localizedReason property", macos(10.10, 11.0), ios(8.0, 14.0))`.
`ItemSearchOptions::local_authentication_context` exists (`item.rs:360`) but needs an `LAContext` object from Rust —
a new objc binding dep. Plan accepts the system-default keychain prompt. What text iOS shows then:
**UNVERIFIED — owed to the U10 simulator probe.**

### C13 OSStatus values for failure mapping — VERIFIED
iOS SDK `Security.framework/Headers/SecBase.h:335` `errSecUserCanceled = -128`, `:346` `errSecAuthFailed = -25293`,
`:361` `errSecInteractionNotAllowed = -25308`. `security-framework-sys-2.17.0/src/base.rs:61` `errSecItemNotFound: OSStatus = -25300`.

### C14 Tauri lifecycle hooks on iOS — VERIFIED (bytes of pinned tauri 2.11.5)
`tauri-2.11.5/src/app.rs:152-169`: `Suspended` — "**iOS**: This is triggered by `applicationWillResignActive`";
`Resumed` — "**iOS**: This is triggered by `applicationWillEnterForeground`". Inference (probe-owed): the Face ID
sheet itself resigns active, so `Suspended` fires during a prompt, but `Resumed` (willEnterForeground) does not —
therefore LOCK ON `Resumed`, STAMP on `Suspended`, never lock on `Suspended`, or the unlock prompt re-locks itself.

### C15 Simulator Face ID enrol / match / non-match — VERIFIED (executed)
`xcrun simctl help | rg -i "biometr|face|enroll|touch"` → no match (exit 1): Xcode 27.0 ships NO simctl biometric
subcommand. The notification names exist in the sim runtime's BiometricKit (`strings` on
`iOS 26.4.simruntime/…/PrivateFrameworks/BiometricKit.framework/BiometricKit`):
`com.apple.BiometricKit.enrollmentChanged`, `com.apple.BiometricKit_Sim.pearl.match`,
`com.apple.BiometricKit_Sim.pearl.nomatch` (pearl = Face ID; `fingerTouch.*` = Touch ID).
`notifyutil` is in the runtime (`RuntimeRoot/usr/bin/notifyutil`); `man notifyutil`: "-p key Post a notification for key." ·
"-g key Get state value for key." · "-s key val Set state value for key."
Read-only probe on the booted iPhone 17 Pro (iOS 26.4): `xcrun simctl spawn booted notifyutil -g com.apple.BiometricKit.enrollmentChanged`
→ `com.apple.BiometricKit.enrollmentChanged 0` (not enrolled). Did NOT mutate the shared sim. Commands:
```
xcrun simctl spawn <udid> notifyutil -s com.apple.BiometricKit.enrollmentChanged 1
xcrun simctl spawn <udid> notifyutil -p com.apple.BiometricKit.enrollmentChanged    # enrol
xcrun simctl spawn <udid> notifyutil -p com.apple.BiometricKit_Sim.pearl.match      # matching face
xcrun simctl spawn <udid> notifyutil -p com.apple.BiometricKit_Sim.pearl.nomatch    # non-matching face
```
That these posts actually drive a pending prompt: **UNVERIFIED — owed to U10 (first run must watch it happen).**

## 3. Forks for the orchestrator

- **F1 plugin or not.** (a) RECOMMENDED: no plugin; `phone_unlock` native command reads the ACL'd key (the read IS
  the Face ID prompt). (b) add `tauri-plugin-biometric` 2.3.3 for `status()` (biometry type label) and a lock that
  also covers the UNPAIRED screen. (b) adds a dep whose success the OS does not enforce (C4); the unpaired screen
  holds nothing that controls the desktop. Rec (a).
- **F2 ACL policy default.** `user-presence` (RECOMMENDED: passcode fallback per C7/C9, survives re-enrol) vs
  `biometry-current-set` (re-enrol orphans every paired desktop, C8). Declared setting either way.
- **F3 missing/invalid lock declaration.** Rec: FAIL CLOSED — treat as locked-immediately, show the typed error
  naming the key; never silently unlocked. The shipped default definition seeds `0` seconds.
- **F4 link on lock.** Rec: CLOSE (drop sender + cached key). Desktop PTYs detach, not die (pty.rs:60); RESUME on
  unlock. Keeping it open streams desktop output into a hidden webview for no user benefit.
- **F5 device with no passcode.** Rec: `AccessibleWhenPasscodeSetThisDeviceOnly` (C7) → write fails loud →
  pairing refused with "set a device passcode"; only an explicit user declaration `lock.enabled=false` writes the
  key without ACL, and the UI then labels the phone UNLOCKED. Changing that declaration requires a fresh unlock.

**Orchestrator rulings (DL-337 item 10):** F1 (a) no plugin · F2 `user-presence` default, declared · F3 fail
closed, shipped default seeds `0` s · F4 close the link on lock, RESUME on unlock · F5 require a device passcode;
`lock.enabled=false` only by explicit declaration, labelled UNLOCKED. Scheduling: after the QR phone units (Q3/Q4
touch `routes.ts` and `mobile/src-tauri/src/lib.rs`).

## 4. Behaviour

- **Cold start:** native state `Locked`. `link_status` still answers (pin holds no secret, no ACL on it — keep it
  so). UI shows LockScreen when paired; no `link_open` until `phone_unlock` succeeds.
- **Background:** `RunEvent::Suspended` → stamp `suspended_at` (monotonic) and emit `phone://privacy` so the webview
  paints an opaque cover before iOS snapshots the app switcher. `RunEvent::Resumed` → if
  `now - suspended_at >= lock.after_background_secs` → lock (drop cached key, close link per F4).
- **Unlocked:** keypair cached in native memory; `link_open` uses the cache, not the keychain, so reconnects do not
  re-prompt. Cache dropped on every lock.
- **Locked:** `link_open`/`link_send` → typed `LinkCommandError::Locked`; the webview cannot bypass it.
- **Unlock outcomes** (from C13): `-128` userCancel → stay locked, "Unlock" button stays; `-25293` failed → stay
  locked, show error; `-25308` not interactive (read attempted while not active) → stay locked, retry on next
  foreground; `-25300` item missing while a pin exists → loud error "device key gone — forget and pair again"
  (never regenerate: `link_identity.rs:13-14` already rules that). Biometry lockout → OS falls to passcode under
  `user-presence` (C9); under `biometry-current-set` it stays locked until the device is unlocked by passcode.
- **Blocking:** the keychain read now waits on a human. Run it in `spawn_blocking`, never on an async worker, and
  never while holding `link_identity::LOCK` beyond the read. Main-thread safety of `SecItemCopyMatching` with UI:
  **UNVERIFIED — U10 must observe it.**

## 5. Units (one named test each)

Settings keys (phone store `hylla-mobile.json`, owned natively; seeded by a shipped default definition, never
compiled): `lock.enabled` (bool), `lock.after_background_secs` (u32), `lock.keychain_policy`
(`user-presence`|`biometry-current-set`), `lock.on_lock_link` (`close`|`keep`).

| Unit | Files | Named test | Oracle |
|---|---|---|---|
| U1 declared lock settings: parse, validate, fail closed | new `mobile/src-tauri/src/phone_lock.rs`, `lib.rs` | `a_missing_or_invalid_lock_declaration_locks_and_names_the_key` | unit, host |
| U2 ACL on device-key write from declared policy | `link_identity.rs` (`SecretStore::write` gains an access policy; `MemoryStore` records it) | `a_device_key_write_carries_the_declared_access_policy` | recording store |
| U3 migrate unprotected key: read → delete → add, same bytes (C11) | `link_identity.rs` | `an_unprotected_device_key_is_rewritten_under_the_policy_with_identical_bytes` | recording store |
| U4 native lock gate on link commands | `link_commands.rs`, `phone_lock.rs` | `link_send_while_locked_is_refused_and_never_reaches_the_desktop` | test responder sees zero frames |
| U5 lifecycle: stamp on Suspended, lock on Resumed ≥ interval, clock seam | `phone_lock.rs`, `lib.rs` (`.run(|app, ev| …)`) | `resume_at_the_declared_interval_locks_and_one_second_before_does_not` | unit, injected clock |
| U6 `phone_unlock` / `phone_lock_state` commands, OSStatus → typed error | `phone_lock.rs`, `lib.rs` handler list | `unlock_maps_cancel_failure_and_not_interactive_to_typed_errors` | fault-injecting store |
| U7 lock screen + privacy cover | `app/src/mobile/LockScreen.tsx`, `MobileApp.tsx` | `the_lock_screen_hides_the_terminal_and_unlock_invokes_phone_unlock` | vitest jsdom |
| U8 routing stays local | `app/src/mobile/ipc/routes.ts` (`LOCAL_COMMANDS += phone_unlock, phone_lock_state`; `plugin:biometric` only if F1(b)) | extend `keeps exactly the plan's phone-local commands on the phone` (`routes.test.ts:74`) with positives + negative `phone_unlockx`, `plugin:biometricx|status` | vitest |
| U9 `NSFaceIDUsageDescription` present, non-empty | `mobile/src-tauri/Info.ios.plist` | `the_ios_plist_declares_a_face_id_usage_description` | file read test |
| U10 simulator probe (RISKY, executed) | `mobile/scripts/` probe | `faceid_nomatch_keeps_the_link_closed_and_match_opens_it` | sim: enrol, launch, `pearl.nomatch` → no RESUME at desktop responder; `pearl.match` → RESUME; also records prompt text (C12) and main-thread behaviour |

Serializers: U2/U3 same file (`link_identity.rs`); U4/U5/U6 share `phone_lock.rs`; U8 separate; U10 needs the one
shared simulator — one sim agent at a time. U10 must use its OWN simulator device (clone), not the booted shared one.

## 6. Dependencies

Recommended path: **NONE new.** security-framework 3.7.0 (pinned, OSV 0 for 3.7.0, C3) covers the ACL (C10).
F1(b) only: `tauri-plugin-biometric = "2.3.3"` under `[target.'cfg(target_os = "ios")'.dependencies]`,
`@tauri-apps/plugin-biometric` `2.3.3` in `mobile/package.json`, `biometric:default` capability, `"biometric"` in
`LOCAL_PLUGINS`. Verification in C1-C5. Orchestrator adds; agents never `cargo add`.

## 7. Self-audit

| Claim | Backing call |
|---|---|
| repo facts §1 | Read link_identity.rs, routes.ts, Cargo.toml, Info.ios.plist, lib.rs, mobile.json, link_commands.rs 130-289, routes.test.ts, MobileApp.tsx; rg Cargo.lock; rg barcode/clipboard; Read pty.rs 40-79 |
| C1 | curl README@tag + rg; Context7 query-docs plugins-workspace |
| C2 | curl crates.io crate + deps; curl npm + parse script |
| C3 | OSV script (with 2 positive controls); GitHub advisory-db contents API (with control) |
| C4 | curl + Read BiometricPlugin.swift@tag |
| C5 | Context7 query-docs plugins-workspace |
| C6-C9 | Apple doc JSON fetch script (5 pages) |
| C10 | Read access_control.rs, passwords_options.rs; rg sys access_control.rs; Context7 query-docs rust-security-framework |
| C11 | rg set_password_internal body |
| C12 | Read passwords_options.rs; rg SecItem.h; Read item.rs 340-374 |
| C13 | rg SecBase.h; rg sys base.rs |
| C14 | rg + Read tauri-2.11.5 app.rs 140-174 |
| C15 | simctl help rg; strings BiometricKit; ls notifyutil; simctl list booted; notifyutil -g; man notifyutil |
| inferences (C8 re-pair consequence, C14 prompt-does-not-fire-Resumed, deletion of ACL'd item needs no auth) | NONE — labelled inference/UNVERIFIED; U10 owes them |

UNVERIFIED, stated: default keychain prompt text; `notifyutil` posts driving a live prompt; `SecItemCopyMatching`
main-thread behaviour; whether `SecItemDelete` of an ACL'd item prompts (matters for `link_forget`) — all U10.
No shell-I/O-preference directive was received in this session.
