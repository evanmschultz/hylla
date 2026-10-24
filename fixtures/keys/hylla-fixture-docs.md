# hylla-fixture-docs — expected graph and doc links per commit

The answer key for the docs-only fixture: Markdown plus one PDF, no code. It is built to serve as
the doc-link plan's **D1d** set (`docs/reference/DOC_LINKING_PLAN_2026-10-04.md` §5b: "Markdown and
one PDF, no code"). Rulings: DL-348 items 2, 4, 5 and 7; DL-217; DL-420; DL-479; DL-485 items 1, 4,
5.

**Where each PDF link form lives (the split).** This repo's PDF, `reference/sheet.pdf`, carries the
one PDF form that links a PDF to Markdown: a `/URI` link to a repo-relative `.md` path. The other
plan §1c forms are in `hylla-fixture-pdf` (internal `/Dest` link, outline entry, DOI, URL,
PDF-to-PDF `/URI` links, judged citations) and in `hylla-fixture-mixed` (the `/A /S /GoTo` action).

## How to read this

**Node names.** `path § Heading` for a section; `path § (untitled)` for the untitled node holding
a preamble or a heading-less file's text (plan L2d); `path` alone for the file-level `doc.File`,
or a PDF's `doc.Doc`; `sheet.pdf p1` for its page. Paths are relative to the artifact root.

**Window words:** OPEN, CLOSE, REVERSION, STAY, SHIFT — as defined in
`hylla-fixture-ts/EXPECTED.md`. OPEN and REVERSION nodes are summarised. **STAY and SHIFT nodes
are NOT re-summarised (DL-485 item 5)**: a section that only SHIFTs (bytes identical, new offset)
keeps its summary. A section's own bytes run from its heading to its first sub-section (plan F24);
a parent section REVERSIONs when a child does, because its summary is built from its children.

**Anchors** are the shipped GitHub rule (plan §1a, F7): lower case, spaces to `-`, other
punctuation removed, a repeat gets `-1`. They come from the CURRENT heading text. A renamed
section keeps its path id (plan §1a: "A renamed section keeps its OLD slug in its id").

**Verbs:** `links-to` (doc → doc). There is no code here, so no `documents`.

**The link pass runs over every doc on every ingest** (plan L2b), so an unchanged doc's link can
close when its target moves, is deleted, or loses its anchor.

**Doc → doc drift rows exist only when doc → doc checks are on** (DL-479 item 2). With them off,
every drift table below is empty.

**Drift rows.** One row per owed check: the section, one link, one change. A check is owed when the
linked end changed against its open version at the base snapshot (a section's own bytes; any byte
of a `doc.File`, L2c), or its path id has no open node now. A link whose anchor stops matching is
one check: the row names the closed section, and the link's re-pointing to the `doc.File` is part of
that change, not a second row. `summary_stale` is the verdict's flag (F17).

**Every ingest:** pass `LICENSE` in the ignore list (no route; it would refuse the whole ingest).
`reference/sheet.pdf` is a PDF, so the ingest asks "do you trust this source?" first (DL-420); a
test approves it explicitly and records that it did. It passes the pure-Rust pre-parse gate
(`hylla-doc/src/gate.rs`): lopdf 0.44.0 loads it, and it holds none of the keys the gate warns on.

**Versions.** No tags. Commits by git hash (snapshots 1-4).

---

## c1 — initial (snapshot 1)

### Nodes (all OPEN) and anchors

| file | sections (nesting) | anchors |
|---|---|---|
| `README.md` | `§ (untitled)` (preamble); `§ hylla-fixture-docs` > `§ Contents` | `hylla-fixture-docs`, `contents` |
| `guide/index.md` | `§ Guide` > `§ Steps`, `§ See also` | `guide`, `steps`, `see-also` |
| `guide/setup.md` | `§ Setup` > `§ Install` > `§ macOS` > `§ Homebrew`; `§ Install` > `§ Linux`; `§ Setup` > `§ Notes`; `§ Setup` > `§ Configure` > `§ Notes` | `setup`, `install`, `macos`, `homebrew`, `linux`, `notes`, `configure`, `notes-1` |
| `reference/api.md` | `§ API` > `§ Endpoints` > `§ GET /items`, `§ POST /items`; `§ API` > `§ Errors` | `api`, `endpoints`, `get-items`, `post-items`, `errors` |
| `reference/faq.md` | `§ FAQ` > `§ Does it run on a Mac?`, `§ Where are the notes?` | `faq`, `does-it-run-on-a-mac`, `where-are-the-notes` |
| `reference/sheet.pdf` | `doc.Doc`, `p1` (and its chunks); one page, text "API sheet" · "Two endpoints: GET /items and POST /items." · "The full reference is api.md." | none |
| `notes/scratch.md` | `§ (untitled)` only | none |
| `CHANGELOG.md` | `§ Changelog` > `§ 0.1.0` | `changelog`, `010` |

