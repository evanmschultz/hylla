# hylla-fixture-python — expected graph per commit

The answer key for ingest, re-ingest and doc links on this repo.
Rulings: DL-348 items 1-10, DL-217, DL-484 item 4, DL-485 items 1, 4 and 5.

It mirrors `hylla-fixture-ts` row for row, in Python: an `ABC` subclass instead of an interface,
re-exports in the package `__init__.py`, and a circular import (`even` and `odd` import each other
with `from . import ...`, which Python resolves at call time). Docstrings sit inside a function's
body, so a docstring edit changes that function's bytes.

## How to read this

**Node names.** `path::Name` — a language unit in the file at `path`, relative to the artifact
root. A method is `Class.method`. A test finds a node by (file, name); the exact id string is
whatever `hylla-model` mints.

**Containers.** `module catalog_fixture.money` is `catalog_fixture/money.py`.
`package catalog_fixture` is the package; its `__init__.py` holds the re-exports. `ARTIFACT` is
level n. There are no file nodes.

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
DL-383 item 3). `pyproject.toml` takes the TOML route. No dependencies. The language server on this
host is pyright 1.1.414 (`pyright-langserver`); `pyright` reports 0 errors on every snapshot.

**Orchestrator rulings for the fixtures (plan §8, "Ruled by the orchestrator (fixtures)").**
- **R1, qualified spans:** a qualified code span is sent to the server AS the qualified query where
  the server answers one (rust-analyzer does, measured). A server that does not uses a declared
  per-language rule deriving the module or package from the result's file. Whether pyright answers
  qualified queries is not measured here. An unqualified span with several exact-name results stays
  ambiguous: no edge. Every span in this README is unqualified except `Catalog.total` (a method
  under its class, matched as before).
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
| `module catalog_fixture.pricing` | class `Priced` (ABC, docstring), `Priced.price_cents` (abstract), class `Book`, `Book.__init__`, `Book.price_cents` |
| `module catalog_fixture.money` | `round_half_up`, `format_cents` |
| `module catalog_fixture.tax` | `apply_tax` (docstring) |
| `module catalog_fixture.catalog` | class `Catalog`, `Catalog.__init__`, `Catalog.add`, `Catalog.count`, `Catalog.subtotal`, `Catalog.total` |
| `module catalog_fixture.even` | `is_even` |
| `module catalog_fixture.odd` | `is_odd` |
| `module catalog_fixture.report` | `render_report` |
| `module catalog_fixture.legacy` | `legacy_total` (docstring) |
| `package catalog_fixture` | `__init__.py`: re-export imports and `__all__` |
| `ARTIFACT` | everything |

### Dependency edges

| from | verb | to |
|---|---|---|
| `catalog_fixture/tax.py::apply_tax` | calls | `catalog_fixture/money.py::round_half_up` |
| `module catalog_fixture.tax` | imports | `round_half_up` |
| `catalog_fixture/catalog.py::Catalog.total` | calls | `apply_tax`, `Catalog.subtotal` |
| `catalog_fixture/catalog.py::Catalog.subtotal` | calls | `Priced.price_cents` (items are typed `list[Priced]`) |
| `module catalog_fixture.catalog` | imports | `Priced`, `apply_tax` |
| `Book` | a dependency edge (subclass of an ABC) | `Priced` |
| `catalog_fixture/even.py::is_even` | calls | `catalog_fixture/odd.py::is_odd` (through `odd.is_odd`) |
| `catalog_fixture/odd.py::is_odd` | calls | `catalog_fixture/even.py::is_even` |
| `module catalog_fixture.even` and `module catalog_fixture.odd` | imports | each other: a circular import |
| `catalog_fixture/report.py::render_report` | calls | `is_even`, `format_cents`, `Catalog.count`, `Catalog.subtotal`, `Catalog.total`; references `Catalog` |
| `catalog_fixture/legacy.py::legacy_total` | calls | `Priced.price_cents`; references `Priced` |
| `package catalog_fixture` | re_exports | `Catalog`, `legacy_total`, `format_cents`, `Book`, `Priced`, `render_report`, `apply_tax` |

