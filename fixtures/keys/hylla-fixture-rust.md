# hylla-fixture-rust — expected graph per commit

The answer key for ingest, re-ingest and doc links on this repo.
Rulings: DL-348 items 1-10, DL-217, DL-484 item 4, DL-485 items 1, 4 and 5.

It mirrors `hylla-fixture-ts` row for row, in Rust: a trait instead of an interface, `pub use`
re-exports in the crate root, and a module cycle (`even` and `odd` `use` each other).

## How to read this

**Node names.** `path::Name` — a language unit in the file at `path`, relative to the artifact
root. A method is `Type::method`. A test finds a node by (file, name); the exact id string is
whatever `hylla-model` mints.

**Containers.** `mod money` is the module in `src/money.rs`. `crate root` is `src/lib.rs` (crate
`hylla_fixture_rust`). `impl Catalog` and `impl Priced for Book` are listed as containers only if
the Rust unit rule mints impl nodes; if it attaches methods to the type instead, read
"`impl Catalog`" as "`Catalog`". `ARTIFACT` is level n. If the Rust rule makes the crate root the
artifact-level node, `crate root` and `ARTIFACT` are one node. There are no file nodes.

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

**Edges.** Dependency verbs: `imports`, `calls`, `references`, `implements`, `re_exports`
(`DEPENDENCY_VERBS`). An edge closes when either endpoint REVERSIONs or CLOSEs; if the relation
still exists, a new one opens (DL-217). Unlisted edges between two STAY nodes STAY.

**Every ingest:** pass `LICENSE` in the ignore list (no route; it would refuse the whole ingest,
DL-383 item 3). `Cargo.toml` takes the TOML route; `Cargo.lock` takes the declared lock-file route
(dependency data).

**One third-party dependency (DL-484 item 1):** `itoa = "=1.0.18"`, a leaf crate with no
dependencies of its own, locked in `Cargo.lock` with its checksum. It is in the local cargo
registry cache, so the fixture builds with `--offline --locked`. It never changes across the four
commits. Its items are outside the artifact: no edge, no stub node, external data only.

**As-if-ingested id of a third-party item** (DL-484 item 1; plan §1b and fork F25, rec a): the
package's registry coordinate and locked version, `crates.io/itoa@1.0.18`, plus the path id Hylla
would mint ingesting that package, taken from rust-analyzer's definition location. Measured:
`itoa::Buffer` → `itoa-1.0.18/src/lib.rs` line 72, so `src/lib.rs::Buffer`; `Buffer::new` →
line 98 (`src/lib.rs::Buffer::new`); `format` → line 106 (`src/lib.rs::Buffer::format`). Which
part fills the `@<branch>` slot is F25's to rule; the test compares the id Hylla mints for this
package with the one it stored.

**A `pub use` re-export is not a second match (orchestrator ruling).** rust-analyzer's
`workspace/symbol` returns the re-export in `src/lib.rs` as a second exact-name result for every
re-exported item (measured at c1: `apply_tax`, `format_cents`, `render_report`, `Catalog` each come
back twice, once at the definition and once at the `pub use` line). A re-export result resolves
through to its definition and does not count as a second match. So every Rust key below stays a
single match: `apply_tax` documents `src/tax.rs::apply_tax`, never "ambiguous". The doc-link
plan's server table carries this rule for rust-analyzer.

**Orchestrator rulings for the fixtures (plan §8, "Ruled by the orchestrator (fixtures)").**
- **R1, qualified spans:** a qualified code span is sent to the server AS the qualified query.
  rust-analyzer answers a path-qualified `workspace/symbol` query directly (measured: exactly one
  result each for `itoa::Buffer` and `units::celsius_to_fahrenheit`). An unqualified span with
  several exact-name results stays ambiguous: no edge.
- **R2, which links decide a check:** a drift check owed by a code change is decided by the links
  as they stood at the BASE snapshot. A link new in this commit is not checked against this
  commit's change; it is judged on its own.

