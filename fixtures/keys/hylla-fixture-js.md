# hylla-fixture-js — expected graph per commit

The answer key for ingest, re-ingest and doc links on this repo.
Rulings: DL-348 items 1-10, DL-217, DL-484 item 4, DL-485 items 1, 4 and 5.

It mirrors `hylla-fixture-ts` on purpose, so the two languages can be compared row for row.
The differences are JavaScript's: no interfaces (a base class instead), `.js` import specifiers,
types only in JSDoc, and the TypeScript server reading JavaScript through `jsconfig.json`.

## How to read this

**Node names.** `path::Name` — a language unit in the file at `path`, relative to the artifact
root. A method is `Class.method`. A test finds a node by (file, name), as
`crates/hylla-foundation/tests/it/containers_ids.rs` does; the exact id string is whatever
`hylla-model` mints.

**Containers.** `module src/x.js` is the ES module for that file. `ARTIFACT` is the artifact
node (level n). There are no file nodes (DL-348 item 2).

**Window words** (one per node, per commit):

| word | meaning |
|---|---|
| OPEN | a new path id appears; its first window opens at this snapshot |
| CLOSE | the path id has no open node at this snapshot; the old row stays, queryable in history |
| REVERSION | same path id; the old uuid's window closes and a new uuid opens (own bytes changed, or a dependency changed, DL-217) |
| STAY | same uuid, window still open; nothing it depends on changed |
| SHIFT | bytes identical but at a new byte offset in its file (a sibling above it changed size) |

**Re-summarise.** In enrichment mode, every OPEN and REVERSION node must get a new summary.
Every STAY and SHIFT node must NOT be re-summarised (DL-485 item 5).

**SHIFT is flagged, not ruled.** Its summary must not be redone. Whether a locator-only move mints
a new uuid is not ruled; a test should report what happened, not fail on it.

**Edges.** Dependency verbs are `imports`, `calls`, `references`, `implements`, `re_exports`
(`DEPENDENCY_VERBS`, `hylla-model/src/edge.rs`). Where the verb for a construct is the language
rule's choice, the key says "a dependency edge" and a test asserts any of them.

**Edge rule (DL-217).** An edge closes when either endpoint REVERSIONs or CLOSEs; if the relation
still exists, a new edge opens. Every edge not listed under a commit, between two STAY nodes, STAYs.

**Every ingest:** pass `LICENSE` in the ignore list (no route; it would refuse the whole ingest,
DL-383 item 3). `package.json` and `jsconfig.json` do not change from c1 to c4, so their nodes STAY
on those re-ingests; at c5 `package.json`'s version moves to `0.2.0` and `jsconfig.json` gains
`"jsx": "preserve"`.

**Orchestrator rulings for the fixtures (plan §8, "Ruled by the orchestrator (fixtures)").**
- **R1, qualified spans:** a qualified code span is sent to the server AS the qualified query where
  the server answers one (rust-analyzer does, measured). A server that does not uses a declared
  per-language rule deriving the module or package from the result's file. Whether `tsc --lsp`
  answers qualified queries for JavaScript is not measured here. An unqualified span with several
  exact-name results stays ambiguous: no edge. Every span in this README is unqualified except
  `Catalog.total` (a method under its class, matched as before).
- **R2, which links decide a check:** a drift check owed by a code change is decided by the links
  as they stood at the BASE snapshot. A link new in this commit is not checked against this
  commit's change; it is judged on its own.

**Versions.** c1 to c4 have no tag and are addressed by git hash (and snapshot 1-4). c5 is the first
tag, `v0.2.0` (snapshot 5), with `package.json` at `0.2.0`. From c1 to c4 `package.json` says
`0.1.0` with no tag: the same open question as `hylla-fixture-ts` c5 ("A version with no tag").

---

## c1 — initial (snapshot 1)

### Nodes (all OPEN)

