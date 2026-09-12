# Deterministic edges from long-form documents — primary-source research

Access date for every source below: **2026-09-12**. No design recommendation is given (out of scope by dispatch).

Note on quoting method: where a source is served as HTML (W3C EPUB 3.3, SPAR ontologies), the quoted
text was extracted from the fetched HTML with whitespace normalized (`strip.py` in this scratchpad).
Wording is verbatim; inter-element whitespace is not byte-exact. CommonMark quotes are byte-exact from
`spec.txt`. GROBID quotes are byte-exact from the repo `.md` source. Crossref quotes are byte-exact
from the REST API JSON.

---

## 1. Markdown

### 1.1 CommonMark specifies link syntax, NOT link RESOLUTION — VERIFIED
PRIMARY · CommonMark Spec 0.31.2, `https://spec.commonmark.org/0.31.2/spec.txt` (fetched 2026-09-12).

Verbatim, `spec.txt:7481-7491`:
> "A [link destination](@) consists of either
>
> - a sequence of zero or more characters between an opening `<` and a
>   closing `>` that contains no line endings or unescaped
>   `<` or `>` characters, or
>
> - a nonempty sequence of characters that does not start with `<`,
>   does not include [ASCII control characters][ASCII control character]
>   or [space] character, and includes parentheses only if (a) they are
>   backslash-escaped or (b) they are part of a balanced pair of
>   unescaped parentheses."

A `rg -in "relative (url|link|path)|resolv" spec.txt` over the whole 9748-line spec returned only
three hits, none of them about URL resolution (`spec.txt:237` on `Markdown.pl` bugs, `:6268` on
emphasis ambiguity, `:9604` on the reference-link parsing appendix).

**Consequence for edge derivation:** the spec gives you the destination *string*. Turning
`../notes/b.md#heading` into an edge to a file on disk is **file-system/URL resolution the spec does
not define**. It is deterministic, but it is *your* determinism, not CommonMark's.