**Versions.**

| tag | commit | snapshot |
|---|---|---|
| `v0.1.0` | c1 | 1 |
| (hash only) | c2 | 2 |
| `v0.2.0` | c3 | 3 |
| (hash only) | c4 | 4 |

---

## c1 — initial (snapshot 1, `v0.1.0`)

### Nodes (all OPEN)

| container | units |
|---|---|
| `mod pricing` | trait `Priced`, `Priced::price_cents` (signature), struct `Book` (fields `title`, `unit_cents`, `quantity`), `impl Priced for Book`, `Book::price_cents` |
| `mod money` | `round_half_up`, `format_cents` (writes the dollars with `itoa::Buffer`) |
| `mod tax` | `apply_tax` (has a doc comment) |
| `mod catalog` | struct `Catalog` (field `items`, `#[derive(Default)]`), `impl Catalog`, `Catalog::new`, `Catalog::add`, `Catalog::count`, `Catalog::subtotal`, `Catalog::total` |
| `mod even` | `is_even` |
| `mod odd` | `is_odd` |
| `mod report` | `render_report` |
| `mod legacy` | `legacy_total` (has a doc comment) |
| `crate root` | the `mod` items and the `pub use` re-exports |
| `ARTIFACT` | everything |

### Dependency edges

| from | verb | to |
|---|---|---|
| `src/tax.rs::apply_tax` | calls | `src/money.rs::round_half_up` |
| `mod tax` | imports (`use`) | `round_half_up` |
| `src/catalog.rs::Catalog::total` | calls | `apply_tax`, `Catalog::subtotal` |
| `src/catalog.rs::Catalog::subtotal` | calls | `Priced::price_cents` (trait method through `dyn Priced`) |
| `src/catalog.rs::Catalog::new` | calls | the derived `Default::default` of struct `Catalog`: **in the artifact**. rust-analyzer's definition for `Self::default()` is the `Default` in `#[derive(Default)]`, `src/catalog.rs` line 4 (measured). Not external data, no as-if-ingested id. The edge lands on struct `Catalog`, the item the derive belongs to; the attribute line sits just before tree-sitter's `struct_item` span, so a test also reports which node the LSP pass mapped line 4 to |
| struct `Catalog` | references | `Priced` (field type `Vec<Box<dyn Priced>>`) |
| `impl Priced for Book` / `Book` | implements | `Priced` |
| `src/even.rs::is_even` | calls | `src/odd.rs::is_odd` |
| `src/odd.rs::is_odd` | calls | `src/even.rs::is_even` |
| `mod even` and `mod odd` | imports | each other: a module cycle |
| `src/report.rs::render_report` | calls | `is_even`, `format_cents`, `Catalog::count`, `Catalog::subtotal`, `Catalog::total`; references `Catalog` |
| `src/legacy.rs::legacy_total` | calls | `Priced::price_cents`; references `Priced` |
| `crate root` | re_exports | `Catalog`, `legacy_total`, `format_cents`, `Book`, `Priced`, `render_report`, `apply_tax` |

**Standard library (no edge; external data with its as-if-ingested id, DL-484 item 1):**
`f64::floor`, `i64::abs`, `format!`, `Iterator::map`, `Iterator::sum`, `Vec::push`, `Vec::len`,
`[String]::join`; from c2 `std::cmp::max`.
These are calls from code, resolved by the server's definition request (one location each), not
doc spans. In a doc span (R1), a bare `max` returns several exact names and stays ambiguous (no
edge, counted); `std::cmp::max` goes as the qualified query and resolves to one `ExternalLink`.

**Third party (no edge; external data with its as-if-ingested id):** `format_cents` (from c3
`format_money`) calls `itoa::Buffer::new` and `itoa::Buffer::format`: ids
`crates.io/itoa@1.0.18` + `src/lib.rs::Buffer::new` and `src/lib.rs::Buffer::format`.

