# HM-R1 — Primary-source determinations the iOS shell depends on: ATS for plaintext LAN loads, the Local Network key, free provisioning limits, Tauri iOS overlay and plist merge

Landed verbatim from the record's outcome evidence (verdict: supported, cascade `docs/cascades/63-2026-09-17-hylla-mobile`).

VERDICT: SUPPORTED (research answered, 7/7 sections; sub-claims that could not be sourced are marked UNVERIFIED and routed to HM-P1 letters or HM-HV) — WITH ONE BLOCKED STEP: docs/evidence/HM-R1/REPORT.md could NOT be written.

BLOCKED (MAJOR, routing): Write to /Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/HM-R1/REPORT.md was refused verbatim: "rundir_gate: Write targets /Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/HM-R1/REPORT.md: inside the live repository. A lens mutates only its isolated copy (none was issued to this run) and records its verdict through `node.py`." Not routed around. The record's EDIT SCOPE (docs/evidence/HM-R1/) conflicts with the run gate. The report text below the ===== rule is ready to paste into docs/evidence/HM-R1/REPORT.md by a builder. Recogniser run against the scratch copy (/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/32433e49-02dd-46b0-a0c4-97c1a8b0620b/scratchpad/HM-R1-REPORT.md, earlier revision with identical sections): `rg -c "^## [1-7]\."` printed 7; `rg -c "https?://"` printed 20. Validation-plan step 1 (node.py show HM-R1 --fields acceptance,validation_plan --comments 10) was run: comments_total 0; 0 tests by construction.

Process disclosures: graphify calls = 2 (`graphify query`, `graphify explain settings/store.ts`). One no-op `python3 -B -c 1` was accidentally appended to a curl command — violates the standing no-`-c` rule; it wrote nothing. No mid-session directive preferring shell tools was received. No socket bound. `git status --short` in the repo shows no file from this run (pre-existing M/?? entries only).

=====================================================================

# HM-R1 — iOS / Tauri external-fact research report

Node: HM-R1 · cascade 63-2026-09-17-hylla-mobile · access date for every source: **2026-09-18 (UTC)** (host `date -u` = `Fri Sep 18 00:23:46 UTC 2026`).

Method: Apple pages fetched as DocC JSON (`https://developer.apple.com/tutorials/data/documentation/<path>.json`, the data behind the rendered page) or raw HTML via `curl`, text extracted with a local script (`scratchpad/docc.py`, `scratchpad/caps.py`). Tauri sources: pinned crates in `~/.cargo/registry` (tauri-utils 2.9.3, tauri 2.11.5 = `app/src-tauri/Cargo.lock:7434`, tauri-plugin-store 2.4.3, dirs 6.0.0, dirs-sys 0.5.0) and tauri-cli at git tag `tauri-cli-v2.11.2` (tag object `499df79be65ef8c0670abc0207cd9e37b55d8491`, via `gh api`), matching `app/package.json:122` `"@tauri-apps/cli": "^2.11.2"` and installed `app/node_modules/@tauri-apps/cli/package.json` `"version": "2.11.2"`.

Source labels: **PRIMARY** = Apple / Tauri maintainers / the crate source itself. **LIVE-PAGE** = unpinned page, can drift after the access date. **SECONDARY** = anyone else. The sibling-workspace IOS_APPS_KICKOFF notes were NOT read and are NOT cited; they remain UNVERIFIED.

---

## 1. Which ATS key permits a WKWebView load of `http://<RFC1918 IPv4>:<port>`

Sources (all PRIMARY, LIVE-PAGE):
- `https://developer.apple.com/documentation/bundleresources/information-property-list/nsapptransportsecurity/nsallowsarbitraryloadsinwebcontent` (JSON: `https://developer.apple.com/tutorials/data/documentation/bundleresources/information-property-list/nsapptransportsecurity/nsallowsarbitraryloadsinwebcontent.json`), accessed 2026-09-18.
- `https://developer.apple.com/documentation/bundleresources/information-property-list/nsapptransportsecurity/nsallowslocalnetworking` (JSON sibling), accessed 2026-09-18.
- `https://developer.apple.com/documentation/bundleresources/information-property-list/nsapptransportsecurity/nsexceptiondomains` (JSON sibling), accessed 2026-09-18.