### 1.2 Heading hierarchy is NOT containment in CommonMark — VERIFIED (REFUTES the common assumption)
PRIMARY · same source. Verbatim, `spec.txt:852-862`:
> "## Container blocks and leaf blocks
>
> We can divide blocks into two types:
> [container blocks](#container-blocks),
> which can contain other blocks, and [leaf blocks](#leaf-blocks),
> which cannot.
>
> # Leaf blocks
>
> This section describes the different kinds of leaf block that make up a
> Markdown document."

ATX headings are defined inside the "Leaf blocks" chapter. `rg -n "hierarch|nest.*section|sectioning"
spec.txt` returned **zero hits**. CommonMark has no `section` element, no nesting of content under a
heading, and no notion of a heading "containing" what follows it.

**Consequence:** "`##` under `#` is containment" is a **convention applied by the consumer**, not a
spec-guaranteed structure. It is deterministic to compute (monotone level stack over the flat block
sequence) but it is derived, and the spec offers no tie-breaking for level skips (`#` → `###`).

### 1.3 Reference-style links — VERIFIED, and matching is case-insensitive
PRIMARY · same source, section "Link reference definitions", quoted via WebFetch of
`https://spec.commonmark.org/0.31.2/`:
> "A link reference definition consists of a link label, optionally preceded by up to three spaces of
> indentation, followed by a colon (`:`), optional spaces or tabs (including up to one line ending), a
> link destination, optional spaces or tabs (including up to one line ending), and an optional link
> title."

and:
> "matching of labels is case-insensitive."

**Consequence:** reference links are fully deterministic *within a single document* — definition and
use are both in the same file, and the label-normalization rule is specified. This is the cleanest
deterministic Markdown edge of the three.

### 1.4 Wikilinks `[[...]]` are NOT CommonMark and NOT GFM — VERIFIED
- `rg -c "wikilink" spec.txt` → **exit 1, zero matches** (CommonMark 0.31.2).
- CommonMark actively parses `[[foo]]` as *nested link labels*, not a wikilink. Verbatim example,
  `spec.txt:8243-8250`:
  ```
  ```````````````````````````````` example
  [[[foo]]]

  [[[foo]]]: /url
  .
  <p>[[[foo]]]</p>
  <p>[[[foo]]]: /url</p>
  ````````````````````````````````
  ```
  i.e. the spec's expected output is the **literal text**, no link.
- PRIMARY · GFM Spec, `https://github.github.com/gfm/` (fetched 2026-09-12):
  > "GFM is a strict superset of CommonMark. All the features which are supported in GitHub user
  > content and that are not specified on the original CommonMark Spec are hence known as
  > **extensions**."
  The extensions enumerated on that page are tables, task list items, strikethrough, extended
  autolinks, disallowed raw HTML. `[[...]]` is not among them.

### 1.5 Obsidian wikilink syntax — VERIFIED (vendor-primary)
PRIMARY (vendor) · `https://obsidian.md/help/links` (fetched 2026-09-12; `help.obsidian.md/links`
301-redirects here).
> "Wikilink: `[[Three laws of motion]]` or `[[Three laws of motion.md]]`"
> "Markdown: `[Three laws of motion](Three%20laws%20of%20motion)` or `[Three laws of motion](Three%20laws%20of%20motion.md)`"

Both forms "are equivalent, and they appear the same way in the editor and links to the same note."

Sub-document targets:
> "`[[About Obsidian#Links are first-class citizens]]`" (heading link)
> "You can link to a block by adding `#^` at the end of your link destination, followed by a unique
> block identifier. For example: `[[2023-01-01#^37066d]]`."
> Display text: "Use a vertical bar (`|`) to change the display text" — "`[[Example|Custom name]]`"

**UNVERIFIED on that page:** Obsidian's *ambiguity resolution* when two notes share a basename (the
commonly cited "shortest path when possible" setting). The page I retrieved did not state a
resolution algorithm. Do not assert one.

### Markdown — what is deterministic, summarized
| Edge | Determinism | Authority |
|---|---|---|
| inline/reference link → destination string | YES | CommonMark (specified) |
| destination string → target file | YES, but by consumer-defined path resolution | NOT CommonMark |
| reference-label → definition (same file) | YES, case-insensitive | CommonMark (specified) |
| heading level → containment tree | YES to compute, but a convention | NOT CommonMark (headings are leaf blocks) |
| `[[wikilink]]` → note | vendor syntax only; basename ambiguity resolution UNVERIFIED | Obsidian docs, not CommonMark/GFM |

---

## 2. Academic papers

### 2.1 GROBID — what it extracts and its OWN accuracy claims — VERIFIED
PRIMARY · `https://raw.githubusercontent.com/kermitt2/grobid/master/doc/Introduction.md`
(fetched 2026-09-12; also rendered at `https://grobid.readthedocs.io/en/latest/Introduction/`).
Byte-exact quotes:

> "__References extraction and parsing__ from articles in PDF format, around .87 F1-score against on
> an independent PubMed Central set of 1943 PDF containing 90,125 references, and around .90 on a
> similar bioRxiv set of 2000 PDF (using the Deep Learning citation model). All the usual publication
> metadata are covered (including DOI, PMID, etc.)."

> "__Citation contexts recognition and resolution__ of the full bibliographical references of the
> article. The accuracy of citation contexts resolution is between .76 and .91 F1-score depending on
> the evaluation collection (this corresponds to both the correct identification of the citation
> callout and its correct association with a full bibliographical reference)."

> "Parsing of __references in isolation__ (above .90 F1-score at instance-level, .95 F1-score at field
> level, using the Deep Learning model)."

