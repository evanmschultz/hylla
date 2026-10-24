# hylla-fixture-ts — expected graph per commit

The answer key for ingest, re-ingest and doc links on this repo.
Rulings: DL-348 items 1-10, DL-217, DL-484 item 4, DL-485 items 1, 4 and 5.

## How to read this

**Node names.** `path::Name` — a language unit in the file at `path`, relative to the artifact
root. A method is `Class.method`. A test finds a node by (file, name), as
`crates/hylla-foundation/tests/containers_ids.rs` does; the exact id string is whatever
`hylla-model` mints.

**Containers.** `module src/x.ts` is the ES module for that file. `ARTIFACT` is the artifact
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
Every STAY and SHIFT node must NOT be re-summarised (DL-485 item 5: only what changed is re-done).

**SHIFT is flagged, not ruled.** Its summary must not be redone. Whether a locator-only move mints
a new uuid is not ruled; a test should report what happened, not fail on it.

**Edges.** Dependency verbs are `imports`, `calls`, `references`, `implements`, `re_exports`
(`DEPENDENCY_VERBS`, `hylla-model/src/edge.rs`). Where the verb for a construct is the language
rule's choice, the key says "a dependency edge" and a test asserts any of them.

**Edge rule (DL-217).** An edge closes when either endpoint REVERSIONs or CLOSEs; if the relation
still exists, a new edge opens. Every edge not listed under a commit, between two STAY nodes, STAYs.

**Every ingest:** pass `LICENSE` in the ignore list. It has no route (`router.rs`,
`unrecognized_extension_has_no_route`) and would otherwise refuse the whole ingest (DL-383 item 3).
`package.json` and `tsconfig.json` take their declared JSON route. They do not change from c1 to c4,
so their nodes STAY on those re-ingests; at c5 `package.json`'s version moves to `0.2.0`.

**Orchestrator rulings for the fixtures (plan §8, "Ruled by the orchestrator (fixtures)").**
- **R1, qualified spans:** a qualified code span is sent to the server AS the qualified query where
  the server answers one (rust-analyzer does, measured). A server that does not uses a declared
  per-language rule deriving the module or package from the result's file. Whether `tsc --lsp`
  answers qualified queries is not measured here. An unqualified span with several exact-name
  results stays ambiguous: no edge. Every span in this README is unqualified except
  `Catalog.total` (a method under its class, matched as before).
- **R2, which links decide a check:** a drift check owed by a code change is decided by the links
  as they stood at the BASE snapshot. A link new in this commit is not checked against this
  commit's change; it is judged on its own.

**Versions.** c1 to c4 have no tag and are addressed by git hash (and snapshot 1-4). c5 is the first
tag, `v0.2.0` (snapshot 5), with `package.json` at `0.2.0`. From c1 to c4 `package.json` says
`0.1.0` with no tag: see the open question under c5.

---

## c1 — initial (snapshot 1)

### Nodes (all OPEN)

| container | units |
|---|---|
| `module src/pricing.ts` | `Priced` (interface), `Priced.priceCents`, `Book` (class), `Book.title`, `Book.unitCents`, `Book.quantity`, `Book.constructor`, `Book.priceCents` |
| `module src/money.ts` | `roundHalfUp`, `formatCents` |
| `module src/tax.ts` | `applyTax` (has a JSDoc comment) |
| `module src/catalog.ts` | `Catalog` (class), `Catalog.items`, `Catalog.add`, `Catalog.count`, `Catalog.subtotal`, `Catalog.total` |
| `module src/even.ts` | `isEven` |
| `module src/odd.ts` | `isOdd` |
| `module src/report.ts` | `renderReport` |
| `module src/legacy.ts` | `legacyTotal` |
| `module src/index.ts` | re-export statements only |
| `ARTIFACT` | all modules above |

Whether field nodes (`Book.title`, `Catalog.items`, ...) exist is the TypeScript unit rule's
choice. Every test below that names a field is skipped when the rule mints none, and says so.

### Dependency edges

