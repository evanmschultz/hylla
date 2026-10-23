# Self-pairing: one agent, its own phone and its own desktop

The phone app shows **Pair with Hylla** and nothing else until it is paired. So
an agent that builds and launches it sees one screen, and every claim about the
terminal, the header and the modifier bar rests on unit tests.

**It is not a wall.** `remote_pairing_show` is a Tauri command
(`app/src-tauri/src/lib.rs`), the frontend calls it as
`invoke<PairingView>("remote_pairing_show")`
(`app/src/features/pairing/PairingPanel.tsx`), and the real-app WebDriver tier
(`app/tests/real-app/README.md`) drives any Tauri command from outside the app.
An agent mints its own pairing link from its own desktop dev build, with no
human and no second machine.

`self-pair.sh` in this directory builds both apps and launches them. The
pairing itself is one verb, which it calls:

```
python3 -B .claude/tools/lanes.py pair <job> --port <webdriver port> [--declare full-app]
```

Use it directly on a desktop from `lanes.py app <job> --wdio` and a phone
from `lanes.py sim <job> --app <phone .app> --bundle-id <id>`. Do not widen
permissions or run shell scripts by hand to pair.

It refuses (exit 3, nothing done) unless the desktop passes every `declare`
check below AND the simulator is `cas-sim-<job>-<pid>`, booted, minted by
`lanes.py sim <job>`. Any other simulator, the developer's own above all, is
never driven. Then it prints one line per step: link on (127.0.0.1, a free port),
link minted, the code counted as shown (the desktop listens for a pairing only
then), typed into the phone, allowed on the desktop, a new device enrolled, the
code no longer shown (cleared on a failure too), unlocked. A phone paired again
in a launch already unlocked shows no Unlock: pairing sees it on the link and
says "already unlocked". It never prints the link. `--shot <png>` screenshots the
phone at the end. Tests: `.claude/tools/lanes_pair_test.py`.

## Letting the phone start the whole-app list

`lanes.py pair --declare full-app` does it before the phone is let on the link,
because an unlocked phone starts its first terminal at once. On a desktop
already paired, run it yourself with the WebDriver port `app --wdio` printed:

```
python3 -B .claude/tools/lanes.py declare <job> full-app --port <webdriver port>
```

It refuses (exit 3, nothing saved) unless all of these hold:

- the list ships: `crates/hylla-settings/seed/phone_link_full_app.json`
- `hylla-lanetest-<job>` is a dir lanetest minted for `<job>`
- one process listens on the port, and every settings.db it holds is in that
  dir's `data`
- the app says it is its lane's slot, `app.hylla.test.slot<k>`, the slot
  `hylla-lanetest-<job>` holds — never `app.hylla` or `app.hylla.dev`. Both
  `lanes.py app <job>` and `self-pair.sh <job>` take the slot and build the
  desktop under it (`lanes.desktop_identity`); a desktop named any other way
  is refused

It then saves the list, keeping the link's on/off and address, checks the save
held, and prints every command. Tests: `.claude/tools/lanes_declare_test.py`.

Test cards for the lane app's board: `python3 -B .claude/tools/lanes.py board-seed <job> <batch.json> [--attach <file>]...`
writes a `hylla_board_batch` item list through the lane's own CLI into `hylla-lanetest-<job>/data`
only (refused, exit 3, without that dir). Its data must declare an embedding model, or `hylla
serve` refuses to start. If the lane app wrote a newer settings.db than the lane CLI reads, it
refuses (exit 3) and says to run `lanes.py cli <job>` first. Tests:
`.claude/tools/lanes_board_seed_test.py`.

## Isolation — not optional

Every one of these is per-agent: WebDriver port, remote-link port, data dir,
cargo target dir, simulator UDID.

**NEVER** touch the booted simulator or `~/Library/Application Support/io.hylla.app*`.
Those are the developer's own phone and app.

## The five moving parts

1. **A desktop built with `--features wdio,tauri/custom-protocol`.** Without
   `custom-protocol` Tauri builds in dev mode and the window points at a Vite
   dev server.
2. **A data dir of its own**, via `HYLLA_DATA_DIR`. The phone link lives in
   that dir's `settings.db` row `phone_link`. Turn it on with `listen` = `127.0.0.1:<port>` through
   `remote_link_settings_save` or `hylla_admin_phone_link_set` (which waits
   for the person's Approve in the app before anything is written) — a simulator
   shares the host's loopback, so the phone reaches it and the port never
   touches the LAN.
3. **A SIGNED phone build** (`pnpm ios:build:sim:dev:signed`). An unsigned build
   cannot reach the Keychain (OSStatus -34018) and reads as a lock that never
   opens. The build reads the Apple team from this Mac's signing certificate
   (`mobile/scripts/apple-team.sh`); set `APPLE_DEVELOPMENT_TEAM` only to pick
   between two teams.
4. **An installed iOS runtime.** `lanes.py sim-pick` chooses the newest
   available one and that runtime's own iPhone; `SELFPAIR_RUNTIME` and
   `SELFPAIR_DEVICE_TYPE` narrow it, and a pair the runtime cannot make is
   refused before any build, naming the types it can.
5. **`idb`** for taps and typing. `idb ui describe-all` does not see WKWebView
   content, but `idb ui describe-point` does, so the centre column is walked for
   an exact label. `mobile/src-tauri/tests/faceid_sim.rs` already does this and
   is the model.

## Proven run

Executed 2026-09-21 in `lanes/cas-wt-selfpair`, WebDriver port 4971, link port
4973, simulator `731B0E4F-FA0D-477E-9B57-94D49D436499` (iPhone 17, iOS 26.4).

A link that is off answers `{"state":"off"}`, and once the `phone_link` row is
on:

```
{"state":"on","link":"http://127.0.0.1:4973/#v=2&k=…&p=…&h=5000",
 "fingerprint":"1c10:5009:7849:acd1:da0a:0d6c:b99d:7bcf","devices":[]}
```

The phone typed that link in, paired, and the desktop logged

```
remote: /rpc connect from 127.0.0.1:61555
remote: /rpc admitted: 5f6f63df6434d1545e5a65273cb0a09f iPhone
pty opened id=2 cols=43 rows=28 owner=Remote
remote rpc: attached session id=1 at 138x62
```

`echo hylla-selfpair-proof` typed on the phone ran on the desktop and its output
came back.

## What broke, and what it means

- **The iOS 27 SDK refuses to launch an app without UIScene adoption**
  (`UIScene life cycle is required for apps built with this SDK`).
  `mobile/src-tauri/Info.ios.plist` declares the scene manifest for it.
- **The first pair attempt failed with `handshake did not finish within 5s`**
  under a host load average of ~700. The retry was admitted immediately. The
  timeout is carried in the link as `h=`.
- **`ios:build:sim:dev:signed` refuses to start** when anything under
  `mobile/src-tauri/gen/apple/` differs from git HEAD, for example an earlier
  interrupted run's `DEVELOPMENT_TEAM`. It prints one command per file to
  discard it; `self-pair.sh` stops rather than pair a previous build.

## What this tier is not

It opens a window and drives a simulator, so nothing gates on it. It is how an
agent SEES a phone surface — never a substitute for reading the screenshot it
writes.