> "__Consolidation/resolution of the extracted bibliographical references__ using the
> [biblio-glutton](https://github.com/kermitt2/biblio-glutton) service or the
> [Crossref REST API](https://api.crossref.org). In both cases, DOI/PMID resolution performance is
> higher than 0.95 F1-score from PDF extraction."

GROBID also claims header extraction, full-text extraction/structuring with document segmentation,
PDF coordinates, name/affiliation/date parsing, patent references, funding info, and "more than 55
final labels" (WebFetch of the readthedocs Introduction page, 2026-09-12).

**CRITICAL framing:** GROBID is **not deterministic**. Its own numbers are F1 scores from CRF/Deep
Learning models. A paper-derived citation edge via PDF is a *statistical* edge with a stated error
rate (≈0.87–0.90 F1 for reference extraction; 0.76–0.91 for tying an in-text callout to a reference).
It sits between "deterministic structure" and "LLM inference", and must not be filed under either.

### 2.2 Crossref — reference lists carrying DOIs — VERIFIED by executing the API
PRIMARY · `https://api.crossref.org/works/10.1038/nature12373` (queried 2026-09-12 with a polite
User-Agent). Byte-exact fields from the returned JSON:
- `"reference-count":30`
- `"is-referenced-by-count":1817`
- Inside the `reference` array: **29 of 30** entries carry a `"DOI"` key (measured:
  `rg -o '"reference":\[.*' cr.json | rg -o '"DOI":"' | wc -l` → 29); all 30 carry `"key"` and all 30
  carry `"unstructured"`.

So for this record a **deterministic, exact, no-inference** citing→cited-DOI edge exists for 29 of 30
references, and one reference is available only as an unstructured string.

**Coverage caveat — Crossref's own framing.** PRIMARY ·
`https://www.crossref.org/documentation/reports/participation-reports/` (fetched 2026-09-12).
Participation Reports measure, per member, the "Percentage of records that include reference lists in
their metadata", across 11 metadata elements and nine work types, and exist so members can "compare
your performance to others". **The existence of this report is itself the evidence that reference
presence is member-dependent and not universal.** I did not retrieve a corpus-wide percentage figure
from a Crossref primary page — see UNKNOWNS.

### 2.3 OpenAlex — `referenced_works` and its stated incompleteness — VERIFIED
PRIMARY (vendor) · `https://help.openalex.org/data/works/citations/` (fetched 2026-09-12; the older
`docs.openalex.org/api-entities/works/work-object` 301-redirects to `help.openalex.org`).

Quoted from that page:
> "When OpenAlex creates a work record, it pulls the reference list from the record's source
> (Crossref, PubMed, and similar)."

References may also be extracted directly from the PDF for open-access works, "which fills gaps".
Matching is by DOI, described as "highly reliable", falling back to "other bibliographic metadata
(less reliable)".

On incompleteness, the page states a work's reference list "can be _shorter_ than the reference list
printed in its PDF", giving these reasons: the cited work is not in OpenAlex (unmatched references are
dropped); the source record's references differ from the final PDF; many Crossref records contain no
references at all; a reference without a DOI failed metadata matching.

**Consequence:** `referenced_works` is a **lossy, recall-limited** projection of the true reference
list, by the vendor's own statement. Precision of DOI-matched edges is claimed high; recall is
explicitly not guaranteed.

### 2.4 Section structure of papers
- From a **PDF**: GROBID "full text extraction and structuring … document segmentation" — model-based,
  no accuracy figure quoted for section segmentation in the text I retrieved. Treat as UNVERIFIED for
  a numeric reliability claim.
- From **publisher XML (JATS/TEI)**: deterministic by construction — but I did not fetch the JATS tag
  library in this session, so I make no cited claim about it. See UNKNOWNS.

---

## 3. Books / EPUB

PRIMARY · W3C Recommendation **EPUB 3.3**, `https://www.w3.org/TR/epub-33/` (fetched 2026-09-12).
Quotes are from the extracted text of that page.

### 3.1 A conforming publication MUST have both a package document and a nav document — VERIFIED
> "MUST contain a package document that conforms to 5. Package document and meet all publication
> resource requirements for the package document."
> "MUST contain an EPUB navigation document that conforms to 7. EPUB navigation document."

### 3.2 The spine — REQUIRED, ordered, and it constrains hyperlink targets — VERIFIED
> "5.7.1 The spine element The spine element defines an ordered list of manifest item references that
> represent the default reading order."
> "Element Name: spine Usage: REQUIRED third child of package , following manifest . Attributes: id
> [optional] page-progression-direction [optional] toc [optional] (legacy) Content Model: itemref [1
> or more] The spine MUST specify at least one EPUB content document or foreign content document."

And — directly load-bearing for internal cross-reference edges:
> "EPUB creators MUST list in the spine all EPUB and foreign content documents that are hyperlinked to
> from publication resources in the spine , where hyperlinking encompasses any linking mechanism that
> requires the user to navigate away from the current resource."
> "Common hyperlinking mechanisms include the href attribute of the [ html ] a and area elements and
> scripted links (e.g., using DOM Events and/or form elements)."
> "The requirement to list hyperlinked resources applies recursively (i.e., EPUB creators must list all
> EPUB and foreign content documents hyperlinked to from hyperlinked documents, and so on.)."
> "EPUB creators also MUST list in the spine all EPUB and foreign content documents hyperlinked to from
> the EPUB navigation document , regardless of whether EPUB creators include the EPUB navigation
> document in the spine ."