| from | verb | to |
|---|---|---|
| `src/tax.ts::applyTax` | calls | `src/money.ts::roundHalfUp` |
| `module src/tax.ts` | imports | `roundHalfUp` |
| `src/catalog.ts::Catalog.total` | calls | `src/tax.ts::applyTax` |
| `src/catalog.ts::Catalog.total` | calls | `src/catalog.ts::Catalog.subtotal` |
| `src/catalog.ts::Catalog.subtotal` | calls | `src/pricing.ts::Priced.priceCents` (the interface member is the LSP definition) |
| `module src/catalog.ts` | imports (type-only) | `Priced`, and imports `applyTax` |
| `src/pricing.ts::Book` | implements | `src/pricing.ts::Priced` |
| `src/even.ts::isEven` | calls | `src/odd.ts::isOdd` |
| `src/odd.ts::isOdd` | calls | `src/even.ts::isEven` |
| `module src/even.ts` and `module src/odd.ts` | imports | each other: an import cycle |
| `src/report.ts::renderReport` | calls | `isEven`, `formatCents`, `Catalog.count`, `Catalog.subtotal`, `Catalog.total` |
| `src/report.ts::renderReport` | references | `Catalog` (parameter type) |
| `src/legacy.ts::legacyTotal` | calls | `Priced.priceCents`; references `Priced` |
| `module src/index.ts` | re_exports | `Catalog`, `legacyTotal`, `formatCents`, `Book`, `Priced`, `renderReport`, `applyTax` |

**Standard library (no edge; kept as external data with its as-if-ingested id, DL-484 item 1):**
`Math.floor` (roundHalfUp), `Math.abs`, `Math.trunc`, `String`, `String.prototype.padStart`
(formatCents), `Array.prototype.reduce`, `Array.prototype.push`, `Array.prototype.join`; from c2
`Math.max`. These are calls from code, resolved by the server's definition request (one location
each), not doc spans. In a doc span (R1), a bare `max` returns several exact names and stays
ambiguous (no edge, counted); a qualified `Math.max` resolves through the qualified query (or the
declared TypeScript rule) to one `ExternalLink`.

### Levels (DL-348 item 2; constraints, not absolute numbers)

- Level 0: `roundHalfUp`, `formatCents`, `Priced`, `Priced.priceCents`.
- `level(applyTax) > level(roundHalfUp)`.
- `level(Catalog.total) > level(applyTax)` and `> level(Catalog.subtotal)`.
- `level(renderReport) > level(Catalog.total)`, `> level(formatCents)`, `> level(isEven)`.
- `isEven` and `isOdd` are one strongly connected component: one enrichment unit, equal level
  (SPEC INV-093). The ingest must terminate.
- `ARTIFACT` has the highest level.

---

## c2 — `roundHalfUp` body changed (snapshot 2)

Change: `return Math.max(0, Math.floor(x + 0.5));`. Nothing else changes.
Behaviour: `applyTax(-1000, 10)` was `-1100`, is now `0`.

| word | nodes |
|---|---|
| REVERSION (re-summarise) | `src/money.ts::roundHalfUp` (own bytes) · `src/tax.ts::applyTax` (callee) · `Catalog.total` (callee) · `renderReport` (callee) · `module src/index.ts` (re-exports `applyTax`, `Catalog`, `renderReport`) · `module src/money.ts`, `module src/tax.ts`, `Catalog`, `module src/catalog.ts`, `module src/report.ts` (a child re-versioned) · `ARTIFACT` |
| SHIFT (must NOT re-summarise) | `src/money.ts::formatCents` (the line above it grew) |
| STAY (must NOT re-summarise) | `Priced`, `Priced.priceCents`, `Book` and its members, `module src/pricing.ts` · `Catalog.add`, `Catalog.count`, `Catalog.subtotal`, `Catalog.items` · `isEven`, `isOdd`, `module src/even.ts`, `module src/odd.ts` · `legacyTotal`, `module src/legacy.ts` · every README node · every config node |
| OPEN / CLOSE | none |

