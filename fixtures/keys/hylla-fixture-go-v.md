# hylla-fixture-go-v — expected graph per commit

The answer key for ingest, re-ingest and doc links on this repo.
Rulings: DL-348 items 1-10, DL-217, DL-484 item 4, DL-485 items 1, 4 and 5.

It mirrors `hylla-fixture-ts` row for row, in Go. Go differences:
- Packages are directories. `parity` is one package in two files (`even.go`, `odd.go`).
- Go forbids import cycles, so the cycle is between functions: `IsEven` and `IsOdd` call each
  other across two files of one package.
- `Book` satisfies `Priced` implicitly; `var _ Priced = Book{}` states it in code.
- Go has no re-export syntax. The root package `fixture` re-exports with type aliases and
  package-level function values (`fixture.go`).
- Methods are declared outside the struct, so struct `Catalog` does not change when a method does.
- c5 adds valid Go that is not best practice (DL-495 item 1; plan §2 "How we prove it").

This repo is separate from `evanmschultz/hylla-fixture-go` and `hylla-fixture-go-2`; it shares no
module path with them and depends on nothing.

## How to read this

**Node names.** `path::Name` — a language unit in the file at `path`, relative to the artifact
root. A method is `Type.Method`. A test finds a node by (file, name); the exact id string is
whatever `hylla-model` mints.

**Containers.** `package money` is the directory `money/`. `package fixture` is the root
directory. `ARTIFACT` is level n. There are no file nodes.

**Window words** (one per node, per commit):

| word | meaning |
|---|---|
| OPEN | a new path id appears; its first window opens at this snapshot |
| CLOSE | the path id has no open node at this snapshot; the old row stays, queryable in history |
| REVERSION | same path id; the old uuid's window closes and a new uuid opens (own bytes changed, or a dependency changed, DL-217) |
| STAY | same uuid, window still open; nothing it depends on changed |
| SHIFT | bytes identical but at a new byte offset in its file |

**Re-summarise.** In enrichment mode, every OPEN and REVERSION node must get a new summary.
Every STAY and SHIFT node must NOT be re-summarised (DL-485 item 5).

**SHIFT is flagged, not ruled.** Its summary must not be redone. Whether a locator-only move mints
a new uuid is not ruled; a test reports what happened.

**Edges.** Dependency verbs: `imports`, `calls`, `references`, `implements`, `re_exports`. An edge
closes when either endpoint REVERSIONs or CLOSEs; if the relation still exists, a new one opens
(DL-217). Unlisted edges between two STAY nodes STAY.

**Every ingest:** pass `LICENSE` in the ignore list (no route; it would refuse the whole ingest,
DL-383 item 3). `go.mod` takes its declared route; if the router has none, it goes in the ignore
list too, and the run names which. From c5, `badge/prefix.txt` (read by `//go:embed`) has no route
either and goes in the ignore list beside `LICENSE` (plan decision 3 may give `.txt` a declared
plain-text route; then it ingests as one `plain-text` node). No dependencies, no `go.sum`. `go vet ./...` and `gofmt -l`
are clean on every snapshot (go 1.27.1, `GOTOOLCHAIN=local`).

**Orchestrator rulings for the fixtures (plan §8, "Ruled by the orchestrator (fixtures)").**
- **R1, qualified spans:** a qualified code span is sent to the server AS the qualified query where
  the server answers one (rust-analyzer does, measured). A server that does not uses a declared
  per-language rule deriving the package from the result's file. Every span in this README is
  package-qualified (`money.RoundHalfUp`); gopls with `symbolStyle: Package` returns that form,
  but whether it answers a qualified query directly is not measured here. An unqualified span with
  several exact-name results stays ambiguous: no edge.
- **R2, which links decide a check:** a drift check owed by a code change is decided by the links
  as they stood at the BASE snapshot. A link new in this commit is not checked against this
  commit's change; it is judged on its own.

**Versions.** All four releases are tags on the module root.

| tag | commit | snapshot |
|---|---|---|
| `v0.1.0` | c1 | 1 |
| (hash only) | c2 | 2 |
| `v0.2.0` | c3 | 3 |
| `v0.3.0` | c4 | 4 |
| `v0.4.0` | c5 | 5 |

