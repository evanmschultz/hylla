# Vendored: Terax v0.8.5

- **Upstream:** https://github.com/crynta/terax-ai — tag `v0.8.5`, vendored 2026-07-12
  (snapshot, `.git` stripped; hard fork per dev ruling — no upstream tracking, selective
  cherry-picks only via a local upstream remote).
- **License:** Apache-2.0 — upstream `LICENSE` retained verbatim in this directory. This notice
  states changes per Apache-2.0 §4(b).
- **Changes from upstream (running log — append per substantive delta):**
  - 2026-07-12: vendored verbatim as Hylla's `app/` base; Hylla panes (graph/search/artifact/
    kanban/settings), hylla-crate path-dep wiring in `src-tauri/`, and de-terax-branding land in
    subsequent commits on this history.
  - 2026-09-25: four upstream fixes cherry-picked BY HAND from `crynta/terax-ai` `main`. Each is
    re-expressed in our bytes (our files have diverged), so none is a verbatim patch. No version
    bump; no upstream manifest, updater, identity or keyring value adopted.

    | upstream sha | fixes | our files changed |
    | --- | --- | --- |
    | `921ee2e4b959eb58d19a6d3081705a8501e3e492` | native context menu on empty tab-bar chrome offered WebKit Reload, which reloads the webview and `pty_close_all`s every shell (upstream #1242) | `src/modules/header/Header.tsx`, `Header.test.tsx`. Ours covers the whole desktop header, not only the tab row, and keeps the native menu on text fields |
    | `ed3c7e139c1d97d2ed17125ef905ccbf9634a9f0` | `strip = true` also stripped proc-macro dylibs, a bogus E0463 on macOS release builds (rust-lang/rust#110536) | `src-tauri/Cargo.toml` profile section only |
    | `4634739554f77d912d733efa137d5d29060b7ded` | readline rewrites of Cmd/Opt navigation and delete stole keys from alt-screen TUIs (vim, less, Claude Code) (upstream #1025) | `src/modules/terminal/lib/keymap.ts`, `keymap.test.ts`, `rendererPool.ts`. Ours folds the three rewrites into one tested `terminalShellRewrite` |
    | `ac88362fd87f779f5a1fc6e49ff813dba4c80fc0` | synthetic DA1/DA2 replies mid-session broke xterm.js response ordering (upstream #1004) | `src-tauri/src/modules/pty/da_filter.rs`; our own `src-tauri/src/modules/remote/terminal.rs` test now sends its DA as the session's first output, since a mid-session DA now passes through |

    Not taken: `4cfc202d` (app-layer `editor.save`). Our CodeMirror `Mod-s` binding already
    saves, and no native menu item claims Cmd+S.
- Upstream instruction files (`TERAX.md`, `AGENTS.md`, `CLAUDE.md`) and contributor guides are not
  carried; Hylla's constitution is `../docs/constitution/`.

# Vendored: shadcn 4.11.0 Tailwind layer

- **Upstream:** the npm package `shadcn` 4.11.0, file `dist/tailwind.css`
  (https://github.com/shadcn-ui/ui), vendored 2026-11-12 as `src/styles/shadcn-tailwind.css`.
  The copy keeps the dev-only shadcn CLI, and the packages it pulls in, out of the install.
- **License:** MIT, copyright (c) 2023 shadcn. The package's `LICENSE.md` is retained verbatim as
  `src/styles/shadcn-tailwind.LICENSE.md`, and the copy's header comment carries the same notice.
  The About page's licence entry comes from `VENDORED_NPM` in `xtask/src/licences.rs`, which reads
  that file.
- **Changes from upstream:** none. The bytes below the header comment are the upstream file. To
  update, copy the file from the new version and change the version here, in the header and in
  `VENDORED_NPM`.
- shadcn UI components are still added with `pnpm dlx shadcn add <name>`, which reads
  `components.json`; nothing installs the CLI.
