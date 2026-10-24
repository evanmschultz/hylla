# hylla-fixture-monorepo — expected graph per commit

The answer key for ingesting one monorepo as ONE artifact.
Rulings: DL-495 items 1 and 3, DL-494 item 3, DL-348 items 1 and 4, DL-484 item 1, DL-383 item 3.
Plan: `docs/reference/INGEST_FIXES_PLAN_2026-10-04.md` §4 ("A monorepo fixture, red until it
passes"). It stays red until the lanes ingest-parts, bage-lsp-folders, ingest-lsp-per-part and
ingest-external-ids land.

Eight parts in four languages. In each language, one part calls a function in another part, and
that call must become an edge.

## How to read this

**Part.** One directory that its language's own build tool treats as a root (plan, "The neutral
name: part"): a Cargo workspace, a Go module, a JS/TS package with its `tsconfig`, a Python
project. Packages inside a part keep their language's name (`crate`, `package`). Whether a part is
also a graph node is the ingest-parts lane's choice; this key names none.

**Node names.** `path::Name` — a language unit in the file at `path`, relative to the ARTIFACT root
(the repository root), never to the part's root (DL-348 item 4). A test finds a node by (file,
name); the exact id string is whatever `hylla-model` mints.

**Containers.** Each language's own containers, as in the single-language keys: a crate root, a Go
package, an ES module, a Python module and package. `ARTIFACT` is level n and holds all eight
parts. There are no file nodes.

**Edges.** Dependency verbs: `imports`, `calls`, `references`, `implements`, `re_exports`.

**Versions.**

| tag | commit | snapshot |
|---|---|---|
| `v0.1.0` | c1 | 1 |

One commit. A re-ingest of c1 onto itself leaves every node STAY and generates no summary
(DL-485 item 5).

---

## The parts

| part | root | how its tool finds it | server |
|---|---|---|---|
| P1 root Cargo workspace | `.` | `Cargo.toml` with `[workspace]`, members `crates/ledger`, `exclude = ["apps/desktop"]` | rust-analyzer |
| P2 desktop Cargo workspace | `apps/desktop` | its own `Cargo.toml` with an empty `[workspace]`; two levels down, excluded by P1 (the shape of a Tauri app crate) | rust-analyzer |
| P3 Go ledger module | `go/ledger` | `go/ledger/go.mod`, listed by `go/go.work` | gopls |
| P4 Go audit module | `tools/audit` | `tools/audit/go.mod`; no `go.work` above it; reaches P3 by a `replace` | gopls |
| P5 TS money package | `web/money` | `package.json` + `tsconfig.json`, listed by `pnpm-workspace.yaml` | `tsc --lsp` |
| P6 TSX UI package | `web/ui` | the same; depends on P5 as `"@mono/money": "workspace:*"` | `tsc --lsp` |
| P7 Python core project | `python/ledger-core` | `pyproject.toml` | pyright |
| P8 Python API project | `python/ledger-api` | `pyproject.toml`; depends on P7 by path (`[tool.uv.sources]`) | pyright |

Not parts: the root `package.json` (the pnpm workspace root, no code) and `go/go.work` (a
workspace file, not a module).

Measured with the real tools: `go env GOWORK` is `go/go.work` inside P3 and empty inside P4.

## Files outside the parts' code

Every file maps to exactly one part or to a declared non-code route, before any write (plan §4
fix 1). Today a file with no route refuses the whole ingest (DL-383 item 3). Until plan §3 lands,
each file below that has no route goes in the ignore list, and the run names it.

| file | route |
|---|---|
| `LICENSE` | none today (plan decision 3 proposes a declared plain-text route) |
| `logo.svg` | none today (plan decisions 3 and 4) |
| `README.md` | Markdown |
| `Cargo.toml`, `crates/ledger/Cargo.toml`, `apps/desktop/Cargo.toml`, both `pyproject.toml` | TOML |
| `package.json` (three), `web/money/tsconfig.json`, `web/ui/tsconfig.json` | JSON |
| `pnpm-workspace.yaml` | its declared route, if one exists; else the ignore list |
| `go/go.work`, `go/ledger/go.mod`, `tools/audit/go.mod` | their declared route, if one exists; else the ignore list (as in `hylla-fixture-go-v`) |
| `Cargo.lock`, `apps/desktop/Cargo.lock`, `tools/audit/go.sum`, `pnpm-lock.yaml`, both `uv.lock` | the lock-file route: dependency data, READ-ONLY nodes, never summarised (DL-494 item 3) |

`web/ui/src/jsx.d.ts` is TypeScript code in P6: a global `JSX` namespace (type `Element`,
interface `IntrinsicElements`), so the TSX type-checks without a UI library.

---

## c1 — initial (snapshot 1, `v0.1.0`)

### Nodes (all OPEN)

| part | container | units |
|---|---|---|
| P1 | crate root `mono_ledger` (`crates/ledger/src/lib.rs`) | `round_cents` (doc comment) |
| P2 | crate root `mono_desktop` (`apps/desktop/src/lib.rs`) | `total_label` (doc comment) |
| P3 | `package ledger` (`go/ledger/`) | `Post` (doc comment) |
| P4 | `package audit` (`tools/audit/`) | `Matches` (doc comment) |
| P5 | `module web/money/src/index.ts` | `formatCents` (JSDoc) |
| P6 | `module web/ui/src/Price.tsx` | `Price` (JSDoc) |
| P6 | `web/ui/src/jsx.d.ts` | namespace `JSX`, `JSX.Element`, `JSX.IntrinsicElements` |
| P7 | `package ledger_core`, `module ledger_core.rates` | `apply_rate` (docstring) |
| P8 | `package ledger_api`, `module ledger_api.quote` | `quote` (docstring) |
| — | `ARTIFACT` | all eight parts; README |