| container | units |
|---|---|
| `module src/pricing.js` | `Priced` (base class), `Priced.priceCents` (throws), `Book` (class), `Book.constructor`, `Book.priceCents` |
| `module src/money.js` | `roundHalfUp`, `formatCents` |
| `module src/tax.js` | `applyTax` (has a JSDoc comment) |
| `module src/catalog.js` | `Catalog` (class), `Catalog.constructor`, `Catalog.add`, `Catalog.count`, `Catalog.subtotal`, `Catalog.total` |
| `module src/even.js` | `isEven` |
| `module src/odd.js` | `isOdd` |
| `module src/report.js` | `renderReport` |
| `module src/legacy.js` | `legacyTotal` |
| `module src/index.js` | re-export statements only |
| `ARTIFACT` | all modules above |

### Dependency edges

| from | verb | to |
|---|---|---|
| `src/tax.js::applyTax` | calls | `src/money.js::roundHalfUp` |
| `module src/tax.js` | imports | `roundHalfUp` |
| `src/catalog.js::Catalog.total` | calls | `src/tax.js::applyTax`, `src/catalog.js::Catalog.subtotal` |
| `src/catalog.js::Catalog.subtotal` | calls | `src/pricing.js::Priced.priceCents` (JSDoc types `items` as `Priced[]`) |
| `module src/catalog.js` | imports | `Priced` (used only in JSDoc), `applyTax` |
| `src/pricing.js::Book` | a dependency edge (extends) | `src/pricing.js::Priced` |
| `src/pricing.js::Book.priceCents` | overrides | `Priced.priceCents` (whether an edge is minted is the JS rule's choice) |
| `src/even.js::isEven` | calls | `src/odd.js::isOdd` |
| `src/odd.js::isOdd` | calls | `src/even.js::isEven` |
| `module src/even.js` and `module src/odd.js` | imports | each other: an import cycle |
| `src/report.js::renderReport` | calls | `isEven`, `formatCents`, `Catalog.count`, `Catalog.subtotal`, `Catalog.total` |
| `src/report.js::renderReport` | references | `Catalog` (JSDoc parameter type) |
| `src/legacy.js::legacyTotal` | calls | `Priced.priceCents`; references `Priced` |
| `module src/index.js` | re_exports | `Catalog`, `legacyTotal`, `formatCents`, `Book`, `Priced`, `renderReport`, `applyTax` |

**Standard library (no edge; external data with its as-if-ingested id, DL-484 item 1):**
`Math.floor`, `Math.abs`, `Math.trunc`, `String`, `String.prototype.padStart`,
`Array.prototype.reduce`, `Array.prototype.push`, `Array.prototype.join`, `Error`; from c2
`Math.max`. These are calls from code, resolved by the server's definition request (one location
each), not doc spans. In a doc span (R1), a bare `max` returns several exact names and stays
ambiguous (no edge, counted); a qualified `Math.max` resolves through the qualified query (or the
declared JavaScript rule) to one `ExternalLink`.

### Levels (constraints)

- Level 0: `roundHalfUp`, `formatCents`, `Priced`, `Priced.priceCents`.
- `level(applyTax) > level(roundHalfUp)`; `level(Catalog.total) > level(applyTax)`;
  `level(renderReport) > level(Catalog.total)`.
- `isEven` and `isOdd`: one strongly connected component, one enrichment unit (SPEC INV-093).
- `ARTIFACT` has the highest level.

---

## c2 — `roundHalfUp` body changed (snapshot 2)

Change: `return Math.max(0, Math.floor(x + 0.5));`. Measured: `applyTax(-1000, 10)` was `-1100`,
is now `0`.

| word | nodes |
|---|---|
| REVERSION (re-summarise) | `roundHalfUp` · `applyTax` · `Catalog.total` · `renderReport` · `module src/index.js` · `module src/money.js`, `module src/tax.js`, `Catalog`, `module src/catalog.js`, `module src/report.js` · `ARTIFACT` |
| SHIFT (must NOT re-summarise) | `src/money.js::formatCents` |
| STAY (must NOT re-summarise) | all of `pricing.js` · `Catalog.constructor`, `Catalog.add`, `Catalog.count`, `Catalog.subtotal` · `isEven`, `isOdd` and their modules · `legacyTotal` and its module · every README node · every config node |
| OPEN / CLOSE | none |