---

## c1 — initial (snapshot 1, `v0.1.0`)

### Nodes (all OPEN)

| container | units |
|---|---|
| `package pricing` | `Priced` (interface, doc comment), `Priced.PriceCents`, struct `Book`, `var _ Priced = Book{}`, `Book.PriceCents` |
| `package money` | `RoundHalfUp`, `FormatCents` |
| `package tax` | `ApplyTax` (doc comment) |
| `package catalog` | struct `Catalog`, `New`, `Catalog.Add`, `Catalog.Count`, `Catalog.Subtotal`, `Catalog.Total` |
| `package parity` | `IsEven` (in `even.go`), `IsOdd` (in `odd.go`) |
| `package report` | `RenderReport` |
| `package legacy` | `LegacyTotal` (doc comment) |
| `package fixture` | aliases `Book`, `Catalog`, `Priced`; vars `ApplyTax`, `FormatCents`, `LegacyTotal`, `NewCatalog`, `RenderReport` |
| `ARTIFACT` | everything |

### Dependency edges

| from | verb | to |
|---|---|---|
| `tax/tax.go::ApplyTax` | calls | `money/money.go::RoundHalfUp` |
| `package tax` | imports | `package money` |
| `catalog/catalog.go::Catalog.Total` | calls | `ApplyTax`, `Catalog.Subtotal` |
| `catalog/catalog.go::Catalog.Subtotal` | calls | `Priced.PriceCents` (through the interface) |
| struct `Catalog`, `Catalog.Add` | references | `Priced` |
| `Book` | implements | `Priced` (implicit; asserted by `var _ Priced = Book{}`) |
| `parity/even.go::IsEven` | calls | `parity/odd.go::IsOdd` |
| `parity/odd.go::IsOdd` | calls | `parity/even.go::IsEven` |
| `report/report.go::RenderReport` | calls | `parity.IsEven`, `money.FormatCents`, `Catalog.Count`, `Catalog.Subtotal`, `Catalog.Total`; references `Catalog` |
| `legacy/legacy.go::LegacyTotal` | calls | `Priced.PriceCents`; references `Priced` |
| `package fixture` declarations | a dependency edge (re-export by alias or value) | `pricing.Book`, `catalog.Catalog`, `pricing.Priced`, `tax.ApplyTax`, `money.FormatCents`, `legacy.LegacyTotal`, `catalog.New`, `report.RenderReport` |

**Standard library (no edge; external data with its as-if-ingested id, DL-484 item 1):**
`math.Floor`, `fmt.Sprintf`, `strings.Join`, builtins `len`, `append`; from c2 builtin `max`.
These are calls from code, resolved by the server's definition request (one location each), not
doc spans. In a doc span (R1), a bare `max` returns several exact names and stays ambiguous (no
edge, counted); a qualified span such as `math.Floor` resolves through the qualified query (or the
declared Go rule) to one `ExternalLink`.

### Levels (constraints)

- Level 0: `RoundHalfUp`, `FormatCents`, `Priced`, `Priced.PriceCents`.
- `level(ApplyTax) > level(RoundHalfUp)`; `level(Catalog.Total) > level(ApplyTax)`;
  `level(RenderReport) > level(Catalog.Total)`.
- `IsEven` and `IsOdd`: one strongly connected component, one enrichment unit (SPEC INV-093).
  `package parity` sits above both.
- `ARTIFACT` has the highest level.

---

## c2 — `RoundHalfUp` body changed (snapshot 2, hash only)

Change: `return max(0, int64(math.Floor(x+0.5)))`. `ApplyTax(-1000, 10)` was `-1100`, is now `0`.

| word | nodes |
|---|---|
| REVERSION (re-summarise) | `RoundHalfUp` · `ApplyTax` · `Catalog.Total` · `RenderReport` · `package money`, `package tax`, `package catalog`, `package report` · the `fixture` declarations `ApplyTax`, `RenderReport` and `package fixture` · `ARTIFACT` |
| SHIFT (must NOT re-summarise) | `money/money.go::FormatCents` |
| STAY (must NOT re-summarise) | struct `Catalog`, `New`, `Catalog.Add`, `Catalog.Count`, `Catalog.Subtotal` · all of `package pricing` · `IsEven`, `IsOdd`, `package parity` · `LegacyTotal`, `package legacy` · the `fixture` declarations `Book`, `Catalog`, `Priced`, `FormatCents`, `LegacyTotal`, `NewCatalog` · README · `go.mod` |
| OPEN / CLOSE | none |