`guide/setup.md` nests four deep, each level with text of its own (plan L2d's no-double-embed
case). It has two headings named `Notes` (anchors `notes` and `notes-1`).

### Links at c1 (the exact answer key)

| from | link | form | expected |
|---|---|---|---|
| `README.md § Contents` | `guide/index.md` | inline | links-to `guide/index.md` |
| `README.md § Contents` | `guide/setup.md#install` | inline + anchor | links-to `guide/setup.md § Install` |
| `README.md § Contents` | `reference/api.md`, `reference/faq.md`, `notes/scratch.md`, `CHANGELOG.md` | inline | links-to each `doc.File` |
| `README.md § Contents` | `reference/sheet.pdf` | inline, to a PDF | links-to the PDF's `doc.Doc` |
| `README.md § Contents` | `guide/` | directory | no edge and reported, unless the Markdown rule declares a directory container |
| `README.md § Contents` | `images/diagram.png` | image | not a link: nothing |
| `README.md § Contents` | `<docs@example.com>` | email autolink | nothing |
| `README.md § Contents` | `<https://example.com/docs>` | URI autolink | no edge; in `external_links` |
| `guide/index.md § Steps` | `setup.md#install` | inline + anchor | links-to `guide/setup.md § Install` |
| `guide/index.md § Steps` | `../reference/api.md#endpoints` | inline + anchor | links-to `reference/api.md § Endpoints` |
| `guide/index.md § Steps` | `[FAQ][faq]` with `[faq]: ../reference/faq.md` | full reference link | links-to `reference/faq.md` |
| `guide/index.md § See also` | `../README.md` | inline | links-to `README.md` |
| `guide/index.md § See also` | `/CHANGELOG.md` | root-relative | links-to `CHANGELOG.md` |
| `reference/api.md § GET /items` | `[setup notes][setup-notes]`, defined as `../guide/setup.md#notes` | full reference link | links-to `guide/setup.md § Notes` (the one under `§ Setup`) |
| `reference/api.md § POST /items` | `../guide/setup.md#notes-1` | duplicate-heading anchor | links-to `guide/setup.md § Notes` (the one under `§ Configure`) |
| `reference/api.md § Errors` | `../guide/setup.md#errors` | missing anchor | links-to `guide/setup.md` (`doc.File`); anchor miss reported |
| `reference/api.md § Errors` | `../guide/setup.md#macos` | inline + anchor | links-to `guide/setup.md § macOS` |
| `reference/faq.md § Does it run on a Mac?` | `../guide/setup.md#macos` | inline + anchor | links-to `guide/setup.md § macOS` |
| `reference/faq.md § Where are the notes?` | `../notes/scratch.md` | inline | links-to `notes/scratch.md` |
| `notes/scratch.md § (untitled)` | `../guide/setup.md` | inline, from a heading-less file | links-to `guide/setup.md`, from the untitled node |
| `reference/sheet.pdf p1` | Link annotation, `/URI (api.md)` | PDF URI to a repo-relative path (plan §1c: the 1a resolver) | relative to the PDF's own directory (shipped rule): links-to `reference/api.md`. A resolver that took the path from the artifact root would look for `api.md` at the root, find nothing, and report it broken: that is the wrong answer |

---

## c2 — section edits, a heading rename, a preamble edit, a new doc (snapshot 2)

Changes:
- `README.md`: only the preamble line changed.
- `guide/setup.md`: `§ Install` text changed; heading `macOS` renamed `Mac`.
- `notes/scratch.md`: text changed (heading-less).
- New `reference/glossary.md`.
- `CHANGELOG.md`: new `§ 0.2.0` above `§ 0.1.0`.

| word | nodes |
|---|---|
| OPEN | `reference/glossary.md`, `§ Glossary`, `§ Endpoint`, `§ Error` · `CHANGELOG.md § 0.2.0` |
| REVERSION (re-summarise) | `README.md § (untitled)`, `README.md` · `setup.md § Install`, `setup.md § macOS` (now named `Mac`, same path id), `§ Setup`, `guide/setup.md` · `scratch.md § (untitled)`, `notes/scratch.md` · `§ Changelog`, `CHANGELOG.md` · the artifact |
| SHIFT (must NOT re-summarise) | `README.md § hylla-fixture-docs`, `§ Contents` · `setup.md § Homebrew`, `§ Linux`, both `§ Notes`, `§ Configure` · `CHANGELOG.md § 0.1.0` |
| STAY (must NOT re-summarise) | all of `guide/index.md`, `reference/api.md`, `reference/faq.md`, `reference/sheet.pdf` |