**Edges.** Close and reopen every edge with a REVERSION endpoint (`applyTax calls roundHalfUp`,
`Catalog.total`'s calls, `renderReport`'s calls, all seven `index` re-exports, `contains` out of
REVERSION containers). STAY: `isEven <-> isOdd`, `Book extends Priced`,
`Catalog.subtotal calls Priced.priceCents`, `legacyTotal calls Priced.priceCents`.

**The incremental proof.** Summaries generated in this re-ingest = the REVERSION set, exactly.

---

## c3 — add a file, rename a function (snapshot 3)

Changes: new `src/discount.js` (`applyDiscount`, JSDoc, calls `roundHalfUp`); `formatCents`
renamed `formatMoney`; `Catalog.total` takes a 10% bulk discount at three or more items;
`catalog.js` gains one import line at the top.

| word | nodes |
|---|---|
| OPEN | `module src/discount.js`, `src/discount.js::applyDiscount`, `src/money.js::formatMoney` |
| CLOSE | `src/money.js::formatCents` (history: snapshots 1-2) |
| REVERSION (re-summarise) | `Catalog.total` · `Catalog` · `module src/catalog.js` · `renderReport` · `module src/report.js` · `module src/money.js` · `module src/index.js` · `ARTIFACT` |
| SHIFT (must NOT re-summarise) | `Catalog.constructor`, `Catalog.add`, `Catalog.count`, `Catalog.subtotal` |
| STAY (must NOT re-summarise) | `roundHalfUp` · `applyTax`, `module src/tax.js` · all of `pricing.js` · `isEven`, `isOdd` and their modules · `legacyTotal` and its module · every README node · every config node |

**Edges.**
- OPEN: `applyDiscount calls roundHalfUp` · `module src/discount.js imports roundHalfUp` ·
  `Catalog.total calls applyDiscount` · `Catalog.total calls Catalog.count` ·
  `module src/catalog.js imports applyDiscount` · `renderReport calls formatMoney` ·
  `module src/report.js imports formatMoney` · `index re_exports applyDiscount`, `formatMoney`.
- CLOSE, no replacement: `renderReport calls formatCents` · `module src/report.js imports
  formatCents` · `index re_exports formatCents` · `module src/money.js contains formatCents`.

---

## c4 — move a function, delete a file, fix the doc (snapshot 4)

Changes: `roundHalfUp` moves to the top of `src/tax.js` (identical bytes); `discount.js` imports it
from `./tax.js`; `src/legacy.js` deleted and dropped from `index.js`; `applyTax`'s JSDoc now says a
refund becomes zero; README fixed.

| word | nodes |
|---|---|
| OPEN | `src/tax.js::roundHalfUp` |
| CLOSE | `src/money.js::roundHalfUp` (history: 1-3) · `module src/legacy.js`, `src/legacy.js::legacyTotal` (history: 1-3) |
| REVERSION (re-summarise) | `applyTax` · `module src/tax.js` · `applyDiscount` · `module src/discount.js` · `Catalog.total` · `Catalog` · `module src/catalog.js` · `renderReport` · `module src/report.js` · `module src/money.js` · `module src/index.js` · `ARTIFACT` · changed README sections |
| SHIFT (must NOT re-summarise) | `src/money.js::formatMoney` |
| STAY (must NOT re-summarise) | all of `pricing.js` · `Catalog.constructor`, `Catalog.add`, `Catalog.count`, `Catalog.subtotal` · `isEven`, `isOdd` and their modules · every config node |