**Edges.** Close and reopen every edge with a REVERSION endpoint. STAY: `IsEven <-> IsOdd`,
`Book implements Priced`, `Catalog.Subtotal calls Priced.PriceCents`, `LegacyTotal calls
Priced.PriceCents`.

---

## c3 — add a package, rename a function (snapshot 3, `v0.2.0`)

Changes: new package `discount` (`discount/discount.go`: `ApplyDiscount`, doc comment, calls
`money.RoundHalfUp`); `FormatCents` renamed `FormatMoney`; `Catalog.Total` takes a 10% bulk
discount at three or more items; `catalog.go`'s import block gains a line; `fixture.go` re-exports
`ApplyDiscount` and `FormatMoney`.

| word | nodes |
|---|---|
| OPEN | `package discount`, `discount/discount.go::ApplyDiscount`, `money/money.go::FormatMoney`, `fixture` declarations `ApplyDiscount`, `FormatMoney` |
| CLOSE | `money/money.go::FormatCents`, `fixture` declaration `FormatCents` (history: 1-2) |
| REVERSION (re-summarise) | `Catalog.Total` · `package catalog` · `RenderReport` · `package report` · `package money` · `fixture` var declarations `ApplyTax`, `LegacyTotal`, `NewCatalog`, `RenderReport` (gofmt re-aligned them, see note) · `package fixture` · `ARTIFACT` |
| SHIFT (must NOT re-summarise) | struct `Catalog`, `New`, `Catalog.Add`, `Catalog.Count`, `Catalog.Subtotal` (the import line above them) · `fixture` aliases `Book`, `Catalog`, `Priced` |
| STAY (must NOT re-summarise) | `RoundHalfUp` · `ApplyTax`, `package tax` · all of `package pricing` · `IsEven`, `IsOdd`, `package parity` · `LegacyTotal`, `package legacy` · README · `go.mod` |

**gofmt note.** `ApplyDiscount` is the longest name in the `var (...)` block, so gofmt re-aligns
every `=` in it: each var line's bytes change at c3, even where its target did not. Those lines
REVERSION for their own bytes. The `type (...)` block's bytes do not change; its lines move down
because `import` gained a line, so they SHIFT. At c4 the longest name is still `ApplyDiscount`, so
no re-alignment happens then.

**Edges.** OPEN: `ApplyDiscount calls RoundHalfUp` · `package discount imports package money` ·
`Catalog.Total calls ApplyDiscount`, `Catalog.Count` · `package catalog imports package discount`
· `RenderReport calls FormatMoney` · fixture re-exports of `ApplyDiscount`, `FormatMoney`.
CLOSE, no replacement: `RenderReport calls FormatCents` · fixture re-export of `FormatCents` ·
`package money contains FormatCents`.

---

## c4 — move a function, delete a package, fix the doc (snapshot 4, `v0.3.0`)

Changes: `RoundHalfUp` moves into `tax/tax.go` (identical bytes; `tax` now imports `math`, not
`money`); `discount` calls `tax.RoundHalfUp`; `money.go` imports only `fmt` and its package comment
says "prints"; package `legacy` deleted and dropped from `fixture.go`; `ApplyTax`'s doc comment
says a refund becomes zero; README fixed.