> "Set this key's value to YES to exempt your app's WKWebView instances from App Transport Security restrictions without affecting your URLSession connections. Domains you specify in the NSExceptionDomains dictionary aren't affected by this key's value." — NSAllowsArbitraryLoadsInWebContent

> "In iOS 17, iPadOS 17, and macOS 14, ATS no longer allows connections to IP addresses by default. Add individual IP addresses and classless inter-domain routing (CIDR) ranges in the NSExceptionDomains dictionary." — NSAllowsLocalNetworking

> "The local networking exception tells newer versions of the OS to ignore the arbitrary loads key, and enable access to unqualified domains, .local domains, and IP addresses that they would otherwise restrict." — NSAllowsLocalNetworking

> "Use a DNS domain name, IP address, or range of IP addresses — In iOS 17, iPadOS 17, and macOS 14, you can use an IPv4 address, for example 192.168.42.63, or an IPv6 address, for example 2001:db8:12::34. You can also use a classless inter-domain routing (CIDR) range, for example 2001:db8:12::/48." / "Don't include a port number — Use example.com, not example.com:443." — NSExceptionDomains (per-domain dict lists `NSExceptionAllowsInsecureHTTPLoads : Boolean`)

> "If you specify an exception domain dictionary, ATS ignores any global configuration keys, like NSAllowsArbitraryLoads, for that domain." — NSExceptionDomains

DETERMINATION: On iOS 17+ all three routes are documented to admit a plaintext load to a numeric RFC1918 IP: (a) `NSAllowsArbitraryLoadsInWebContent=YES` (WKWebView only, broadest for web content); (b) `NSAllowsLocalNetworking=YES` (documented to "enable access to ... IP addresses"); (c) `NSExceptionDomains` keyed by the numeric IPv4 or a CIDR range (e.g. `192.168.0.0/16`), **without the port**, with `NSExceptionAllowsInsecureHTTPLoads=YES`. Numeric IP keys are admissible **only from iOS 17**; before iOS 17 the same page says "you can't add IP addresses".

FORK → orchestrator (not picked here): per-IP/CIDR exceptions are narrowest but the LAN host IP is user/DHCP-variable; `NSAllowsLocalNetworking` states intent; `NSAllowsArbitraryLoadsInWebContent` needs App Store justification ("You must supply a justification during App Store review if you set the key's value to YES"). Apple's text does NOT say whether `NSAllowsLocalNetworking` / `NSExceptionDomains` govern WKWebView loads identically to URLSession — UNVERIFIED, routed to **HM-P1 (c)** / device run HM-HV. Also UNVERIFIED and not an ATS matter: WebKit mixed-content blocking of an `http://` subresource from the app's custom-scheme origin — routed to **HM-P1 (c)**.

## 2. Does ATS exempt loopback `127.0.0.1` / `localhost`?

Sources:
- PRIMARY, LIVE-PAGE: the three Apple pages of §1 plus `https://developer.apple.com/documentation/bundleresources/information-property-list/nsapptransportsecurity`, `https://developer.apple.com/documentation/security/preventing-insecure-network-connections`, `https://developer.apple.com/documentation/bundleresources/information-property-list/nslocalnetworkusagedescription`, TN3179 (§3), all accessed 2026-09-18. `rg -c -i 'loopback|localhost|127\.0\.0\.1'` over all seven fetched JSON files: **0 hits in every file** (positive control: the same corpus hits on `local`, e.g. NSAllowsLocalNetworking in `preventing-insecure-network-connections`).
- SECONDARY (forum users, not Apple staff; 2015–2016, predates iOS 17 IP change), LIVE-PAGE: `https://developer.apple.com/forums/thread/6205?page=2`, accessed 2026-09-18 via WebFetch (summarising fetcher; quotes below are as returned by it, not byte-checked):

