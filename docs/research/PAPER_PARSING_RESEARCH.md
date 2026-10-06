# Paper Parsing Research — Hierarchical Document Graphs for KG + RAG

> Deep research report, 2026-07-07. Commissioned by the paper-hierarchy directive
> (MVP_BUILD_PLAN.md wave notes, 2026-07-08 entry): doc→page-only ingestion is ruled too coarse;
> papers get a paper/section/paragraph(-chunk) containment hierarchy with token-size-limited
> leaves and deterministic §6.9-style ordinal IDs. This report answers four questions with
> cited evidence: (1) structure extraction from scholarly PDFs, (2) chunk size + strategy,
> (3) chunk OVERLAP evidence, (4) stable IDs under re-parse + hierarchical
> summarization/retrieval fit. Ends with a concrete Hylla recommendation + open questions.
>
> **Method + evidence discipline:** five parallel web-research agents, each under strict
> tool-call-per-claim verification; every factual claim below carries a source URL. Claims that
> could not be verified are marked **UNKNOWN** rather than filled in. Where an agent could only
> confirm a claim via an official-domain search snippet (not a direct page fetch), it is marked
> *[search-level]*; unmarked claims trace to a directly fetched page.

---

## 1. Structure extraction from scholarly PDFs

### 1.1 Tool survey (verified July 2026)