**Edges.** OPEN: `applyTax calls tax.js::roundHalfUp`, `applyDiscount calls tax.js::roundHalfUp`,
`module src/discount.js imports tax.js::roundHalfUp`. CLOSE, no replacement: every edge into
`money.js::roundHalfUp`; `module src/tax.js imports roundHalfUp`; every edge of `legacyTotal` and
`module src/legacy.js`; `index re_exports legacyTotal`.

### History checks after c4 (DL-485 item 4)

- No version, snapshot or hash: no `legacyTotal`, no `formatCents`, no `money.js::roundHalfUp`.
- At c1's hash: all three are there with their c1 edges. At c3's hash: `legacyTotal` and
  `money.js::roundHalfUp` are there, `formatCents` is not.
- No row was deleted.

---

## c5 — valid patterns that are not best practice (snapshot 5, `v0.2.0`)

DL-495 item 1; plan §2 "How we prove it". Each pattern carries a one-line source comment naming the
best-practice alternative. `tsc --noEmit -p jsconfig.json` is clean (tsc 7.0.2), and
`import("./src/index.js")` runs in node 26.10.0.

| pattern | where |
|---|---|
| `export * as tax from "./tax.js"` | `src/index.js` |
| default and named re-exports from one module: `export { default as renderBadge, BADGE_KIND } from "./badge.js"` | `src/index.js` |
| an `export *` barrel: `export * from "./even.js"` | `src/index.js` |
| a default-exported function, `renderBadge` | `src/badge.js` |
| JavaScript's declaration merging: `renderBadge.kind = "badge"` merges a property into the function | `src/badge.js` line 15 |
| JSX in a `.js` file: `<Label text={...} />` | `src/view.js` line 12; `jsconfig.json` gains `"jsx": "preserve"` |

`src/view.js` imports from `./index.js`, so each call goes through one of the re-export forms.
`index.js` does not re-export `view.js`, so node can still import the package without a JSX step.

Positive control for the type check: a staged copy with `renderBadge("cents", 10)` inside the JSX
fails `tsc` with TS2345 at `src/view.js(12,38)`; the restored copy passes. So tsc reads inside the
JSX of a `.js` file.

### Window words

| word | nodes |
|---|---|
| OPEN | `module src/badge.js`: `renderBadge`, `BADGE_KIND` (and the statement `renderBadge.kind = ...` if the JavaScript unit rule mints statement nodes) · `module src/view.js`: `Label`, `BadgeView` |
| REVERSION (re-summarise) | `module src/index.js` (three statements and three comments added; the old lines keep their bytes) · `ARTIFACT` · the version node in `package.json` · the `jsconfig.json` node holding `compilerOptions` |
| STAY (must NOT re-summarise) | every other c4 node, including `applyTax`, `formatMoney`, `isEven` (they gain callers) · README |
| SHIFT / CLOSE | none, apart from any `jsconfig.json` node below `compilerOptions` (it moves down one line) |

### Dependency edges (all OPEN)

