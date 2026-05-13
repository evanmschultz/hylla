# DROP_5.3 — Research Stream B — Unstructured Doc Parsing Libraries + ta vs goldmark Deep Compare

**Authored**: 2026-05-13 by go-research-agent (Stream B).
**Output path** (this file): `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/RESEARCH/doc_parsing_libs.md`.
**Status**: research findings, no decisions. Recommendations are option-sets for the orchestrator + dev to ratify.

This document compiles findings for the polyglot-foundation rebuild's choice of Go libraries to parse unstructured document content (markdown, pdf, docx, doc, txt, rst, adoc, org) and to produce **deterministic hierarchical identifiers** per chunk/section/heading. The central org-strategic question is `ta` vs `goldmark` for markdown.

---

## §1 — Goals + constraints

### §1.1 Three goals carried verbatim from the spawn

1. **Per-file-type library matrix.** Evaluate Go libraries for: `.md`, `.pdf` (general + paper-like academic), `.docx`, `.doc`, `.txt`, `.rst`, `.adoc`, `.org`, and any Go-native multi-format orchestrator (Python's `unstructured.io` equivalent). Per pair assess: hierarchical AST output, deterministic ID derivation, maintenance, license, dep footprint, MVP-readiness.
2. **`ta` vs `goldmark` deep compare** for the markdown parser slot, across six angles: determinism, ta's actual ID-gen rules today, AST richness, structured editing, extensibility/polyglot, maintenance/dep cost.
3. **Recommendation** per dev's directive — *don't just pick a lib if we have something close in development we can adapt and use better*. Pick exactly one of: (a) goldmark for markdown / ta retained for structured-editing seam, (b) backport goldmark-missing features into ta, use ta as the markdown parser, (c) goldmark for parsing + ta for editing (composition), (d) some other path.

### §1.2 Constraints anchored in SPEC + project memory

- **§1.1.12** of `SPEC.md`: Hylla Go binary stays single-static, **no CGO runtime deps**. Distribution package may bundle external binaries as sibling files (the LSP shipping model), but the binary itself cannot link cgo.
- **§1.1.13** of `SPEC.md`: no SQLite. (Not directly load-bearing for doc parsing but listed for invariant context.)
- **§1.1.10** of `SPEC.md`: clean-slate rebuild from contracts, no copy-forward of current-tree implementation.
- **`feedback_no_v2_naming`** memory: no "v2" / "successor" framing — the rebuild is the design.
- **`feedback_fail_loud_always`** memory: silent precedence / silent default-coercion is wrong everywhere. Doc-parsing adapters must fail loudly on ambiguous structure rather than guessing.
- **Pre-MVP** posture (memory `project_hylla_pre_mvp`): cost ceiling on third-party dep adoption is moderate but tolerates rework. We can pick stricter libs now and replace later if the choice was wrong.

### §1.3 What "deterministic hierarchical identifier" must satisfy

This is the operational definition this research uses to grade libraries:

1. **Stability across re-parses.** Parse identical input bytes twice → same ID per section in both runs (no monotonic counters keyed off process state).
2. **Stability across re-runs from cold start.** No PID/seed/timestamp/random in the ID.
3. **Hierarchical composition.** ID for a section reflects its position in the heading tree (`<grandparent>.<parent>.<self>` or equivalent), not just the section's own text.
4. **Collision handling is explicit.** Duplicate same-position siblings must either error loudly or apply a documented deterministic rule (NOT silent renaming).
5. **Slug rules are documented + ASCII-deterministic.** Unicode normalization, case-folding, whitespace squashing all spec'd in source.

Anything that depends on document position counters keyed off in-memory render order (e.g. goldmark's default duplicate-resolution; see §3.1 below) fails (1) only if duplicate-collision actually fires — for non-colliding inputs the rule is purely text-driven and deterministic. This nuance matters for the recommendation.

---

## §2 — Per-file-type Go library matrix

Per-row sources are cited inline. UNKNOWNS are explicit. No fabricated API signatures — when Context7 doesn't return an API surface I name it as unknown rather than invent one.

### §2.1 `.md` (Markdown / CommonMark / GFM)

| Library | Hierarchical AST? | Deterministic ID? | Maintenance | License | Dep footprint | MVP-readiness | Source |
|---|---|---|---|---|---|---|---|
| `github.com/yuin/goldmark` | **Yes.** Full CommonMark AST (block + inline). `text.Segment{Start, End, Padding}` byte offsets per node (verbatim quote §3.1 below). | **Yes for unique headings; conditionally yes for duplicates.** `parser.WithAutoHeadingID()` opt-in (verbatim quote §3.1). Algorithm not exposed in Context7 README excerpts — see §3.1 UNKNOWNS. | Active; widely adopted (Hugo uses it). 52 Context7 snippets indexed. | MIT. | Pure-Go, no cgo. Multiple modules under `yuin/goldmark/*`. | **Ready out-of-the-box.** | Context7 `/yuin/goldmark` snippets quoted §3.1. |
| `github.com/evanmschultz/ta` (org-owned) | **Partial.** ATX-heading-only via `scanATX` (`ta/main/internal/backend/md/scanner.go`); body bytes are opaque. Headings at non-declared levels are body content, NOT split into AST nodes. | **Yes, hierarchical-address scheme `<type-name>.<chain-joined-with-dots>`**, see §3.2 verbatim. Collisions ARE detected (returns `ErrSlugCollision`). | Active org-controlled (recent commits include f37/f38 batch-ops + huh removal — last 20 commits 2026-04 / 2026-05). Go 1.26.2. | Org-owned, license TBD (file not consulted; not committed by this research). | Pure-Go, depends on cobra/mcp-go/bubbletea/lipgloss/charmbracelet x exp. | **Adapter not yet wired.** ta is an MCP server today, NOT a library Hylla imports. Adoption would require either (a) extracting `internal/backend/md` as an importable library + (b) writing a Hylla→ta-MCP-client adapter. See §3 + §4. | Direct read of ta/main source. |
| `github.com/gomarkdown/markdown` | Yes (CommonMark + extensions AST). | UNKNOWN — not researched (Context7 budget spent on goldmark + pdfcpu + unioffice). | UNKNOWN. | UNKNOWN. | UNKNOWN. | UNKNOWN. | — |
| `github.com/russross/blackfriday/v2` | Yes (legacy AST). | UNKNOWN. | Legacy; goldmark is the modern replacement; not researched further. | BSD-2 (commonly cited; unverified by this research). | Pure-Go. | Not recommended (community has migrated to goldmark). | — |

**Recommendation pre-view**: see §5.1. Short version: goldmark for parse; consider ta-as-MCP-client (composition) for structured editing.

### §2.2 `.pdf` — general (non-paper) PDFs

| Library | Structure-output? | Deterministic ID basis? | Maintenance | License | Dep footprint | MVP-readiness | Source |
|---|---|---|---|---|---|---|---|
| `github.com/pdfcpu/pdfcpu` | **Page-level + content-stream extraction.** `func ExtractContentFile(inFile, outDir string, selectedPages []string, conf *model.Configuration) error` — extracts PDF content streams (raw PDF source) by page selection. `func (xRefTable *XRefTable) PageContent(d types.Dict, pageNr int) ([]byte, error)` — page content in PDF syntax. **NOT** an out-of-the-box hierarchical text-section extractor. | Could derive from page number + content-stream byte offset. PDFs themselves have no canonical "section" concept; structure must be inferred. | Active. 3002 snippets at `/websites/pkg_go_dev_github_com_pdfcpu_pdfcpu`. Source reputation High. | Apache 2.0 (commonly cited for pdfcpu — unverified by this research; verify before adoption). | Pure-Go (verified via Context7 snippets — no cgo). | **Adequate for raw extraction; not adequate for paper-like section detection.** | Context7 `/websites/pkg_go_dev_github_com_pdfcpu_pdfcpu`. |
| `github.com/ledongthuc/pdf` | **Text-only**: "A simple Go library for reading PDF files that enables extraction of plain text content and styled text with font and formatting information." 36 snippets. | Same as pdfcpu — would have to infer sections from styling/font. | Active per Context7 metadata. Reputation High. Benchmark 57.3 (lower than pdfcpu). | UNKNOWN — Context7 metadata didn't list it. | Pure-Go (no cgo flagged). | **MVP-adequate for plain-text dumps**; not adequate for hierarchy. | Context7 `/ledongthuc/pdf` resolve. |
| `github.com/unidoc/unipdf` | UNKNOWN structure; not researched in depth. | UNKNOWN. | Active commercial. | **Commercial license required** (unidoc family — see §2.3 for unioffice's metered-key model — unipdf is the same model). | UNKNOWN — commercial. | **REJECTED** per pre-MVP cost + Apache-2.0-forever invariant alignment; commercial-license dep is incompatible with the rebuild's open posture. | Context7 metadata cross-ref to unioffice's metered-key model. |

**UNKNOWN block 2.2.A**: I did not directly verify pdfcpu's license file. Before adoption verify `LICENSE` in `pdfcpu/pdfcpu` repo.

**UNKNOWN block 2.2.B**: pdfcpu's `ExtractContent` returns raw PDF content streams (PDF syntax operators), not pre-flattened plain text. Producing usable per-section text from those streams requires either (a) calling a separate text-flattener step pdfcpu may expose (Context7 budget didn't surface one), or (b) using ledongthuc/pdf's text extractor on top. This is **subprocess-or-second-pass** territory and should be tagged as a per-section adapter implementation concern.

### §2.3 `.pdf` — paper-like / academic PDFs (abstract, sections, references, figures, citations)

| Library / pipeline | Status | Verdict |
|---|---|---|
| **Pure-Go academic PDF parser** | **UNKNOWN — none surfaced via Context7 budget.** Tools like grobid (Java/CRF model), science-parse (Scala+Python), anystyle (Ruby) are NOT pure-Go. | **No native Go path.** Subprocess to external tool is the only MVP path. |
| pdfcpu + custom heuristics | Possible but requires building a heading/abstract/references heuristic on top of raw text. | **Adapter-pattern viable for MVP**; section detection by regex/whitespace + font-size heuristics. Not robust enough for arbitrary academic PDFs. |
| Subprocess to grobid/science-parse | External JVM/Python tool. Sibling-binary distribution per §1.1.12 model is feasible. | **Defer post-MVP.** Sibling-bundling a JVM is a much bigger ship than sibling-bundling LSPs. |

**UNKNOWN block 2.3.A**: I did not surface ANY pure-Go academic PDF parser via the Context7 budget allotted. This is a **major capability gap** — the rebuild SPEC mentions research-paper ingest as a primary use case (§1.3 of SPEC), and there is no Go-native solution. Route this back to the orchestrator (§7.1).

### §2.4 `.docx` (OOXML Word)

| Library | Structure-output? | Deterministic ID basis? | Maintenance | License | Dep footprint | MVP-readiness | Source |
|---|---|---|---|---|---|---|---|
| `github.com/unidoc/unioffice/v2` | **Yes.** `doc.ExtractText()` returns `Items` with structured paragraph/table/hyperlink info. Style info exposed via `Heading1`/etc style names. Iterable Paragraphs() and Runs(). | Could derive from paragraph index + style name. | Active. 143 Context7 snippets. | **REQUIRES METERED KEY**: every Context7 example begins with `_ = license.SetMeteredKey("your-api-key")`. **REJECTED** per §1.1.9 Apache-2.0-forever — a metered-key commercial dep is incompatible. | Pure-Go. | **REJECTED on license.** | Context7 `/unidoc/unioffice` verbatim quotes §2.4.A below. |
| `github.com/esword618/unioffice` | Fork? UNKNOWN provenance. 35 snippets, High reputation. | UNKNOWN. | UNKNOWN. | UNKNOWN — may inherit unioffice license issues or may be open. Treat as **investigate before adopt**. | UNKNOWN. | Defer pending license review. | Context7 resolve. |
| `github.com/nguyenthenguyen/docx` | Capabilities: "reading, editing, and replacing text, links, headers, footers, and images". 22 snippets, High reputation, Benchmark 95.3. | UNKNOWN ID-derivation surface. | Apparent maintenance signal positive. | UNKNOWN — verify LICENSE before adopt. | Pure-Go (no cgo flagged). | **MVP-viable text+structure extractor.** | Context7 resolve. |
| `github.com/fumiama/go-docx` | "functional Go library for reading and writing .docx files, optimized for editing text, pictures, tables, and shapes". 4 snippets. | UNKNOWN. | Less coverage; not researched in depth. | UNKNOWN. | UNKNOWN. | Reserve as candidate. | Context7 resolve. |

**Verbatim §2.4.A — unioffice metered-key requirement** (Context7 `/unidoc/unioffice` quote):

```go
package main

import (
    "fmt"
    "github.com/unidoc/unioffice/v2/common/license"
    "github.com/unidoc/unioffice/v2/document"
    "log"
)

func main() {
    _ = license.SetMeteredKey("your-api-key")
    ...
}
```

The unioffice family is commercial. **Hylla cannot adopt unioffice without compromising §1.1.9.**

### §2.5 `.doc` (legacy Word binary)

**No Go library surfaced via Context7 budget.** The legacy `.doc` binary format requires reading Microsoft Compound File Binary Format + OLE2 streams. Pure-Go support is **UNKNOWN**.

Options:
- **Subprocess** to `libreoffice --headless --convert-to docx` and then route to the docx adapter. Subprocess + sibling-binary distribution model (per §1.1.12).
- **Defer** — `.doc` is legacy; modern docs are docx. MVP can ship without `.doc` support.

**Recommendation pre-view**: defer to post-MVP, document explicitly. Route as UNKNOWN §7.

### §2.6 `.txt` (plain text)

**No library needed.** Pure-stdlib `bufio.Scanner` walking lines; structural detection via:
- Optional `regexp` for heading patterns (e.g. `^={3,}$`, `^-{3,}$`, ALL-CAPS lines, numbered-section regexes).
- Optional indentation-based hierarchy detection.

Determinism: trivially yes if the rules are documented + deterministic. The whole "library" is hand-written in `internal/lang/txt/` (or wherever doc-side adapters live — see §6.1 of SPEC).

**MVP-readiness**: trivial. Cost is in **schema design** (what counts as a section?) not in dep adoption.

### §2.7 `.rst` (reStructuredText)

**No Go-native library surfaced via Context7 budget.** Docutils is Python.

Options:
- Subprocess to Python `docutils` (`rst2xml`, `rst2html5`) — heavy distro footprint.
- Pure-Go RST parser: **UNKNOWN** if any exists with non-trivial coverage. Not surfaced.
- **Defer** — RST is most common in Python ecosystems; less so for cross-domain corpora.

Route as UNKNOWN §7.

### §2.8 `.adoc` (AsciiDoc)

**No Go-native library surfaced via Context7 budget.** Asciidoctor is Ruby/Java.

Options:
- Subprocess to `asciidoctor` (Ruby).
- Pure-Go AsciiDoc parser: **UNKNOWN**. Not surfaced.
- **Defer** — AsciiDoc is rare outside the IBM/Red Hat / docs-as-code crowd.

Route as UNKNOWN §7.

### §2.9 `.org` (Org-mode)

Context7 returned:
- `/bzg/org-mode` — **the canonical Org-mode itself (Emacs Lisp).** NOT a Go library. (Context7 returned the org-mode reference, not a Go parser.)
- `/jkitchin/org-ref`, `/trevoke/org-gtd.el` — Emacs Lisp packages.
- `/websites/orgroam_manual` — Org-roam (Emacs).

**No Go-native Org-mode parser surfaced via Context7 budget.** The most commonly cited Go option historically is `github.com/niklasfasching/go-org` — **NOT verified by Context7 in this research**. Route as UNKNOWN §7.

### §2.10 Cross-format orchestration (Go-native `unstructured.io` equivalent)

**No Go-native equivalent surfaced via Context7 budget.** Python's `unstructured.io` covers all the formats above via subprocess composition + ML extraction. The closest Go-side is `github.com/tmc/langchaingo` (which Context7 mentioned was prioritized for budget but not queried — see §10 Hylla Feedback).

**Conclusion for §2.10**: Hylla must **build its own multi-format adapter layer** (per `internal/lang/<format>/` polyglot adapter contract, SPEC §6.1). There is no third-party Go cross-format orchestrator to lean on.

This is **load-bearing**: the rebuild's polyglot adapter pattern (one adapter per content-type) is the ONLY path for doc-side. There is no shortcut via a single library.

---

## §3 — `ta` vs `goldmark` deep compare

### §3.1 goldmark — what Context7 surfaced verbatim

**Configuration to enable heading IDs** (Context7 `/yuin/goldmark` verbatim):

```go
md := goldmark.New(
          goldmark.WithExtensions(extension.GFM),
          goldmark.WithParserOptions(
              parser.WithAutoHeadingID(),
          ),
          goldmark.WithRendererOptions(
              html.WithHardWraps(),
              html.WithXHTML(),
          ),
      )
```

**Internal processing flow** (Context7 verbatim):

```
            <Markdown in []byte, parser.Context>
                           |
                           V
            +-------- parser.Parser ---------------------------
            | 1. Parse block elements into AST
            |   1. If a parsed block is a paragraph, apply
            |      ast.ParagraphTransformer
            | 2. Traverse AST and parse blocks.
            |   1. Process delimiters(emphasis) at the end of
            |      block parsing
            | 3. Apply parser.ASTTransformers to AST
                           |
                           V
                      <ast.Node>
                           |
                           V
            +------- renderer.Renderer ------------------------
            | 1. Traverse AST and apply renderer.NodeRenderer
            |    corespond to the node type
                           |
                           V
                        <Output>
```

**Byte offsets per node** (Context7 verbatim):

> `text.Segment` has 3 attributes: `Start`, `End`, `Padding`.

**Heading attribute syntax — explicit ID** (Context7 verbatim):

```markdown
## heading ## {#id .className attrName=attrValue class="class1 class2"}

## heading {#id .className attrName=attrValue}
```

Note from Context7: "Attribute syntax is subject to change as per CommonMark discussions."

**UNKNOWN block 3.1.A — goldmark's exact AutoHeadingID generation algorithm.** Context7's README excerpts confirm `parser.WithAutoHeadingID()` exists and is opt-in. They do **NOT** quote the source-level algorithm (slugify rules, duplicate-resolution scheme, Unicode normalization choices). Verifying against `parser/auto_heading_id.go` was attempted via WebFetch — **WebFetch was denied** in this research session, so I cannot quote the source. The widely-cited behavior in the community is: lowercase + replace non-alphanumeric with `-` + trim + append `-1`, `-2`, etc. on duplicates within a document — but this is **NOT VERIFIED** by me. Treat as a **must-verify-before-adopt** item: read `parser/auto_heading_id.go` and `extension/auto_heading_id.go` from the goldmark repo before committing to goldmark for ID generation. Or override with the explicit `{#id}` attribute syntax (verbatim above) — that is fully deterministic by author intent.

### §3.2 `ta` — what the source actually does

Read directly from `/Users/evanschultz/Documents/Code/hylla/ta/main/`.

**`internal/record/record.go` — Backend interface (verbatim)**:

```go
// Backend is the per-format seam. All format-specific byte-level work
// (section scanning, canonical emission, surgical splicing) lives behind
// this interface; the lang-agnostic layer above it (schema resolution,
// validation, search, MCP routing) speaks only Section, Record, and raw
// file buffers.
type Backend interface {
	// List returns every section address under scope, or every section
	// in the buffer when scope == "".
	List(buf []byte, scope string) ([]string, error)

	// Find locates one section by full address. The returned bool is
	// false when no section matches; err is non-nil only for parse
	// failures on buf.
	Find(buf []byte, section string) (Section, bool, error)

	// Emit serializes a validated Record to this format's canonical
	// bytes for the given section address. The returned bytes include
	// the heading/header line for the record.
	Emit(section string, rec Record) ([]byte, error)

	// Splice replaces (or appends) a section's bytes in buf, preserving
	// every byte outside the touched range verbatim. emitted is the
	// bytes produced by Emit for the same section address.
	Splice(buf []byte, section string, emitted []byte) ([]byte, error)
}
```

The interface is **4 methods**: `List`, `Find`, `Emit`, `Splice`. Two are read-only (`List`/`Find`), two are write-side (`Emit`/`Splice`).

**`internal/record/record.go` — Section + DeclaredType (verbatim)**:

```go
type Section struct {
	Path   string
	Range  [2]int
	Record Record
}

type DeclaredType struct {
	Name    string
	Heading int
}
```

`Section.Path` is the full address (`"<db>.<type>.<id>..."`), `Range` is byte offsets `[start, end)` per V2-PLAN §2.11.

**`internal/backend/md/scanner.go` — `Heading` + `scanATX` (verbatim excerpts)**:

```go
type Heading struct {
	Level     int
	Text      string
	Slug      string
	Chain     []string
	Address   string
	LineStart int
	LineEnd   int
	ByteRange [2]int
}
```

**ID-generation rules in ta — verbatim from `scanner.go` source comments + body** (NOT inferred):

> *Addressing (V2-PLAN §5.3.2 / §5.5, 2026-04-21 hierarchical refinement):*
>
> - *A scan-time stack maps each declared level to its current slug.*
> - *When a heading at declared level N is encountered, stack slots at levels > N are cleared; stack[N] becomes this heading's slug.*
> - *The Chain for this heading = slugs currently in the stack at declared levels <= N, in shallowest-to-deepest order, inclusive of the just-set self slot. Empty slots (declared ancestor level with no heading yet seen — the "orphan H3 under H1 with missing H2" case) are skipped; chain keeps only slugs actually present.*
> - *Address = typeByLevel[N] + "." + strings.Join(Chain, ".").*

**Collision rule — verbatim**:

> *Slug-collision detection is per FULL ADDRESS: two declared headings that produce the same chain-resolved address return ErrSlugCollision. Two H3 "prereqs" under the same H2 collide; two H3 "prereqs" under different H2 parents do not (different parent slugs → different addresses). Collisions inside non-declared levels are ignored — those slugs never compose a record address.*

**Slug rule — verbatim from `slugFromHeading` body**:

```go
func slugFromHeading(text string) string {
	text = strings.ToLower(text)
	var b strings.Builder
	b.Grow(len(text))
	prevHyphen := true
	for i := 0; i < len(text); i++ {
		c := text[i]
		switch {
		case c >= 'a' && c <= 'z', c >= '0' && c <= '9':
			b.WriteByte(c)
			prevHyphen = false
		default:
			if !prevHyphen {
				b.WriteByte('-')
				prevHyphen = true
			}
		}
	}
	return strings.TrimRight(b.String(), "-")
}
```

**Source comment** (verbatim): *"Non-ASCII characters are stripped (this is deliberate — stable across OSes without a normalization dep; §5.3 'tool controls what ends up on disk' lets us keep it narrow)."*

**Body-range rule — verbatim from `scanner.go`**:

> *A declared heading's range runs from its heading line to the start of the next heading at the SAME OR SHALLOWER declared level, or EOF. Deeper declared headings between the two are part of this heading's body bytes AND have their own narrower nested ranges.*

**Schema-validation gate — verbatim from `internal/schema/validate.go`**:

```go
// Validate checks data against the schema entry selected by sectionPath.
// sectionPath is the simple "<db>.<type>.<id>" form; the multi-instance
// "<db>.<instance>.<type>.<id>" form is resolved ahead of this call by
// the §12.3 address resolver. Validate returns nil if the data conforms,
// ErrUnknownSectionType wrapped with the offending segment if no schema
// is registered, or a *ValidationError aggregating every field-level
// failure.
func (r Registry) Validate(sectionPath string, data map[string]any) error { ... }
```

**MCP-tool items[] shape — verbatim from `internal/mcpsrv/tools.go`**:

```go
mcp.WithArray(
    "items",
    mcp.Required(),
    mcp.Description("Items to read. Each: {id (string, required), fields (string array, optional — narrows per-item response to a {fields} map)}. Empty array errors. Duplicate ids ALLOWED on read."),
    mcp.Items(map[string]any{
        "type": "object",
        "properties": map[string]any{
            "id":     map[string]any{"type": "string"},
            "fields": map[string]any{"type": "array", "items": map[string]any{"type": "string"}},
        },
        "required": []any{"id"},
    }),
),
```

Universal `items[]` shape across `get`, `create`, `update`, `delete`. Read tools allow duplicate ids (idempotent); mutation tools reject duplicate ids (ambiguous order).

**Recent ta activity — verbatim from `git log --oneline -20`**:

```
35f65e6 docs: close f38d huh-removal tracker; link vhs demos (f38f)
9686ed0 chore: scrub residual huh references; consolidate styles + keymap (f38d-7)
d606f25 feat(menu): bubbletea menu; delete huh_theme; clear huh from go.mod (f38d-5)
6079f94 feat(form): bubbletea formmodel; delete huh_form.go (f38d-3)
8ca1049 feat(confirm): bubbletea confirm + huh import strips (f38d-4)
...
9da0632 feat(ops): batch get/update/create/delete with items[] shape (f37)
376ee00 feat(ops): ta move with --copy and items[] universal shape (f36)
```

ta is **actively developed** as of 2026-05 with recent batch-ops + TUI work.

### §3.3 Six-angle deep compare

#### §3.3.1 Angle 1 — Determinism

| | goldmark | ta |
|---|---|---|
| **Heading ID generation rule** | `WithAutoHeadingID()` opt-in. **Algorithm not surfaced verbatim by Context7** (UNKNOWN block 3.1.A). Author can override with `{#id}` syntax for full determinism. | **Fully spec'd** in source. Lowercase ASCII slugify, hyphen-collapse, trim. Hierarchical chain over declared heading levels. Non-ASCII stripped (deliberate). |
| **Duplicate handling** | Community-claimed: append `-1`, `-2` based on document order. **Unverified by this research.** This IS state-dependent on document position — changing the order of two duplicate-named sections changes their IDs. | **Fail loud** (`ErrSlugCollision`). Two same-chain duplicates error out. No silent renaming. Aligns with memory `feedback_fail_loud_always`. |
| **Hierarchy in ID** | Flat. ID is per heading, NOT a chain. To get a hierarchical address you'd compose `<doc-id>#<h1-slug>/<h2-slug>` yourself from the AST. | Native. `<type-name>.<h1-slug>.<h2-slug>.<h3-slug>` etc. The chain is the ID. |
| **Cross-parse stability** | Stable on identical input (no PID/timestamp). | Stable on identical input. |

**Verdict §3.3.1**: ta's ID model is **stronger** for the deterministic-hierarchical-ID use case. ta IS the hierarchical-address scheme; goldmark requires you to build the hierarchy on top of its flat ID-per-heading.

#### §3.3.2 Angle 2 — AST richness

| | goldmark | ta |
|---|---|---|
| **Block-level coverage** | Full CommonMark: paragraphs, lists (ordered + unordered + nested), code blocks (fenced + indented), blockquotes, thematic breaks, tables (via GFM extension), task lists, footnotes (via extension), definition lists (via extension). | **ATX headings only.** Body bytes are opaque slices `ByteRange[start, end)`. Non-heading block structure (paragraphs, lists, code) is NOT in the AST — it's in the body bytes of the enclosing declared section. |
| **Inline-level coverage** | Full: emphasis, strong, links, images, code spans, raw HTML. | None — body is bytes. |
| **Byte offsets per node** | `text.Segment{Start, End, Padding}` per node (Context7 verbatim §3.1). | `ByteRange [2]int` per declared heading section only. Sub-section content is opaque. |
| **Fenced-code awareness in scanner** | Yes (CommonMark). | Yes — `scanATX` tracks ```` ``` ```` + `~~~` fence state so `#` lines inside fences are NOT treated as headings. Verbatim from scanner.go comments. |

**Verdict §3.3.2**: goldmark's AST is **far richer**. For Hylla's concept-extraction use case (where Mode 3 GDD wants to attach concept tags to paragraphs, list items, code blocks — not just headings), goldmark's AST is essential. ta's heading-only addressing covers only the heading-tree; the body is opaque.

This is the **biggest gap**.

#### §3.3.3 Angle 3 — Structured editing

| | goldmark | ta |
|---|---|---|
| **Parse-only?** | Yes. Parse → AST → render. No surgical edit operations. To edit, you re-emit the entire document from a mutated AST OR you do byte-level patching using `text.Segment` offsets yourself. | **No.** ta has `Emit` (serialize a Record to bytes) + `Splice` (replace a section's byte range in buf, preserving every byte outside the touched range verbatim). |
| **Cases handled by `Splice`** (verbatim from ta `backend.go`) | n/a | • Section exists → byte-range replacement<br>• Section doesn't exist, top-of-chain → append at EOF with blank-line separator<br>• Section doesn't exist, declared parent exists → insert at end of parent's body range<br>• Section doesn't exist, parent missing → `ErrParentMissing` (fail loud; caller must materialize parent first) |
| **Validation gate before write** | n/a (goldmark is parse/render only). | `Registry.Validate(sectionPath, data)` — schema-driven field validation against `[<db>.<type>.fields.<field>]` config. Atomic re-validation on merge. |
| **Round-trip preservation** | Lossy by default (AST→render does not preserve byte-exact spaces, list-marker styles, etc.). Author has to choose preservation strategy. | **Byte-exact** outside touched range. Section bytes inside the replaced range are re-emitted from the validated Record; everything else is preserved verbatim. |

**Verdict §3.3.3**: ta is **dramatically stronger** for Mode 3 GDD (Hylla edits doc content programmatically). The `Splice`+`Emit` pair with strict-orphan write semantics (`ErrParentMissing`) IS the structured-editing seam Hylla would otherwise have to invent. ta's design **already aligns with `feedback_fail_loud_always`** (orphan writes error).

#### §3.3.4 Angle 4 — Extensibility / polyglot framing

| | goldmark | ta |
|---|---|---|
| **Extension API** | Mature. `parser.ASTTransformer`, `renderer.NodeRenderer`, `parser.WithBlockParsers`, etc. Plug-in HTML / XHTML / markdown-flavor extensions. | The 4-method `record.Backend` interface IS the extension point. Current implementations: `internal/backend/md` (ATX) and `internal/backend/toml` (per ta's `internal/backend/` dir listing — `md/`, `toml/`). Adding a new format = implement `record.Backend` for that format. |
| **Could the Backend interface be implemented for PDF / DOCX?** | n/a — goldmark is markdown-only. | **In principle yes** — `List`, `Find`, `Emit`, `Splice` are format-neutral. But: <br>• `Emit` requires a deterministic canonical serialization (trivial for MD/TOML; non-trivial for PDF/DOCX because those are NOT line-oriented byte formats — re-emitting a docx from a Record means rebuilding the XML zip).<br>• `Splice` requires byte-range surgery that preserves "every byte outside touched range" — works for line-oriented text formats; doesn't work for compressed/binary formats without rewriting the entire file. |
| **Verdict on polyglot extension** | goldmark scales for markdown variants only. | ta's interface scales for **line-oriented text formats** (MD, TOML, RST, AsciiDoc, Org, txt). It does NOT scale clean to PDF/DOCX/doc without redefining what "byte range" means. |

**Verdict §3.3.4**: ta's interface is **fine for the text-format slice** but does NOT generalize to binary formats. For PDF/DOCX, Hylla needs a separate adapter pattern that returns sections-as-structured-data + does NOT preserve byte-exact splice (because the format doesn't support it).

#### §3.3.5 Angle 5 — Maintenance + dependency cost

| | goldmark | ta |
|---|---|---|
| **Adoption breadth** | Very wide. Hugo, Caddy docs, many docs-site generators. Context7: 52 snippets. | Org-internal only. |
| **Org control over breaking changes** | None. Upstream choices govern. | **Total.** ta is `github.com/evanmschultz/ta` — same dev. |
| **Adoption cost as a library** | `go get github.com/yuin/goldmark` + 3 sub-modules (`parser`, `extension`, `renderer`). Pure-Go. | **Currently ta is an MCP server, NOT a library.** `cmd/ta/main.go` builds a binary; the `internal/` packages are private (per `internal/` semantics — Go disallows external import). Adopting ta as a parser requires either:<br>(a) **Extract `internal/backend/md` + `internal/record` + `internal/schema` into a separate public `pkg/` namespace** (breaking change at ta's API surface).<br>(b) **Use ta over MCP** — Hylla calls `mcp__ta__get / create / update / search` as a client. Composition pattern; ta keeps its MCP-only posture. |
| **Pure-Go?** | Yes. | Yes — verified via `go.mod` (charm.land/bubbletea, lipgloss, charmbracelet/x — all pure-Go). |
| **Footprint impact** | Small. goldmark depends on essentially nothing outside stdlib. | **Heavy** if vendored as a library — pulls cobra, mcp-go, bubbletea, lipgloss, charmbracelet/x, glamour, chroma, etc. The TUI layer is unwanted in a parser dep. Workaround: extract md backend to a sibling repo `ta-md` with NO TUI deps. |

**Verdict §3.3.5**: goldmark wins on **drop-in cost** today; ta wins on **org control** but requires structural work (extract `internal/` to `pkg/` OR adopt MCP-composition pattern).

#### §3.3.6 Angle 6 — Mapping to Hylla's polyglot adapter contract (SPEC §6.1)

SPEC §6.1 declares per-content-type adapters under `internal/lang/<format>/`. Each adapter has ports it implements (parser, dep-manifest, stdlib-detector, etc.).

For markdown specifically, the adapter would need to expose:
- A **parser port** that emits structural nodes (sections, paragraphs, lists, code blocks) with byte offsets.
- A **deterministic-ID port** that produces stable hierarchical IDs per section/block.
- (Mode 3 GDD only) A **structured-editing port** that emits + splices in-place.

| Adapter port | goldmark surface | ta surface |
|---|---|---|
| Parser port | `goldmark.Parser().Parse(text.Reader)` → `ast.Node` tree, full block + inline coverage. | `md.Backend.List` + `md.Backend.Find` over ATX headings. No sub-heading AST. |
| Deterministic-ID port | Compose from AST: walk heading tree, use `WithAutoHeadingID` OR explicit `{#id}` attribute. Hierarchy added by you. | Native `<type-name>.<chain>` address. |
| Structured-editing port | Author must build on top of `text.Segment` offsets. | Native `md.Backend.Emit` + `md.Backend.Splice`. |

**Verdict §3.3.6**: **Neither library covers all three ports in one piece.** Composition is required:
- goldmark covers parser + ID-generation (post-author-built hierarchy).
- ta covers structured editing (and adds its own ID model on top).

---

## §4 — ta-backport feasibility list (IF ta-backport recommended)

**Features in goldmark that ta currently lacks** (must add to ta for ta-only adoption):

1. **Full block-level AST.** ta's scanner is ATX-only. Adding paragraphs / lists / blockquotes / code blocks / tables to ta's AST means writing a CommonMark block-parser inside ta. Estimated effort: **substantial** — goldmark itself is ~5kLOC of block-parser code.
2. **Inline-level AST.** Even more work — emphasis, links, code spans, etc. Goldmark's inline parser is ~3kLOC.
3. **GFM extensions** (task lists, tables, autolinks, strikethrough, footnotes). Each is its own extension module.
4. **CommonMark compliance test suite.** Goldmark passes the official CommonMark test suite. ta would need its own conformance harness.
5. **Setext headings** (`Heading\n====`). ta scanner.go comment: *"Setext (Heading\n====) is ignored on read. Tool-emitted content never produces setext; hand-edited setext headings are a documented limitation."*
6. **Indented ATX** (1-3 spaces). ta requires col-0; CommonMark allows 0-3 spaces.
7. **Heading attribute syntax** (`{#id .class}`). ta doesn't parse this.
8. **Text/Segment offsets per inline node.** ta has byte ranges per declared section only; would need to extend to inline.

**Conclusion §4**: backporting goldmark INTO ta is a **massive build** — essentially re-implementing goldmark inside ta's package layout. Not justified pre-MVP.

---

## §5 — Recommendation per file type

### §5.1 Markdown — **Option (c): goldmark for parsing + ta for structured editing (composition)**

Rationale:

1. **goldmark is the only viable parser for Mode 1 (extract)** because ta's AST is heading-only. Concept extraction needs to see paragraphs, lists, code blocks, etc.
2. **ta's `Backend` interface IS the structured-editing seam Hylla wants for Mode 3 (Hylla edits doc programmatically).** Re-implementing `Emit`+`Splice` over goldmark's AST would be reinventing what ta already has + tested.
3. **Composition path** (concrete):
   - `internal/lang/md/parser/` — goldmark adapter producing structural nodes with `text.Segment` byte offsets per node, hierarchical IDs derived from AST heading walk (explicit `{#id}` preferred for determinism; `WithAutoHeadingID()` as fallback after verifying its algorithm — see UNKNOWN 3.1.A).
   - `internal/lang/md/edit/` — **ta-MCP-client adapter.** Hylla's editor calls ta over MCP (or, if ta extracts to a public library, imports ta directly). The Mode 3 GDD write path goes through ta's schema-validated `create`/`update` with universal `items[]` shape.
4. **Why not extract ta into a library?** Per `feedback_no_v2_naming` + pre-MVP cost — extracting `internal/` to `pkg/` is a breaking change for ta. MCP composition is non-invasive on the ta side, well-aligned with Hylla's MCP-first invariant (§1.1.1 stdio MCP only), and the universal `items[]` shape on ta tools matches Hylla's call style.

**Counter-position (Option a — goldmark only, drop ta)**: viable if Hylla decides Mode 3 GDD structured editing is post-MVP and Modes 1+2 (extract + concept-tag) only need parse-side. In that case adopt goldmark, defer ta integration. **This is the cheaper option.**

**Counter-position (Option b — backport goldmark into ta)**: rejected per §4. Massive build, no MVP justification.

### §5.2 PDF (general) — **pdfcpu for raw extraction; build heuristic section-detection adapter on top**

Rationale: pdfcpu is pure-Go, active, well-indexed. License needs verification before adoption (UNKNOWN block 2.2.A). Section detection is a Hylla-side heuristic (font-size + whitespace + regex), not a third-party concern.

**Counter-position**: ledongthuc/pdf if text-only is enough; lighter footprint.

### §5.3 PDF (academic) — **defer to post-MVP; route as UNKNOWN §7**

No pure-Go academic-PDF parser exists. Subprocess to grobid/science-parse is a much bigger ship than sibling-bundling LSPs. MVP: ship general-PDF only, document the gap.

### §5.4 DOCX — **nguyenthenguyen/docx pending license review**

unioffice family is commercial (metered key, §2.4.A). nguyenthenguyen/docx looks viable but license needs direct verification.

**UNKNOWN block 5.4.A**: I did not verify nguyenthenguyen/docx's LICENSE file. Verify before adoption.

### §5.5 DOC (legacy) — **defer to post-MVP**

No Go-native path. Subprocess to libreoffice is the only viable option; defer.

### §5.6 TXT — **stdlib only, hand-rolled in `internal/lang/txt/`**

No third-party dep needed.

### §5.7 RST / ADOC / ORG — **defer to post-MVP; route as UNKNOWN §7**

No Go-native libraries surfaced via Context7 budget. `niklasfasching/go-org` mentioned in community but NOT verified — must surface before adopt.

---

## §6 — Composition path (how the per-format adapters fit SPEC §6.1)

SPEC §6.1 declares: per-content-type adapters live under `internal/lang/<format>/` and implement ports defined in `internal/ports/`.

For doc-side content, the adapter pattern looks like:

```
internal/lang/
  md/
    parser/         # goldmark adapter — implements DocParserPort
    edit/           # ta-MCP-client adapter — implements DocEditorPort (Mode 3 GDD only)
  pdf/
    parser/         # pdfcpu adapter + heuristic section detector — implements DocParserPort
  docx/
    parser/         # nguyenthenguyen/docx adapter — implements DocParserPort (pending license)
  txt/
    parser/         # stdlib + regex hand-roll — implements DocParserPort
```

Ports (declared in `internal/ports/doc.go` — new file):

```go
// DocParserPort parses a document buffer into structural nodes with
// deterministic hierarchical IDs and byte/page offsets per node.
//
// NOT a public Go interface example — illustrative shape only; the
// concrete signature is the planner's call in DROP_5.4 or later.
type DocParserPort interface {
    Parse(ctx context.Context, contentType string, buf []byte) (DocTree, error)
}

// DocEditorPort (Mode 3 GDD only) performs structured edits on a
// document, preserving every byte outside the touched range.
//
// Illustrative — concrete shape locked in the GDD-Mode-3 drop.
type DocEditorPort interface {
    Emit(ctx context.Context, contentType string, section Section, record Record) ([]byte, error)
    Splice(ctx context.Context, contentType string, buf []byte, section Section, emitted []byte) ([]byte, error)
}
```

**The DocEditorPort port lives in the SPEC's Mode 3 GDD scope. For MVP (Modes 1+2 only), only DocParserPort needs to exist.** This is the cheapest path: ship goldmark parser-only for MD, ship pdfcpu parser-only for PDF, ship hand-rolled TXT, defer everything else.

---

## §7 — UNKNOWNs routed back to orch

1. **§7.1 Academic-paper PDF parsing has no Go-native path.** Route: dev call needed on whether MVP includes academic-paper ingest, or whether that's a post-MVP feature behind a subprocess (grobid/science-parse) gate.
2. **§7.2 RST, ADOC, ORG have no surfaced Go-native parsers.** Route: dev call on whether MVP supports these or defers. `niklasfasching/go-org` is the most likely candidate but unverified.
3. **§7.3 goldmark's exact AutoHeadingID algorithm is UNKNOWN.** (Block 3.1.A.) Before adoption read `parser/auto_heading_id.go` and `extension/auto_heading_id.go` from the goldmark repo directly. Or commit to using explicit `{#id}` attributes only (fully deterministic by author intent, sidesteps the algorithm question).
4. **§7.4 Library license verification deferred.** pdfcpu (Apache 2.0 unverified), nguyenthenguyen/docx (unverified), ta (org-owned but no LICENSE file consulted in this research). All require direct LICENSE-file reads before adoption.
5. **§7.5 ta integration path.** Two options on the table — extract `internal/` to `pkg/` (ta-side breaking change) vs MCP-composition (Hylla calls ta over MCP). Dev call needed; both are viable. MCP-composition is cheaper.
6. **§7.6 Legacy `.doc` support.** No Go path. Subprocess to libreoffice or defer entirely. Dev call.
7. **§7.7 Context7 budget didn't reach `tmc/langchaingo` DocumentLoaders.** May contain useful pre-built loaders for markdown / PDF / docx. Worth surfacing in a follow-up research session.

---

## §8 — File-update impact (cross-ref with `RESEARCH/FILE_UPDATE_TRACKER.md`)

Files that this research stream's findings would change, if dev ratifies the §5 recommendations:

### §8.1 Worktree-root authoring files

| File | Likely change |
|---|---|
| `SPEC.md` | New §X (between §6.1 and §6.2 likely) "Doc-side adapter contract" — declares `DocParserPort` + `DocEditorPort` shape, lists per-format adapters under `internal/lang/<format>/`, locks **goldmark for MD parse** + **pdfcpu for PDF** + **TXT stdlib** + **DOCX deferred pending license review** + **DOC/RST/ADOC/ORG/academic-PDF deferred post-MVP**. Cross-refs §1.1.10 (clean-slate) + §6.1 (polyglot adapter pattern). |
| `SPEC.md` | New §X.Y "Structured editing seam" — if Mode 3 GDD is in-scope, declares `DocEditorPort` + ta-MCP-composition path. If Mode 3 is post-MVP, this becomes a §11 deferred entry. |
| `POLYGLOT_GDD_DESIGN_NOTES.md` | New Part XX "Doc parsing libraries" — captures research findings, the goldmark+ta composition rationale, the academic-PDF gap. |
| `REFINEMENTS.md` | Add: "Doc-side adapter ports — academic-PDF support deferred post-MVP per Stream B §7.1", "RST/ADOC/ORG deferred post-MVP per Stream B §7.2", "goldmark AutoHeadingID algorithm verification before adopt per Stream B §7.3", "ta integration path decision — extract vs MCP-composition per Stream B §7.5". |

### §8.2 DROP_5.3 sub-drop files

| File | Likely change |
|---|---|
| `DROP_5.3/.../SKETCH.md` | R3 absorbing this research — new §X for doc-parsing libraries; cross-refs §6.6 ingest skip-list (deferred formats per §5) + §6.7 dep-tracking model (unaffected). |
| `DROP_5.3/.../PLAN.md` | R2 — if Stream B is in scope for 5.3 droplets, add a droplet "wire goldmark adapter behind DocParserPort under `internal/lang/md/parser/`". If Stream B is forward-only (SPEC declares, build drop adopts), no PLAN.md change. |

### §8.3 Possibly affected sibling sub-drops

| File | Likely change |
|---|---|
| `DROP_5.1/.../SKETCH.md` + `PLAN.md` (already-built adapter contract §6.1) | Retroactive into DROP_5.1 — `DocParserPort` becomes a new port in the §6.1 adapter contract list. Tracked via DROP_5b retroactive, not edited in 5.3. |
| `DROP_5.4` / `5.5` / `5.6` / `5.7` (not yet scaffolded) | Scope may shift if doc-side adapters are pulled into one of these. Ownership reassignment when scaffolded. |

### §8.4 Cross-org files

| File | Likely change |
|---|---|
| `ta/main/` | If Hylla goes Option (c) composition via MCP: zero change required on ta's side. If Option (c) variant via direct import: ta needs to extract `internal/backend/md` + `internal/record` + `internal/schema` to a public `pkg/` namespace — this is a **breaking change at ta's API surface**. Either way: deferred until dev call. |

---

## §9 — Possible ta enhancements (IF goldmark for parse + ta retained for editing)

If Option (c) lands, ta could absorb these enhancements over time to unify the two roles eventually:

1. **Expose ta's md backend as a public library.** Move `internal/backend/md`, `internal/record`, `internal/schema` to `pkg/` so consumers can import directly (replaces MCP-composition with library-composition; lower latency).
2. **Extend ta's scanner to cover more than ATX headings.** Add list / paragraph / code-block awareness with the SAME hierarchical-address discipline — could converge with goldmark over time.
3. **Add explicit ID-attribute parsing** (`## heading {#id}`). Lets authors override the slugify with explicit IDs, mirroring goldmark's syntax. Makes ta and goldmark interchangeable on the ID axis.
4. **Setext heading support** (currently a documented limitation). Round-trip parity with goldmark on read.
5. **Indented ATX support** (0-3 spaces). CommonMark conformance step.
6. **Optional: write a thin ta-side adapter that wraps goldmark for the parse-side**, so ta's backend exposes a richer AST while keeping `Backend` interface stable. ta becomes the unified MD package — best of both.

None of these are required for the §5.1 recommendation; all are post-recommendation optimizations.

---

## §10 — Hylla Feedback

Recording each Hylla / external-tool friction observed during Stream B:

### §10.1 Web tools were denied (WebFetch + WebSearch)

I attempted to verify goldmark's exact AutoHeadingID source via WebFetch on `https://github.com/yuin/goldmark/blob/master/parser/auto_heading_id.go` and `https://github.com/yuin/goldmark/blob/master/extension/auto_heading_id.go`. **Both calls were permission-denied** in this research session. WebSearch was also denied. This forced me to record block 3.1.A as UNKNOWN rather than provide the verbatim algorithm.

**Suggestion to orch**: when spawning research-agent for library-internal verification work, ensure the agent's WebFetch + WebSearch capabilities are not blocked, OR pre-pull the relevant source via a different tool and pass file paths in the spawn prompt.

### §10.2 Bash `find` / `sed` calls blocked

Multiple Bash invocations on the ta worktree (`find`, `sed -n`) were rejected. I was forced to compose investigation through `ls` + `cat` (which was allowed). Not a Hylla issue per se but a tool-allowlist friction. **Suggestion**: spawn prompt should pre-declare which read-only Bash subcommands the research agent may use, especially for repo exploration.

### §10.3 Hylla MCP grounding hit non-doc Go-internal nodes

A `hylla_search_keyword` for "markdown parser adapter goldmark" returned 10 nodes — all Go-source adapters (`Ledger`, `Resolver`, `Parser.ParseFiles` etc.). **None were markdown-specific**, confirming current Hylla has no markdown / goldmark adapter today. This was an expected miss (current Hylla is Go-only) but I report it here because the rebuild plans to add doc-side adapters and Hylla's keyword index should be able to surface them once they exist.

**Suggestion**: when doc-side adapters land in the rebuild, ensure Hylla's ingest covers their summary/docstring fields so future research queries can find them.

### §10.4 Context7 budget exhausted before reaching `tmc/langchaingo`

The original spawn budget was 3 query-docs calls. I spent them on goldmark, pdfcpu, unioffice. I did not reach langchaingo's DocumentLoaders for markdown/PDF/docx, which the spawn explicitly mentioned might contain useful pre-built loaders. **Suggestion**: a higher Context7 budget (5-6 calls) would have closed the langchaingo gap. Tracked as UNKNOWN §7.7.

---

## §11 — Convergence summary (deliverable footer)

- **Markdown**: Option (c) — goldmark for parse, ta-MCP-composition for structured editing.
- **PDF (general)**: pdfcpu for raw extract + Hylla-side heuristic section detector. License verify pending.
- **PDF (academic)**: defer post-MVP; no Go-native path.
- **DOCX**: nguyenthenguyen/docx pending license review; unioffice rejected on commercial-license.
- **DOC**: defer post-MVP; subprocess only.
- **TXT**: stdlib + regex, hand-rolled.
- **RST / ADOC / ORG**: defer post-MVP; no Go-native paths surfaced.

UNKNOWNs §7.1–7.7 routed to orchestrator for dev decision.

This research compiles findings only. The orchestrator + dev decide which options to ratify into SPEC.