### Cross-part edges (the point of this fixture)

| from | verb | to | parts |
|---|---|---|---|
| `apps/desktop/src/lib.rs::total_label` | calls | `crates/ledger/src/lib.rs::round_cents` | P2 → P1 |
| `tools/audit/audit.go::Matches` | calls | `go/ledger/ledger.go::Post` | P4 → P3 |
| `package audit` | imports | `package ledger` | P4 → P3 |
| `web/ui/src/Price.tsx::Price` | calls | `web/money/src/index.ts::formatCents` | P6 → P5 |
| `module web/ui/src/Price.tsx` | imports | `formatCents` | P6 → P5 |
| `python/ledger-api/ledger_api/quote.py::quote` | calls | `python/ledger-core/ledger_core/rates.py::apply_rate` | P8 → P7 |
| `module ledger_api.quote` | imports | `apply_rate` | P8 → P7 |

Every part is one end of exactly one cross-part call. The callee parts (P1, P3, P5, P7) make no
cross-part call of their own: P1 cannot depend on the excluded P2 without a cycle, and the other
three mirror it.

**Third party and standard library (no edge; external data with its as-if-ingested id,
DL-484 item 1):** `cmp.Equal` in `Matches` → `github.com/google/go-cmp@v0.7.0` +
`cmp/compare.go::Equal` (gopls answers `cmp/compare.go` line 95 in the module cache, measured);
`fmt.Sprintf`; `format!`, `f64::floor`; `Math.abs`, `Math.trunc`, `String`,
`String.prototype.padStart`. go-cmp is in the local module cache, so the Go checks run with
`GOPROXY=off`.

### What must NOT appear

- A part left out, or ingested as a separate artifact (DL-495 item 3).
- Any stored path id that starts with `/` or holds a machine path (`/Volumes/`, `/Users/`,
  a module cache, a `node_modules` path). In-artifact targets are artifact-relative; external ones
  carry their origin id (plan §4 fix 4).
- A unit in P2 with an empty answer dropped silently. A part whose readiness probe stays empty
  refuses loudly (plan §4 fix 3).
- `Price calls formatCents` recorded as external, or as an edge into `Price.tsx` itself.
- Two `round_cents` nodes. rust-analyzer lists it twice when both workspaces are linked (below);
  it is one unit.

### Measured: what each server answers for the four calls

One server per language, rooted at the repository root, on a bare copy of c1 (no `node_modules`,
no venv), as Hylla's server copy is today (plan §4). Then with the setting the plan's fix declares.

| call | bare copy, no config | with the fix's setting |
|---|---|---|
| P2 → P1 (rust-analyzer) | definition: none; `total_label` is not a workspace symbol (P2 not loaded) | `linkedProjects` = root and `apps/desktop` `Cargo.toml`: → `crates/ledger/src/lib.rs` line 4. `round_cents` is then listed twice, same place |
| P4 → P3 (gopls) | → `go/ledger/ledger.go` line 7, with no config | not needed |
| P6 → P5 (`tsc --lsp`) | → `web/ui/src/Price.tsx` line 1, its own import line: an in-file answer, NOT a resolution | package links (`pnpm install --offline --frozen-lockfile` makes `web/ui/node_modules/@mono/money` → `web/money`): → `web/money/src/index.ts` line 2 |
| P8 → P7 (pyright) | definition: none | `extraPaths` = `python/ledger-core`, `python/ledger-api` through `workspace/configuration`: → `python/ledger-core/ledger_core/rates.py` line 1 |

### Levels (constraints)

- Level 0: `round_cents`, `Post`, `formatCents`, `apply_rate`.
- `level(total_label) > level(round_cents)`; `level(Matches) > level(Post)`;
  `level(Price) > level(formatCents)`; `level(quote) > level(apply_rate)`.
- `ARTIFACT` has the highest level.

### Timing (plan §4 "How we prove it")

- The parts parse in parallel (DL-495 item 3). The node stage takes at most 1.2× the node stage of
  its largest part ingested alone.

### Toolchain checks (all pass on c1, run from the snapshot alone)

- Rust: `cargo check --offline --locked --workspace --all-targets` at the root, and
  `cargo check --offline --locked --all-targets` in `apps/desktop` (cargo 1.98.1).
- Go: `go vet ./...` in `go/ledger` and in `tools/audit`, `gofmt -l` clean (go 1.27.1,
  `GOTOOLCHAIN=local`, `GOPROXY=off`, `GOFLAGS=-mod=readonly`).
- TS: `pnpm install --offline --frozen-lockfile` (pnpm 12.6.0), then `tsc --noEmit` in `web/money`
  and `web/ui` (tsc 7.0.2). `web/ui`'s check reads `web/money/src/index.ts` through the link.
- Python: `uv lock --check --offline` in both projects (uv 0.12.23); `pyright` 0 errors in
  `ledger-core`, and in `ledger-api` against a venv from `uv sync --offline --locked`.
  Control: without that venv, pyright reports `reportMissingImports` for `ledger_core.rates` on
  `quote.py` line 1, so the cross-part import is really checked.

### Not measured

- Whether rust-analyzer shares crate data between linked projects, and its load time with many
  (plan §4 "What it costs").
- What `<span>` in `Price.tsx` resolves to (the local `JSX.IntrinsicElements` is expected).

---

## Doc links

`README.md` has no code spans and no links: no doc-link edges, README nodes only.