Scope limit, also verbatim:
> "Note As hyperlinks to resources outside the EPUB container are not publication resources , they are
> not subject to the requirement to include in the spine (e.g., web pages and web-hosted resources)."

### 3.3 `toc` nav — the only MANDATORY navigation aid; hierarchy is real but ORDER is only SHOULD
> "This specification defines three types of navigation aid: toc Identifies the nav element that
> contains the table of contents."
> "The toc nav is the only navigation aid that EPUB creators must include in the EPUB navigation
> document."
> "7.4.2 The toc nav element The primary navigational hierarchy of an EPUB publication is defined in a
> nav element [ html ] whose epub:type attribute set to the value \" toc \" [ epub-ssv-11 ] (i.e., the
> toc nav element)."
> "EPUB creators SHOULD order the references in the toc nav element such that they reflect both: the
> order of the referenced EPUB content documents in the spine ; and the order of the targeted elements
> within their respective EPUB content documents ."

`page-list` and `landmarks` are optional:
> "The page-list nav element is OPTIONAL in EPUB navigation documents and MUST NOT occur more than once."

**Consequence:** ToC nesting (nested `ol`/`li` in `toc` nav) is a **guaranteed-present, deterministic
containment hierarchy**. Its agreement with spine order is a SHOULD, so toc-order and spine-order can
legitimately disagree and a consumer must not assume they are the same tree.

### 3.4 NCX — legacy, optional, superseded — VERIFIED
> "5.9.5 NCX The NCX [ opf-201 ] provides a table of contents for EPUB 2 reading systems ."
> "Note The EPUB navigation document replaces the NCX for EPUB 3 reading systems."
> "5.9 Legacy features 5.9.1 Introduction The package document legacy features are retained from EPUB 2
> only to allow EPUB creators to author content that can function, to some degree, in reading systems
> that only support EPUB 2 publications."
> "5.9.2 Support EPUB creators MAY include the legacy features defined in this section for compatibility
> purposes with EPUB 2 reading systems."

So: **NCX MUST NOT be relied on as present in EPUB 3.3.** It is a MAY.

### 3.5 Index terms — NOT guaranteed by EPUB 3.3
The WebFetch of the spec reported no normative requirement for index structure, and my greps over the
extracted text surfaced `index` only in the legacy/structural-vocabulary vicinity, not as a
conformance requirement. **An EPUB index, where present, comes from the separate EPUB Indexes spec /
`epub:type` structural semantics vocabulary, which I did NOT retrieve this session.**
Status: **UNVERIFIED — could not retrieve.** Do not claim index-term edges are spec-guaranteed.

---

## 4. What fraction needs semantic inference?

### VERDICT: **UNKNOWN — no measured study retrieved.**