| Tool | Latest release | License | Deployment | Scholarly-structure fit |
|---|---|---|---|---|
| **GROBID** | 0.9.0, 2026-04-07 ([releases](https://api.github.com/repos/kermitt2/grobid/releases)) | Apache-2.0 | Java REST service, Docker, CPU-friendly | Best-in-class scholarly semantics: header metadata, section tree, references, citation links → TEI XML |
| **Docling** (IBM / LF AI & Data) | v2.110.0, 2026-07-04, weekly cadence ([releases](https://github.com/docling-project/docling/releases)) | MIT | Python lib, local models, CPU-capable (x86_64 + arm64) | Hierarchical `DoclingDocument`: layout, reading order, TableFormer tables, formulas, heading levels (v2.109 added heading-level inference from bookmarks) |
| **MinerU** (OpenDataLab) | 3.4.2, 2026-07-03 ([releases](https://github.com/opendatalab/MinerU/releases)) | Custom "MinerU Open Source License" (Apache-2.0-based **with added conditions**, since 3.1.0; previously AGPL-3.0) | Python; VLM backend needs GPU (4GB min), pipeline backend CPU | SOTA raw parse quality (see benchmarks) |
| **marker** (datalab-to) | v1.10.2, 2026-01-31 ([releases](https://api.github.com/repos/datalab-to/marker/releases)) | Code GPL-3.0; **Surya model weights: modified OpenRAIL-M — free only for research/personal/startups under $2M funding/revenue** ([repo](https://github.com/datalab-to/marker)) | Python + PyTorch, ~3.17GB VRAM/worker; hosted API | Good markdown output; license disqualifying |
| **unstructured** | 0.24.0, 2026-07-06 ([PyPI](https://pypi.org/project/unstructured/)) | Apache-2.0 | Python lib + commercial platform | Emits **flat** typed elements (Title/NarrativeText/Table) — hierarchy must be reconstructed; benchmark scores UNKNOWN |
| **Nougat** (Meta) | 0.1.0-base, 2023-08-22; effectively dormant (one dep-swap commit 2026-02-21 after 2.5y gap, 121 open issues) ([repo](https://github.com/facebookresearch/nougat)) | Code MIT; **weights CC-BY-NC** | Python + GPU transformer | Non-commercial weights disqualifying; superseded |
| **pymupdf4llm** | 1.28.0, 2026-06-29 ([PyPI](https://pypi.org/project/pymupdf4llm/)) | **AGPL-3.0** or Artifex commercial (inherits PyMuPDF/MuPDF) | Pure Python over C MuPDF, CPU, no model downloads | Font-size-scan heading detection (see §1.3); AGPL contaminates |
| **LlamaParse** | Hosted API only; `llama-parse` client deprecated ("maintained until May 1, 2026", migrate to `llama-cloud>=1.0`) ([PyPI](https://pypi.org/project/llama-parse/)) | MIT client, commercial hosted API | HTTP — documents leave the machine | Not local; benchmark UNKNOWN (marker's adversarial self-benchmark scores it 84.24 vs marker 95.67) |

Accuracy evidence:

- **GROBID** self-reports ~0.87 F1 reference extraction on PubMed Central, 0.76–0.91 F1
  citation-context recognition, 68 semantic full-text labels, ~10.6 PDF/s; production users
  include ResearchGate, Semantic Scholar, Internet Archive Scholar
  ([README](https://github.com/kermitt2/grobid)). It is absent from the markdown-output
  benchmarks below because it emits TEI XML.
- **MinerU2.5-Pro tops OmniDocBench v1.6 at 95.75 overall** (vs Gemini 3 Pro 92.91, GPT-4o
  86.59, Marker 78.44) — but OmniDocBench is from the same org (OpenDataLab)
  ([OmniDocBench](https://github.com/opendatalab/OmniDocBench)). Independent cross-check:
  **olmOCR-bench** scores MinerU 2.5.4 at 75.2±1.1, marker 1.10.1 at 76.1±1.1, datalab's
  Chandra 0.1.0 at 83.1±0.9 (top), olmOCR itself 82.4 ([olmocr](https://github.com/allenai/olmocr)).
  Each vendor tops its own benchmark — treat both leaderboards as partially self-graded.
- **Docling**'s technical report (arXiv:2408.09869) describes the DocLayNet layout model +
  TableFormer but refrains from reporting accuracy scores; comparative benchmark position
  **UNKNOWN** ([arXiv](https://arxiv.org/abs/2408.09869)).

### 1.2 Rust-embeddable vs sidecar

**Nothing production-grade is embeddable in a Rust process today.** Every serious structure
extractor is a Python or Java sidecar. Verified Rust-native candidates:

- **ferrules** ([repo](https://github.com/AmineDiro/ferrules)) — Rust layout analysis via
  yolo-doclaynet ONNX models, markdown/JSON out, CLI + HTTP. **GPL-3.0**, v0.1.11
  (2026-02-18), self-labeled Work In Progress. The only real Rust layout-analysis project;
  license + maturity disqualify it for now.
- **extractous** ([repo](https://github.com/yobix-ai/extractous)) — Rust core wrapping Apache
  Tika via GraalVM + Tesseract. Apache-2.0, active — but **text + metadata only, no layout
  analysis**; does not solve the section/figure/table problem.
- **pdfium via `pdfium-render`** (Hylla's existing path) — per-page text, per-char font
  attributes, rendering, in-process — but no layout model; structure comes from your own
  heuristics or the PDF outline (see §1.3).

### 1.3 The cheap heuristic tier: font-attribute heading detection over pdfium

**What pdfium actually exposes (verified on docs.rs / pdfium source):**

- pdfium C API: `FPDFText_GetFontSize` (per-char, points), `FPDFText_GetFontWeight` (-1 if
  undefined), `FPDFText_GetFontInfo` (name + flags), `FPDFText_CountRects`/`GetRect`
  (style-run rectangles) ([fpdf_text.h](https://pdfium.googlesource.com/pdfium/+/refs/heads/main/public/fpdf_text.h)).
- `pdfium-render` `PdfPageTextChar`: `font_name()`, `font_weight()` (**docs warn: may be
  unreliable for built-in fonts**), `font_is_italic()`, `font_is_bold_reenforced()`,
  `scaled_font_size()` vs `unscaled_font_size()` (raw `Tf` size can be distorted by
  text-matrix scaling), `tight_bounds()`, `origin()`, fill/stroke color, `is_generated()`
  ([docs.rs](https://docs.rs/pdfium-render/latest/pdfium_render/prelude/struct.PdfPageTextChar.html)).
- `PdfPageTextSegments`: pdfium merges characters on the same line sharing the same font
  settings into segments — a natural minimum same-style span for heuristics *[search-level +
  kreuzberg docs.rs mirror]*.
- **Gap:** pdfium gives chars/segments/rects, **not reading order or blocks** — column
  detection and line/paragraph grouping (the pdfminer-LAParams equivalent) must be built on top.

**The canonical heuristic** — max-frequency font size = body text, larger = heading, ranked
sizes = heading levels — is well-precedented: the widely-cited PyMuPDF walkthrough
([Medium](https://medium.com/data-science/extracting-headers-and-paragraphs-from-pdf-using-pymupdf-676e8421c467),
its author calls it "a naive approach" for "somewhat similarly structured documents");
pymupdf4llm productizes exactly this (`IdentifyHeaders` scans font sizes → `#`–`######`,
with `TocHeaders` PDF-outline fallback and a user callable over span properties)
([repo](https://github.com/pymupdf/pymupdf4llm)); and the academic formalization
(Budhiraja & Mago, arXiv:1809.01477) codifies the signal set: max-frequency-size threshold,
bold-or-not, word count, text case, POS counts. Their supervised decision tree hits **96.95%
accuracy** (0.986 sensitivity), dropping to **94.73%** out-of-distribution — but the paper
publishes **no accuracy numbers for the pure heuristic baselines**
([ar5iv](https://ar5iv.labs.arxiv.org/html/1809.01477)).

**Evidence-backed failure modes:**

1. **Two-column reading order.** PDF stores drawing instructions, not reading order; naive
   extraction interleaves columns. pdfminer.six's layout analysis is a 3-stage heuristic
   (chars→lines→boxes; `word_margin` exists because "the PDF format has no notion of the
   space character") ([pdfminer docs](https://pdfminersix.readthedocs.io/en/latest/topic/converting_pdf_to_text.html)).
   Classic XY-cut reading-order scores **BLEU-4 0.749 on complex layouts / 0.797 mean** vs
   XY-Cut++ 0.986/0.988 on DocBench-100 — i.e. plain XY-cut loses ~25% reading-order fidelity
   on complex pages; documented failures: L-shaped regions, cross-layout cells, error
   propagation ([arXiv:2504.10258](https://arxiv.org/html/2504.10258v1)).
2. **Math.** pypdf maintainers: math extraction (fractions, sub/superscripts, roots) is
   "extremely difficult and currently completely out of reach" for text-run tools
   ([pypdf#2009](https://github.com/py-pdf/pypdf/issues/2009)); equation glyphs live in math
   fonts (e.g. `CMMI*`) with no PDF-level marker distinguishing equations — "text is just
   text" ([PyMuPDF discussion](https://github.com/pymupdf/PyMuPDF/discussions/763)).
   Sub/superscript glyphs are font-size outliers that pollute the size histogram.
3. **Bold-same-size / implicit headings.** pymupdf4llm's own docs caveat inconsistent
   typography and no-size-differentiation documents ([repo](https://github.com/pymupdf/pymupdf4llm)).
   *[search-level]* HiPS-adjacent snippets: heuristics "cannot reliably detect blocks
   delimited by headings in bold fonts without special margins" ([arXiv:2509.00909](https://arxiv.org/pdf/2509.00909)).
4. **Template shift.** DocLayNet (arXiv:2206.01062): models trained on scientific-repository
   layouts drop "significantly" on diverse layouts — a fortiori for rules
   ([arXiv](https://arxiv.org/abs/2206.01062)). For an arXiv-heavy corpus this cuts the other
   way: scholarly PDFs are the *easy*, consistent case.
5. **Scanned / vector-text PDFs.** pdfplumber "works best on machine-generated, rather than
   scanned, PDFs", no built-in OCR ([repo](https://github.com/jsvine/pdfplumber)); some PDFs
   store text as vector geometry with no text layer at all *[search-level]*
   ([PyMuPDF discussion 3558](https://github.com/pymupdf/PyMuPDF/discussions/3558)). A
   scanned-vs-digital routing check (visible-text length + image count) must run before the
   heuristic tier ([firecrawl/pdf-inspector, Rust](https://github.com/firecrawl/pdf-inspector),
   *[search-level]*).
6. **Captions vs headings:** distinguished by proximity to visual elements + semantics, not
   font alone; no quantified misclassification-rate study found — **UNKNOWN**.

No clean quantified heuristic-vs-ML layout comparison exists beyond the XY-cut reading-order
number; PyMuPDF's own "PyMuPDF-Layout" pitch for the enriched-heuristic tier is "10× faster
PDF parsing without GPUs" — the vendor's stated trade is speed/cost, not accuracy parity
([pymupdf.io blog](https://pymupdf.io/blog/pymupdf-layout-10-faster-pdf-parsing-without-gpus),
*[search-level]*).

---

## 2. Chunking: size and strategy (measured evidence)

### 2.1 The evals

| Eval | Setup | Finding |
|---|---|---|
| **Chroma** "Evaluating Chunking Strategies for Retrieval" (Smith & Troynikov, 2024) ([report](https://www.trychroma.com/research/evaluating-chunking)) | Token-level recall/precision/IoU, 5 corpora, 472 queries, text-embedding-3-large | Recursive-200-tokens/0-overlap: recall 88.1, IoU 6.9 — "performs well". ClusterSemanticChunker-200: best precision/IoU (8.0). LLM chunker: best recall (91.9) but worst precision (3.9). Recursive beat pure token-splitting at equal size. |
| **LlamaIndex** chunk-size eval ([blog](https://www.llamaindex.ai/blog/evaluating-the-ideal-chunk-size-for-a-rag-system-using-llamaindex-6207e5d3fec5)) | Uber 10-K, sizes 128–2048, GPT-4-judged faithfulness/relevancy | Both metrics peak at **1024** ("Average Faithfulness seems to reach its zenith at chunk_size of 1024… Relevancy … also peaking at 1024"). Per-size numeric table is an image — exact values **UNKNOWN**. Single-document, LLM-judged. |
| **NVIDIA** chunking-strategy eval (2025) ([blog](https://developer.nvidia.com/blog/finding-the-best-chunking-strategy-for-accurate-ai-responses/)) | 5 datasets (~2000+ PDFs), fixed pipeline, token 128–2048 @15% overlap vs page-level vs section-level | **Page-level best average accuracy (0.648) and lowest variance (0.107)**; per-dataset best varies (Earnings: 512; FinanceBench/RAGBattle: 1024); ~9% gap best-to-worst. |
| **Unstructured** "Financial Report Chunking for RAG" (arXiv:2402.05131) ([paper](https://arxiv.org/html/2402.05131v3)) | FinanceBench, fixed 128/256/512 vs element-based structural chunking | Page-retrieval accuracy: fixed-128 72.34%, fixed-256 73.05%, fixed-512 68.09%, **element-based 84.40% with half the chunks** (62,529 vs 112,155). "Element type based chunking… yields the best chunk size without tuning." |
| **"Is Semantic Chunking Worth the Computational Cost?"** (arXiv:2410.13070) ([paper](https://arxiv.org/abs/2410.13070)) | Semantic vs fixed across 3 task types | "The computational costs associated with semantic chunking are not justified by consistent performance gains." |
| **"Rethinking Chunk Size For Long-Document Retrieval"** (arXiv:2505.21700) ([paper](https://arxiv.org/abs/2505.21700)) | 64–1024 tokens, multi-dataset, multi-embedder | Small (64-128) wins factoid; large (512-1024) wins broad-context; **embedder-dependent** (Stella prefers large, Snowflake small). No universal optimum. |
| **Anthropic** Contextual Retrieval ([post](https://www.anthropic.com/engineering/contextual-retrieval)) | Guidance + eval of chunk *augmentation* | Chunks "usually no more than a few hundred tokens"; prepending a 50–100-token LLM situating context cuts retrieval failure 35% (embeddings) → 49% (+BM25) → 67% (+rerank). Augmentation moves the needle far more than size tuning. |

### 2.2 Synthesis

- **No universal size.** Controlled *retrieval* evals cluster small (~200 tokens: Chroma;
  128–256 beat 512 fixed-size: Unstructured; "a few hundred": Anthropic); end-to-end
  *answer-quality* evals favor larger (1024: LlamaIndex; 512–1024/page: NVIDIA). A defensible
  leaf default: **~200–500 tokens**, with hierarchy (parents) supplying the larger context —
  which is exactly the small-to-big pattern (§4).
- **Structure-aware beats fixed-size wherever both were measured:** element-based 84.40% vs
  73.05% best-fixed (Unstructured); page-level best-average (NVIDIA); recursive > token
  splitter at equal size (Chroma).
- **Semantic (embedding-boundary) chunking is not worth it as a default:** no consistent gains
  for the cost (arXiv:2410.13070); Chroma's best semantic variant only marginally beats
  recursive-200 (IoU 8.0 vs 6.9). If LLM budget exists, spend it on contextual augmentation
  (Anthropic: 35–67% failure reduction) or on Hylla's grounded summaries — not boundary
  detection.
- Hylla's SPEC **§6.10 default (500-token Paragraph cap, sentence→clause split cascade)** sits
  inside the evidence-supported band and its sentence-boundary preference matches the most
  cost-effective method in the 2026 systematic study (§3.1 below).

---

## 3. Chunk OVERLAP: what the evidence actually shows

This was the dev's explicit question. Verdict up front: **the evidence base for overlap is
thin-to-negative; no rigorous eval supports the folklore 10–20% rule; hierarchical
parent-child retrieval is the structural replacement, and its canonical implementations use
zero overlap.**

### 3.1 Measured evidence

- **Strongest direct ablation — overlap gives no benefit.** Bennani & Moslonka, "A Systematic
  Analysis of Chunking Strategies for Reliable Question Answering" (arXiv:2601.14123, Jan
  2026) systematically varied method, size, overlap, context length (Natural Questions,
  SPLADE + Mistral-8B): "**(i) overlap provides no measurable benefit and increases indexing
  cost**"; sentence chunking most cost-effective; "context cliff" beyond ~2.5k tokens
  ([abs](https://arxiv.org/abs/2601.14123)). Caveat: single factoid dataset, one
  retriever/generator pair.
- **Chroma: no-overlap matched or beat overlap even on recall.** "Unsurprisingly, reducing
  chunk overlap improves IoU scores, as this metric penalizes redundant information"
  (verbatim); recursive-400: recall 89.5 with 0 overlap vs 88.1 with 200-token overlap
  (precision/IoU also better without) ([report](https://www.trychroma.com/research/evaluating-chunking);
  per-row numbers as extracted from the report's tables).
- **The ONLY measured pro-overlap-% result is narrow.** NVIDIA "tested 10%, 15%, and 20%
  overlap values and found 15% to perform the best on FinanceBench with 1,024 token chunks" —
  **0% was not tested**, one dataset, one size; the post itself hedges that this merely
  "aligns with the 10–20% overlap commonly seen in industry practices"
  ([blog](https://developer.nvidia.com/blog/finding-the-best-chunking-strategy-for-accurate-ai-responses/)).
- **Sliding-window as a technique helped once.** Wang et al. "Searching for Best Practices in
  RAG" (arXiv:2407.01219) fixed overlap at 20 tokens throughout, but measured techniques:
  original 95.74% faithfulness / small-to-big 96.67% / sliding-window 97.41% (one dataset,
  LLM-judged) ([paper](https://arxiv.org/html/2407.01219v1)). Note small-to-big and
  sliding-window land within a point of each other.
- **Overlap has a measured query-time cost:** with overlap chunking, "top-k retrieval often
  returns near-adjacent chunks that repeat evidence and waste prompt budget"
  ([arXiv:2606.01542](https://arxiv.org/abs/2606.01542)).

### 3.2 The folklore layer (recommendations with zero cited evals)

- **Azure AI Search** is internally inconsistent: "start with… 512 tokens… and an initial
  overlap of 25%" in one section vs "10-15%" in its fixed-size table vs Text Split skill
  defaults of 2000/500 chars (25% again) — no evaluation cited for any number
  ([learn.microsoft.com](https://learn.microsoft.com/en-us/azure/search/vector-search-how-to-chunk-documents)).
- **Pinecone's current chunking guide does not mention overlap at all**
  ([guide](https://www.pinecone.io/learn/chunking-strategies/)); whether its 2023 guide
  originated the advice: **UNKNOWN** (archive unreachable).
- **Unstructured argues AGAINST overlap for semantically-bounded chunks:** overlap is
  off-by-default for normal chunks, applied only when splitting an oversized element, and
  "because normal chunks are formed from whole elements that each have a clean semantic
  boundary, this option may 'pollute' normal chunks"
  ([docs](https://unstructured.readthedocs.io/en/latest/core/chunking.html)).
- **Origin of "10–20%":** no eval establishing it was found anywhere; it is an unsourced
  starting-point convention that NVIDIA's single narrow data point is then read as confirming.

### 3.3 Hierarchy as the overlap replacement

The boundary-loss problem overlap tries to patch — "pick small chunks and a definition split
across two chunks means the LLM only ever sees half of it"
([ZeroEntropy](https://zeroentropy.dev/concepts/parent-document-retrieval/), a page with no
measured metrics) — is solved structurally by returning the parent:

- **LangChain ParentDocumentRetriever** docstring: small docs "so that their embeddings can
  most accurately reflect their meaning" + long parents so "the context of each chunk is
  retained"; its canonical example uses parent 2000 / child 400 with **no overlap parameter on
  either splitter** ([source](https://raw.githubusercontent.com/langchain-ai/langchain/master/libs/langchain/langchain_classic/retrievers/parent_document_retriever.py)).
- **LlamaIndex AutoMergingRetriever** (HierarchicalNodeParser defaults 2048/512/128)
  "recursively 'merges' subsets of leaf nodes that reference a parent node beyond a given
  threshold"; **overlap is never mentioned** ([docs](https://developers.llamaindex.ai/python/examples/auto_merging_retriever/)).
- **LlamaIndex SentenceWindowNodeParser** explicitly supersedes size/overlap: "chunk size
  settings are not used, in favor of following the window settings" (±5 sentences attached as
  metadata) ([docs](https://developers.llamaindex.ai/python/examples/node_postprocessor/metadatareplacementdemo/)).

**Honest gap:** no published eval directly A/Bs "child chunks with vs without overlap *under*
parent/auto-merging retrieval" — the support is structural + the revealed preference of the
canonical implementations. That A/B belongs in Hylla's open questions (§6).

---

## 4. Stable IDs under re-parsing

### 4.1 What real systems do

- **Pure content-hash IDs** (identity = hash of content, edit ⇒ new ID): LangChain indexing
  API hashes page_content+metadata into a deterministic UUIDv5 (`uuid5(NAMESPACE_UUID,
  sha1(...))`), with cleanup modes (`incremental`/`full`) deleting a source's stale hashes on
  re-index — cross-version chunk continuity comes from the `source_id` grouping, **not** a
  stable per-chunk identity ([blog](https://www.langchain.com/blog/syncing-data-sources-to-vector-stores),
  [source](https://raw.githubusercontent.com/langchain-ai/langchain/master/libs/core/langchain_core/indexing/api.py)).
  Haystack 2.x `Document._create_id()` = SHA-256 over content+blob+meta+embeddings — with
  deliberate hash-stability engineering when fields were removed
  ([source](https://raw.githubusercontent.com/deepset-ai/haystack/main/haystack/dataclasses/document.py)).
  Microsoft GraphRAG text-unit IDs: `gen_sha512_hash(row, ["text"])`
  ([source](https://raw.githubusercontent.com/microsoft/graphrag/main/packages/graphrag/graphrag/index/utils/hashing.py)).
  Weaviate recommends deterministic `generate_uuid5` from object properties *[search-level]*
  ([docs](https://docs.weaviate.io/weaviate/manage-objects/import)); txtai `autoid: uuid5`
  *[search-level]* ([docs](https://neuml.github.io/txtai/embeddings/configuration/general/)).
- **Stable anchor + content-hash dirty-bit** (the closest published analogue to Hylla's
  registry): LlamaIndex keeps a **stable user-assigned `doc_id`** plus a doc_id→content-hash
  map; `refresh_ref_docs()` "will only update documents who have the same doc `id_`, but
  different text contents" ([docs](https://developers.llamaindex.ai/python/framework/module_guides/indexing/document_management/)).
  Identity is anchored; the hash only detects change.
- **Positional ordinals:** no formal "insertion-shift" literature found — **UNKNOWN** as a
  named topic. Production RAG systems dodge it by doc-scoped delete-and-replace (chunks have
  no cross-version identity at all) *[search-level, practitioner]*
  ([dev.to](https://dev.to/derrickryangiggs/rag-pipeline-deep-dive-ingestion-chunking-embedding-and-vector-search-2877)).
  The clearest *officially documented* ordinal instability is GitHub's own anchor docs: "If
  you edit a heading, or if you change the order of headings with 'identical' anchors, you
  will also need to update any links to those headings as the anchors will change"
  ([GitHub docs](https://docs.github.com/en/get-started/writing-on-github/getting-started-with-writing-and-formatting-on-github/basic-writing-and-formatting-syntax#section-links)).
- **Heading-slug anchors** (validating §6.9's design): GitHub auto-anchors = lowercase,
  spaces→hyphens, punctuation stripped, duplicates get "-1", "-2" auto-increment — i.e. §6.9's
  exact shape — and GitHub itself documents that they break on edit/reorder (above).
  Docusaurus offers explicit `{#custom-id}` "even if the heading text changes" plus a
  `write-heading-ids` CLI to **freeze all auto IDs into explicit ones** — auto→explicit
  anchor-on-first-encounter as a first-class workflow *[search-level]*
  ([docs](https://docusaurus.io/docs/next/markdown-features/toc)). Sphinx recommends explicit
  labels decoupled from titles for the same reason *[search-level]*
  ([docs](https://www.sphinx-doc.org/en/master/usage/referencing.html)). **Hylla's
  stable-slug-on-first-encounter registry + rename alias edges is precisely the
  "freeze-auto-into-explicit" mitigation, applied automatically.**

### 4.2 Re-identifying unnamed/edited text (the paragraph problem)

Paragraphs have no headings to slug. Two complementary published techniques:

- **Hypothes.is fuzzy anchoring** — the strongest published model for "rename aliases for
  unnamed text": store **redundant selectors** (structural range + absolute position +
  exact quote with 32-char before/after context) and re-attach via a verify-then-degrade
  cascade (range → position → context-first fuzzy match → quote-only fuzzy, Bitap algorithm);
  position is only a **hint** for the content match; unresolvable anchors become explicit
  "orphans" rather than silently mis-anchoring ([hypothes.is blog](https://web.hypothes.is/blog/fuzzy-anchoring/)).
- **Content-defined chunking (FastCDC, USENIX ATC'16)** — boundaries chosen from content via
  rolling hash, so an insertion shifts boundaries only locally; unchanged paragraphs keep
  their content hash across edits elsewhere; FastCDC is 3–10x faster than Rabin CDC at
  comparable dedup ([paper](https://www.usenix.org/system/files/conference/atc16/atc16-paper-xia.pdf)).
  For prose, the natural-boundary analogue is: paragraph boundaries ARE content-defined
  (blank lines / layout blocks), so paragraph-level content hashes are already
  shift-resistant — only the *edited* paragraph's hash changes.

**Mapping to §6.9 semantics for paragraphs:** ordinal = the human-readable slug
(anchor-on-first-encounter: `para-3` is cached at first ingest); a per-paragraph
**content hash stored as node metadata** = the re-identification key on re-parse (exact-hash
match ⇒ same node even if it moved ordinally, mirroring rename aliasing); fuzzy/context match
= the degraded tier for *edited* paragraphs (or, cheaper: treat edited paragraphs as
new-node + old-node-orphaned, which is what LangChain/GraphRAG effectively do). See §7.

---

## 5. Hierarchical summarization + retrieval fit

- **RAPTOR** (arXiv:2401.18059): 100-token sentence-preserving leaves; UMAP + GMM **soft
  clustering** (a node can join multiple clusters); GPT-3.5 summaries per cluster; recurse
  bottom-up until clustering is infeasible. **Collapsed-tree retrieval beat tree-traversal**
  (search all layers at once — "retrieves information that is at the correct level of
  granularity"). Gains: QuALITY 82.6% with GPT-4 vs 62.3% prior best; QASPER 55.7 F1
  ([paper](https://arxiv.org/html/2401.18059v1)). **Key fit note for Hylla:** RAPTOR's
  parents are *cluster*-derived, not containment-derived — Hylla's containment tree +
  separately-minted concept groups already covers both axes (containment = structure, concept
  groups = the semantic-cluster axis), so RAPTOR's lesson to import is *retrieval across all
  levels simultaneously*, not its clustering.
- **Parent-document / auto-merging retrieval** (LangChain / LlamaIndex, cited in §3.3): embed
  small leaves, return parents. Directly compatible with Hylla's SEARCH-FIRST invariant —
  leaves are the search hits, `graph_nav` up the containment spine is the parent expansion.
- **Bottom-up child-complete summaries — published precedent:** Microsoft GraphRAG builds
  element summaries → hierarchical Leiden communities → community summaries where, at higher
  levels, "if all element summaries fit within the token limit… proceed as for leaf-level…
  Otherwise… iteratively substitute sub-community summaries (shorter) for their associated
  element summaries (longer) until they fit" — **compression, never omission**, and the
  substitution rule structurally requires child summaries to exist first (an implicit
  bottom-up dependency) ([arXiv:2404.16130](https://arxiv.org/html/2404.16130v2),
  [dataflow docs](https://microsoft.github.io/graphrag/index/default_dataflow/)). No published
  system was found that enforces child-completeness as a *hard scheduling gate* — **UNKNOWN**;
  Hylla's §6.7-style gate is stricter than published practice, and GraphRAG's
  substitute-summary-for-raw-children rule is the proven budget-overflow policy to pair
  with it.

---

## 6. Recommendation for Hylla

### 6.1 Structure tier(s) — two-tier, fail-loud between them

**Tier 1 (default, in-process, MVP): pdfium-native heuristic outline.**
Build on the existing `hylla-doc` pdfium-render path (U2.4): per-char
`scaled_font_size()`/font-name/bold signals → same-style line runs → the max-frequency-size
body-text baseline → heading candidates from {size rank, boldness (weight + name-substring +
`font_is_bold_reenforced()`, since `font_weight()` is unreliable for built-ins), numbering
patterns ("2.1"), short-line/title-case} → section tree. **Check the PDF outline/bookmarks
first** (pymupdf4llm's `TocHeaders` precedent; Docling v2.109 does the same) — when present
it is authoritative and skips the font heuristics. Prerequisites baked in, per the evidence:
(a) a scanned-vs-digital router (visible-text length + image count) that routes scanned PDFs
to page-only ingestion rather than garbage sections; (b) column detection + XY-cut-style
reading order over text runs *before* paragraph grouping (naive order loses ~25% fidelity on
complex layouts — arXiv:2504.10258); (c) math-font glyphs (`CMMI*`, symbol fonts,
sub/superscript size outliers) excluded from the font-size histogram and folded into their
surrounding paragraph, never emitted as headings. When heading detection yields nothing
confident, **fail loud into doc→page-only** (the current spine) with an explicit
`structure_tier: "page-fallback"` marker on the doc node — never a silently flat
one-paragraph-per-page tree.

**Tier 2 (optional sidecar, post-MVP or behind config): GROBID and/or Docling.**
Nothing production-grade is Rust-embeddable; the clean-license sidecar picks are **GROBID
0.9.0 (Apache-2.0)** — the only tool emitting native scholarly semantics (section tree,
references, citation links; the reference/citation edges are a direct feed for Hylla's
cross-artifact edge minting) — and/or **Docling (MIT)** for layout/tables/formulas. Both run as
Docker sidecars — a tradeoff to weigh now that Hylla is otherwise Docker-free (embedded libsql
storage, no container-based test tiers); gate behind an optional feature/flag rather than a hard dependency.
Avoid: marker
(GPL + revenue-capped weights), pymupdf4llm (AGPL), Nougat (NC weights, dormant), LlamaParse
(hosted, deprecated client); MinerU only after reading its custom license's added conditions.
The adapter seam: both tiers emit the same `paper/section/paragraph` node shape, so Tier 2 is
a drop-in structure provider behind the §6.1 doc-adapter contract.

### 6.2 Chunk size

Keep **SPEC §6.10 as-is: 500-token Paragraph cap, sentence→clause split cascade,
split-exhausted flag**. It sits in the evidence band (retrieval evals favor ~200–500;
answer-context needs are met by the *parent section*, not a bigger leaf — the small-to-big
pattern), and its sentence-boundary preference matches the most cost-effective method in the
one systematic 2026 study (arXiv:2601.14123). The natural leaf is the **layout paragraph**
(structure-aware chunking beat fixed-size in every measured comparison: 84.40% vs 73.05%
element-vs-fixed, page-level best-average at NVIDIA); the token cap only splits oversized
paragraphs. Do NOT add embedding-based semantic chunking (arXiv:2410.13070: cost not
justified) — Hylla's LLM budget is already committed to the higher-leverage grounded-summary
enrichment (same family as Anthropic's contextual augmentation, the intervention with the
largest measured retrieval gains).

### 6.3 Overlap policy

**Zero overlap between paragraph leaves.** Grounds: the two systematic ablations found no
benefit and real costs (arXiv:2601.14123: "no measurable benefit and increases indexing
cost"; Chroma: no-overlap ≥ overlap even on recall); the 10–20% rule traces to no eval;
overlap duplicates text across nodes, which for Hylla specifically would (a) corrupt the
child-completeness summary gate with double-counted content, (b) break clean containment
semantics, and (c) waste retrieval slots on near-duplicates (arXiv:2606.01542). Hylla's
hierarchy IS the boundary-context mechanism (parent section retrieval = the canonical
zero-overlap parent-child pattern in LangChain/LlamaIndex). Within-split-family only, if the
§6.10 cascade splits one oversized paragraph, an optional one-sentence boundary carry between
`split-N` siblings is the only defensible overlap — and even that should wait for the A/B
(§7). Ship zero-overlap; make the leaf→parent drill-up (`graph_nav` containment expansion)
the documented retrieval pattern.

### 6.4 ID scheme — §6.9 mapping

Format (direct §6.9 extension, integer ordinals per the dev directive):

```
<artifact_ref>/<file-path>/<section-slug-chain>/para-<N>          N = 1-based ordinal
<artifact_ref>/<file-path>/<section-slug-chain>/para-<N>-split-<M> (§6.10 cascade splits)
```

e.g. `arxiv.org/abs/2401.18059@v1/paper.pdf/methods/clustering/para-2`.

- **Sections:** exactly §6.9 as written — heading-title slugs, stable-on-first-encounter
  registry, `section-rename` alias edges, intra-file `overview`/`overview-2` dedup. This is
  independently validated: GitHub's auto-anchor algorithm is the same shape and GitHub
  documents its edit-fragility; Docusaurus/Sphinx solve it with explicit
  frozen-on-first-encounter IDs — Hylla's registry is that mitigation automated.
- **Paragraphs (unnamed → ordinal slug + content-hash anchor):** `para-N` is the slug,
  cached in the registry at first encounter. Because ordinals shift on insertion (the GitHub
  "-1/-2 anchors change on reorder" failure), each Paragraph node also stores
  `content_hash` (xxHash64 of normalized text — reuse the bage normalization discipline).
  On re-parse, within the same section scope: (1) exact content-hash match ⇒ same node ID,
  even if the paragraph's current position differs from its ordinal (position is a hint, not
  identity — the hypothes.is principle); (2) unmatched new paragraphs mint the next ordinals
  from the registry high-water mark (`para-7` even if inserted second — ordinals are
  stable-on-first-encounter names, NOT positions; a `position` field carries current order);
  (3) old paragraphs with no hash match are **orphaned explicitly** (hypothes.is orphan
  semantics — summaries/edges preserved, node marked stale), with an optional later fuzzy
  tier (context-window match, Bitap-style) minting `paragraph-rewrite` alias edges — the
  paragraph analogue of `section-rename`. This is deliberately stricter than industry
  practice (LangChain/GraphRAG just delete-and-replace with pure content-hash IDs, losing all
  cross-version identity), because Hylla's summaries + concept edges hang off node IDs and
  must survive re-ingest.
- **Rename interaction:** a section rename does NOT rename descendant paragraph IDs
  (the section keeps its first-encounter slug, so paragraph ID prefixes are already stable).

### 6.5 Enrichment fit

Paragraph leaves are the containment children of Sections; Sections of the Paper — the
existing child-completeness gate + `hylla_enrichment_ready` dep-leveling applies unchanged.
Two imports from the literature: (1) **GraphRAG's overflow rule** — when a Section's children
exceed the summary-context budget, substitute child *summaries* for child *raw text*
(compression, never omission; Hylla's bottom-up gate guarantees those summaries exist —
the gate is exactly what makes the substitution always possible); (2) **RAPTOR's collapsed-tree
lesson** — expose retrieval across all hierarchy levels at once (leaves + section summaries +
paper summary all embedded and searchable), not level-by-level traversal; that is the measured
winner and Hylla's search projection already permits it.

---

## 7. OPEN QUESTIONS (empirical, on OUR corpus)

1. **Overlap A/B (dev-requested):** zero-overlap paragraphs vs 1-sentence boundary carry vs
   15% token overlap, measured on real Hylla debrief queries against the ingested paper
   corpus with parent-expansion ON — the literature has NO overlap-under-hierarchical-retrieval
   ablation (§3.3 gap); ours would be genuinely novel evidence. Metrics: retrieval hit rate on
   gold passages + duplicate-content rate in top-k + index size.
2. **Tier-1 heading-detection accuracy on arXiv PDFs:** run the pdfium heuristic tier over
   ~50 corpus papers, compare extracted section trees against ground truth (arXiv LaTeX
   source headings, or GROBID output as silver labels). Decision threshold: what section-level
   F1 makes Tier 1 shippable alone vs forcing the GROBID/Docling sidecar into MVP scope?
3. **Math handling:** measure how often math-font glyph exclusion + histogram filtering
   prevents garbage headings/paragraphs on math-heavy papers; decide whether equations become
   their own leaf kind (like code blocks) or fold into surrounding paragraphs. Vision-model
   formula extraction (Docling/MinerU) is the known escalation path.
4. **Two-column reading order:** what fraction of the target corpus is two-column, and does a
   simple column-split + XY-cut reach acceptable paragraph ordering there, or does complex
   layout force Tier 2? (Evidence says naive ordering loses ~25% on complex pages.)
5. **Paragraph identity churn rate:** re-ingest papers across real revisions (arXiv v1→v2
   pairs) and measure exact-hash match rate — is the fuzzy re-anchoring tier (Bitap/context
   match, `paragraph-rewrite` aliases) worth building, or is orphan-and-remint sufficient
   because scholarly PDFs rarely re-ingest with edits?
6. **Leaf size on our embedder:** 2505.21700 shows the optimum is embedder-dependent — sweep
   the §6.10 cap (250/500/750) against the declared embedding model (DL-161; canonical evidence
   model in HYLLA §8) before shipping a default split-size definition.
7. **PDF section hierarchy depth** (already tracked as an open quality question in
   CLAUDE.md): does Tier 1 reliably recover *nested* sections (2.1 under 2) or only a flat
   section list? Affects whether the slug-chain is ever deeper than one level for Tier-1-parsed
   papers.
8. **GROBID reference edges:** if/when Tier 2 lands, evaluate GROBID citation-link extraction
   as a feed for cross-artifact `references` edges (paper→paper), a direct input to the
   cross-domain concept-group killer feature.

---

## Source index

Structure tools: [GROBID](https://github.com/kermitt2/grobid) · [Docling](https://github.com/docling-project/docling) · [Docling report](https://arxiv.org/abs/2408.09869) · [MinerU](https://github.com/opendatalab/MinerU) · [OmniDocBench](https://github.com/opendatalab/OmniDocBench) · [olmOCR](https://github.com/allenai/olmocr) · [marker](https://github.com/datalab-to/marker) · [unstructured](https://pypi.org/project/unstructured/) · [Nougat](https://github.com/facebookresearch/nougat) · [pymupdf4llm](https://pypi.org/project/pymupdf4llm/) · [LlamaParse](https://pypi.org/project/llama-parse/) · [ferrules](https://github.com/AmineDiro/ferrules) · [extractous](https://github.com/yobix-ai/extractous)

Heuristics: [pdfium fpdf_text.h](https://pdfium.googlesource.com/pdfium/+/refs/heads/main/public/fpdf_text.h) · [pdfium-render PdfPageTextChar](https://docs.rs/pdfium-render/latest/pdfium_render/prelude/struct.PdfPageTextChar.html) · [PyMuPDF heading recipe](https://medium.com/data-science/extracting-headers-and-paragraphs-from-pdf-using-pymupdf-676e8421c467) · [arXiv:1809.01477](https://ar5iv.labs.arxiv.org/html/1809.01477) · [XY-Cut++ arXiv:2504.10258](https://arxiv.org/html/2504.10258v1) · [pdfminer layout](https://pdfminersix.readthedocs.io/en/latest/topic/converting_pdf_to_text.html) · [pypdf#2009](https://github.com/py-pdf/pypdf/issues/2009) · [DocLayNet arXiv:2206.01062](https://arxiv.org/abs/2206.01062) · [pdfplumber](https://github.com/jsvine/pdfplumber)

Chunking/overlap: [Chroma report](https://www.trychroma.com/research/evaluating-chunking) · [LlamaIndex size eval](https://www.llamaindex.ai/blog/evaluating-the-ideal-chunk-size-for-a-rag-system-using-llamaindex-6207e5d3fec5) · [NVIDIA eval](https://developer.nvidia.com/blog/finding-the-best-chunking-strategy-for-accurate-ai-responses/) · [arXiv:2402.05131](https://arxiv.org/html/2402.05131v3) · [arXiv:2410.13070](https://arxiv.org/abs/2410.13070) · [arXiv:2505.21700](https://arxiv.org/abs/2505.21700) · [arXiv:2601.14123](https://arxiv.org/abs/2601.14123) · [arXiv:2407.01219](https://arxiv.org/html/2407.01219v1) · [arXiv:2606.01542](https://arxiv.org/abs/2606.01542) · [Anthropic contextual retrieval](https://www.anthropic.com/engineering/contextual-retrieval) · [Azure chunking](https://learn.microsoft.com/en-us/azure/search/vector-search-how-to-chunk-documents) · [Unstructured chunking docs](https://unstructured.readthedocs.io/en/latest/core/chunking.html) · [Pinecone guide](https://www.pinecone.io/learn/chunking-strategies/)

IDs/hierarchy: [LangChain indexing blog](https://www.langchain.com/blog/syncing-data-sources-to-vector-stores) · [LangChain indexing source](https://raw.githubusercontent.com/langchain-ai/langchain/master/libs/core/langchain_core/indexing/api.py) · [LlamaIndex doc management](https://developers.llamaindex.ai/python/framework/module_guides/indexing/document_management/) · [Haystack Document source](https://raw.githubusercontent.com/deepset-ai/haystack/main/haystack/dataclasses/document.py) · [GraphRAG hashing source](https://raw.githubusercontent.com/microsoft/graphrag/main/packages/graphrag/graphrag/index/utils/hashing.py) · [GitHub anchor docs](https://docs.github.com/en/get-started/writing-on-github/getting-started-with-writing-and-formatting-on-github/basic-writing-and-formatting-syntax#section-links) · [Docusaurus TOC](https://docusaurus.io/docs/next/markdown-features/toc) · [Sphinx referencing](https://www.sphinx-doc.org/en/master/usage/referencing.html) · [hypothes.is fuzzy anchoring](https://web.hypothes.is/blog/fuzzy-anchoring/) · [FastCDC](https://www.usenix.org/system/files/conference/atc16/atc16-paper-xia.pdf) · [RAPTOR arXiv:2401.18059](https://arxiv.org/html/2401.18059v1) · [ParentDocumentRetriever source](https://raw.githubusercontent.com/langchain-ai/langchain/master/libs/langchain/langchain_classic/retrievers/parent_document_retriever.py) · [AutoMergingRetriever](https://developers.llamaindex.ai/python/examples/auto_merging_retriever/) · [SentenceWindow](https://developers.llamaindex.ai/python/examples/node_postprocessor/metadatareplacementdemo/) · [GraphRAG paper arXiv:2404.16130](https://arxiv.org/html/2404.16130v2) · [GraphRAG dataflow](https://microsoft.github.io/graphrag/index/default_dataflow/)