**Edges.** Close and reopen: every edge with a REVERSION endpoint, e.g. `applyTax calls
roundHalfUp`, `Catalog.total calls applyTax`, `Catalog.total calls Catalog.subtotal`, all of
`renderReport`'s calls, all seven `index` re-exports, and every `contains` edge out of a
REVERSION container. STAY: `isEven <-> isOdd`, `Book implements Priced`,
`Catalog.subtotal calls Priced.priceCents`, `legacyTotal calls Priced.priceCents`.

**The incremental proof.** Count summaries generated in this re-ingest: exactly the REVERSION
set above, no more. `formatCents` (a changed sibling in the same file) must not be one of them.

---

## c3 — add a file, rename a function (snapshot 3)

Changes:
- New file `src/discount.ts`: `applyDiscount` (JSDoc) calls `roundHalfUp`.
- `formatCents` renamed `formatMoney` (same body); callers updated in `report.ts` and `index.ts`.
- `Catalog.total` now takes a 10% bulk discount at three or more items.
- `catalog.ts` gains one import line at the top.

| word | nodes |
|---|---|
| OPEN | `module src/discount.ts`, `src/discount.ts::applyDiscount`, `src/money.ts::formatMoney` |
| CLOSE | `src/money.ts::formatCents` (stays in history at snapshots 1-2) |
| REVERSION (re-summarise) | `Catalog.total` (own bytes) · `Catalog`, `module src/catalog.ts` · `renderReport` (own bytes) · `module src/report.ts` · `module src/money.ts` (child set changed) · `module src/index.ts` · `ARTIFACT` |
| SHIFT (must NOT re-summarise) | `Catalog.add`, `Catalog.count`, `Catalog.subtotal`, `Catalog.items` (the import line above them) |
| STAY (must NOT re-summarise) | `roundHalfUp` (gains a caller; callers never re-version a callee) · `applyTax`, `module src/tax.ts` · all of `pricing.ts` · `isEven`, `isOdd` and their modules · `legacyTotal`, `module src/legacy.ts` · every README node · every config node |

Every OPEN node is summarised too (it has no summary yet). `formatMoney` is a new path id, so it
is summarised fresh; carrying `formatCents`'s summary across a rename is not ruled.

**Edges.**
- OPEN: `applyDiscount calls roundHalfUp` · `module src/discount.ts imports roundHalfUp` ·
  `Catalog.total calls applyDiscount` · `Catalog.total calls Catalog.count` ·
  `module src/catalog.ts imports applyDiscount` · `renderReport calls formatMoney` ·
  `module src/report.ts imports formatMoney` ·
  `index re_exports applyDiscount` · `index re_exports formatMoney` · `contains` for each OPEN node.
- CLOSE, no replacement: `renderReport calls formatCents` · `module src/report.ts imports
  formatCents` · `index re_exports formatCents` · `module src/money.ts contains formatCents`.

---

## c4 — move a function, delete a file, fix the doc (snapshot 4)

Changes:
- `roundHalfUp` moves from `src/money.ts` to the top of `src/tax.ts` (identical bytes).
- `src/discount.ts` now imports it from `./tax`.
- `src/legacy.ts` is deleted; `index.ts` drops its re-export.
- `applyTax`'s JSDoc now says a refund becomes zero.
- README fixed to match the code.

| word | nodes |
|---|---|
| OPEN | `src/tax.ts::roundHalfUp` |
| CLOSE | `src/money.ts::roundHalfUp` (history: snapshots 1-3) · `module src/legacy.ts`, `src/legacy.ts::legacyTotal` (history: snapshots 1-3) |
| REVERSION (re-summarise) | `applyTax` (callee moved; JSDoc changed) · `module src/tax.ts` · `applyDiscount` (callee moved) · `module src/discount.ts` · `Catalog.total` · `Catalog` · `module src/catalog.ts` · `renderReport` · `module src/report.ts` · `module src/money.ts` (child removed) · `module src/index.ts` · `ARTIFACT` · README sections that changed (see doc links) |
| SHIFT (must NOT re-summarise) | `src/money.ts::formatMoney` (the function above it left) |
| STAY (must NOT re-summarise) | all of `pricing.ts` · `Catalog.add`, `Catalog.count`, `Catalog.subtotal`, `Catalog.items` · `isEven`, `isOdd` and their modules · every config node |