What I tried (2026-09-12):
- WebSearch: *"measured study fraction of document relationships recoverable from explicit structure
  versus requiring semantic inference knowledge graph documents"* — returned KG-construction surveys
  (arXiv 2511.05991, 2310.04835, 2207.03771, etc.), none of which measures this ratio. The search
  tool's own summary stated: "I could not locate a specific empirical study measuring what fraction of
  document relationships can be recovered from explicit document structure versus requiring semantic
  inference in knowledge graph construction."
- WebSearch: *"separate structural and semantic edge types document knowledge graph hyperlink versus
  inferred relation evaluation"* — returned link-prediction papers (SASILP, relation-semantic fusion),
  which measure *link prediction accuracy*, not the structural/semantic split of a real document corpus.

**What CAN be said, sourced, without inventing a number:**
- OpenAlex states outright that `referenced_works` "can be _shorter_ than the reference list printed in
  its PDF" and lists four causes — i.e. even the *purely structural* citation edge is incomplete in
  practice, with no stated recall figure (§2.3).
- GROBID's citation-context resolution is 0.76–0.91 F1 (§2.1) — so even connecting a citation to its
  in-text use, arguably the most mechanical "semantic-adjacent" task, is not solved deterministically.
- SciCite (§5.2) exists as a labelled dataset *because* citation intent is not derivable from the
  citation edge, but the paper does not quantify what fraction of document relationships are of that
  kind.

Anyone stating a percentage here is stating an opinion. **UNKNOWN.**

---

## 5. Structural vs semantic edges — published work, and whether they are separated

### 5.1 CiTO — separates the factual citation edge from its rhetorical characterization — VERIFIED
PRIMARY · SPAR Ontologies, CiTO current, `https://sparontologies.github.io/cito/current/cito.html`
(fetched 2026-09-12). Extracted-text quotes:

> "CiTO)_** is an ontology written in OWL 2 DL to enable characterization of the nature or type of
> citations, both factually and rhetorically, and to permit these descriptions to be published on the
> Web."
> "CiTO allows one to create metadata describing citations that are distinct from metadata describing
> the cited works themselves, and permits the motives of an author when referring to another document
> to be captured."
> "CiTO contains just two main object properties, `cito:cites` and its inverse `cito:isCitedBy`, each of
> which has forty-one sub-properties, plus four additional generic object properties – i.e.
> `cito:shareAuthorWith`, `cito:sharesAuthorInstitutionWith`, `cito:sharesFundingAgencyWith` and
> `cito:likes` – that may be used even outside a citation."
> "cites another one (i.e., the cited paper) according to a particular citation function (e.g.,
> `cito:extends`, `cito:usesMethodIn`, `cito:supports`)."
> "CiTO makes available a mechanism that permits the citation itself to be reified, so that it can
> become the subject or object of other RDF statements."

The property list retrieved from the same page includes, verbatim in sequence: "cites cites as
authority cites as data source cites as evidence cites as metadata document cites as potential
solution cites as recommended reading cites as related cites as source document cites for information
compiles confirms contains assertion from corrects …".

**This is the direct answer to the question.** CiTO's architecture is exactly the structural/semantic
separation: `cito:cites` is the bare, deterministically-derivable edge; the 41 sub-properties are the
semantic characterizations, and they are **sub-properties**, not alternatives — so a consumer that only
trusts structure can query `cito:cites` and get everything, while a consumer wanting intent queries the
specialization. Citation reification lets the edge itself carry further statements.

### 5.2 SciCite / ACL-ARC — semantic citation intent is an ML task with stated error — VERIFIED
PRIMARY · Cohan et al., "Structural Scaffolds for Citation Intent Classification in Scientific
Publications", `https://arxiv.org/abs/1904.01608` (abstract fetched 2026-09-12). Verbatim abstract:

> "Identifying the intent of a citation in scientific papers (e.g., background information, use of
> methods, comparing results) is critical for machine reading of individual publications and automated
> analysis of the scientific literature. We propose structural scaffolds, a multitask model to
> incorporate structural information of scientific papers into citations for effective classification of
> citation intents. Our model achieves a new state-of-the-art on an existing ACL anthology dataset
> (ACL-ARC) with a 13.3% absolute increase in F1 score, without relying on external linguistic resources
> or hand-engineered features as done in existing methods. In addition, we introduce a new dataset of
> citation intents (SciCite) which is more than five times larger and covers multiple scientific domains
> compared with existing datasets."