### Levels (constraints)

- Level 0: `round_half_up`, `format_cents`, `Priced`, `Priced::price_cents`.
- `level(apply_tax) > level(round_half_up)`; `level(Catalog::total) > level(apply_tax)`;
  `level(render_report) > level(Catalog::total)`.
- `is_even` and `is_odd`: one strongly connected component, one enrichment unit (SPEC INV-093).
- `ARTIFACT` has the highest level.

---

## c2 — `round_half_up` body changed (snapshot 2)

Change: `std::cmp::max(0, (x + 0.5).floor() as i64)`. `apply_tax(-1000, 10)` was `-1100`, is `0`.

| word | nodes |
|---|---|
| REVERSION (re-summarise) | `round_half_up` · `apply_tax` · `Catalog::total` · `impl Catalog` · `render_report` · `mod money`, `mod tax`, `mod catalog`, `mod report` · `crate root` (re-exports `apply_tax`, `render_report`) · `ARTIFACT` |
| SHIFT (must NOT re-summarise) | `src/money.rs::format_cents` |
| STAY (must NOT re-summarise) | struct `Catalog` (no method lives inside a Rust struct) · `Catalog::new`, `Catalog::add`, `Catalog::count`, `Catalog::subtotal` · all of `mod pricing` · `is_even`, `is_odd`, `mod even`, `mod odd` · `legacy_total`, `mod legacy` · README · `Cargo.toml`, `Cargo.lock` |
| OPEN / CLOSE | none |

Note the Rust difference from TS: struct `Catalog` STAYs, because its methods live in
`impl Catalog`, not in the struct.

**Edges.** Close and reopen every edge with a REVERSION endpoint. STAY: `is_even <-> is_odd`,
`Book implements Priced`, `Catalog::subtotal calls Priced::price_cents`,
`legacy_total calls Priced::price_cents`.

---

## c3 — add a file, rename a function (snapshot 3, `v0.2.0`)

Changes: new `src/discount.rs` (`apply_discount`, doc comment, calls `round_half_up`);
`format_cents` renamed `format_money`; `Catalog::total` takes a 10% bulk discount at three or more
items; `catalog.rs` gains a `use` line at the top; `lib.rs` adds `mod discount` and re-exports;
`Cargo.toml` and `Cargo.lock` move to version `0.2.0`.

| word | nodes |
|---|---|
| OPEN | `mod discount`, `src/discount.rs::apply_discount`, `src/money.rs::format_money` |
| CLOSE | `src/money.rs::format_cents` (history: 1-2) |
| REVERSION (re-summarise) | `Catalog::total` · `impl Catalog` · `mod catalog` · `render_report` · `mod report` · `mod money` · `crate root` · `ARTIFACT` · the version nodes in `Cargo.toml` and `Cargo.lock` |
| SHIFT (must NOT re-summarise) | struct `Catalog`, `Catalog::new`, `Catalog::add`, `Catalog::count`, `Catalog::subtotal` |
| STAY (must NOT re-summarise) | `round_half_up` · `apply_tax`, `mod tax` · all of `mod pricing` · `is_even`, `is_odd` and their modules · `legacy_total`, `mod legacy` · README |

**Edges.** OPEN: `apply_discount calls round_half_up` · `mod discount imports round_half_up` ·
`Catalog::total calls apply_discount`, `Catalog::count` · `mod catalog imports apply_discount` ·
`render_report calls format_money` · `mod report imports format_money` ·
`crate root re_exports apply_discount`, `format_money`.
CLOSE, no replacement: `render_report calls format_cents` · `mod report imports format_cents` ·
`crate root re_exports format_cents` · `mod money contains format_cents`.

---

## c4 — move a function, delete a file, fix the doc (snapshot 4, hash only)

Changes: `round_half_up` moves to the top of `src/tax.rs` (identical bytes; `tax.rs` drops its
`use`); `discount.rs` uses `crate::tax::round_half_up`; `src/legacy.rs` deleted, with its `mod` and
`pub use` lines; `apply_tax`'s doc comment now says a refund becomes zero; README fixed.