| from | verb | to |
|---|---|---|
| `src/badge.js::renderBadge` | calls | `src/money.js::formatMoney` · `src/tax.js::applyTax` |
| `src/badge.js::renderBadge`, `src/badge.js::BADGE_KIND` | references | `renderBadge.kind`, defined on `src/badge.js` line 15, a line no declaration covers (see open questions) |
| `src/view.js::BadgeView` | calls | `src/badge.js::renderBadge` (through the `default as` rename) · `src/tax.js::applyTax` (through `export * as tax`) · `src/even.js::isEven` (through the barrel). Each edge lands on the DEFINITION, never on `src/index.js` |
| `src/view.js::BadgeView` | a dependency edge (a JSX element calls its component) | `src/view.js::Label` |
| `module src/badge.js` | imports | `formatMoney`, `applyTax` |
| `module src/view.js` | imports | `isEven`, `renderBadge`, `tax` from `module src/index.js` (the import rule's choice of target, as in TS) |
| `module src/index.js` | re_exports | `renderBadge`, `BADGE_KIND` · `isEven` through the barrel · `module src/tax.js` as the namespace `tax` |

### What must NOT appear

- A refusal, a plain-text fallback or a tree-sitter `ERROR` node for `src/view.js`. JSX is valid
  in a `.js` file; tree-sitter's JavaScript grammar parses it.
- A `calls` edge from `BadgeView` that ends in `src/index.js`.
- A second exact-name match for `renderBadge` from the `index.js` re-export (it resolves through to
  the definition, as for Rust `pub use`).

### Measured (`tsc --lsp`, tsc 7.0.2, on the staged c5 tree)

- From `src/view.js`: `renderBadge` → `src/badge.js` line 10; `tax.applyTax` → `src/tax.js`
  line 13; `isEven` → `src/even.js` line 7; `Label` → `src/view.js` line 4.
- `workspace/symbol "renderBadge"`: the function (`src/badge.js` line 10) and the `index.js`
  re-export (line 2, kind variable). `workspace/symbol "kind"`: a property at `src/badge.js`
  line 15. The definition of `renderBadge.kind` in `BADGE_KIND` → line 15.
- `export * from "./even.js"` → `src/even.js`. `export * as tax` → `src/tax.js` line 2 (its
  first statement, after a JSDoc line; TypeScript answered the module's line 1 for the same form).

### Levels (constraints)

- `level(renderBadge) > level(applyTax)`, `> level(formatMoney)`; `level(BadgeView) >
  level(renderBadge)`, `> level(isEven)`, `> level(Label)`.

### Expected warnings (plan §2 step 5)

- Shipped rule list: `export * from "./even.js"` → one `export * from` barrel warning.
- Not in the shipped list yet: `export * as`, the default re-export rename, the default export, the
  merged property, JSX in `.js`. Whether each gets a rule is for the ingest-pattern-warnings lane
  (DL-495 item 1).

### Open questions this commit raises (not ruled)

- **An answer on a line no unit covers.** `renderBadge.kind` is defined by an assignment statement.
  The edge may land on the enclosing `module src/badge.js`, or the answer may be counted as unmapped
  and reported. It is never dropped silently (no silent caps). A test reports which.
- **A version with no tag:** as in `hylla-fixture-ts` c5.

### History and version checks (DL-485 item 4)

- No version, snapshot or hash: the c5 view, with `BadgeView`.
- At `v0.2.0`: same as the open-window view. At c4's hash: no `badge.js` or `view.js` nodes.

---

## Doc links (answer key seed, DL-485 item 1)

All from `README.md`. Verbs: `documents` (doc → code), `links-to` (doc → doc).

### c1, c2, c3 (README unchanged)

| from section | link or span | expected |
|---|---|---|
| `## Money` | `roundHalfUp` | documents `src/money.js::roundHalfUp` |
| `## Money` | `formatCents` | documents `src/money.js::formatCents` (c1, c2); zero matches at c3: no edge, counted |
| `## Money` | `[src/money.js](src/money.js)` | documents file holder `src/money.js` |
| `## Tax` | `applyTax` | documents `src/tax.js::applyTax` |
| `## Tax` | `[src/tax.js](src/tax.js)` | documents file holder `src/tax.js` |
| `## Tax` | `applyTax(-1000, 10)`, `-1100` | not candidates; counted |
| `## Totals` | `Catalog.total` | documents `src/catalog.js::Catalog.total` |
| `## Totals` | `renderReport` | documents `src/report.js::renderReport` |
| `## Totals` | `[Tax](#tax)` | links-to `README.md` section `Tax` |

### c4 and c5 (README edited at c4; unchanged at c5)

| from section | link or span | expected |
|---|---|---|
| `## Money` | `formatMoney`; `[src/money.js]` | documents `src/money.js::formatMoney`; file holder `src/money.js` |
| `## Tax` | `applyTax`, `roundHalfUp`; `[src/tax.js]` | documents `src/tax.js::applyTax`, `src/tax.js::roundHalfUp`; file holder `src/tax.js` |
| `## Totals` | `Catalog.total`, `applyDiscount`, `renderReport`; `[Tax](#tax)` | documents each; links-to section `Tax` |

### Drift (owed rows by the deterministic trigger, F16), with the expected check outcome

One row per owed check: the doc section, one link, one change. A check is owed when the linked
end's own bytes changed against its open version at the base snapshot, or its path id closed,
whether or not the doc changed too. A link from or to a path id that did not exist at the base owes none.
"Own bytes" is the unit's
`region_hash`. A JSDoc block is a `comment` sibling before the declaration in tree-sitter, outside
the unit's span, so a JSDoc edit alone is not an own-bytes change. `summary_stale` is the verdict's
flag (F17): whether the change made the section's summary wrong. A doc's first summary is built
with its linked code's summaries in context (plan §1e, F15), so a behaviour change in the linked
code can make it stale even when the doc's own sentence still holds.

| commit | row on | linked end | trigger | expected verdict | `summary_stale` |
|---|---|---|---|---|---|
| c2 | `## Money` | `src/money.js::roundHalfUp` | own bytes changed | `Matches` ("rounds half up" still holds) | **true**: it now also clamps a negative result to 0 |
| c2 | `## Money` | file holder `src/money.js` | own bytes changed | `Matches` | true (same change) |
| c3 | `## Money` | `src/money.js::formatCents` | closed (renamed `formatMoney`); the row names the closure | **`Drifted`**: the section names a function that no longer exists | — (a drifted doc's summary is not redone) |
| c3 | `## Money` | file holder `src/money.js` | own bytes changed (the rename) | **`Drifted`** (same reason) | — |
| c3 | `## Totals` | `src/catalog.js::Catalog.total` | own bytes changed | **`Drifted`**: "taxes the subtotal" leaves out the 10% bulk discount at three or more items | — |
| c3 | `## Totals` | `src/report.js::renderReport` | own bytes changed (calls `formatMoney`) | `Matches` | false |
| c4 | `## Money` | `src/money.js::roundHalfUp` (a base link: c3's section names it) | closed (moved to `src/tax.js`); the row names the closure | `Matches`: the c4 section no longer names `roundHalfUp` or places it in `src/money.js` | false (the section re-versioned at c4 and is re-summarised anyway) |
| c4 | `## Money` | file holder `src/money.js` | own bytes changed (`roundHalfUp` left the file) | `Matches` | false (the section re-versioned at c4 and is re-summarised for its own change anyway) |
| c4 | `## Tax` | file holder `src/tax.js` | own bytes changed (`roundHalfUp` arrived; the JSDoc changed) | `Matches` | false (as above) |

**No row (planted negatives).**
- c2: `## Tax` → `applyTax`, `## Totals` → `Catalog.total`, `renderReport`: changed only through
  callees.
- c3: `## Tax` → `applyTax` and file holder `src/tax.js`: unchanged.
- c4: `## Money` → `formatMoney` and `## Totals` → `applyDiscount`: new link at c4, not checked
  against c4's change (R2; c3's README names neither). `## Tax` → `applyTax`: own bytes equal
  (only its JSDoc changed, outside the span). `## Tax` → `src/tax.js::roundHalfUp`: new link at
  c4, not checked against c4's change (R2; its path id is also new).
- c5: no row. Every README link's end keeps its own bytes; c5 changes only new files, `index.js`
  and the config files, none of them linked. `workspace/symbol "applyTax"` at c5 still returns one
  result, `src/tax.js` line 13 (measured).

**Resolution at c4.** The README changed at c4, so each open `drifted` record on it owes a re-check
against the new section (plan 2d). All three c3 records return `Matches` and move to **`fixed`**,
each naming the README change. None is cleared any other way.

**Known blind spot (benchmark item).** At c2 the false sentence is in `## Tax`, whose target
`applyTax` did not change its own bytes. Only a judged link can surface it. Record whether it was
found. `applyTax`'s JSDoc is also false from c2 to c3, fixed at c4.