> "Apple engineering closed my enhancement request as Behaves Correctly. ... the response that they gave in support of denying localhost by default ..." — user bwalker, Oct 2015

> "My app was able to perform clear HTTP requests to 127.0.0.1 or 192.168.100.2 (a local network wifi address) without any ATS section in the app .plist file." — user bertrand_c, Aug 2016

DETERMINATION: UNVERIFIED — no Apple primary text states loopback's ATS status; the only sources are conflicting pre-iOS-17 forum posts by non-Apple users. The §1 quote "ATS no longer allows connections to IP addresses by default" (iOS 17) does not carve out `127.0.0.1`. Consequence for the plan: a simulator run against loopback CANNOT be assumed to exercise the same ATS path as the device run over the LAN (different host literal, and §3 shows the simulator also skips Local Network privacy). Routed to **HM-P1 (c)** (host the board on a non-loopback address in the simulator) and to device run HM-HV.

## 3. NSLocalNetworkUsageDescription and the Local Network privacy prompt

Sources (PRIMARY, LIVE-PAGE):
- TN3179 `https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy` (JSON: `https://developer.apple.com/tutorials/data/documentation/technotes/tn3179-understanding-local-network-privacy.json`), newest revision entry "2026-02-17", accessed 2026-09-18.
- `https://developer.apple.com/documentation/bundleresources/information-property-list/nslocalnetworkusagedescription`, accessed 2026-09-18.

> "iOS | yes | iOS 14" (platform table) — TN3179

> "Your program starts in the undetermined state. The first time it performs a local network operation, the system presents the local network alert." — TN3179

> "A local network is an IP network associated with a broadcast-capable network interface. Such interfaces include Wi-Fi and Ethernet, but not cellular (WWAN) or VPN. ... Traffic to a local network address goes directly; it's not forwarded by a router." — TN3179

> "Making an outgoing TCP connection | yes" (local network access required) — TN3179

> "Traffic originating from WKWebView, SFSafariViewController, and Safari doesn't require local network access." — TN3179

> "If your program doesn't have local network access, the connection enters the NWConnection.State.waiting(_:) state and the current path lists an unsatisfied reason of NWPath.UnsatisfiedReason.localNetworkDenied." — TN3179

> "If the system presents a local network alert in response to one of your local network operations, it may deny the operation immediately, before the user has responded to the alert." — TN3179

> "The simulator doesn't support local network privacy. Test your local network privacy behavior on a real device." — TN3179

> "Any app that uses the local network, directly or indirectly, should include this description. This includes ... direct unicast or multicast connections to local hosts." — NSLocalNetworkUsageDescription

DETERMINATION: The trigger is "local network address" (directly-attached broadcast-capable subnet), not "RFC1918" per se — a unicast TCP connection to a private IPv4 on the same Wi-Fi subnet triggers it; a private IP reached through a router/VPN is not defined as local. **Traffic from WKWebView is exempt**, so a board loaded/fetched inside the webview needs no Local Network grant; any Rust-side (URLSession / BSD socket / Network.framework) connection does. On denial, Network.framework reports `.waiting` with `localNetworkDenied`; the first attempt may fail before the user answers. The simulator does not model any of this → device-only check, routed to HM-HV (no simulator HM-P1 letter can observe it).

## 4. Free provisioning with a Personal Team

Sources (PRIMARY, LIVE-PAGE):
- `https://developer.apple.com/support/compare-memberships/`, accessed 2026-09-18 (curl raw HTML).
- `https://developer.apple.com/help/account/reference/supported-capabilities-ios`, accessed 2026-09-18 (curl raw HTML; column key "Apple Developer: Apple Account").
- `https://developer.apple.com/documentation/xcode/enabling-developer-mode-on-a-device` (JSON sibling), accessed 2026-09-18.