Note what the title itself asserts: *structural* information is used as a **scaffold** to predict the
*semantic* label. The two are treated as distinct information sources.

### 5.3 DoCO — a separate ontology for structural containment — VERIFIED
PRIMARY · SPAR Ontologies, DoCO current, `https://sparontologies.github.io/doco/current/doco.html`
(fetched 2026-09-12).
> "a general unifying ontological framework for describing different aspects related to the content of
> scientific and other scholarly texts"

DoCO models chapters, sections, parts, paragraphs, sentences, lists, footnotes, formulae, tables,
figures, bibliographies, indexes, appendices, abstracts, prefaces, colophons. Containment is expressed
through `po:contains` / `po:isContainedBy` (Pattern Ontology) and `dcterms:hasPart` /
`dcterms:isPartOf`.

**The separation is at the ONTOLOGY level in the SPAR family:** structural containment lives in DoCO,
citation (and its rhetorical typing) lives in CiTO. They are different vocabularies with different
properties — the strongest sourced evidence in this report that published systems do keep the two apart.

---

## UNKNOWNS

1. **Fraction of document relationships needing semantic inference — UNKNOWN.** No measured study
   retrieved; two targeted searches returned only surveys and link-prediction work. (§4)
2. **Obsidian basename-ambiguity resolution — UNVERIFIED.** `obsidian.md/help/links` as retrieved
   states the syntaxes and equivalence but no resolution algorithm for two notes sharing a name.
3. **Crossref corpus-wide reference coverage percentage — UNVERIFIED.** Participation Reports prove
   coverage is measured per member and varies; I did not retrieve a primary Crossref page stating an
   overall percentage of records carrying reference lists. A WebSearch summary cited a ~50M-with-
   references / ~30M-open figure from the 2020 public data file, but I did not fetch that primary page
   and therefore do NOT assert it.
4. **EPUB index terms — UNVERIFIED.** EPUB 3.3 as retrieved carries no normative index requirement;
   the EPUB Indexes spec and the `epub:type` structural semantics vocabulary were not retrieved.
5. **JATS / TEI section-structure guarantees — UNVERIFIED.** Not fetched this session. GROBID's own
   section-segmentation accuracy also has no numeric claim in the text I retrieved.
6. **GROBID's F1 numbers are self-reported** on its own documentation against PMC/bioRxiv sets. I did
   not retrieve a third-party replication.
7. **EPUB/SPAR quotes are whitespace-normalized** from fetched HTML, not byte-exact from the source
   document. Wording is verbatim; spacing is not.

---

## SELF-AUDIT