| word | nodes |
|---|---|
| OPEN | `tax/tax.go::RoundHalfUp` |
| CLOSE | `money/money.go::RoundHalfUp` (history: 1-3) · `package legacy`, `legacy/legacy.go::LegacyTotal`, `fixture` declaration `LegacyTotal` (history: 1-3) |
| REVERSION (re-summarise) | `ApplyTax` · `package tax` · `ApplyDiscount` · `package discount` · `Catalog.Total` · `package catalog` · `RenderReport` · `package report` · `package money` (comment, imports, child removed) · `fixture` vars `ApplyTax`, `ApplyDiscount`, `RenderReport` (targets re-versioned) · `package fixture` (import and var lines removed) · `ARTIFACT` · changed README sections |
| SHIFT (must NOT re-summarise) | `money/money.go::FormatMoney` · `fixture` aliases `Book`, `Catalog`, `Priced` and vars `FormatMoney`, `NewCatalog` (the `legacy` import line above them left) |
| STAY (must NOT re-summarise) | struct `Catalog`, `New`, `Catalog.Add`, `Catalog.Count`, `Catalog.Subtotal` · all of `package pricing` · `IsEven`, `IsOdd`, `package parity` · `go.mod` |

**Edges.** OPEN: `ApplyTax calls tax.RoundHalfUp` · `ApplyDiscount calls tax.RoundHalfUp` ·
`package discount imports package tax`. CLOSE, no replacement: every edge into
`money.RoundHalfUp`; `package tax imports package money`; `package discount imports package
money`; every edge of `LegacyTotal` and `package legacy`; the fixture re-export of `LegacyTotal`.

### History and version checks (DL-485 item 4)

- No version, snapshot or hash: no `LegacyTotal`, `FormatCents` or `money.RoundHalfUp`.
- At `v0.1.0`: c1 bodies; `FormatCents`, `LegacyTotal`, `money.RoundHalfUp` exist.
- At c2's hash: `RoundHalfUp` has the c2 body; no tag names this state.
- At `v0.2.0`: `FormatMoney`, `ApplyDiscount` exist; `FormatCents` does not.
- At `v0.3.0`: `tax.RoundHalfUp` exists; `money.RoundHalfUp` and `LegacyTotal` do not.
- Version order is `v0.1.0 < v0.2.0 < v0.3.0` by semver, matching snapshot order.
- No row was deleted.

---

## c5 — valid patterns that are not best practice (snapshot 5, `v0.4.0`)

Each pattern carries a one-line source comment naming the best-practice alternative.
`go vet ./...`, `go build ./...` and `gofmt -l` are clean (go 1.27.1, `GOTOOLCHAIN=local`).

| pattern | where |
|---|---|
| blank import `import _ "embed"`, for `//go:embed prefix.txt` | `badge/badge.go` line 6, its first import |
| `_ = x`: `_ = parity.IsEven(int(total))` | `badge/badge.go`, inside `Badge` |
| dot import `. ".../money"`, then a bare `FormatMoney(...)` | `badge/badge.go` |

`badge/badge.go` sorts first among the Go files on purpose: today's readiness probe is the first
imported name of the first file (plan §2), and here that is the blank import.

`fixture.go` re-exports `Badge`. `Badge` is shorter than `ApplyDiscount`, so gofmt re-aligns
nothing: every existing line keeps its bytes (the c5 diff of `fixture.go` is two added lines).

### Window words

| word | nodes |
|---|---|
| OPEN | `package badge` · `badge/badge.go::Badge` · `badge/badge.go::prefix` (package var) · `fixture` var `Badge` |
| REVERSION (re-summarise) | `package fixture` (an import line and a var line added) · `ARTIFACT` |
| SHIFT (must NOT re-summarise) | `fixture` aliases `Book`, `Catalog`, `Priced` and vars `ApplyDiscount`, `ApplyTax`, `FormatMoney`, `NewCatalog`, `RenderReport` (lines added above them) |
| STAY (must NOT re-summarise) | every other c4 node, including `ApplyTax`, `FormatMoney`, `IsEven` (they gain callers) · README · `go.mod` |
| CLOSE | none |

### Dependency edges (all OPEN)

| from | verb | to |
|---|---|---|
| `badge/badge.go::Badge` | calls | `tax/tax.go::ApplyTax` · `parity/even.go::IsEven` (inside `_ = ...`) · `money/money.go::FormatMoney` (unqualified, through the dot import) |
| `badge/badge.go::Badge` | references | `badge/badge.go::prefix` |
| `package badge` | imports | `package money` (the dot import) · `package parity` · `package tax` |
| `package fixture` | imports | `package badge` |
| `fixture` var `Badge` | a dependency edge (re-export by value) | `badge/badge.go::Badge` |

