# The real-app tier

Drives the **actual desktop app** — real window, real WKWebView, real `invoke()`.

Playwright cannot reach this. Playwright talks to the devserver over HTTP, and
`src/lib/hylla/client.ts` sends Tauri and HTTP down **different branches**. The
Tauri branch had no test at all. `tauri::test`'s mock runtime has no webview, so
it cannot cover it either.

The test lives at `app/src-tauri/tests/it/real_app_ipc.rs`.

## What it covers that Playwright cannot

- The real `invoke()` IPC path, end to end.
- The real WKWebView, not Chromium.
- Real data-dir resolution and real app startup.
- Screenshots of the real window, taken through the driver.

It **adds to** Playwright. It does not replace it. Playwright stays the right
tool for what renders in a browser context.

## How it works

macOS ships no WKWebView WebDriver, so the driver runs **inside the app**:
`tauri-plugin-wdio-webdriver` serves W3C WebDriver on `TAURI_WEBDRIVER_PORT`.
It is behind the `wdio` Cargo feature, off by default, so it cannot reach a
shipped binary.

On macOS the test starts the app **in the background** (`open -g`, through a
small `.app` wrapper around the binary). Its window shows behind your work and
never takes the keyboard. The wrapper, the app's session daemon and its macOS
state are removed when the test ends.

The test starts the app, waits for `/status`, opens a session, asks the page to
`invoke("hylla_graph_stats")`, and asserts the node count is above a floor an
empty corpus cannot reach.

## Run it

Three things are needed first.

**1. A corpus copy.** Never point the app at a corpus you care about.

```
mkdir -p /path/to/scratch/data
cp ~/your/corpus.db /path/to/scratch/data/hylla.db
```

**2. The frontend, built.** Without it the app opens a blank window.

```
cd app && pnpm build
```

**3. The app binary, with the feature and with `tauri/custom-protocol`.**
Without `custom-protocol` Tauri builds in dev mode and the app points at the
Vite dev server instead of its own assets.

```
cargo build --manifest-path app/src-tauri/Cargo.toml \
  --features wdio,tauri/custom-protocol \
  --target-dir /path/to/target-wdio
```

**Use a target dir of its own.** `cargo nextest run` rebuilds the binary
*without* the feature and overwrites it in a shared target dir.

Then:

```
HYLLA_REALAPP_BIN=/path/to/target-wdio/debug/hylla-app \
HYLLA_REALAPP_DATA_DIR=/path/to/scratch/data \
HYLLA_REALAPP_SHOT=/path/to/scratch/real-app.png \
cargo nextest run --manifest-path app/src-tauri/Cargo.toml \
  -E 'test(=real_app_ipc::real_app_ipc_reports_the_real_corpus)' --no-capture
```

`pnpm -C app test:real-app` does steps 2-4 for you once
`HYLLA_REALAPP_DATA_DIR` is set, plus two build dirs under the declared scratch
root declared by `CASCADE_SCRATCH_ROOT` and its `.hylla-scratch-root` marker:
`HYLLA_REALAPP_TARGET` for the
wdio binary and `CARGO_TARGET_DIR` for the tests. It refuses to start without
either, since cargo's default would build inside the checkout.

Without `HYLLA_REALAPP_BIN` and `HYLLA_REALAPP_DATA_DIR` the test prints a named
SKIP. It opens a window, so it is opt-in.

`HYLLA_REALAPP_SHOT` is optional. Read the screenshot it writes — a green run is
not acceptance for a surface.

## The clipboard tests

`real_app_card_text.rs` and `real_app_terminal_paste.rs` copy and paste. The
system clipboard is the person's, so a `wdio` build never writes it:

- Every copy and paste in that build uses a private pasteboard
  (`use_private_pasteboard` in `src/wdio_native.rs`). Tests put text, a file or
  a picture there through `RealApp::put_text` and its siblings.
- Each test reads the system clipboard's change count at the start and the end,
  and fails if it moved.

They open a window, so they are `#[ignore]`d: a default run reports them
SKIPPED. The local gate's `real-app` step (`cargo xtask ci-job real-app`)
runs `real_app_terminal_paste.rs` and `real_app_card_text.rs`.