`src/tax.ts::roundHalfUp` must end with a summary. Generating it again or carrying it over by
identical bytes is not ruled.

**Edges.**
- OPEN: `applyTax calls tax.ts::roundHalfUp` · `applyDiscount calls tax.ts::roundHalfUp` ·
  `module src/discount.ts imports tax.ts::roundHalfUp` · `module src/tax.ts contains roundHalfUp`.
- CLOSE, no replacement: every edge into `money.ts::roundHalfUp` · `module src/tax.ts imports
  roundHalfUp` (tax no longer imports anything) · `legacyTotal calls Priced.priceCents` ·
  `legacyTotal references Priced` · `module src/legacy.ts imports Priced` · `index re_exports
  legacyTotal` · `ARTIFACT contains module src/legacy.ts`.

### History checks after c4 (DL-485 item 4)

- A query with no version, snapshot or hash returns no `legacyTotal`, no `formatCents`, no
  `money.ts::roundHalfUp`.
- At c1's hash (snapshot 1): `legacyTotal`, `formatCents` and `money.ts::roundHalfUp` are there,
  each with the edges listed under c1.
- At c3's hash: `legacyTotal` and `money.ts::roundHalfUp` are there; `formatCents` is not.
- No row was deleted: every node and edge ever opened still exists with a closed or open window.

---

## c5 — valid patterns that are not best practice (snapshot 5, `v0.2.0`)

DL-495 item 1; plan §2 "How we prove it". Each pattern carries a one-line source comment naming the
best-practice alternative. `tsc --noEmit -p tsconfig.json` is clean (tsc 7.0.2).

| pattern | where |
|---|---|
| `export * as tax from "./tax"` | `src/index.ts` |
| default and named re-exports from one module: `export { default as renderBadge, makeBadge, type Badge } from "./badge"` | `src/index.ts` |
| an `export *` barrel: `export * from "./even"` | `src/index.ts` |
| a default-exported function, `renderBadge` | `src/badge.ts` |
| declaration merging: two `export interface Badge` declarations | `src/badge.ts` |

`src/receipt.ts` imports `isEven`, `renderBadge` and `tax` from `./index`, so each call goes
through one of the re-export forms above.

### Window words

| word | nodes |
|---|---|
| OPEN | `module src/badge.ts`: BOTH `Badge` interface declarations, `Badge.kind`, `Badge.cents`, `makeBadge`, `renderBadge` · `module src/receipt.ts`: `receipt` |
| REVERSION (re-summarise) | `module src/index.ts` (three statements and three comments added; the old lines keep their bytes) · `ARTIFACT` · the version node in `package.json` |
| STAY (must NOT re-summarise) | every other c4 node, including `applyTax`, `formatMoney`, `isEven` (they gain callers) · README · `tsconfig.json` |
| SHIFT / CLOSE | none (the old re-export statements move down, but they are not units) |

### Dependency edges (all OPEN)