Anchors after c2 in `setup.md`: `macos` is gone; `mac` exists.

### Link changes at c2

| from | change |
|---|---|
| `api.md § Errors` (unchanged doc) | `#macos` no longer matches: links-to `§ macOS` CLOSES; links-to `guide/setup.md` (`doc.File`) OPENS; anchor miss reported |
| `faq.md § Does it run on a Mac?` (unchanged doc) | same as above |
| `reference/glossary.md § Endpoint` | links-to `reference/api.md § Endpoints` (OPEN) |
| `reference/glossary.md § Error` | links-to `reference/api.md § Errors` (OPEN) |

### Doc → doc drift rows at c2 (only when on), with the expected check outcome

| row on | linked end | why | expected verdict | `summary_stale` |
|---|---|---|---|---|
| `README.md § Contents` | `setup.md § Install` | section changed | `Matches` | false |
| `README.md § Contents` | `notes/scratch.md` | heading-less file changed (L2c) | `Matches` | false |
| `README.md § Contents` | `CHANGELOG.md` | a section was added | `Matches` | false |
| `guide/index.md § Steps` | `setup.md § Install` | section changed | `Matches` | false |
| `guide/index.md § See also` | `README.md` | only its preamble changed (L2c) | `Matches` | false |
| `guide/index.md § See also` | `CHANGELOG.md` | a section was added | `Matches` | false |
| `api.md § Errors` | `setup.md § macOS` | renamed: the `#macos` link closed and re-pointed to `guide/setup.md`; the row names the closure | **`Drifted`**: the link's anchor no longer exists | — |
| `api.md § Errors` | `guide/setup.md` (the `#errors` link) | the file it lands on changed | `Matches`: "a section that does not exist" is still true | false |
| `faq.md § Does it run on a Mac?` | `setup.md § macOS` | renamed: as above | **`Drifted`** (as above) | — |
| `faq.md § Where are the notes?` | `notes/scratch.md` | heading-less file changed | `Matches` | false |
| `notes/scratch.md § (untitled)` | `guide/setup.md` | the file it links to changed (`§ Install` text, the `macOS` heading) | `Matches` | false |

**No row (planted negatives):** `api.md § GET /items` and `§ POST /items` link to the two
`§ Notes` sections, which only SHIFTed; `guide/index.md § Steps` to `api.md § Endpoints` and
`reference/faq.md` (unchanged); `README.md § Contents` to `reference/sheet.pdf` (unchanged);
`sheet.pdf p1` to `reference/api.md` (unchanged).

---

## c3 — delete a doc with open drift, move a doc (snapshot 3)

Changes: `reference/faq.md` deleted. `notes/scratch.md` moved to `notes/ideas.md` (identical
bytes). No other file changed; the links to the old paths are now broken.

| word | nodes |
|---|---|
| OPEN | `notes/ideas.md`, `ideas.md § (untitled)` |
| CLOSE | `reference/faq.md` and its three sections · `notes/scratch.md` and `scratch.md § (untitled)` (history: snapshots 1-2) |
| REVERSION (re-summarise) | the artifact |
| STAY (must NOT re-summarise) | every other node, `reference/sheet.pdf` included |

`ideas.md § (untitled)` is a new path id with the same bytes as the closed scratch node. It must end
with a summary; carrying the old one across a move is not ruled.

### Link changes at c3 (all in unchanged docs)

| from | change |
|---|---|
| `README.md § Contents` | links-to `reference/faq.md` CLOSES; links-to `notes/scratch.md` CLOSES; both reported broken |
| `guide/index.md § Steps` | `[FAQ][faq]` links-to CLOSES; reported broken |
| every link out of `faq.md` and `scratch.md` | CLOSES with its source |
| `ideas.md § (untitled)` | links-to `guide/setup.md` (OPEN) |

**DL-485 item 4 (a doc with open drift, deleted).** Every c2 drift row on `faq.md`'s sections
closes with the doc, at snapshot 3, keeping its state: `§ Does it run on a Mac?` → `§ macOS` closes
as `drifted`; `§ Where are the notes?` → `notes/scratch.md` closes as `matched`. So does the
`matched` row on `scratch.md § (untitled)`. Nothing is deleted. At c2's hash, `faq.md`, its sections,
its links and its open `drifted` record are all there. With no temporal argument, or at c3, none of
them is. The c3 report names the records the removal closed.

### Doc → doc drift rows at c3 (only when on), with the expected check outcome