**Standard library (no edge; external data with its as-if-ingested id, DL-484 item 1):**
`math.floor`, `abc.ABC`, `abc.abstractmethod`, builtins `divmod`, `abs`, `sum`, `len`,
`str.join`, `list.append`; from c2 builtin `max`.
These are calls from code, resolved by the server's definition request (one location each), not
doc spans. In a doc span (R1), a bare `max` returns several exact names and stays ambiguous (no
edge, counted); a qualified `builtins.max` resolves through the qualified query (or the declared
Python rule) to one `ExternalLink`.

### Levels (constraints)

- Level 0: `round_half_up`, `format_cents`, `Priced`, `Priced.price_cents`.
- `level(apply_tax) > level(round_half_up)`; `level(Catalog.total) > level(apply_tax)`;
  `level(render_report) > level(Catalog.total)`.
- `is_even` and `is_odd`: one strongly connected component, one enrichment unit (SPEC INV-093).
- `ARTIFACT` has the highest level.

---

## c2 — `round_half_up` body changed (snapshot 2)

Change: `return max(0, math.floor(x + 0.5))`. Measured: `apply_tax(-1000, 10)` was `-1100`, is `0`.

| word | nodes |
|---|---|
| REVERSION (re-summarise) | `round_half_up` · `apply_tax` · `Catalog.total` · `Catalog` · `render_report` · `module catalog_fixture.money`, `.tax`, `.catalog`, `.report` · `package catalog_fixture` · `ARTIFACT` |
| SHIFT (must NOT re-summarise) | `catalog_fixture/money.py::format_cents` |
| STAY (must NOT re-summarise) | all of `pricing.py` · `Catalog.__init__`, `Catalog.add`, `Catalog.count`, `Catalog.subtotal` · `is_even`, `is_odd` and their modules · `legacy_total` and its module · README · `pyproject.toml` |
| OPEN / CLOSE | none |

**Edges.** Close and reopen every edge with a REVERSION endpoint. STAY: `is_even <-> is_odd`,
`Book -> Priced`, `Catalog.subtotal calls Priced.price_cents`, `legacy_total calls
Priced.price_cents`.

---

## c3 — add a file, rename a function (snapshot 3, `v0.2.0`)

Changes: new `catalog_fixture/discount.py` (`apply_discount`, docstring, calls `round_half_up`);
`format_cents` renamed `format_money`; `Catalog.total` takes a 10% bulk discount at three or more
items; `catalog.py` gains an import line at the top; `__init__.py` re-exports change;
`pyproject.toml` moves to version `0.2.0`.

| word | nodes |
|---|---|
| OPEN | `module catalog_fixture.discount`, `catalog_fixture/discount.py::apply_discount`, `catalog_fixture/money.py::format_money` |
| CLOSE | `catalog_fixture/money.py::format_cents` (history: 1-2) |
| REVERSION (re-summarise) | `Catalog.total` · `Catalog` · `module catalog_fixture.catalog` · `render_report` · `module catalog_fixture.report` · `module catalog_fixture.money` · `package catalog_fixture` · `ARTIFACT` · the version node in `pyproject.toml` |
| SHIFT (must NOT re-summarise) | `Catalog.__init__`, `Catalog.add`, `Catalog.count`, `Catalog.subtotal` |
| STAY (must NOT re-summarise) | `round_half_up` · `apply_tax`, `module catalog_fixture.tax` · all of `pricing.py` · `is_even`, `is_odd` and their modules · `legacy_total` and its module · README |

**Edges.** OPEN: `apply_discount calls round_half_up` · `module .discount imports round_half_up` ·
`Catalog.total calls apply_discount`, `Catalog.count` · `module .catalog imports apply_discount` ·
`render_report calls format_money` · `module .report imports format_money` ·
`package re_exports apply_discount`, `format_money`.
CLOSE, no replacement: `render_report calls format_cents` · `module .report imports format_cents`
· `package re_exports format_cents` · `module .money contains format_cents`.