| # | Claim | Backing tool call this session | Verdict |
|---|---|---|---|
| 1 | CommonMark defines link destination syntax | Bash curl `spec.commonmark.org/0.31.2/spec.txt` + Read 7481-7494 | VERIFIED |
| 2 | CommonMark does not specify relative-URL resolution | Bash `rg -in "relative (url\|link\|path)\|resolv"` → 3 unrelated hits | VERIFIED |
| 3 | Link reference definition syntax + case-insensitive label matching | WebFetch `spec.commonmark.org/0.31.2/` | VERIFIED |
| 4 | ATX headings are leaf blocks; no section/hierarchy in spec | Bash `rg -n "^## Container blocks"`, Read 852-865; `rg -n "hierarch\|sectioning"` → 0 | VERIFIED |
| 5 | `wikilink` appears 0 times in CommonMark 0.31.2 | Bash `rg -c "wikilink" spec.txt` → exit 1 | VERIFIED |
| 6 | CommonMark renders `[[[foo]]]` as literal text | Read spec.txt 8243-8250 (spec example block) | VERIFIED |
| 7 | GFM is a strict superset; wikilinks not an extension | WebFetch `github.github.com/gfm/` | VERIFIED |
| 8 | Obsidian wikilink / heading / block / alias syntax | WebFetch `obsidian.md/help/links` | VERIFIED |
| 9 | Obsidian ambiguity resolution algorithm | same fetch — absent | UNVERIFIED |
| 10 | GROBID reference extraction ≈.87/.90 F1 | Bash curl of `doc/Introduction.md` + `rg -n "F1-score"` | VERIFIED (self-reported) |
| 11 | GROBID citation-context resolution .76–.91 F1 | same | VERIFIED (self-reported) |
| 12 | GROBID references-in-isolation >.90/.95 F1 | same | VERIFIED (self-reported) |
| 13 | GROBID DOI/PMID resolution >0.95 F1 | same | VERIFIED (self-reported) |
| 14 | GROBID extraction feature list, "more than 55 final labels" | WebFetch grobid.readthedocs.io Introduction | VERIFIED |
| 15 | Crossref record carries `reference` array with DOIs; 29/30 on 10.1038/nature12373 | Bash curl `api.crossref.org/works/...` + two `rg -o \| wc -l` counts | VERIFIED (single record, n=1 — NOT a corpus claim) |
| 16 | Crossref Participation Reports measure "% of records that include reference lists" | WebFetch crossref.org participation-reports | VERIFIED |
| 17 | Crossref corpus-wide reference coverage % | not fetched from primary | UNVERIFIED — excluded from findings |
| 18 | OpenAlex builds `referenced_works` from source records + OA PDFs; DOI match "highly reliable" | WebFetch `help.openalex.org/data/works/citations/` | VERIFIED |
| 19 | OpenAlex states `referenced_works` can be shorter than the printed list, 4 reasons | same | VERIFIED |
| 20 | EPUB 3.3 conformance requires package doc AND nav doc | Bash curl + strip.py + Read epub33.txt 186-191 | VERIFIED |
| 21 | spine REQUIRED, ordered, ≥1 itemref | Read epub33.txt 977-980 | VERIFIED |
| 22 | spine MUST list all internally hyperlinked content docs, recursively | Read epub33.txt 981-985 | VERIFIED |
| 23 | toc nav is the only mandatory navigation aid | Read epub33.txt 1229-1230 | VERIFIED |
| 24 | toc nav is "the primary navigational hierarchy"; spine-order agreement is SHOULD | Read epub33.txt 1234-1236 | VERIFIED |
| 25 | page-list nav is OPTIONAL | Read epub33.txt 1240 | VERIFIED |
| 26 | NCX is a legacy feature, MAY, replaced by nav doc | Read epub33.txt 1026-1031, 1041-1043 | VERIFIED |
| 27 | EPUB 3.3 guarantees index terms | not established | UNVERIFIED — stated as such |
| 28 | No measured study on structural-vs-semantic fraction | 2 WebSearch calls, both negative | UNKNOWN — reported as such |
| 29 | CiTO purpose, 2 main properties + 41 sub-properties each, reification | Bash curl cito.html + strip.py + rg; lines 5,7,8,10,11,12 of cito.txt | VERIFIED |
| 30 | SciCite abstract, intent categories, +13.3% absolute F1 | WebFetch `arxiv.org/abs/1904.01608` | VERIFIED |
| 31 | DoCO purpose, components, po:contains/dcterms:hasPart | WebFetch sparontologies doco | VERIFIED |
| 32 | SPAR separates structure (DoCO) from citation typing (CiTO) | follows from #29 + #31, both fetched | VERIFIED |

No claim in the findings above lacks a row here. Claims #9, #17, #27 are labelled UNVERIFIED in place
and are not used to support any conclusion. Claim #15 is explicitly scoped to one record.

**Instruction-integrity note:** I received no mid-session instruction preferring shell tools over the
built-in Read/Write tools. Shell was used only to RUN `curl`, `rg`, `wc` and a scratchpad-local
`python3 -B strip.py`; every file read in this session went through `Read`, and the only file written
is this report plus that scratchpad helper. No repository file was created, modified, or staged.