| row on | linked end | why | expected verdict | `summary_stale` |
|---|---|---|---|---|
| `README.md § Contents` | `reference/faq.md` | target closed (deleted) | **`Drifted`**: the list links a page that is gone | — |
| `README.md § Contents` | `notes/scratch.md` | target closed (moved) | **`Drifted`** | — |
| `guide/index.md § Steps` | `reference/faq.md` | target closed | **`Drifted`** | — |

`api.md § Errors` → `§ macOS` stays open (`drifted`): its doc did not change.

---

## c4 — fix the broken links (snapshot 4)

Changes: `README.md § Contents` drops the FAQ line and links `notes/ideas.md`; `guide/index.md
§ Steps` drops the FAQ step and its definition; `api.md § Errors` links `#mac`; `CHANGELOG.md`
gains `§ 0.3.0`.

| word | nodes |
|---|---|
| OPEN | `CHANGELOG.md § 0.3.0` |
| REVERSION (re-summarise) | `README.md § Contents`, `§ hylla-fixture-docs`, `README.md` · `index.md § Steps`, `§ Guide`, `guide/index.md` · `api.md § Errors`, `§ API`, `reference/api.md` · `§ Changelog`, `CHANGELOG.md` · the artifact |
| SHIFT (must NOT re-summarise) | `index.md § See also` · `CHANGELOG.md § 0.2.0`, `§ 0.1.0` |
| STAY (must NOT re-summarise) | `README.md § (untitled)` · `api.md § Endpoints`, `§ GET /items`, `§ POST /items` · all of `guide/setup.md`, `reference/glossary.md`, `reference/sheet.pdf`, `notes/ideas.md` |

### Links at c4 (full current set)

| from | expected |
|---|---|
| `README.md § Contents` | links-to `guide/index.md`, `setup.md § Install`, `reference/api.md`, `reference/sheet.pdf`, `notes/ideas.md`, `CHANGELOG.md`; `guide/` and the image and email as at c1; the URL in `external_links` |
| `guide/index.md § Steps` | links-to `setup.md § Install`, `api.md § Endpoints` |
| `guide/index.md § See also` | links-to `README.md`, `CHANGELOG.md` |
| `api.md § GET /items` | links-to `setup.md § Notes` (under Setup) |
| `api.md § POST /items` | links-to `setup.md § Notes` (under Configure) |
| `api.md § Errors` | `#errors`: links-to `guide/setup.md`, anchor miss reported · `#mac`: links-to `setup.md § Mac` (the renamed section, same path id as c1's `§ macOS`) |
| `glossary.md § Endpoint`, `§ Error` | links-to `api.md § Endpoints`, `api.md § Errors` |
| `ideas.md § (untitled)` | links-to `guide/setup.md` |
| `sheet.pdf p1` | links-to `reference/api.md` |

### Drift at c4 (only when on)

**Resolution.** Three docs with open `drifted` records changed themselves, so each record owes a
re-check against the new section (plan 2d). Expected: each returns `Matches` and moves to
**`fixed`**, naming the doc change:
- `README.md § Contents` → `reference/faq.md` and → `notes/scratch.md` (c3);
- `guide/index.md § Steps` → `reference/faq.md` (c3);
- `api.md § Errors` → `setup.md § macOS` (c2; it now links `#mac`).

**New owed rows:**

| row on | linked end | why | expected verdict | `summary_stale` |
|---|---|---|---|---|
| `README.md § Contents` | `guide/index.md` | a section in it changed (`§ Steps`) | `Matches` | false |
| `README.md § Contents` | `reference/api.md` | a section in it changed (`§ Errors`) | `Matches` | false |
| `README.md § Contents` | `CHANGELOG.md` | a section was added | `Matches` | false |
| `guide/index.md § See also` | `README.md` | a section in it changed | `Matches` | false |
| `guide/index.md § See also` | `CHANGELOG.md` | a section was added | `Matches` | false |
| `glossary.md § Error` | `api.md § Errors` | the section changed | `Matches` | false |
| `sheet.pdf p1` | `reference/api.md` | a section in it changed | `Matches` ("The full reference is api.md.") | false |

**No row:** links to `setup.md § Install`, `api.md § Endpoints`, both `§ Notes`, `guide/setup.md`,
`notes/ideas.md` and `reference/sheet.pdf` (none changed at c4).

### History checks after c4

- No version, snapshot or hash: no `reference/faq.md`, no `notes/scratch.md`.
- At c1's hash: both exist, with every c1 link above.
- At c2's hash: `faq.md § Does it run on a Mac?` has its open `drifted` record.
- `setup.md § macOS` / `§ Mac` is one path id across all four snapshots; its name at c1 is `macOS`.
- No row was deleted.