---

## c4 — move a function, delete a file, fix the doc (snapshot 4, hash only)

Changes: `round_half_up` moves to `catalog_fixture/tax.py` above `apply_tax`, with `import math`
(identical function bytes); `money.py` loses `import math`; `discount.py` imports from `.tax`;
`legacy.py` deleted and dropped from `__init__.py`; `apply_tax`'s docstring now says a refund
becomes zero; README fixed.

| word | nodes |
|---|---|
| OPEN | `catalog_fixture/tax.py::round_half_up` |
| CLOSE | `catalog_fixture/money.py::round_half_up` (history: 1-3) · `module catalog_fixture.legacy`, `catalog_fixture/legacy.py::legacy_total` (history: 1-3) |
| REVERSION (re-summarise) | `apply_tax` (callee moved; docstring changed) · `module .tax` · `apply_discount` · `module .discount` · `Catalog.total` · `Catalog` · `module .catalog` · `render_report` · `module .report` · `module .money` · `package catalog_fixture` · `ARTIFACT` · changed README sections |
| SHIFT (must NOT re-summarise) | `catalog_fixture/money.py::format_money` |
| STAY (must NOT re-summarise) | all of `pricing.py` · `Catalog.__init__`, `Catalog.add`, `Catalog.count`, `Catalog.subtotal` · `is_even`, `is_odd` and their modules · `pyproject.toml` |

**Edges.** OPEN: `apply_tax calls tax.py::round_half_up` · `apply_discount calls
tax.py::round_half_up` · `module .discount imports tax.py::round_half_up`. CLOSE, no replacement:
every edge into `money.py::round_half_up`; `module .tax imports round_half_up`; every edge of
`legacy_total` and `module .legacy`; `package re_exports legacy_total`.

### History and version checks (DL-485 item 4)

- No version, snapshot or hash: no `legacy_total`, `format_cents` or `money.py::round_half_up`.
- At `v0.1.0`: c1 bodies; `format_cents` and `legacy_total` exist.
- At c2's hash: `round_half_up` has the c2 body.
- At `v0.2.0`: `format_money` and `apply_discount` exist; `format_cents` does not.
- No row was deleted.

---

## Doc links (answer key seed, DL-485 item 1)

All from `README.md`. Verbs: `documents` (doc → code), `links-to` (doc → doc).

### c1, c2, c3 (README unchanged)

| from section | link or span | expected |
|---|---|---|
| `## Money` | `round_half_up` | documents `catalog_fixture/money.py::round_half_up` |
| `## Money` | `format_cents` | documents `catalog_fixture/money.py::format_cents` (c1, c2); zero matches at c3: no edge, counted |
| `## Money` | `[catalog_fixture/money.py](...)` | documents file holder `catalog_fixture/money.py` |
| `## Tax` | `apply_tax` | documents `catalog_fixture/tax.py::apply_tax` |
| `## Tax` | `[catalog_fixture/tax.py](...)` | documents file holder `catalog_fixture/tax.py` |
| `## Tax` | `apply_tax(-1000, 10)`, `-1100` | not candidates; counted |
| `## Totals` | `Catalog.total` | documents `catalog_fixture/catalog.py::Catalog.total` |
| `## Totals` | `render_report` | documents `catalog_fixture/report.py::render_report` |
| `## Totals` | `[Tax](#tax)` | links-to `README.md` section `Tax` |

### c4 (README edited)

| from section | link or span | expected |
|---|---|---|
| `## Money` | `format_money`; file link | documents `money.py::format_money`; file holder `catalog_fixture/money.py` |
| `## Tax` | `apply_tax`, `round_half_up`; file link | documents `tax.py::apply_tax`, `tax.py::round_half_up`; file holder `catalog_fixture/tax.py` |
| `## Totals` | `Catalog.total`, `apply_discount`, `render_report`; `[Tax](#tax)` | documents each; links-to section `Tax` |