| word | nodes |
|---|---|
| OPEN | `src/tax.rs::round_half_up` |
| CLOSE | `src/money.rs::round_half_up` (history: 1-3) · `mod legacy`, `src/legacy.rs::legacy_total` (history: 1-3) |
| REVERSION (re-summarise) | `apply_tax` · `mod tax` · `apply_discount` · `mod discount` · `Catalog::total` · `impl Catalog` · `mod catalog` · `render_report` · `mod report` · `mod money` · `crate root` · `ARTIFACT` · changed README sections |
| SHIFT (must NOT re-summarise) | `src/money.rs::format_money` |
| STAY (must NOT re-summarise) | struct `Catalog`, `Catalog::new`, `Catalog::add`, `Catalog::count`, `Catalog::subtotal` · all of `mod pricing` · `is_even`, `is_odd` and their modules · `Cargo.toml`, `Cargo.lock` |

**Edges.** OPEN: `apply_tax calls tax.rs::round_half_up` · `apply_discount calls
tax.rs::round_half_up` · `mod discount imports tax.rs::round_half_up`. CLOSE, no replacement:
every edge into `money.rs::round_half_up`; `mod tax imports round_half_up`; every edge of
`legacy_total` and `mod legacy`; `crate root re_exports legacy_total`.

### History and version checks (DL-485 item 4)

- No version, snapshot or hash: no `legacy_total`, `format_cents` or `money.rs::round_half_up`.
- At `v0.1.0`: `round_half_up` is the c1 body (no `max`); `format_cents` and `legacy_total` exist.
- At c2's hash: `round_half_up` has the c2 body; still `format_cents`.
- At `v0.2.0`: `format_money` and `apply_discount` exist; `format_cents` does not;
  `money.rs::round_half_up` and `legacy_total` do.
- At c4's hash (latest): matches the open-window view.
- No row was deleted.

---

## Doc links (answer key seed, DL-485 item 1)

All from `README.md`. Verbs: `documents` (doc → code), `links-to` (doc → doc).

### c1, c2, c3 (README unchanged)

| from section | link or span | expected |
|---|---|---|
| `## Money` | `round_half_up` | documents `src/money.rs::round_half_up` |
| `## Money` | `format_cents` | documents `src/money.rs::format_cents` (c1, c2); zero matches at c3: no edge, counted |
| `## Money` | `itoa::Buffer` (third-party item) | sent as the qualified query `itoa::Buffer` (R1); rust-analyzer returns exactly one result (measured), outside the artifact: one `ExternalLink` with `as_ingested_id` = `crates.io/itoa@1.0.18` + `src/lib.rs::Buffer`; no edge. (The bare last segment `Buffer` returns nothing under workspace scope, measured; it is not what is asked.) |
| `## Money` | `[src/money.rs](src/money.rs)` | documents file holder `src/money.rs` |
| `## Tax` | `apply_tax` | documents `src/tax.rs::apply_tax` |
| `## Tax` | `[src/tax.rs](src/tax.rs)` | documents file holder `src/tax.rs` |
| `## Tax` | `apply_tax(-1000, 10)`, `-1100` | not candidates; counted |
| `## Totals` | `Catalog::total` | documents `src/catalog.rs::Catalog::total` |
| `## Totals` | `render_report` | documents `src/report.rs::render_report` |
| `## Totals` | `[Tax](#tax)` | links-to `README.md` section `Tax` |

### c4 (README edited)

| from section | link or span | expected |
|---|---|---|
| `## Money` | `format_money`; `itoa::Buffer`; `[src/money.rs]` | documents `src/money.rs::format_money`; `ExternalLink` for `itoa::Buffer` as at c1; file holder `src/money.rs` |
| `## Tax` | `apply_tax`, `round_half_up`; `[src/tax.rs]` | documents `src/tax.rs::apply_tax`, `src/tax.rs::round_half_up`; file holder `src/tax.rs` |
| `## Totals` | `Catalog::total`, `apply_discount`, `render_report`; `[Tax](#tax)` | documents each; links-to section `Tax` |