**Standard library (no edge; external data):** the blank import of `embed` resolves to
`$GOROOT/src/embed/embed.go` line 130 (measured). No node, no edge.

### What must NOT appear

- No node and no name use named `_` from `import _ "embed"` or `_ = ...`.
- The c1 node `var _ Priced = Book{}` stays one node, and is never a readiness probe.
- No refusal, and no readiness wait beyond the server's own ready time plus 1 s (plan §2).

### Measured (gopls, `symbolStyle: Package`, on the staged c5 tree)

- `workspace/symbol "_"` returns `pricing._`, the c1 `var _ Priced = Book{}` at
  `pricing/pricing.go` line 15. So a probe keyed on `_` gets an answer from another file.
- Definition on the `_` of `_ "embed"` → `badge/badge.go` line 6, the import itself: an in-file
  answer, which the plan's readiness rule rejects.
- Definition on the `_` of `_ = ...` → none.
- Dot-imported `FormatMoney` → `money/money.go` line 6. `IsEven` inside `_ =` →
  `parity/even.go` line 4. `ApplyTax` → `tax/tax.go` line 12. `prefix` → `badge/badge.go` line 15.

### Levels (constraints)

- `level(Badge) > level(ApplyTax)`, `> level(FormatMoney)`, `> level(IsEven)`, `> level(prefix)`.
- `IsEven` and `IsOdd` stay one strongly connected component.

### Expected warnings (plan §2 step 5)

- Shipped rule list: the dot import → one Go dot-import warning.
- Not in the shipped list yet: the blank import, `_ = x`. Whether each gets a rule is for the
  ingest-pattern-warnings lane (DL-495 item 1).

### History and version checks (DL-485 item 4)

- No version, snapshot or hash: the c5 view, with `package badge`.
- At `v0.4.0`: same as the open-window view. At `v0.3.0`: no `package badge`, no `fixture.Badge`.
- Version order is `v0.1.0 < v0.2.0 < v0.3.0 < v0.4.0` by semver, matching snapshot order.

---

## Doc links (answer key seed, DL-485 item 1)

All from `README.md`. gopls is asked with `symbolStyle: Package`, so spans are written
`pkg.Name` (DOC_LINKING_PLAN F13).

### c1, c2, c3 (README unchanged)

| from section | link or span | expected |
|---|---|---|
| `## Money` | `money.RoundHalfUp` | documents `money/money.go::RoundHalfUp` |
| `## Money` | `money.FormatCents` | documents `money/money.go::FormatCents` (c1, c2); zero matches at c3: no edge, counted |
| `## Money` | `[money/money.go](money/money.go)` | documents file holder `money/money.go` |
| `## Tax` | `tax.ApplyTax` | documents `tax/tax.go::ApplyTax` |
| `## Tax` | `[tax/tax.go](tax/tax.go)` | documents file holder `tax/tax.go` |
| `## Tax` | `ApplyTax(-1000, 10)`, `-1100` | not candidates; counted |
| `## Totals` | `catalog.Catalog.Total` | documents `catalog/catalog.go::Catalog.Total` |
| `## Totals` | `report.RenderReport` | documents `report/report.go::RenderReport` |
| `## Totals` | `[Tax](#tax)` | links-to `README.md` section `Tax` |

### c4 and c5 (README edited at c4; unchanged at c5)

| from section | link or span | expected |
|---|---|---|
| `## Money` | `money.FormatMoney`; file link | documents `money/money.go::FormatMoney`; file holder `money/money.go` |
| `## Tax` | `tax.ApplyTax`, `tax.RoundHalfUp`; file link | documents `tax/tax.go::ApplyTax`, `tax/tax.go::RoundHalfUp`; file holder `tax/tax.go` |
| `## Totals` | `catalog.Catalog.Total`, `discount.ApplyDiscount`, `report.RenderReport`; `[Tax](#tax)` | documents each; links-to section `Tax` |

### Drift (owed rows by the deterministic trigger, F16), with the expected check outcome

