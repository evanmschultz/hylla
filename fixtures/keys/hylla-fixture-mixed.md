# hylla-fixture-mixed — expected graph and doc links per commit

The answer key for the mixed-language fixture. It is built to serve as the doc-link plan's **D1**
set (`docs/reference/DOC_LINKING_PLAN_2026-10-04.md` §5b) and as DL-484 item 4's mixed repo.
Rulings: DL-348 items 1-10, DL-217, DL-479, DL-484 items 1 and 4, DL-485 items 1, 4 and 5.

## How to read this

**Node names.** `path::Name` for a code unit; `path § Heading` for a Markdown section;
`path § (untitled)` for the untitled section node holding a preamble or a heading-less file's text
(plan L2d); `path` alone for the file-level doc node (`doc.File`, or the PDF's `doc.Doc`);
`spec.pdf p1`, `p2` for pages. Paths are relative to the artifact root.

**Window words:** OPEN, CLOSE, REVERSION, STAY, SHIFT — defined exactly as in
`hylla-fixture-ts/EXPECTED.md`. OPEN and REVERSION nodes are summarised. **STAY and SHIFT nodes
are NOT re-summarised, code and doc alike (DL-485 item 5)**: a doc section that only SHIFTs (bytes
identical, new offset) keeps its summary.

**Docs are different (DL-479).** A doc whose own bytes did not change STAYs. When code it links to
changes, it is owed a drift **check**, not a re-summary. It is re-summarised only if the check
finds it still matches and its summary went stale. A drifted doc is flagged, never rewritten, and
listed in the ingest report.

**Verbs** (plan §1e): `documents` (doc → code, sure), `links-to` (doc → doc, sure), `realizes`
(code → doc, judged by an LLM), `judged-documents` / `judged-links-to` (judged). "file holder" is a
file's `file.Source` holder.

**Every ingest:** pass `LICENSE` in the ignore list (no route; it would refuse the whole ingest).
Four language roots, each with its own build file: `rust/Cargo.toml`, `ts/tsconfig.json`,
`python/pyproject.toml`, `go/go.mod`. All four language servers must be on the system, or the
ingest refuses naming the missing one (DL-348 item 1). `docs/spec.pdf` is a PDF: the ingest asks
"do you trust this source?" first (DL-420); a test approves it explicitly and records that it did.

**Dependencies.** The Rust part has one third-party dependency, `itoa = "=1.0.18"` (a leaf crate),
locked in `rust/Cargo.lock` with its checksum and held in the local cargo registry cache, so it
builds `--offline --locked`. TS, Python and Go have none. Everything builds offline.

**As-if-ingested id** (DL-484 item 1; plan §1b, fork F25 rec a): registry coordinate and locked
version, then the path id Hylla would mint ingesting that package, from rust-analyzer's definition
location. Measured: `itoa::Buffer` → `itoa-1.0.18/src/lib.rs` line 72, so
`crates.io/itoa@1.0.18` + `src/lib.rs::Buffer`. Which part fills the `@<branch>` slot is F25's.

**A `pub use` re-export is not a second match (orchestrator ruling).** rust-analyzer's
`workspace/symbol` returns the `pub use` line in `rust/src/lib.rs` as a second exact-name result
for each re-exported function (measured at c2: `celsius_to_fahrenheit`, `fahrenheit_to_celsius`,
`km_to_miles` each come back twice). The re-export resolves through to its definition and does not
count as a second match, so each span below is a single match. The plan's server table carries
this rule for rust-analyzer.

**Orchestrator rulings for the fixtures (plan §8, "Ruled by the orchestrator (fixtures)").**
- **R1, qualified spans:** a qualified code span is sent to the server AS the qualified query.
  rust-analyzer answers path-qualified `workspace/symbol` queries directly (measured: exactly one
  result each for `itoa::Buffer` and `units::celsius_to_fahrenheit`). A server that does not
  support qualified queries uses a declared per-language rule deriving the module or package from
  the result's file. An unqualified span with several exact-name results stays ambiguous: no edge.
  This rules the `a::b` fork below.
- **R2, which links decide a check:** a drift check owed by a code change is decided by the links
  as they stood at the BASE snapshot. A link new in this commit is not checked against this
  commit's change; it is judged on its own.

**Versions.** No tags. Commits by git hash (snapshots 1-3).

---

## c1 — initial (snapshot 1)

### Code nodes (all OPEN)

| container | units | dependency edges |
|---|---|---|
| Rust `crate root` (`rust/src/lib.rs`) | `describe_temp`, `count_label` | `describe_temp calls celsius_to_fahrenheit`; crate root re_exports the three `units` functions |
| Rust `mod units` | `celsius_to_fahrenheit`, `fahrenheit_to_celsius`, `km_to_miles` | none inside the artifact |
| TS `module ts/src/convert.ts` | `toFahrenheit`, `parseTemp` | none |
| TS `module ts/src/format.ts` | `formatTemp` | `formatTemp calls toFahrenheit`; module imports it |
| Python `package mixed_stats` | `__init__.py` re-exports | re_exports `drop_outliers`, `round_all`, `mean`, `median` |
| Python `module mixed_stats.stats` | `mean`, `median` | none |
| Python `module mixed_stats.clean` | `drop_outliers`, `round_all` | `drop_outliers calls mean`; module imports it |
| Go `package temp` | `ToFahrenheit`, `Describe` | `Describe calls ToFahrenheit` |

Standard library (external data, as-if-ingested id, no edge): `format!`; `Number.prototype.toFixed`,
`String.prototype.trim`, `String.prototype.slice`, `Number`, `Error`; `statistics.fmean`,
`statistics.median`, builtins `abs`, `round`; `fmt.Sprintf`.

Third party (external data, no edge): `count_label` calls `itoa::Buffer::new` and
`itoa::Buffer::format`: `crates.io/itoa@1.0.18` + `src/lib.rs::Buffer::new`,
`src/lib.rs::Buffer::format`.

### Doc nodes (all OPEN)

| file | nodes |
|---|---|
| `README.md` | `§ (untitled)` (the two-line preamble), `§ hylla-fixture-mixed`, `§ Layout`, `§ Outside links` |
| `docs/overview.md` | `§ Overview`, `§ Rust`, `§ TypeScript`, `§ Python`, `§ Go`, `§ Standard library` |
| `docs/design.md` | `§ Design` > `§ Input` > `§ Parsing` > `§ Whitespace`; `§ Output` (four levels, each with its own text) |
| `docs/units.md` | `§ Units`, `§ Distance` |
| `docs/stats.md` | `§ Statistics`, `§ Mean`, `§ Median`, `§ Outliers` |
| `docs/glossary.md` | `§ (untitled)` (preamble), `§ Glossary`, `§ Celsius`, `§ Fahrenheit` |
| `docs/notes.md` | `§ (untitled)` only (no headings) |
| `docs/forms.md` | `§ Link forms` > `§ Reference links`, `§ Code locations`, `§ Code names`, `§ Blocks`, `§ Outside` |
| `docs/spec.pdf` | `doc.Doc`, `p1`, `p2` (and their chunks) |

Every byte of `README.md`, `glossary.md` and `notes.md` is in exactly one of the untitled node and
the top-level sections (plan L2d).

### Sure doc links at c1 (the exact answer key)

| from | link or span | expected |
|---|---|---|
| `README.md § Layout` | `docs/overview.md`, `docs/design.md`, `docs/glossary.md`, `docs/notes.md` | links-to each `doc.File` |
| `README.md § Layout` | `docs/spec.pdf` | links-to the PDF's `doc.Doc` |
| `README.md § Outside links` | `<https://example.com/hylla>`, CommonMark spec URL | no edge; both in `external_links` |
| `README.md § Outside links` | `<fixtures@example.com>` | email autolink: nothing |
| `docs/overview.md § Rust` | `[units.rs](../rust/src/units.rs)` | documents file holder `rust/src/units.rs` |
| `docs/overview.md § Rust` | span `celsius_to_fahrenheit`; ```` ```rs ```` call target | documents `rust/src/units.rs::celsius_to_fahrenheit` (one edge; the `pub use` result resolves through) |
| `docs/overview.md § Rust` | span `describe_temp`; ```` ```rs ```` call target | documents `rust/src/lib.rs::describe_temp` (one edge) |
| `docs/overview.md § Rust` | span `count_label` | documents `rust/src/lib.rs::count_label` |
| `docs/overview.md § Rust` | span `itoa::Buffer` (third-party item) | sent as the qualified query `itoa::Buffer` (R1); rust-analyzer returns exactly one result (measured), outside the artifact: one `ExternalLink` with `as_ingested_id` = `crates.io/itoa@1.0.18` + `src/lib.rs::Buffer`; no edge |
| `docs/overview.md § Rust` | ```` ```rs ```` names `f`, `line` | declared by the block: dropped |
| `docs/overview.md § TypeScript` | span `formatTemp` | documents `ts/src/format.ts::formatTemp` |
| `docs/overview.md § TypeScript` | `[format.ts](../ts/src/format.ts)` | documents file holder `ts/src/format.ts` |
| `docs/overview.md § Python` | `[stats](stats.md#mean)` | links-to `docs/stats.md § Mean` |
| `docs/overview.md § Python` | ```` ```py ```` call target `drop_outliers` | documents `python/mixed_stats/clean.py::drop_outliers` (`kept` dropped) |
| `docs/overview.md § Go` | span `temp.ToFahrenheit` | documents `go/temp/temp.go::ToFahrenheit` |
| `docs/overview.md § Go` | span `temp.Describe` | documents `go/temp/temp.go::Describe` |
| `docs/overview.md § Standard library` | `std::cmp::max`, `statistics.median`, `Math.round` | each is qualified, so each goes as the qualified query, or through the declared per-language rule where the server takes no qualified query (R1; only rust-analyzer's support is measured). Each resolves to exactly one target outside the artifact: an `ExternalLink` with its as-if-ingested id (DL-484 item 1); no edge. `statistics.median` must NOT match the in-artifact `python/mixed_stats/stats.py::median`: its module is `mixed_stats.stats`, not `statistics`. A bare `max` or `median` would be ambiguous (several exact names): no edge, counted |
| `docs/design.md § Output` | `overview.md#typescript` | links-to `docs/overview.md § TypeScript` |
| `docs/design.md § Output` | `overview.md#rounding` | links-to `docs/overview.md` (`doc.File`); anchor miss reported |
| `docs/units.md § Units` | spans `celsius_to_fahrenheit`, `km_to_miles`, `fahrenheit_to_celsius` | documents `rust/src/units.rs::celsius_to_fahrenheit`, `rust/src/units.rs::km_to_miles`, `rust/src/units.rs::fahrenheit_to_celsius` |
| `docs/units.md § Units` | `[the units module](rust/src/units.rs)` | **shipped rule set:** resolves to `docs/rust/src/units.rs`, which does not exist: no edge, reported broken. **Project rule set with base = artifact root:** documents file holder `rust/src/units.rs` (the F7 reader case) |
| `docs/units.md § Distance` | span `km_to_miles` | documents `rust/src/units.rs::km_to_miles` |
| `docs/stats.md § Statistics` | `[stats.py]`, `[clean.py]` | documents file holders `python/mixed_stats/stats.py`, `python/mixed_stats/clean.py` |
| `docs/stats.md § Mean` | span `mean` | documents `python/mixed_stats/stats.py::mean` |
| `docs/stats.md § Median` | span `median` | documents `python/mixed_stats/stats.py::median` |
| `docs/stats.md § Outliers` | span `drop_outliers` | documents `python/mixed_stats/clean.py::drop_outliers` |
| `docs/notes.md § (untitled)` | `[the overview](overview.md)` | links-to `docs/overview.md`, from the untitled node, never from `doc.File` |
| `docs/spec.pdf p1` | internal link as a GoTo **action** (`/A << /S /GoTo /D [p2 /XYZ ...] >>`) | links-to `docs/spec.pdf p2`. The `/Dest` form is covered by `hylla-fixture-pdf` |

### Every other link form (`docs/forms.md`, unchanged in all three commits)

| from | link or span | form | expected |
|---|---|---|---|
| `forms.md § Reference links` | `[output rules][out]`, `[out]: design.md#output` | full reference link + anchor | links-to `docs/design.md § Output` |
| `forms.md § Reference links` | `[Glossary][]`, defined `[glossary]: glossary.md` | collapsed reference link; the label matches case-insensitively (CommonMark 0.31.2) | links-to `docs/glossary.md` |
| `forms.md § Reference links` | `[notes]`, defined `[NOTES]: notes.md` | shortcut reference link; label case-folded | links-to `docs/notes.md` |
| `forms.md § Code locations` | `../ts/src/convert.ts#L6-L17` | link with a line range | documents file holder `ts/src/convert.ts`; the range is dropped (line ranges go stale, F4) |
| `forms.md § Code locations` | span `../go/temp/temp.go:7-9` | a code span that is a path, with `:N-M` | documents file holder `go/temp/temp.go`, resolved like a Markdown link from `docs/` (F4); `:7-9` dropped |
| `forms.md § Code locations` | `[the mixed_stats folder](../python/mixed_stats/)` | directory link to code | documents `package mixed_stats` if the Python unit rule declares the package node as the directory's container; otherwise no edge, reported as a directory link. A test reports which |
| `forms.md § Code names` | span `parseTemp()` | `name()`: the trailing `()` is dropped | documents `ts/src/convert.ts::parseTemp` |
| `forms.md § Code names` | span `units::celsius_to_fahrenheit` | in-repo `a::b` | **RULED (R1):** sent as the qualified query `units::celsius_to_fahrenheit`; rust-analyzer returns exactly one result (measured): documents `rust/src/units.rs::celsius_to_fahrenheit` (the `pub use` result, if any, resolves through) |
| `forms.md § Blocks` | fence with no info string, holding `celsius_to_fahrenheit(21.5)` | no info string | no candidates; counted under "no info string" |
| `forms.md § Blocks` | ```` ```pseudo ```` holding `formatTemp(21.5)` | info string mapped to no language | no candidates; counted and named `pseudo` (F19) |
| `forms.md § Outside` | `../../hylla-fixture-docs/README.md` | path outside the artifact | no edge; in `external_links` as a path outside the artifact, with no `as_ingested_id` |

**The `a::b` fork, now RULED (R1).** Background: rust-analyzer reports no container for a
module-level item from a last-segment query (measured: `celsius_to_fahrenheit`,
`fahrenheit_to_celsius`, `km_to_miles`, `describe_temp`, `count_label`, `round_half_up`,
`apply_tax` all `None`; a method's container is its type, e.g. `total` → `Catalog`), so comparing a
container against `units` would match nothing. R1 sends the span as the qualified query instead,
and rust-analyzer answers it with exactly one result (measured). Expected: documents
`rust/src/units.rs::celsius_to_fahrenheit`. Servers without qualified queries use the declared
per-language rule deriving the module from the result's file.

Spans that are not one name are not candidates and are counted: the fenced-block declarations
above, and the two `forms.md § Blocks` fences.

### Judged links at c1 (agent-proposed seed, to be graded and spot-checked, DL-485 item 1)

| from | verb | to | why |
|---|---|---|---|
| `ts/src/convert.ts::parseTemp` | realizes | `docs/design.md § Parsing` and `§ Whitespace` | parses "number + C/F", trims spaces |
| `ts/src/format.ts::formatTemp` | realizes | `docs/spec.pdf p2` | "print with one decimal place" |
| `docs/notes.md § (untitled)` | judged-documents | `go/temp/temp.go::ToFahrenheit`, `rust/src/units.rs::celsius_to_fahrenheit` | "the Go and Rust converters" |
| `docs/glossary.md § Celsius`, `§ Fahrenheit` | judged-documents | the three Celsius-to-Fahrenheit functions (`toFahrenheit`, `ToFahrenheit`, `celsius_to_fahrenheit`) | defines the scales they convert |

### Planted drift already true at c1

`docs/stats.md § Mean` says `mean` "returns the middle value". It returns the average. No code
changes under it, so no deterministic row is owed; only a judged check can find it. It is fixed in
c2 (plant f).

---

## c2 — one of each drift case (snapshot 2)

### What changed, by plan item (plan §5b, "D1's second commit plants one of each")

| plant | change | doc that names it (unchanged unless said) |
|---|---|---|
| a. changed, doc now wrong | `formatTemp` prints whole degrees (`toFixed(0)`) | `overview.md § TypeScript` ("one decimal place"); fixed in c3 |
| a2. changed, doc now wrong, doc deleted later | `fahrenheit_to_celsius` now rounds to one decimal place | `units.md § Units` ("it never rounds"); the doc is deleted in c3 with this record open |
| b. changed, doc holds, summary stale | `celsius_to_fahrenheit`: `c * 9.0 / 5.0` to `c * 1.8` | `overview.md § Rust` ("multiplying by 9/5"), `units.md § Units` |
| c. changed, no effect on its doc | `median` sorts first; same result | `stats.md § Median` |
| d. renamed, unchanged doc names it | Go `ToFahrenheit` renamed `CelsiusToFahrenheit` | `overview.md § Go` |
| e. moved, unchanged doc names it | `km_to_miles` moved to new `rust/src/distance.rs` | `units.md § Distance` (holds), `units.md § Units` (says it lives in the units module: now wrong) |
| f. doc edited to fix a planted drift | `stats.md § Mean` now says "arithmetic average" | itself |
| g. sibling changed, documented fn untouched | `round_all` rounds to 2 places; `drop_outliers` untouched | `stats.md § Outliers`, `overview.md § Python` |
| h. a `realizes` source changed | `parseTemp` accepts lower case | `design.md § Parsing` ("Upper case only") |
| i. doc with open drift deleted | in c3 (below): `units.md` | — |
| j. section changed in a doc linked by file | `design.md § Input` text | `README.md § Layout` links `docs/design.md` |
| k. text changed on a PDF page an internal link lands on | `spec.pdf p2` now "whole degrees" | `spec.pdf p1` GoTo action, `README.md § Layout` |
| l. preamble-only change in a doc linked by file | `glossary.md § (untitled)` | `README.md § Layout`, `forms.md § Reference links` |
| m. heading-less doc linked by file changed | `notes.md § (untitled)` | `README.md § Layout`, `forms.md § Reference links` |
| extra: callee-only change | `describe_temp` unchanged, its callee changed | `overview.md § Rust` |
| extra: locator-only move | `count_label` bytes unchanged, lines inserted above it | `overview.md § Rust` |

### Code windows

| word | nodes |
|---|---|
| OPEN | Rust `mod distance`, `rust/src/distance.rs::km_to_miles` · Go `go/temp/temp.go::CelsiusToFahrenheit` |
| CLOSE | `rust/src/units.rs::km_to_miles` · `go/temp/temp.go::ToFahrenheit` (both stay in history at snapshot 1) |
| REVERSION (re-summarise) | `celsius_to_fahrenheit` · `fahrenheit_to_celsius` (own bytes) · `describe_temp` (callee) · `mod units` · Rust crate root · `formatTemp` · `parseTemp` · TS modules `convert`, `format` · `median` · `round_all` · Python modules `stats`, `clean`, `package mixed_stats` · `Describe` · `package temp` · `ARTIFACT` |
| SHIFT (must NOT re-summarise) | `rust/src/lib.rs::count_label` (two lines inserted above it) |
| STAY (must NOT re-summarise) | `toFahrenheit` · `mean` · `drop_outliers` · every config node, including `rust/Cargo.toml` and `rust/Cargo.lock` |

### Doc windows

| word | nodes |
|---|---|
| REVERSION (own bytes; re-summarise) | `stats.md § Mean`, `§ Statistics`, `docs/stats.md` · `design.md § Input`, `§ Design`, `docs/design.md` · `glossary.md § (untitled)`, `docs/glossary.md` · `notes.md § (untitled)`, `docs/notes.md` · `spec.pdf p2` and its chunks, `docs/spec.pdf` |
| SHIFT (must NOT re-summarise) | `stats.md § Median`, `§ Outliers` · `design.md § Parsing`, `§ Whitespace`, `§ Output` · `glossary.md § Glossary`, `§ Celsius`, `§ Fahrenheit` |
| STAY (must NOT re-summarise) | all of `README.md`, `docs/overview.md`, `docs/units.md`, `docs/forms.md` · `spec.pdf p1` |

### Sure-link changes at c2

| from | change |
|---|---|
| `overview.md § Go` | `documents ToFahrenheit` CLOSES; `temp.ToFahrenheit` now has zero matches: no edge, counted |
| `units.md § Units`, `§ Distance` | `documents units.rs::km_to_miles` CLOSES; `documents distance.rs::km_to_miles` OPENS (the span re-points) |
| every edge to a REVERSION or OPEN/CLOSE node | closes and reopens per the edge rule |

### Owed drift rows at c2 — doc → code (always on), with the expected check outcome

One row per owed check: the doc section, one link, one change. A check is owed when the linked
end's own bytes (`region_hash`) changed against its open version at the base snapshot, or its path
id closed. Judged links count too (F21) and are reported "inferred link". `summary_stale` is the
verdict's flag (F17): whether the change made the section's summary wrong; a doc's first summary is
built with its linked code's summaries in context (plan §1e, F15).

| row on | linked end | trigger | expected verdict | `summary_stale` |
|---|---|---|---|---|
| `overview.md § TypeScript` | `ts/src/format.ts::formatTemp` | own bytes | **`Drifted`** (a): the doc says one decimal place | — |
| `overview.md § TypeScript` | file holder `ts/src/format.ts` | own bytes | **`Drifted`** (a) | — |
| `overview.md § Rust` | `rust/src/units.rs::celsius_to_fahrenheit` | own bytes | `Matches` (b): 1.8 is 9/5 | **true** (b) |
| `overview.md § Rust` | file holder `rust/src/units.rs` | own bytes | `Matches` | true (b) |
| `units.md § Units` | `rust/src/units.rs::celsius_to_fahrenheit` | own bytes | `Matches` (b) | true (b) |
| `units.md § Units` | `rust/src/units.rs::fahrenheit_to_celsius` | own bytes | **`Drifted`** (a2): "it never rounds" is now false | — |
| `units.md § Units` | `rust/src/units.rs::km_to_miles` | closed (moved); the span re-points to `distance.rs` | **`Drifted`** (e): "live in the units module" is now false for `km_to_miles` | — |
| `units.md § Units` | file holder `rust/src/units.rs` | own bytes. **Project rule set only**: under the shipped rule set this link is broken, so no row | **`Drifted`** (e: `km_to_miles` left the module the doc names) | — |
| `units.md § Distance` | `rust/src/units.rs::km_to_miles` | closed (moved); the row names the move | `Matches` (e): it still multiplies by 0.621371 | false |
| `overview.md § Go` | `go/temp/temp.go::ToFahrenheit` | closed (renamed) | **`Drifted`** (d): the doc names a gone function | — |
| `overview.md § Go` | `go/temp/temp.go::Describe` | own bytes | `Matches` | false |
| `stats.md § Median` | `python/mixed_stats/stats.py::median` | own bytes | `Matches` (c) | false |
| `stats.md § Statistics` | file holder `python/mixed_stats/stats.py` | own bytes | `Matches` | false |
| `stats.md § Statistics` | file holder `python/mixed_stats/clean.py` | own bytes (`round_all`) | `Matches` | false |
| `design.md § Parsing` | `parseTemp` via judged `realizes` (inferred link) | source changed | **`Drifted`** (h): "Upper case only" is now false | — |
| `design.md § Whitespace` | `parseTemp` via judged `realizes` (inferred link) | source changed | `Matches`: spaces are still ignored | false |
| `spec.pdf p2` | `formatTemp` via judged `realizes` (inferred link) | source changed | `Matches`: p2 itself now says "whole degrees" | false (p2 re-versioned for its own text and is re-summarised anyway) |
| `notes.md § (untitled)` | `go/temp/temp.go::ToFahrenheit` via `judged-documents` (inferred) | closed (renamed) | `Matches`: the note names no function | false |
| `notes.md § (untitled)` | `rust/src/units.rs::celsius_to_fahrenheit` via `judged-documents` (inferred) | own bytes | `Matches` | false |
| `glossary.md § Celsius` | `go/temp/temp.go::ToFahrenheit` via `judged-documents` (inferred) | closed (renamed) | `Matches`: a scale definition | false |
| `glossary.md § Celsius` | `rust/src/units.rs::celsius_to_fahrenheit` via `judged-documents` (inferred) | own bytes | `Matches` | false |
| `glossary.md § Fahrenheit` | `go/temp/temp.go::ToFahrenheit` via `judged-documents` (inferred) | closed (renamed) | `Matches` | false |
| `glossary.md § Fahrenheit` | `rust/src/units.rs::celsius_to_fahrenheit` via `judged-documents` (inferred) | own bytes | `Matches` | false |
| `forms.md § Code locations` | file holder `ts/src/convert.ts` | own bytes (`parseTemp`) | `Matches` | false |
| `forms.md § Code locations` | file holder `go/temp/temp.go` | own bytes (the rename) | `Matches`: lines 7-9 are still the converter | false |
| `forms.md § Code locations` | `package mixed_stats` — **only if** the directory link resolved at c1 | its children changed | `Matches` | false |
| `forms.md § Code names` | `ts/src/convert.ts::parseTemp` | own bytes | `Matches`: it still reads a temperature | false |
| `forms.md § Code names` | `rust/src/units.rs::celsius_to_fahrenheit` (the `a::b` span, resolved under R1) | own bytes | `Matches` | false |

The judged rows assume each judged link seeded at c1 is still open at c2; a judged link whose end
closed (`ToFahrenheit`) closes with it, and its row names that closure.

### No row owed at c2 (each is a planted negative)

| section | linked end | why no row |
|---|---|---|
| `overview.md § Rust` | `describe_temp` | changed only through its callee |
| `overview.md § Rust` | `count_label` | SHIFT only: own bytes equal, new offset |
| `stats.md § Outliers`, `overview.md § Python` | `drop_outliers` | its bytes and its callee `mean` are untouched; only sibling `round_all` changed (g, F16) |
| `stats.md § Mean` | `mean` | `mean` did not change; the doc changed itself (f) |
| `glossary.md § Celsius`, `§ Fahrenheit` | TS `toFahrenheit` (judged) | unchanged |
| `overview.md § Standard library`, `overview.md § Rust` | external ids (`std::cmp::max`, ..., `itoa::Buffer`) | outside the artifact |

### Owed drift rows at c2 — doc → doc (only when doc → doc checks are on, DL-479)

| row on | linked end | case | expected verdict | `summary_stale` |
|---|---|---|---|---|
| `README.md § Layout` | `docs/design.md` | j: a section in it changed | `Matches` | false |
| `README.md § Layout` | `docs/spec.pdf` | k: page 2 changed | `Matches` ("a two-page PDF") | false |
| `README.md § Layout` | `docs/glossary.md` | l: only its preamble changed | `Matches` | false |
| `README.md § Layout` | `docs/notes.md` | m: heading-less file changed | `Matches` | false |
| `spec.pdf p1` | `spec.pdf p2` | k: the GoTo action's target page changed | `Matches` ("rules are on page 2") | false |
| `overview.md § Python` | `stats.md § Mean` | the linked section changed | `Matches` | false |
| `forms.md § Reference links` | `docs/glossary.md` | l | `Matches` | false |
| `forms.md § Reference links` | `docs/notes.md` | m | `Matches` | false |

No row: `forms.md § Reference links` → `design.md § Output` (SHIFT only); `notes.md` →
`docs/overview.md` and `design.md § Output` → `overview.md` (overview unchanged).
With doc → doc checks off: none of these rows exist.

---

## c3 — add a file, delete a doc with open drift, fix a drifted doc (snapshot 3)

Changes: new `python/mixed_stats/summary.py` (`summarize` calls `mean`, `median`), re-exported from
`__init__.py`; `docs/units.md` deleted; `overview.md § TypeScript` now says "in whole degrees, for
example 22 C".

### Code windows

| word | nodes |
|---|---|
| OPEN | `module mixed_stats.summary`, `python/mixed_stats/summary.py::summarize` |
| REVERSION (re-summarise) | `package mixed_stats` · `ARTIFACT` |
| STAY (must NOT re-summarise) | every other code node, including `mean` and `median` (they gain a caller) |

**Edges.** OPEN: `summarize calls mean`, `summarize calls median`, the module's imports,
`package re_exports summarize`.

### Doc windows

| word | nodes |
|---|---|
| CLOSE | `docs/units.md`, `units.md § Units`, `units.md § Distance`, and every edge from them (history: snapshots 1-2) |
| REVERSION (own bytes; re-summarise) | `overview.md § TypeScript`, `§ Overview` (a child changed), `docs/overview.md` |
| SHIFT (must NOT re-summarise) | `overview.md § Python`, `§ Go`, `§ Standard library` (the text above them changed length) |
| STAY (must NOT re-summarise) | `overview.md § Rust` · every other doc node |

### Drift records at c3

**Removed doc (DL-485 item 4).** Every drift row on `units.md` closes its window with the doc, at
snapshot 3, keeping its state. That includes three open `drifted` records (§ Units →
`fahrenheit_to_celsius`, § Units → `km_to_miles`, and under the project rule set § Units → file
holder `rust/src/units.rs`) and the `matched` ones. Nothing is deleted. A history query at c2's hash
returns the doc, its sections, its `documents` edges and its open drift rows (state `drifted`). A
query at c3, or with no temporal argument, returns none of them. The c3 ingest report names each
record the removal closed; later reports do not list them as open.

**Drifted → fixed.** `overview.md § TypeScript` changed itself, so its two open `drifted` records
(→ `formatTemp`, → file holder `ts/src/format.ts`) each owe a re-check against the new section.
Expected: `Matches` → state **`fixed`**, each naming the c3 doc change.

**Still open after c3:** `overview.md § Go` → `ToFahrenheit` (`drifted`, d) and `design.md
§ Parsing` → `parseTemp` (`drifted`, h, inferred link). c3 changes none of their ends.

**New owed rows at c3 — doc → code:**

| row on | linked end | trigger | expected verdict | `summary_stale` |
|---|---|---|---|---|
| `forms.md § Code locations` | `package mixed_stats` — **only if** the directory link resolved | a child was added | `Matches` | false |

No row: `stats.md § Mean`, `§ Median` → `mean`, `median` (they gained a caller; own bytes equal).

**New owed rows at c3 — doc → doc (only when on):**

| row on | linked end | why | expected verdict | `summary_stale` |
|---|---|---|---|---|
| `README.md § Layout` | `docs/overview.md` | a section in it changed | `Matches` | false |
| `docs/notes.md § (untitled)` | `docs/overview.md` | a section in it changed | `Matches` | false |
| `design.md § Output` | `overview.md § TypeScript` | the linked section changed | `Matches` ("follows the TypeScript formatter") | false |
| `design.md § Output` | `docs/overview.md` (the `#rounding` anchor miss lands here) | a section in it changed | `Matches` | false |

### History checks after c3

- No version, snapshot or hash: no `docs/units.md`, no `ToFahrenheit`, no
  `rust/src/units.rs::km_to_miles`.
- At c1's hash: all three exist, with `units.md`'s c1 edges.
- At c2's hash: `units.md` exists with its three open `drifted` records; `overview.md
  § TypeScript` has the c2 text and its two open `drifted` records.
- No row was deleted.