### Drift (owed rows by the deterministic trigger, F16), with the expected check outcome

One row per owed check: the doc section, one link, one change. A check is owed when the linked
end's own bytes changed against its open version at the base snapshot, or its path id closed,
whether or not the doc changed too. A link from or to a path id that did not exist at the base owes none.
"Own bytes" is the unit's `region_hash`. A Python docstring is the first statement of the function
body, INSIDE the unit's span, so a docstring edit is an own-bytes change (unlike a Rust `///`, Go
`//` or TS/JS JSDoc comment). `summary_stale` is the verdict's flag (F17): whether the change made
the section's summary wrong. A doc's first summary is built with its linked code's summaries in
context (plan §1e, F15), so a behaviour change in the linked code can make it stale even when the
doc's own sentence still holds.

| commit | row on | linked end | trigger | expected verdict | `summary_stale` |
|---|---|---|---|---|---|
| c2 | `## Money` | `catalog_fixture/money.py::round_half_up` | own bytes changed | `Matches` ("rounds half up" still holds) | **true**: it now also clamps a negative result to 0 |
| c2 | `## Money` | file holder `catalog_fixture/money.py` | own bytes changed | `Matches` | true (same change) |
| c3 | `## Money` | `catalog_fixture/money.py::format_cents` | closed (renamed `format_money`); the row names the closure | **`Drifted`**: the section names a function that no longer exists | — (a drifted doc's summary is not redone) |
| c3 | `## Money` | file holder `catalog_fixture/money.py` | own bytes changed (the rename) | **`Drifted`** (same reason) | — |
| c3 | `## Totals` | `catalog_fixture/catalog.py::Catalog.total` | own bytes changed | **`Drifted`**: "taxes the subtotal" leaves out the 10% bulk discount at three or more items | — |
| c3 | `## Totals` | `catalog_fixture/report.py::render_report` | own bytes changed (calls `format_money`) | `Matches` | false |
| c4 | `## Money` | `catalog_fixture/money.py::round_half_up` (a base link: c3's section names it) | closed (moved to `tax.py`); the row names the closure | `Matches`: the c4 section no longer names `round_half_up` or places it in `money.py` | false (the section re-versioned at c4 and is re-summarised anyway) |
| c4 | `## Money` | file holder `catalog_fixture/money.py` | own bytes changed (`round_half_up` and `import math` left the file) | `Matches` | false (the section re-versioned at c4 and is re-summarised for its own change anyway) |
| c4 | `## Tax` | `catalog_fixture/tax.py::apply_tax` | own bytes changed (its docstring now says a refund becomes zero) | `Matches` | false (as above) |
| c4 | `## Tax` | file holder `catalog_fixture/tax.py` | own bytes changed (`round_half_up` arrived; the docstring changed) | `Matches` | false (as above) |

**No row (planted negatives).**
- c2: `## Tax` → `apply_tax`, `## Totals` → `Catalog.total`, `render_report`: changed only through
  callees.
- c3: `## Tax` → `apply_tax` and file holder `catalog_fixture/tax.py`: unchanged.
- c4: `## Money` → `format_money` and `## Totals` → `apply_discount`: new link at c4, not checked
  against c4's change (R2; c3's README names neither). `## Tax` → `tax.py::round_half_up`: new link
  at c4, not checked against c4's change (R2; its path id did not exist at c3 either).

**Resolution at c4.** The README changed at c4, so each open `drifted` record on it owes a re-check
against the new section (plan 2d). All three c3 records return `Matches` and move to **`fixed`**,
each naming the README change. None is cleared any other way.

**Known blind spot (benchmark item).** At c2 the false sentence is in `## Tax`; `apply_tax`'s own
bytes did not change. Only a judged link can surface it. `apply_tax`'s docstring is false from c2
to c3, fixed at c4.
