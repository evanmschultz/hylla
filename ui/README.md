# `ui/` — Wails + SolidJS + Astro Desktop Shell (Hylla)

The `ui/` subtree is the Hylla desktop app: a Wails v2 host (`ui/main.go`)
that embeds the Astro+SolidJS frontend at `ui/frontend/dist/` via `//go:embed`
and exposes Go services to JS through in-process method bindings. Structure
mirrors `tillsyn/main/ui/` — copy-and-adapt from that working pattern.

## Run

Two mage targets wrap the Wails CLI. **Run from the project root**, not from
inside `ui/` (mage looks for `magefile.go` in cwd and the magefile lives at
`polyglot-foundation/magefile.go`):

- `mage uiDev` — hot-reload Wails+Astro dev loop. Starts `wails dev` inside
  `ui/`, which launches the Astro dev server on `http://localhost:4348`,
  builds the Go host with the `wails` build tag, and opens a native WebView
  window with live-reload wired to both sides. Use this for day-to-day FE
  development.
- `mage uiBuild` — production binary. Runs `wails build` inside `ui/`,
  emitting `ui/build/bin/Hylla.app/Contents/MacOS/Hylla` on macOS. Embeds
  the built Astro output and links against the pinned `github.com/wailsapp/wails/v2`
  module — no external Wails runtime needed at launch.

Prerequisites (one-time):
- `wails` (Wails v2 CLI) on `$PATH` — installed via `go install github.com/wailsapp/wails/v2/cmd/wails@latest`
- `pnpm` 10+ on `$PATH`
- `go mod tidy` from project root to pull `wails`, `pelletier/go-toml/v2`, `magefile/mage/mg`
- `cd ui/frontend && pnpm install && pnpm approve-builds` (pick esbuild + sharp)

## Wiring (in-process Go bindings)

The FE talks to Go through in-process Wails bindings, NOT through MCP. Wails'
codegen walks the methods on the `App` struct in `ui/main.go` and emits
JS-side wrapper functions reachable from the browser as
`window.go.main.App.<MethodName>`.

Current bindings (milestone 1):

- `App.Ping() string` — minimal connectivity check returning `"pong from hylla wails host"`.
- `App.ListDrops() ([]DropDTO, error)` — reads every cascade.drop record under
  `.ta/cascade/drops/drop_*/drop.toml` and returns a flat DropDTO slice sorted
  by `drop_number`. Read-only; no mutations.

`DropDTO` is the JS-friendly wire-format projection of a cascade.drop record;
see `ui/types.go` for the full field list. The ambient TypeScript declaration
in `ui/frontend/src/types/wails.d.ts` pins the shape on the JS side.

## Testing

- **Frontend unit / integration**: `cd ui/frontend && pnpm test:unit` (vitest)
- **Frontend E2E**: `cd ui/frontend && pnpm test:e2e` (playwright against the
  Astro dev server at `http://localhost:4348`; window.go is stubbed per-test).
  See `ui/frontend/playwright.config.ts` + `ui/frontend/tests/smoke.spec.ts`.
- **Go-host tests**: `mage testPkg github.com/evanmschultz/hylla/ui` —
  exercises the binding-helper functions (drop-file parsing, nonNil helper).

## Milestones

This subtree lands in incremental milestones; each is reviewable on its own
before the next starts.

- **Milestone 1 (current)**: Wails window opens, FE calls `App.ListDrops()`,
  rendering the 8 historical cascade drops as a plain list. Playwright smoke
  verifies the page renders.
- **Milestone 2 (planned)**: per-drop detail view + navigation between drops.
  Real-data reads via `App.GetDrop(id)`.
- **Milestone 3 (planned)**: planner-node + droplet tree rendering under each
  drop. QA twin records inline.

Replace `web/templates_embed/` (the ta-team mockup) with this subtree's
production viewer once milestone 3 ships.