| from | verb | to |
|---|---|---|
| `src/badge.ts::renderBadge` | calls | `src/badge.ts::makeBadge` · `src/money.ts::formatMoney` · `src/tax.ts::applyTax` |
| `src/badge.ts::makeBadge` | references | `Badge`: BOTH declarations (the server answers two locations, see below) |
| `src/receipt.ts::receipt` | calls | `src/badge.ts::renderBadge` (through the `default as` rename) · `src/tax.ts::applyTax` (through the `export * as tax` namespace) · `src/even.ts::isEven` (through the `export *` barrel). Each edge lands on the DEFINITION, never on `src/index.ts` |
| `module src/badge.ts` | imports | `formatMoney`, `applyTax` |
| `module src/receipt.ts` | imports | `isEven`, `renderBadge`, `tax` from `module src/index.ts` (whether the edge lands on the index module or on each definition is the import rule's choice; a test reports which) |
| `module src/index.ts` | re_exports | `renderBadge`, `makeBadge`, `Badge` (type only) · `isEven` through the barrel · `module src/tax.ts` as the namespace `tax` |

### What must NOT appear

- A `calls` edge from `receipt` that ends in `src/index.ts`.
- The re-export of `renderBadge` counted as a second match. `workspace/symbol "renderBadge"`
  returns the function (`src/badge.ts` line 18) and the `index.ts` re-export (line 2, kind
  variable); a re-export resolves through to its definition, as for Rust `pub use`.
- One `Badge` declaration dropped: both are nodes, and the merged type is both.

### Measured (`tsc --lsp`, tsc 7.0.2, on the staged c5 tree)

- From `src/receipt.ts`: `renderBadge` → `src/badge.ts` line 18; `tax.applyTax` → `src/tax.ts`
  line 9; `tax` → `src/tax.ts` (the module); `isEven` → `src/even.ts` line 3.
- `export * from "./even"` → `src/even.ts`; `export * as tax` → `src/tax.ts`.
- `workspace/symbol "Badge"` lists two interfaces, lines 5 and 9. Definition of the `Badge` in
  `makeBadge`'s return type → BOTH, `src/badge.ts` lines 5 and 9.

### Levels (constraints)

- `level(makeBadge) > level(Badge)`; `level(renderBadge) > level(makeBadge)`, `> level(applyTax)`,
  `> level(formatMoney)`; `level(receipt) > level(renderBadge)`, `> level(isEven)`.

### Expected warnings (plan §2 step 5)

- Shipped rule list: `export * from "./even"` → one `export * from` barrel warning.
- Not in the shipped list yet: `export * as`, the default re-export rename, the default export,
  declaration merging. Whether each gets a rule is for the ingest-pattern-warnings lane (DL-495
  item 1).

### Open questions this commit raises (not ruled)

- **Two declarations, one name.** Both `Badge` interfaces share `src/badge.ts::Badge`. The key
  requires a node each (no byte may be lost, DL-348 item 7); how their path ids differ is not ruled.
- **A definition answer with two locations.** The key asks for one edge per location. Whether that
  is the rule, or a declared per-server rule picks one, is not ruled.
- **A version with no tag.** DL-496 item 2: a query "at version X" resolves to the earliest git hash
  carrying X. If "carrying" means the manifest's version, `0.1.0` resolves to c1. If it means a
  release tag, `0.1.0` has no answer and fails loud. This fixture tells the two apart; the test
  records which one Hylla does.

### History and version checks (DL-485 item 4)

- No version, snapshot or hash: the c5 view, with `receipt`.
- At `v0.2.0`: same as the open-window view. At c4's hash: no `badge.ts` or `receipt.ts` nodes.
- At version `0.1.0`: see the open question above.

---

## Doc links (answer key seed, DL-485 item 1)

All links come from `README.md`. Verbs from `docs/reference/DOC_LINKING_PLAN_2026-10-04.md` §1e:
`documents` (doc → code), `links-to` (doc → doc). "file holder" = that file's `file.Source`
holder.

### c1, c2, c3 (README unchanged)

| from section | link or span | expected |
|---|---|---|
| `# hylla-fixture-ts` | — | none |
| `## Money` | `roundHalfUp` | documents `src/money.ts::roundHalfUp` |
| `## Money` | `formatCents` | documents `src/money.ts::formatCents` (c1, c2); zero matches at c3: no edge, counted unresolved |
| `## Money` | `[src/money.ts](src/money.ts)` | documents file holder `src/money.ts` |
| `## Tax` | `applyTax` | documents `src/tax.ts::applyTax` |
| `## Tax` | `[src/tax.ts](src/tax.ts)` | documents file holder `src/tax.ts` |
| `## Tax` | `applyTax(-1000, 10)`, `-1100` | not candidates; counted |
| `## Totals` | `Catalog.total` | documents `src/catalog.ts::Catalog.total` |
| `## Totals` | `renderReport` | documents `src/report.ts::renderReport` |
| `## Totals` | `[Tax](#tax)` | links-to `README.md` section `Tax` |

### c4 and c5 (README edited at c4; unchanged at c5)

| from section | link or span | expected |
|---|---|---|
| `## Money` | `formatMoney` | documents `src/money.ts::formatMoney` |
| `## Money` | `[src/money.ts](src/money.ts)` | documents file holder `src/money.ts` |
| `## Tax` | `applyTax` | documents `src/tax.ts::applyTax` |
| `## Tax` | `roundHalfUp` | documents `src/tax.ts::roundHalfUp` (exactly one match now) |
| `## Tax` | `[src/tax.ts](src/tax.ts)` | documents file holder `src/tax.ts` |
| `## Tax` | `applyTax(-1000, 10)`, `0` | not candidates; counted |
| `## Totals` | `Catalog.total`, `applyDiscount`, `renderReport` | documents each |
| `## Totals` | `[Tax](#tax)` | links-to `README.md` section `Tax` |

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
| c2 | `## Money` | `src/money.ts::roundHalfUp` | own bytes changed | `Matches` ("rounds half up" still holds) | **true**: it now also clamps a negative result to 0 |
| c2 | `## Money` | file holder `src/money.ts` | own bytes changed | `Matches` | true (same change) |
| c3 | `## Money` | `src/money.ts::formatCents` | closed (renamed `formatMoney`); the row names the closure | **`Drifted`**: the section names a function that no longer exists | — (a drifted doc's summary is not redone) |
| c3 | `## Money` | file holder `src/money.ts` | own bytes changed (the rename) | **`Drifted`** (same reason) | — |
| c3 | `## Totals` | `src/catalog.ts::Catalog.total` | own bytes changed | **`Drifted`**: "taxes the subtotal" leaves out the 10% bulk discount at three or more items | — |
| c3 | `## Totals` | `src/report.ts::renderReport` | own bytes changed (calls `formatMoney`) | `Matches` | false |
| c4 | `## Money` | `src/money.ts::roundHalfUp` (a base link: c3's section names it) | closed (moved to `src/tax.ts`); the row names the closure | `Matches`: the c4 section no longer names `roundHalfUp` or places it in `src/money.ts` | false (the section re-versioned at c4 and is re-summarised anyway) |
| c4 | `## Money` | file holder `src/money.ts` | own bytes changed (`roundHalfUp` left the file) | `Matches` | false (the section re-versioned at c4 and is re-summarised for its own change anyway) |
| c4 | `## Tax` | file holder `src/tax.ts` | own bytes changed (`roundHalfUp` arrived; the JSDoc changed) | `Matches` | false (as above) |

**No row (planted negatives).**
- c2: `## Tax` → `applyTax` (changed only through its callee; `src/tax.ts` bytes unchanged);
  `## Totals` → `Catalog.total`, `renderReport` (changed only through callees).
- c3: `## Tax` → `applyTax` and file holder `src/tax.ts`: unchanged.
- c4: `## Money` → `formatMoney` and `## Totals` → `applyDiscount`: new link at c4, not checked
  against c4's change (R2; c3's README names neither). `## Tax` → `applyTax`: own bytes equal
  (only its JSDoc changed, outside the span). `## Tax` → `src/tax.ts::roundHalfUp`: new link at
  c4, not checked against c4's change (R2; its path id is also new).
- c5: no row. Every README link's end keeps its own bytes; c5 changes only new files, `index.ts`
  and `package.json`, none of them linked. The span `applyTax` still resolves to one definition:
  `workspace/symbol "applyTax"` at c5 returns one result, `src/tax.ts` line 9 (measured). The
  namespace `tax` is not a workspace symbol (query `tax`: no exact-name result, measured).

**Resolution at c4.** The README changed at c4, so each open `drifted` record on it owes a re-check
against the new section (plan 2d). All three c3 records return `Matches` and move to **`fixed`**,
each naming the README change. None is cleared any other way.

**Known blind spot (benchmark item).** At c2 the README's false sentence is in `## Tax`
("Refunds pass through: ... is -1100"), but `applyTax`'s own bytes did not change, so the
deterministic trigger owes no row there. Only a judged link (`realizes` from `roundHalfUp` to
`## Tax`, or `judged-documents`) can surface it. Record whether it was found.

**In-code doc drift.** From c2 to c3, `applyTax`'s JSDoc ("A negative amount ... stays negative")
is false. It is fixed at c4.
