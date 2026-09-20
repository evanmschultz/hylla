# HM-P1 — executed probe report (RERUN 2: iOS 27.0 sim runtime installed)

VERDICT: SUPPORTED — all six letters executed on the real pinned CLI, real Xcode 27, real simulator, real board server. (a) (b) (e) (f) decided; (c) INCONCLUSIVE by the oracle's own rule (all three legs connected — the ATS key is NOT load-bearing on the simulator, because the sim reaches the host's LAN IP over `lo0`); (d) partially decided, touch residual routed to HM-HV. The M4 mixed-content fear is answered NEGATIVE: the `http:` iframe loads inside the Tauri page with no key at all. Two build-recipe defects found that every HM build droplet inherits (deployment target 14.0; direct-path CLI invocation writes a broken `node tauri` build phase).

Run window 2026-09-18T03:25Z–03:33Z (`date -u`). Scaffold /private/tmp/hm-p1 (reused). Host LAN IP 192.168.1.81 (`ipconfig getifaddr en0` → `192.168.1.81`; `lan_address()` returned the same on the prior run). Sim: iPhone 17 Pro `317AB6BA-A92E-4606-A6A5-6D4FCEBB6E05` (iOS 26.4.1 runtime — the only iPhone 17 Pro; the 27.0 runtime has iPhone 18 Pro/17/17e/Air, no 17 Pro). `APPLE_DEVELOPMENT_TEAM` unset for every tauri call. Nothing installed, no sudo, no Homebrew call.