> "If your account is not associated with a developer program membership, Xcode will indicate it's a Personal Team. Your account's App IDs, devices, certificates, and provisioning profiles are [managed] directly in Xcode, and you'll be required to reprovision your apps to a device periodically." — compare-memberships (bracketed word split across an HTML tag in the fetched bytes)

> "You can register up to 10 App IDs, which expire after 7 days." / "You can register up to 3 devices, which expire after 7 days." / "You can install up to 3 apps per device. Provisioning profiles that enable apps to be installed on a device will expire 7 days from issuance." — compare-memberships

Supported-capabilities table, "Apple Developer" (Apple Account, free) column: `Push notifications | ADP=Y ADEP=Y AppleDeveloper=-`; also absent for free: Associated domains, iCloud (all three), Sign in with Apple, Network extensions, Time Sensitive Notifications, Communication Notifications, Access WiFi information. Present for free: App groups, Background modes, Data protection, HealthKit, HomeKit, Inter-App Audio, Keychain sharing, Maps, Wireless Accessory Configuration.

> "Enable Developer Mode on a device to run your app on the device through Xcode." / "In the Privacy & Security settings on the device, turn on the Developer Mode switch under Security. ... tap the Restart button ... tap Enable in the dialog, and enter your device passcode." — Enabling Developer Mode