- Run them with `--run-ignored only` and `HYLLA_REALAPP_BIN` set.
- Build the tests with the same features as the binary
  (`--features wdio,tauri/custom-protocol`). Otherwise nextest rebuilds
  `hylla-app` without WebDriver into the same target dir.
- Asked for but unable to run (no binary), a test fails as NOT RUN. It never
  passes unrun.

`real_app_pastes_a_copied_file_by_name_and_a_copied_picture_empty` puts a
Finder-style file copy, then a picture, on the clipboard and records the bytes a
program gets from Cmd+V. A copied file must arrive as its name: Claude Code
matches that name to the clipboard's file and reads the picture. An empty paste
makes Claude Code read the clipboard's image, and for a copied file that image
is the file's generic icon.

`real_app_terminal_drop.rs` drops files on a terminal running `cat` and checks
the escaped paths it reads. One is a staged screenshot that is removed as the
drop returns, as macOS removes it: the path typed must be the app's kept copy
in the project's `.hylla/drops/`, holding the screenshot's bytes. It is opt-in
the same way, and the local gate's `real-app` step runs it too. The drop
uses a private pasteboard, so it never touches the system clipboard.

## The files tier, and the gate that runs it

`explorer.test.ts` and `attachments.test.ts` hold the front end's boundary
fakes to the real desktop:

- `FakeDisk` (`src/modules/explorer/fsBoundary.test-support.ts`) for
  `fs_read_dir`, `fs_stat`, `fs_rename`, `fs_copy`, `fs_search` and the watch
  leases.
- `FakeAttachments` (`src/features/attachments/attachmentBoundary.test-support.ts`)
  for `hylla_attachment_place`, `hylla_attachment_place_choose` and
  `hylla_attachment_save`.

Each call is made on the real app and on the fake, and the answers must match.
`explorer.test.ts` also drags with the OS's own mouse (`left_mouse` in
`src-tauri/src/wdio_native.rs`).

`terminals.test.ts` drives the terminal sessions in Settings (list, rename
with Enter, the name limit, reset, close) and "Reset terminal" from the
command palette on the app's own terminal service.

`src-tauri/tests/it/real_app_files.rs` runs the file specs on an app it starts in
the background, on a throwaway home and data dir.
`src-tauri/tests/it/real_app_terminals.rs` runs `terminals.test.ts` on an app of
its own: it takes the app's focus and windows, so beside the file specs in one
app it broke them. `src-tauri/tests/it/real_app_type_look.rs` runs
`type-look.test.ts` on an app of its own too, after seeding the cards it
measures: it changes the window's text size as it goes. A skipped spec fails
any of them. `cargo xtask ci-job real-app` runs all three, with the rest of
`REAL_APP_FILTER` (`xtask/src/gate_map.rs`): the local gate recipe calls it
when the map selects the tier (`docs/constitution/gate.md`), and
`cargo xtask ci-job nightly` calls it whatever changed. The hosted `nightly.yml` runs it on
`macos-26` once a night and on demand, never on a pull request or a push; it holds no merge.

`png.test.ts` checks the screenshot reader `type-look.test.ts` measures with.
It needs no app, so the app's own vitest run (`vitest-app`) runs it.

For a manual run, use a fresh owned WebDriver app and test home. Launch the app
in the background with `open -g`, and use its declared WebDriver port:

```
HYLLA_REALAPP_WEBDRIVER=http://127.0.0.1:<port> \
HYLLA_REALAPP_HOME=<root>/hylla-lanetest-<job>/home/workspace \
HYLLA_REALAPP_SHOTS=<dir> \
node_modules/.bin/vitest run tests/real-app/explorer.test.ts tests/real-app/attachments.test.ts
```

Run it on a freshly launched app. A second run on the same app fails its tree
cases: the tree no longer shows folders made after the first run, even after
Refresh. Measured with the tree case alone; the cause is not found yet.

## Not in CI

The rest of the tier needs a windowing session and a real corpus, so no gate
runs it yet.