## (a) INIT
Final init (after the two recipe fixes below):
```
cd /private/tmp/hm-p1 && env -u APPLE_DEVELOPMENT_TEAM PATH=/Users/evanschultz/Developer/hylla/hylla/main/app/node_modules/.bin:$PATH npm run tauri -- ios init --ci
```
EXIT: 0
```
Created project at /tmp/hm-p1/src-tauri/gen/apple/hm-p1-probe.xcodeproj
victory: Project generated successfully!
$ rg -n "iOS: 1|PRODUCT_BUNDLE_IDENTIFIER|bundleIdPrefix" src-tauri/gen/apple/project.yml
3:  bundleIdPrefix: io.hylla.probe
5:    iOS: 15.0
14:      PRODUCT_BUNDLE_IDENTIFIER: io.hylla.probe
$ rg -n "xcode-script" src-tauri/gen/apple/project.yml
83:      - script: npm run -- tauri ios xcode-script -v --platform ${PLATFORM_DI...
```
Recipe finding A1 (deployment target): plain `tauri ios init --ci` (prior run's gen/apple) wrote `project.yml:5 iOS: 14.0`, and `tauri ios build` then failed:
```
/tmp/hm-p1/src-tauri/gen/apple/hm-p1-probe.xcodeproj: error: The iOS Simulator deployment target 'IPHONEOS_DEPLOYMENT_TARGET' is set to 14.0, but the range of supported deployment target versions is 15.0 to 27.0.x. (in target 'hm-p1-probe_iOS' from project 'hm-p1-probe')
** ARCHIVE FAILED **
EXIT=1
```
`--config '{"bundle":{"iOS":{"minimumSystemVersion":"15.0"}}}'` on BUILD did NOT fix it (same error, EXIT=1; pbxproj still `IPHONEOS_DEPLOYMENT_TARGET = 14.0;`) — the value is baked at init. Fix that worked: `bundle.iOS.minimumSystemVersion: "15.0"` in tauri.conf.json, then re-init (gen/apple moved aside) → `project.yml:5 iOS: 15.0`, pbxproj `IPHONEOS_DEPLOYMENT_TARGET = 15.0;`. (Context7 `/tauri-apps/tauri-docs` "bundle iOS minimumSystemVersion ... IPHONEOS_DEPLOYMENT_TARGET": docs say "Defaults to `15.0`. Maps to the IPHONEOS_DEPLOYMENT_TARGET value" — the pinned 2.11.2 CLI generated 14.0, so the docs are ahead of the pin.)

Recipe finding A2 (CLI invocation path): init run as `/…/app/node_modules/.bin/tauri ios init --ci` (direct absolute path) wrote the build phase `node tauri ios xcode-script …`, which fails inside xcodebuild:
```
Error: Cannot find module '/private/tmp/hm-p1/src-tauri/gen/apple/tauri'
Command PhaseScriptExecution failed with a nonzero exit code
** ARCHIVE FAILED **
EXIT=1
```
Init via `npm run tauri -- ios init --ci` with the pinned bin dir on PATH writes `npm run -- tauri ios xcode-script …`, which works. The CLI is still the pinned one (`which tauri` under that PATH → `/Users/evanschultz/Developer/hylla/hylla/main/app/node_modules/.bin/tauri`).

DECISION: SUPPORTED — init succeeds with Xcode 27 and writes gen/apple; bundle id line `project.yml:14 PRODUCT_BUNDLE_IDENTIFIER: io.hylla.probe`; buildable only with minimumSystemVersion ≥ 15.0 set BEFORE init and with init run through a package-manager script.

## (b) SIM BUILD AND LAUNCH
```
cd /private/tmp/hm-p1 && env -u APPLE_DEVELOPMENT_TEAM PATH=/Users/evanschultz/Developer/hylla/hylla/main/app/node_modules/.bin:$PATH npm run tauri -- ios build --debug --target aarch64-sim --no-sign
```
EXIT: 0
```
        Info connection; remote_addr=127.0.0.1:56026 conn_id=0
    Finished 1 iOS Bundle at:
        /private/tmp/hm-p1/src-tauri/gen/apple/build/arm64-sim/hm-p1-probe.app
```
.app path: `/private/tmp/hm-p1/src-tauri/gen/apple/build/arm64-sim/hm-p1-probe.app` (a runnable .app, not only an xcarchive). `plutil -p` → `"CFBundleIdentifier" => "io.hylla.probe"`, `"CFBundleName" => "hm-p1-probe"`, `"MinimumOSVersion" => "15.0"`.
```
xcrun simctl boot 317AB6BA-A92E-4606-A6A5-6D4FCEBB6E05; xcrun simctl bootstatus 317AB6BA-A92E-4606-A6A5-6D4FCEBB6E05 -b; xcrun simctl install booted <app>; xcrun simctl launch booted io.hylla.probe
BOOT_EXIT=0
	Finished
INSTALL_EXIT=0
03:28:12
io.hylla.probe: 20564
LAUNCH_EXIT=0
$ date -u +%H:%M:%S; sleep 10; date -u +%H:%M:%S; kill -0 20564
03:28:16
03:28:26
KILL0_EXIT=0
```
Recipe finding B1: a SECOND `tauri ios build` with the previous .app still present fails:
```
       Error failed to rename app /private/tmp/hm-p1/src-tauri/gen/apple/build/hm-p1-probe_iOS.xcarchive/Products/Applications/hm-p1-probe.app: Directory not empty (os error 66)
EXIT=1
```
Moving `build/arm64-sim/hm-p1-probe.app` aside made the rebuild pass (EXIT=0). HM-B1's rebuild step must clear the output .app first.

DECISION: SUPPORTED — build exits 0, .app at the path above, launch prints pid 20564, `kill -0` succeeds 10 s later.

## (c) HOSTING THE BOARD OVER A NON-LOOPBACK ADDRESS
```
python3 -B -u /Users/evanschultz/Developer/hylla/hylla/main/.claude/skills/cascade/proto/cascade serve --host 192.168.1.81 --port 8791 --no-build 2>&1
```
EXIT: 143 (SIGTERM by the probe at end of run). Deviation: the dispatch's `2> …/docs/evidence/HM-P1/server.log` was REFUSED by the run gate (`rundir_gate: \`>\` redirect to …/server.log is a shell-mediated file write. Use the Write tool…`); stderr was captured by the harness task-output file instead and copied VERBATIM into `docs/evidence/HM-P1/server.log` with the Write tool (50 lines). Bind check:
```
$ lsof -nP -iTCP:8791 -sTCP:LISTEN
Python  20880 evanschultz    3u  IPv4 0xf07240c38290c3c5      0t0  TCP 192.168.1.81:8791 (LISTEN)
```
`<lan-ip>` from `ipconfig getifaddr en0` (lan_address is reachable only under `--lan`, per the record's M2). Key used for leg 2: `NSAllowsArbitraryLoadsInWebContent` (HM-R1 §1 leaves the key a fork; objective's named fallback). Log lines carry no timestamp (`_log` at server.py:134 prints `[board] <msg>`), so "after the launch" is bracketed by line count taken immediately before `simctl launch`.

Leg 1 — NO key (no `src-tauri/Info.ios.plist`; `plutil -p <app>/Info.plist | rg -c NSAppTransportSecurity` → no output):
```
LOG_LINES_BEFORE=       2
03:28:59
io.hylla.probe: 21007
03:29:19
11:[board] "GET /api/events HTTP/1.1" 200 -      (server.log line 13)
RG_EXIT=0
```
Leg 2 — WITH key (rebuild EXIT=0; `plutil -p` → `"NSAppTransportSecurity" => { "NSAllowsArbitraryLoadsInWebContent" => true }`):
```
LOG_LINES_BEFORE=      14
03:30:23
io.hylla.probe: 22252
03:30:44
11:[board] "GET /api/events HTTP/1.1" 200 -      (server.log line 25)
RG_EXIT=0
```
Leg 3 — key REMOVED (Info.ios.plist moved to /private/tmp/hm-p1/Info.ios.plist.removed AND the written-back key stripped from `gen/apple/hm-p1-probe_iOS/Info.plist`, which the leg-2 build had merged into lines 43–47; rebuild EXIT=0; `plutil -p … | rg -c NSAppTransportSecurity` → RGC_EXIT=1, absent):
```
LOG_LINES_BEFORE=      26
03:31:06
io.hylla.probe: 22836
03:31:26
11:[board] "GET /api/events HTTP/1.1" 200 -      (server.log line 37)
RG_EXIT=0
```
(server.log lines 39–50 = the `io.hylla.probe.dev` launch in (e), not a leg.)

Why the key is not observable here — WebKit networking log, leg 1:
```
com.apple.WebKit.Networking[21011:3773fde] [com.apple.network:connection] [C12.1 IPv4#8bd47042:8791 ready socket-flow (satisfied (Path is satisfied), interface: lo0)] …
	[C11.1.1 … 192.168.1.81:56115<->IPv4#8bd47042:8791]
	Connected Path: satisfied (Path is satisfied), interface: lo0
```
The simulator shares the host network stack; a connection to the host's own LAN IP goes over `lo0`. Mixed-content / ATS messages: `log show --last 6m` with predicate `(process BEGINSWITH "hm-p1-probe" OR process BEGINSWITH "com.apple.WebKit") AND (eventMessage CONTAINS[c] "mixed content" OR eventMessage CONTAINS[c] "App Transport Security" OR eventMessage CONTAINS "-1022")` → 0 lines (`rg -c "^20"` RG_EXIT=1).

Screenshots: `docs/evidence/HM-P1/c_nokey_board.png` (leg 1), `docs/evidence/HM-P1/c_keyremoved_board.png` (leg 3). `c_nokey_board.png` shows the probe header (magenta), then the live board (`CASCADE ● live`, `all cascades · 5243 nodes`, lane list, board/graph tab bar at bottom) filling the remaining viewport full-width to the bottom edge. No Local Network prompt appeared.

DECISION: INCONCLUSIVE — all three legs show `GET /api/events` within 20 s; the ATS key is NOT load-bearing on the simulator (traffic rides `lo0`). Decided sub-facts: (1) the Tauri page does NOT block the plaintext `http:` iframe as mixed content — the M4 risk is refuted on the simulator; (2) the iframe fills the viewport below the header. The ATS question for a physical device on a real LAN is undecided here → HM-HV (physical device) owns it.

## (d) IFRAME SCROLL
```
xcrun simctl io booted screenshot /Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/HM-P1/c_nokey_board.png
```
EXIT: 0
```
Wrote screenshot to: /Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/HM-P1/c_nokey_board.png
```
The board is taller than the viewport (list cut mid-card at "AP"), and the board's own bottom tab bar (board | graph) is visible at the bottom of the screen. So the iframe did NOT expand to its content height: it stays at its CSS height (`calc(100vh - 64px - env(safe-area-inset-top))`), and the board overflows inside it. No WebKit console output about scrolling. Whether a touch drag scrolls the iframe content can't be tested, because simctl injects no gesture.

DECISION: PARTIAL — iframe is fixed-height/clipped (does not expand); touch-scroll behaviour UNDECIDED → routed to HM-HV.

## (e) OVERLAY IDENTITY
```
cd /private/tmp/hm-p1 && env -u APPLE_DEVELOPMENT_TEAM PATH=/Users/evanschultz/Developer/hylla/hylla/main/app/node_modules/.bin:$PATH npm run tauri -- ios build --debug --target aarch64-sim --no-sign --config '{"identifier":"io.hylla.probe.dev","productName":"Probe Dev"}'
```
EXIT: 0
```
    Finished 1 iOS Bundle at:
        /private/tmp/hm-p1/src-tauri/gen/apple/build/arm64-sim/Probe Dev.app
== hm-p1-probe.base.app
  "CFBundleIdentifier" => "io.hylla.probe"
  "CFBundleName" => "hm-p1-probe"
== Probe Dev.app
  "CFBundleExecutable" => "Probe Dev"
  "CFBundleIdentifier" => "io.hylla.probe.dev"
  "CFBundleName" => "Probe Dev"
PLUTIL_EXIT=0
```
CFBundleDisplayName: ABSENT in both (no key emitted; the generated Info.plist has none). project.yml unchanged after the overlay build (`13: PRODUCT_NAME: hm-p1-probe`, `14: PRODUCT_BUNDLE_IDENTIFIER: io.hylla.probe`) — the overlay acts at build time without re-init.
```
xcrun simctl install booted "$B/hm-p1-probe.base.app"   I1=0
xcrun simctl install booted "$B/Probe Dev.app"          I2=0
$ xcrun simctl listapps booted | rg -n '^\s+"io\.hylla\.probe(\.dev)?" ='
777:    "io.hylla.probe" =     {
799:    "io.hylla.probe.dev" =     {
783:        CFBundleIdentifier = "io.hylla.probe";
805:        CFBundleIdentifier = "io.hylla.probe.dev";
$ xcrun simctl get_app_container booted io.hylla.probe data
/Users/evanschultz/Library/Developer/CoreSimulator/Devices/317AB6BA-A92E-4606-A6A5-6D4FCEBB6E05/data/Containers/Data/Application/2C2EB167-FCC6-4EAD-8837-AE2CB0630E14
$ xcrun simctl get_app_container booted io.hylla.probe.dev data
/Users/evanschultz/Library/Developer/CoreSimulator/Devices/317AB6BA-A92E-4606-A6A5-6D4FCEBB6E05/data/Containers/Data/Application/123CBE65-C018-43C6-A6B4-C9BD23D6159F
$ xcrun simctl launch booted io.hylla.probe.dev
io.hylla.probe.dev: 23690
```
DECISION: SUPPORTED — the `--config` overlay on `ios build` changes CFBundleIdentifier and CFBundleName (and the .app/executable name to `Probe Dev`). Both identifiers are installed side by side, and their data containers differ. The fallback (`ios init --config` in a second copy) was not needed.

## (f) STORE PATH
Page code (`src/index.html`): `T.store.load("settings.json",{autoSave:false})` → `set("board_url","http://192.168.1.81:8791/")` → `save()`. The in-app header rendered `store: saved via global store api; readback=http://192.168.1.81:8791/` (visible in c_nokey_board.png).
```
D=$(xcrun simctl get_app_container booted io.hylla.probe data); cd "$D" && find . -name "settings.json" -print
DATA=/Users/evanschultz/Library/Developer/CoreSimulator/Devices/317AB6BA-A92E-4606-A6A5-6D4FCEBB6E05/data/Containers/Data/Application/C3A86116-05C7-4F78-93F5-DC6C174000FC
./Library/Application Support/io.hylla.probe/settings.json
FIND_EXIT=0
{
  "board_url": "http://192.168.1.81:8791/"
}
```
Dev variant, after its launch: `123CBE65-…/Library/Application Support/io.hylla.probe.dev/settings.json`.

Side fact: re-installing `io.hylla.probe` moved its data container from `C3A86116-…` (now `No such file or directory`) to `2C2EB167-…`. `settings.json` was carried over to the new UUID. Consumers must re-query `get_app_container` after every install, never cache the path.

DECISION: SUPPORTED — store file at `<data container>/Library/Application Support/<identifier>/settings.json` (confirms the HM-R1 §7 prediction), with a separate file per identifier.

## Findings
- MAJOR (c): the ATS question cannot be decided on the simulator. The three legs are identical and the traffic rides `lo0`, so HM-B2's ATS key choice has no simulator evidence either way. A physical device on the LAN (HM-HV) is the only venue that can decide it. The mixed-content (M4) risk IS refuted: no block and no console message.
- MAJOR (a) recipe: pinned CLI 2.11.2 generates `IPHONEOS_DEPLOYMENT_TARGET 14.0`, which Xcode 27 rejects. `bundle.iOS.minimumSystemVersion ≥ "15.0"` must be in tauri.conf.json BEFORE `ios init`, because a build-time `--config` does not fix it.
- MAJOR (a) recipe: running `ios init` via the direct `.bin/tauri` path bakes `node tauri ios xcode-script` into project.yml, which breaks the build. Init must run via a package-manager script (`npm run tauri -- ios init`), so the phase reads `npm run -- tauri …`.
- MINOR (b): a rebuild fails with os error 66 while the previous `build/arm64-sim/<name>.app` exists, so the output must be cleared before a rebuild.
- MINOR (f/e): the data container UUID changes on reinstall.
- MINOR (e): no CFBundleDisplayName is emitted by either build.
- GUARD note: `tauri ios build` itself accepts a loopback connection (`Info connection; remote_addr=127.0.0.1:56026 conn_id=0`). This is the CLI's own xcode-script channel, inherent to the pinned tool and not written by the probe. It is inferred from that log line; I did not lsof it. No prompt fired.

## STOPPED
Not stopped. No macOS Local Network privacy prompt appeared at any step. The only socket the probe started was the board server on 192.168.1.81:8791 (lsof above). It was killed at the end; afterwards `lsof -nP -iTCP:8791 -sTCP:LISTEN` → LSOF_EXIT=1.

## Cleanup / scratch
Server killed. `simctl uninstall booted io.hylla.probe`, `… io.hylla.probe.dev` run, sim `317AB6BA-…` shut down (SHUT=0). Scaffold changes this run, all under /private/tmp/hm-p1: `src-tauri/tauri.conf.json` (+ `bundle.iOS.minimumSystemVersion "15.0"`); gen/apple regenerated (old copies at `src-tauri/gen/apple.v14`, `apple.v14b`, `apple.nodepath`); `Info.ios.plist.removed`; build outputs `build/arm64-sim/{hm-p1-probe.nokey,.key,.base,Probe Dev}.app`; `src-tauri/target/`. Repo writes: `docs/evidence/HM-P1/{REPORT.md,server.log,c_nokey_board.png,c_keyremoved_board.png}` only.

## Process disclosures
graphify calls: 1 (`graphify query "cascade proto server serve --host log_message _api_events"`). Context7 calls: 1 (`query-docs /tauri-apps/tauri-docs` "bundle iOS minimumSystemVersion config IPHONEOS_DEPLOYMENT_TARGET default 14.0"; id reused from the prior run's resolve). One `sed -n` read was denied at the permission layer; `rg -A` was used instead. The dispatch said there was no Read/Write tool; there was, and it was used for file reads/writes. No mid-session directive preferring shell tools was received.