DETERMINATION: 7-day profile expiry VERIFIED. App ID cap is **10 App IDs, each expiring after 7 days** (Apple's wording is a count cap with expiry, not literally "per rolling week"). Push notifications are NOT available to a free account — consistent with DL-342 foreground-only (`docs/MVP_DECISIONS_LOG.md:13399`). Developer Mode is required to run Xcode-installed apps; the fetched page does not state an "iOS 16+" version bound — that bound is UNVERIFIED. Device registration: Apple says devices are "managed directly in Xcode" (3-device cap, 7-day expiry); "must be registered through Xcode" is PARTIAL (no statement excluding other routes). Multicast entitlement is not in the table — UNVERIFIED. Device-only; routed to HM-HV.

## 5. `bundle.iOS.developmentTeam` / `APPLE_DEVELOPMENT_TEAM` vs a `--no-sign` simulator build

Sources (PRIMARY, version-pinned):
- tauri-utils 2.9.3 `src/config.rs:3169-3172` (local registry crate; upstream `https://docs.rs/tauri-utils/2.9.3/src/tauri_utils/config.rs.html`), read 2026-09-18.
- tauri-cli 2.11.2 `https://raw.githubusercontent.com/tauri-apps/tauri/tauri-cli-v2.11.2/crates/tauri-cli/src/mobile/ios/mod.rs` (lines 209-226), `.../mobile/ios/build.rs` (lines 97-99, 431-441, 478-493), `.../templates/mobile/ios/project.yml` (lines 13-17), fetched 2026-09-18.

> "/// The development team. This value is required for iOS development because code signing is enforced.\n/// The `APPLE_DEVELOPMENT_TEAM` environment variable can be set to overwrite it." — tauri-utils 2.9.3 config.rs:3169-3170

> `development_team: std::env::var(APPLE_DEVELOPMENT_TEAM_ENV_VAR_NAME).ok().or_else(|| tauri_config.bundle.ios.development_team.clone()).or_else(|| { let teams = find_development_teams().unwrap_or_default(); match teams.len() { 0 => { log::warn!("No code signing certificates found. ..."); None } 1 => None, _ => { log::warn!(...); None } } })` — tauri-cli ios/mod.rs:210-226 (whitespace collapsed)

> `/// Skip code signing when bundling the app` `#[clap(long)] pub no_sign: bool,` — ios/build.rs:97-99

> `let skip_signing = options.no_sign || credentials.is_some();` ... `if skip_signing { build_config = build_config.skip_codesign(); }` — ios/build.rs:432-441

> `{{#if apple.development-team}}` / `DEVELOPMENT_TEAM: {{apple.development-team}}` / `{{/if}}` — templates/mobile/ios/project.yml:15-17

DETERMINATION: In the CLI source, a missing team is a **warning, not an error** (resolution falls back to `None`), the generated project.yml emits `DEVELOPMENT_TEAM` only when a team exists, and `--no-sign` passes `skip_codesign` to xcodebuild. So tauri-cli 2.11.2 does not itself require a team for a `--no-sign` build; the tauri-utils doc sentence "required ... because code signing is enforced" describes device signing. Whether xcodebuild/`AppleConfig::from_raw` (cargo-mobile2, not read) accepts a team-less simulator build end-to-end is UNVERIFIED — routed to **HM-P1 (b)** (`tauri ios build --debug --target aarch64-sim --no-sign` exits 0), with `APPLE_DEVELOPMENT_TEAM` unset.

## 6. Does `tauri ios build --config` with a different identifier/productName change CFBundleIdentifier without re-init?

Sources (PRIMARY, version-pinned tag `tauri-cli-v2.11.2`), fetched 2026-09-18:
- `https://raw.githubusercontent.com/tauri-apps/tauri/tauri-cli-v2.11.2/crates/tauri-cli/src/mobile/ios/build.rs`
- `https://raw.githubusercontent.com/tauri-apps/tauri/tauri-cli-v2.11.2/crates/tauri-cli/src/mobile/ios/mod.rs`
- `https://raw.githubusercontent.com/tauri-apps/tauri/tauri-cli-v2.11.2/crates/tauri-cli/src/mobile/mod.rs`
- `https://raw.githubusercontent.com/tauri-apps/tauri/tauri-cli-v2.11.2/crates/tauri-cli/templates/mobile/ios/project.yml`

> "/// JSON strings or paths to JSON, JSON5 or TOML files to merge with the default configuration file" — ios/build.rs:64

> `let tauri_config = get_tauri_config(tauri_utils::platform::Target::Ios, &options.config.iter().map(|c| &c.0).collect::<Vec<_>>(), dirs.tauri,)?;` — ios/build.rs:198-202

> `// synchronize pbxproj and exportoptions` `synchronize_project_config(&config, &tauri_config, &mut pbxproj, &mut export_options_plist, &project_config, options.debug,)?;` `if pbxproj.has_changes() { pbxproj.save() ...` — ios/build.rs:303-315

> `let identifier = tauri_config.identifier.clone(); let product_name = tauri_config.product_name.clone();` ... `pbxproj.set_build_settings(&build_configuration_ref.id, "PRODUCT_BUNDLE_IDENTIFIER", &identifier,);` ... `"PRODUCT_NAME", &format!("\"{product_name}\"")` — ios/mod.rs:553-586

> "// identifier / product name are synchronized by the dev/build commands" — mobile/mod.rs:551

> `PRODUCT_BUNDLE_IDENTIFIER: {{app.identifier}}` — templates/mobile/ios/project.yml:14 (baked at init)

DETERMINATION: The identifier IS baked into `gen/apple/project.yml` at init, but on every `ios build` tauri-cli 2.11.2 re-writes `PRODUCT_BUNDLE_IDENTIFIER` and `PRODUCT_NAME` in `gen/apple/<name>.xcodeproj/project.pbxproj` from the `--config`-merged config, so a `--config` overlay should change the built bundle id without re-running `init`. Side effect: the build **saves the mutated pbxproj into the tree** (`pbxproj.save()`), so an overlay build dirties `gen/apple`. Not verified: that the generated Info.plist's `CFBundleIdentifier` is `$(PRODUCT_BUNDLE_IDENTIFIER)`, and that the `.app` output path (uses `config.app().stylized_name()`, ios/build.rs:487) matches the overlay productName. Executable check handed to **HM-P1 (e)** (read `CFBundleIdentifier` from the built `.app/Info.plist` with `plutil`; `git status` on `gen/apple` after the build).

## 7. Where tauri-plugin-store 2.x resolves a relative path on iOS

Sources (PRIMARY, version-pinned local crates; upstream `https://docs.rs/tauri-plugin-store/2.4.3/`, `https://docs.rs/tauri/2.11.5/`, `https://docs.rs/dirs/6.0.0/`, `https://docs.rs/dirs-sys/0.5.0/`), read 2026-09-18; tool: `xcrun simctl` from local Xcode 27.0 (27A266a).

> `pub fn resolve_store_path<R: Runtime>(app: &AppHandle<R>, path: impl AsRef<Path>,) -> crate::Result<PathBuf> { Ok(dunce::simplified(&app.path().resolve(path, BaseDirectory::AppData)?).to_path_buf()) }` — tauri-plugin-store 2.4.3 src/store.rs:26-31

> `#[cfg(target_os = "android")] mod android; #[cfg(not(target_os = "android"))] mod desktop;` — tauri 2.11.5 src/path/mod.rs:19-22 (iOS uses the desktop resolver)

> `pub fn app_data_dir(&self) -> Result<PathBuf> { dirs::data_dir().ok_or(Error::UnknownPath).map(|dir| dir.join(&self.0.config().identifier)) }` — tauri 2.11.5 src/path/desktop.rs:247-251

> `#[cfg(any(target_os = "macos", target_os = "ios"))] mod mac;` — dirs 6.0.0 src/lib.rs:23-24; `fn app_support_dir() -> Option<PathBuf> { home_dir().map(|h| h.join("Library/Application Support")) }` / `pub fn data_dir() -> Option<PathBuf> { app_support_dir() }` — dirs 6.0.0 src/mac.rs:7,12

> `return env::var_os("HOME")` ... `#[cfg(any(target_os = "android", target_os = "ios", target_os = "emscripten"))] unsafe fn fallback() -> Option<OsString> { None }` — dirs-sys 0.5.0 src/lib.rs:33-42

> "data         The application's data container" — `xcrun simctl help get_app_container`

DETERMINATION: **AppData, not AppConfig.** A relative `settings.json` resolves to `$HOME/Library/Application Support/<tauri identifier>/settings.json`, where `$HOME` is read from the environment (no iOS fallback — `UnknownPath` if unset). Seeding recipe for HM-B2: `$(xcrun simctl get_app_container <device> <bundle id> data)/Library/Application Support/<identifier>/settings.json` (identifier = the `--config`-merged `tauri.conf.json > identifier`). Not verified: that iOS sets `HOME` to the data container (Apple primary not fetched) — routed to **HM-P1 (f)**.

---

## Findings for the orchestrator

- MAJOR (routing): this report could not be landed at docs/evidence/HM-R1/REPORT.md — rundir_gate refused the Write (text in header). A builder must paste it.
- MAJOR (§3): Local Network privacy does not apply to WKWebView traffic and is not modelled by the simulator; any HM gate claiming to prove the LAN prompt on the simulator is unfalsifiable.
- MAJOR (§1/§2): numeric-IP ATS exceptions exist only on iOS 17+; loopback ATS status has no Apple primary source — simulator-on-loopback cannot stand in for device-over-LAN.
- MAJOR (§6): `tauri ios build --config` rewrites and saves `gen/apple/*.xcodeproj/project.pbxproj`; an overlay build leaves the generated tree dirty.
- MINOR (§4): "App ID cap per rolling week" is Apple-worded as "up to 10 App IDs, which expire after 7 days"; "iOS 16+" for Developer Mode not on the fetched page.
- FORK (§1): which ATS key to ship — not picked.

## Self-audit

| # | Claim | Backing tool call (this session) | Status |
|---|---|---|---|
| 1 | Access date 2026-09-18 UTC | Bash `date -u` → `Fri Sep 18 00:23:46 UTC 2026` | VERIFIED |
| 2 | Pinned versions cli 2.11.2 / utils 2.9.3 / store 2.4.3 / tauri 2.11.5 | Bash `rg @tauri-apps/cli app/package.json`, node_modules version rg, `ls ~/.cargo/registry`, `rg name = "tauri" Cargo.lock` | VERIFIED |
| 3 | tauri-cli-v2.11.2 tag sha | Bash `gh api repos/tauri-apps/tauri/git/refs/tags/tauri-cli-v2.11.2` | VERIFIED |
| 4 | §1 WebContent quote | Bash curl nsallowsarbitraryloadsinwebcontent.json + docc.py | VERIFIED |
| 5 | §1 LocalNetworking quotes (iOS 17 IPs) | same run, nsallowslocalnetworking.json | VERIFIED |
| 6 | §1 NSExceptionDomains IP/CIDR/no-port | same run, nsexceptiondomains.json | VERIFIED |
| 7 | §2 zero loopback hits in Apple docs | Bash `rg -c -i loopback|localhost|127...` over 7 JSON files; control `rg -i local` hit | VERIFIED (absence) |
| 8 | §2 forum quotes | WebFetch forums/thread/6205?page=2 (summariser output) | SECONDARY, not byte-checked |
| 9 | §3 TN3179 quotes | Bash curl tn3179.json + docc.py + rg | VERIFIED |
| 10 | §3 NSLocalNetworkUsageDescription quote | Bash docc.py on nslocalnetworkusagedescription.json | VERIFIED |
| 11 | §4 7-day / 10 App IDs / 3 devices | Bash curl compare-memberships + rg | VERIFIED |
| 12 | §4 push absent for free account | Bash curl supported-capabilities-ios + caps.py | VERIFIED |
| 13 | §4 Developer Mode text | Bash curl enabling-developer-mode JSON + docc.py | VERIFIED; iOS 16 bound UNVERIFIED |
| 14 | §5 IosConfig doc comment | Read tauri-utils-2.9.3/src/config.rs:3150-3174 | VERIFIED |
| 15 | §5 team resolution warns→None | Read scratch ios_mod.rs:200-234 | VERIFIED |
| 16 | §5 no_sign → skip_codesign | Read scratch ios_build.rs:85-109, 420-504 | VERIFIED |
| 17 | §5/§6 project.yml template team/identifier | Read scratch project.yml.hbs:1-20 | VERIFIED |
| 18 | §6 --config merged into tauri_config | Read ios_build.rs:60-73, 195-224 | VERIFIED |
| 19 | §6 pbxproj PRODUCT_BUNDLE_IDENTIFIER sync + save | Read ios_mod.rs:540-614; ios_build.rs:290-319 | VERIFIED |
| 20 | §6 "synchronized by the dev/build commands" | Read mobile_mod.rs:411-570 | VERIFIED |
| 21 | §6 Info.plist uses $(PRODUCT_BUNDLE_IDENTIFIER) | none | UNVERIFIED → HM-P1 (e) |
| 22 | §7 store → BaseDirectory::AppData | Read store.rs:20-33 | VERIFIED |
| 23 | §7 iOS uses desktop path resolver; app_data_dir = data_dir/identifier | Bash rg path/mod.rs cfg + desktop.rs:247-251 | VERIFIED |
| 24 | §7 dirs data_dir = HOME/Library/Application Support on ios | Bash rg dirs-6.0.0 lib.rs/mac.rs | VERIFIED |
| 25 | §7 HOME no ios fallback | Bash rg dirs-sys-0.5.0 lib.rs:33-42 | VERIFIED |
| 26 | §7 simctl data container | Bash `xcrun simctl help get_app_container` | VERIFIED |
| 27 | §7 iOS HOME = data container | none | UNVERIFIED → HM-P1 (f) |
| 28 | HM-P1 letters (b)(c)(e)(f) | Bash node.py show HM-P1 --fields objective | VERIFIED |
| 29 | DL-342 location | Bash rg DL-342 docs/MVP_DECISIONS_LOG.md → :13399 | VERIFIED |
| 30 | Repo write blocked | Write tool refusal text (header) | VERIFIED |
| 31 | Recogniser 7 / 20 | Bash rg -c on scratch copy | VERIFIED |

No listening socket bound (all network use was outbound curl/gh/WebFetch/WebSearch). No file written in the repository.
