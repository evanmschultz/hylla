# FE size audit — total client JS budget

Governing rule: HYLLA §3 DL-111 (size limits are measured goals; rebaseline allowed for justified
capability) + developer ruling: bump only where the growth is real capability, not waste.

## Numbers (size-limit, gzip, `dist/assets/*.js`, `pnpm build`)

| budget | limit before | before | after | limit after |
|---|---|---|---|---|
| main window eager | 540 kB | 354.17 kB | 354.17 kB | 540 kB |
| graph window eager | 620 kB | 199.17 kB | 199.17 kB | 620 kB |
| kanban window eager | 250 kB | 199.18 kB | 199.18 kB | 250 kB |
| **total client JS** | 1560 kB | **~1786.9 kB** (FAIL, +226.9) | **1727.0 kB** (1727023 B) | **1760 kB** |

Waste removed: ~59.9 kB gz. Remaining over the old limit: 167 kB, attributed below to capability.
New limit margin: 33 kB (~1.9%).

## Method

- Chunk composition: `vite build --sourcemap` into a scratch dir, per-chunk `sourcesContent` share
  scaled to each chunk's gzip size; duplicate detection = same package at >1 version across all
  chunk sourcemaps.
- `pnpm analyze:eager`: only `@xterm` is eager in the main window (by design — terminal is the main
  window); settings window has no watched heavy package.
- Build at the limit-setting commit (`ef2432d5`, 2026-07-13) was NOT run: exporting that tree needs
  `git archive`/worktree, which is orchestrator-only. Growth is derived from the manifest diff
  `ef2432d5..HEAD -- app/package.json` instead: the only bundle-relevant dependency added is
  `@cosmos.gl/graph` (renderer ruled by HYLLA §9); sigma was then the renderer.

## Waste removed

1. **Duplicate CodeMirror core** (largest item, ~53 kB gz). `@codemirror/view` 6.43.4 + 6.43.11 and
   `@codemirror/state` 6.7.0 + 6.7.4 were both bundled (also `commands` 6.10.4/6.11.0, `search`
   6.7.1/6.7.2): direct deps resolved to the older versions while `codemirror@6.0.2` (via
   `@uiw/react-codemirror`) resolved the newer. Besides bytes, two `@codemirror/state` instances is a
   known CodeMirror hazard (extension identity checks across instances). Fix:
   `pnpm update @codemirror/view@6.43.11 @codemirror/state@6.7.4 @codemirror/commands@6.11.0 @codemirror/search@6.7.2`
   — raises four `package.json` floors to versions ALREADY in the lockfile. Lockfile delta: zero
   package versions added, 4 removed (only peer-snapshot keys re-keyed). Registry ages at run time:
   389h / 363h / 822h / 457h, none deprecated; `pnpm-workspace.yaml` `minimumReleaseAge: 4320`
   also passed.
2. **Dead sigma renderer stack** (sigma chunk 13.2 kB -> graphology-only chunk; sigma itself was
   already tree-shaken out of production). Deleted, each proven unreferenced:
   - `app/src/features/graph/sigmaSettings.ts` — zero importers (knip + `rg sigmaSettings`: only
     `docs/MVP_DECISIONS_LOG.md` history).
   - `app/src/features/graph/spike/{main.tsx,GraphSpike.tsx,fpsProbe.ts,generateGraph.ts,useFa2Layout.ts}`
     + `app/spike.html` — reachable only from `spike.html`, which is not a `rolldownOptions.input`
     entry (dev-only sigma de-risk spike, superseded by the cosmos.gl ruling). No test/spec/config
     references (`rg 'spike\.html|features/graph/spike'`).
   - deps removed with `pnpm remove`: `sigma`, `@react-sigma/core`, `graphology-layout-forceatlas2`
     (only the spike imported them), `@tauri-apps/plugin-process` (zero JS importers; the Rust
     `tauri-plugin-process` crate in `src-tauri/Cargo.toml` is untouched). `graphology` KEPT:
     `toGraphology.ts` is the live semantic model.
   - `vite.config.ts` manualChunks rule narrowed to `/graphology` -> chunk `graphology`.
3. **knip false positives fixed in config, not by deletion**: `graph/main.tsx`, `kanban/main.tsx`,
   `mobile/main.tsx` (+ `MobileShell.tsx`, `mobileTheme.ts` via it) are HTML entries
   (`graph.html`, `kanban.html`, `mobile.html`); `protocolShim.ts` is a `vite.config.ts` alias
   target; `@fontsource/jetbrains-mono` is referenced by `url()` in `src/styles/fonts.css`. Added as
   entries / ignoreDependencies; knip's redundant-entry and stale-ignore hints applied.

## Capability that explains the remaining growth (lazy, never in an eager window budget)

| chunk | gz | content |
|---|---|---|
| `GraphPage-*` | 128.7 kB | @cosmos.gl/graph 34%, dompurify 11% (cosmos dep), @luma.gl engine/shadertools/core, gl-bench (cosmos), graph feature src |
| `webgl-device-*` | 28.8 kB | @luma.gl/webgl (cosmos renderer device) |
| `webgl-developer-tools-*` | 25.1 kB | @luma.gl/probe.gl dev tools, lazy-imported by luma |
| total | ~182.6 kB | cosmos.gl renderer (HYLLA §9) |

## Not changed, recorded as candidates

- Remaining multi-version packages: 14 `@radix-ui/*` internals (2-3 versions each), `marked`
  16.4.2/17.0.6, `@ai-sdk/provider(-utils)`. A full `pnpm dedupe` probe in a scratch copy moved the
  total by only ~2 kB beyond the CodeMirror fix AND would ADD packages (`@emnapi/runtime`
  1.11.1/1.11.2), so it is not a pure removal and was not applied.
- `@iconify-json/catppuccin/icons.json` whole-set import (`iconResolver` chunk 73.3 kB, lazy):
  terax design mapping any file type to an icon; subsetting risks missing icons — needs its own unit.
- Rolldown `includeDependenciesRecursively` places CodeMirror core (view/state/language) inside the
  `cm-lang-css-*` chunk (122 kB) instead of `codemirror-*`. Byte-neutral naming quirk, not
  duplication.
- knip still reports 99 unused exports + 84 unused exported types (pre-existing, tree-shaken) and
  2 unlisted binaries (`lsof`, `ps` in `tests/e2e/graph-scale.spec.ts`).