### Drift (owed rows by the deterministic trigger, F16), with the expected check outcome

One row per owed check: the doc section, one link, one change. A check is owed when the linked
end's own bytes changed against its open version at the base snapshot, or its path id closed,
whether or not the doc changed too. A link from or to a path id that did not exist at the base owes none.
"Own bytes" is the unit's
`region_hash`; a Rust `///` comment is a sibling of the `function_item` in tree-sitter, outside the
unit's span, so a doc-comment edit alone is not an own-bytes change. `summary_stale` is the
verdict's flag (F17): whether the change made the section's summary wrong. A doc's first summary
is built with its linked code's summaries in context (plan §1e, F15), so a behaviour change in the
linked code can make it stale even when the doc's own sentence still holds.

| commit | row on | linked end | trigger | expected verdict | `summary_stale` |
|---|---|---|---|---|---|
| c2 | `## Money` | `src/money.rs::round_half_up` | own bytes changed | `Matches` ("rounds half up" still holds) | **true**: it now also clamps a negative result to 0 |
| c2 | `## Money` | file holder `src/money.rs` | own bytes changed | `Matches` | true (same change) |
| c3 | `## Money` | `src/money.rs::format_cents` | closed (renamed `format_money`); the link names the closure | **`Drifted`**: the section names a function that no longer exists | — (a drifted doc's summary is not redone) |
| c3 | `## Money` | file holder `src/money.rs` | own bytes changed (the rename) | **`Drifted`** (same reason) | — |
| c3 | `## Totals` | `src/catalog.rs::Catalog::total` | own bytes changed | **`Drifted`**: "taxes the subtotal" leaves out the 10% bulk discount at three or more items | — |
| c3 | `## Totals` | `src/report.rs::render_report` | own bytes changed (calls `format_money`) | `Matches` | false |
| c4 | `## Money` | `src/money.rs::round_half_up` (a base link: c3's section names it) | closed (moved to `src/tax.rs`); the row names the closure | `Matches`: the c4 section no longer names `round_half_up` or places it in `src/money.rs` | false (the section re-versioned at c4 and is re-summarised anyway) |
| c4 | `## Money` | file holder `src/money.rs` | own bytes changed (`round_half_up` left the file) | `Matches` | false (the section re-versioned at c4 and is re-summarised for its own change anyway) |
| c4 | `## Tax` | file holder `src/tax.rs` | own bytes changed (`round_half_up` arrived; the doc comment changed) | `Matches` | false (as above) |

**No row (planted negatives).**
- c2: `## Tax` → `apply_tax`, `## Totals` → `Catalog::total`, `render_report`: changed only through
  callees.
- c3: `## Tax` → `apply_tax` and file holder `src/tax.rs`: unchanged.
- c4: `## Money` → `format_money` and `## Totals` → `apply_discount`: new link at c4, not checked
  against c4's change (R2; c3's README names neither). `## Tax` → `apply_tax`: own bytes equal
  (only its `///` comment changed, outside the span). `## Tax` → `src/tax.rs::round_half_up`: new
  link at c4, not checked against c4's change (R2; its path id is also new).
- `itoa::Buffer`: external, never drift-checked.

**Resolution at c4.** The README changed at c4, so each open `drifted` record on it owes a re-check
against the new section (plan 2d). All three c3 records return `Matches` and move to **`fixed`**,
each naming the README change. None is cleared any other way.

**Known blind spot (benchmark item).** At c2 the false sentence is in `## Tax`; `apply_tax`'s own
bytes did not change. Only a judged link can surface it. `apply_tax`'s doc comment is false from c2
to c3, fixed at c4.