One row per owed check: the doc section, one link, one change. A check is owed when the linked
end's own bytes changed against its open version at the base snapshot, or its path id closed,
whether or not the doc changed too. A link from or to a path id that did not exist at the base owes none.
"Own bytes" is the unit's `region_hash`; a Go `//` doc comment is a sibling of the
`function_declaration` in tree-sitter, outside the unit's span. `summary_stale` is the verdict's
flag (F17): whether the change made the section's summary wrong. A doc's first summary is built
with its linked code's summaries in context (plan §1e, F15), so a behaviour change in the linked
code can make it stale even when the doc's own sentence still holds.

| commit | row on | linked end | trigger | expected verdict | `summary_stale` |
|---|---|---|---|---|---|
| c2 | `## Money` | `money/money.go::RoundHalfUp` | own bytes changed | `Matches` ("rounds half up" still holds) | **true**: it now also clamps a negative result to 0 |
| c2 | `## Money` | file holder `money/money.go` | own bytes changed | `Matches` | true (same change) |
| c3 | `## Money` | `money/money.go::FormatCents` | closed (renamed `FormatMoney`); the row names the closure | **`Drifted`**: the section names a function that no longer exists | — (a drifted doc's summary is not redone) |
| c3 | `## Money` | file holder `money/money.go` | own bytes changed (the rename) | **`Drifted`** (same reason) | — |
| c3 | `## Totals` | `catalog/catalog.go::Catalog.Total` | own bytes changed | **`Drifted`**: "taxes the subtotal" leaves out the 10% bulk discount at three or more items | — |
| c3 | `## Totals` | `report/report.go::RenderReport` | own bytes changed (calls `FormatMoney`) | `Matches` | false |
| c4 | `## Money` | `money/money.go::RoundHalfUp` (a base link: c3's section names `money.RoundHalfUp`) | closed (moved to `tax/tax.go`); the row names the closure | `Matches`: the c4 section no longer names `RoundHalfUp` or places it in `money/money.go` | false (the section re-versioned at c4 and is re-summarised anyway) |
| c4 | `## Money` | file holder `money/money.go` | own bytes changed (`RoundHalfUp`, `math` and the old package comment left) | `Matches` | false (the section re-versioned at c4 and is re-summarised for its own change anyway) |
| c4 | `## Tax` | `tax/tax.go::ApplyTax` | own bytes changed (`money.RoundHalfUp(` became `RoundHalfUp(`) | `Matches` | false (as above) |
| c4 | `## Tax` | file holder `tax/tax.go` | own bytes changed | `Matches` | false (as above) |

Go differs from the other four languages at c4: a package-qualified call is inside the function's
bytes, so moving `RoundHalfUp` changes `ApplyTax` and `ApplyDiscount` themselves. In Rust, TS, JS
and Python the call text did not change (only an import line did), so the `ApplyTax` row does not
exist there. `ApplyDiscount`'s own change owes no row in any language: c3's README does not name
it, so its link is new at c4 (R2).

**No row (planted negatives).**
- c2: `## Tax` → `tax.ApplyTax`, `## Totals` → `Catalog.Total`, `RenderReport`: changed only
  through callees.
- c3: `## Tax` → `ApplyTax` and file holder `tax/tax.go`: unchanged.
- c4: `## Money` → `FormatMoney` and `## Totals` → `ApplyDiscount`: new link at c4, not checked
  against c4's change (R2; c3's README names neither, so `ApplyDiscount`'s own-bytes change owes no
  row). `## Tax` → `tax.RoundHalfUp`: new link at c4, not checked against c4's change (R2; its path
  id did not exist at c3 either). `## Totals` → `Catalog.Total`, `RenderReport`: own bytes equal.
- c5: no row. Every README link's end keeps its own bytes; c5 changes only `package badge` and
  `fixture.go`, neither linked.

**Resolution at c4.** The README changed at c4, so each open `drifted` record on it owes a re-check
against the new section (plan 2d). All three c3 records return `Matches` and move to **`fixed`**,
each naming the README change. None is cleared any other way.

**Known blind spot (benchmark item).** At c2 the false sentence is in `## Tax`; `ApplyTax`'s own
bytes did not change. Only a judged link can surface it. `ApplyTax`'s doc comment is false from c2
to c3, fixed at c4.
