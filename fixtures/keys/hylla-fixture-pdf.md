# hylla-fixture-pdf — expected graph and doc links per commit

The answer key for the PDF-only fixture. It is built to serve as the doc-link plan's **D1p** set
(`docs/reference/DOC_LINKING_PLAN_2026-10-04.md` §1c and §5b).
Rulings: DL-348 items 1, 4 and 7; DL-217; DL-420; DL-479; DL-485 items 1, 4 and 5.

## How to read this

**Node names.** `file.pdf` is the PDF's file-level node (`doc.Doc`); `file.pdf p1`, `p2` are its
pages (`doc.Page`). Chunks under a page follow the page. Paths are relative to the artifact root.

**Window words:** OPEN, CLOSE, REVERSION, STAY — as in `hylla-fixture-ts/EXPECTED.md`. A page
REVERSIONs when its text changes; the `doc.Doc` REVERSIONs when any page does. A page whose text
did not change STAYs even though the file's byte offsets moved (the xref table is rewritten).

**The files.** Uncompressed PDF 1.4, ASCII only, one Type1 font (Helvetica), no JavaScript, no
embedded files, no forms. They are written byte-exact by a script (`mkpdf.py`, in the fixture
sources' `_verify/`), never by a text editor: every xref entry must be exactly 20 bytes, ending in
space + LF (PDF 32000-1 §7.5.4), and an editor that strips trailing spaces makes it 19, which lopdf
refuses ("invalid file trailer"). Checked on every file:
- `pdfcheck.py`: header, `startxref`, every xref entry 20 bytes and pointing at its object,
  `/Size`, every stream `/Length`, ASCII only, and none of the keys or names the gate warns on
  (`/JS`, `/JavaScript`, `/AA`, `/OpenAction`, `/Launch`, `/EF`, `/EmbeddedFile(s)`,
  `/RichMedia`, `/XFA`, `/AcroForm`, `/Encrypt`);
- lopdf 0.44.0, the version Hylla locks and `hylla-doc/src/gate.rs` parses with, loads each with
  the right page count (a 19-byte-entry copy fails to load: the positive control);
- `pdfinfo` and `pdftotext` (poppler) open each; the text below is what `pdftotext` extracts.

So they pass the pure-Rust pre-parse gate unchanged: lopdf parses them, and no warning key is
present.

**Trust (DL-420).** A PDF can carry malware, so the ingest asks "do you trust this source?" first.
A test approves it explicitly and records that it did.

**Verbs:** `links-to` (doc → doc, sure), `cites` (only when an in-corpus node carries the DOI),
`judged-links-to` / `judged-cites` (LLM tier).

**Doc → doc drift rows exist only when doc → doc checks are on** (DL-479 item 2). One row per owed
check: the page, one link, one change. A page has no locator, so it changed when any of its chunks
changed (plan F16); a `doc.Doc` changed when any page under it did. `summary_stale` is the verdict's
flag (F17). Judged links count too (F21) and are reported "inferred link".

**Re-summarise.** OPEN and REVERSION nodes are summarised; STAY nodes are not (DL-485 item 5).

**Every ingest:** pass `LICENSE` in the ignore list (no route; it would refuse the whole ingest).

**Versions.** No tags. Commits by git hash (snapshots 1-3).

---

## Page text (as `pdftotext` extracts it)

| page | text |
|---|---|
| `paper.pdf p1` | "A Tiny Paper on Rounding" · "Abstract. We compare rounding rules [1] and their effect on totals [2]." · "Section 2 has the results." · "The worked examples are in appendix.pdf." |
| `paper.pdf p2` (c1) | "2 Results" · "Half-up rounding sends 2.5 to 3." · "References" · "[1] D. E. Knuth. The Art of Computer Programming, Vol. 2. doi:10.5555/1234567" · "[2] A. Author. Totals and Taxes. https://example.com/totals" |
| `paper.pdf p2` (c2, c3) | as c1, but "Half-up rounding sends 2.5 to 3 and -2.5 to -2." |
| `appendix.pdf p1` | "Appendix A. Worked examples" · "2.5 rounds to 3 and 2.4 rounds to 2." · "Back to the paper: paper.pdf" |
| `errata.pdf p1` | "Errata" · "In paper.pdf, reference [1] should cite Volume 2, Third Edition." |

Document titles (Info dictionary): "A Tiny Paper on Rounding", "Appendix A", "Errata".

---

## c1 — paper and appendix (snapshot 1)

| word | nodes |
|---|---|
| OPEN | `paper.pdf`, `paper.pdf p1`, `paper.pdf p2` · `appendix.pdf`, `appendix.pdf p1` |

### Sure links at c1 (the exact answer key)

| from | annotation | expected |
|---|---|---|
| `paper.pdf p1` | Link, `/Dest` to page 2 ("Section 2 has the results.") | links-to `paper.pdf p2` |
| `paper.pdf p1` | Link, `/URI (appendix.pdf)` | repo-relative path, resolved like a Markdown link (plan §1c): links-to `appendix.pdf` |
| `paper.pdf p2` | Link, `/URI (https://example.com/totals)` | no edge; in `external_links` |
| `paper.pdf p2` | text `doi:10.5555/1234567` | no in-corpus node carries this DOI: no `cites`; in `external_links` |
| `paper.pdf` | outline item "Results" to page 2 | a bookmark, not a link: no edge (plan §1c) |
| `appendix.pdf p1` | Link, `/URI (paper.pdf)` | links-to `paper.pdf` |

### Judged links at c1 (agent-proposed seed, DL-485 item 1)

| from | verb | to | why |
|---|---|---|---|
| `paper.pdf p1` callout "[1]" | judged-cites | reference [1] on `paper.pdf p2` | numbered citation to its bibliography entry |
| `paper.pdf p1` callout "[2]" | judged-cites | reference [2] on `paper.pdf p2` | as above |
| `appendix.pdf p1` | judged-links-to | `paper.pdf p2` | its examples are the results' rounding rule |

---

## c2 — revise the results page, add errata (snapshot 2)

| word | nodes |
|---|---|
| OPEN | `errata.pdf`, `errata.pdf p1` |
| REVERSION | `paper.pdf p2` (text changed) and its chunks · `paper.pdf` |
| STAY | `paper.pdf p1` · `appendix.pdf`, `appendix.pdf p1` |

### Link changes at c2

| from | change |
|---|---|
| `errata.pdf p1` | Link `/URI (paper.pdf)`: links-to `paper.pdf` (OPEN) |
| `paper.pdf p1` | links-to `paper.pdf p2`: closes and reopens (its target REVERSIONed) |
| `appendix.pdf p1` | links-to `paper.pdf`: closes and reopens |

### Doc → doc drift rows at c2 (only when on)

| row on | linked end | why | expected verdict | `summary_stale` |
|---|---|---|---|---|
| `paper.pdf p1` | `paper.pdf p2` | the internal link's target page changed (a `doc.Page` target with no locator, plan F16) | `Matches` ("Section 2 has the results.") | false |
| `appendix.pdf p1` | `paper.pdf` | a page under the linked document changed | `Matches` ("Back to the paper") | false |
| `paper.pdf p1` | reference [1] on `paper.pdf p2`, via `judged-cites` (inferred) | the page holding it changed | `Matches`: the reference text did not change | false |
| `paper.pdf p1` | reference [2] on `paper.pdf p2`, via `judged-cites` (inferred) | as above | `Matches` | false |
| `appendix.pdf p1` | `paper.pdf p2`, via `judged-links-to` (inferred) | the page changed | `Matches`: the appendix's examples (2.5 → 3, 2.4 → 2) still follow the stated rule | false |

**No row:** `paper.pdf p1` to `appendix.pdf` (the appendix did not change); `errata.pdf p1` to
`paper.pdf` (`errata.pdf` is new at c2: a doc with no base version owes no check).

---

## c3 — remove the appendix (snapshot 3)

| word | nodes |
|---|---|
| CLOSE | `appendix.pdf`, `appendix.pdf p1`, and its link to `paper.pdf` (history: snapshots 1-2) |
| STAY | every node of `paper.pdf` and `errata.pdf` |

`paper.pdf` did not change, but its p1 link to `appendix.pdf` now has no target: links-to CLOSES
and the link is reported broken.

### Doc → doc drift rows at c3 (only when on)

| row on | linked end | why | expected verdict | `summary_stale` |
|---|---|---|---|---|
| `paper.pdf p1` | `appendix.pdf` | target closed (deleted) | **`Drifted`**: "The worked examples are in appendix.pdf." names a file that is gone | — |

The record stays open: nothing in this repo fixes it.

**DL-485 item 4.** The c2 rows on `appendix.pdf p1` (both `matched`) close with the appendix, at
snapshot 3, keeping their state, and stay in history. The judged link from `appendix.pdf p1`
closes with its source.

### History checks after c3

- No version, snapshot or hash: no `appendix.pdf`.
- At c1's hash: `appendix.pdf` and both its links exist; `paper.pdf p2` has the c1 text.
- At c2's hash: `paper.pdf p2` has the c2 text and `errata.pdf` exists.
- No row was deleted.
