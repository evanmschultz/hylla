# DROP_5.1 — Polyglot tree-sitter + 3-tier catalog + LSP requirements

**State:** planning
**Blocked by:** —
**Paths (expected):** `SPEC.md` (worktree root; markdown-only amendments)
**Packages (expected):** —
**PLAN.md ref:** `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` → 5.1 row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-12
**Closed:** —

## Scope

Amend `SPEC.md` to land the polyglot tree-sitter foundation per `POLYGLOT_GDD_DESIGN_NOTES.md` Parts I, II, III. Specifically:

- **§6.2** replaced from monolithic 6-kind taxonomy with **3-tier hierarchical catalog** (code-side + doc-side; tier 1 structural + tier 2 analysis-substrate + tier 3 opaque-in-body). Content-duplication invariant (parent contains child text per loop-in-function analogy). Kind-hierarchy resolution (`Method is-a Function`, etc.).
- **§6.1** per-language-adapter contract amended with **tier-2 emission contract** + **LSP-required-from-day-one for cross-file dep-graph correctness**.
- **§6.5** replaced "initial language set" with **12 MVP languages** (Go, TypeScript, JavaScript, Python, Rust, Java, C, C++, C#, Swift, Kotlin, Ruby) + **8 post-MVP languages** (PHP, Scala, Elixir, Bash, Lua, Dart, Zig, Haskell).
- **§6.6** expanded from markdown-only framing to **doc-format table** (MVP: Markdown, HTML, RST, plain text; post-MVP: AsciiDoc, Org-mode, LaTeX, Jupyter Notebooks; deferred: PDF). **Research-spike drop named** as implementation-strategy gate. **Never-use-ta-directly discipline** recorded explicitly.
- **NEW §6.8** — **LSP shipping strategy**: Tier A (Hylla-distribution-bundled by default — gopls, sourcekit-lsp, typescript-language-server, html-language-server, css-language-server, ruff, rust-analyzer, clangd subject to size budget) / Tier B (Hylla-fetcher-installed on-demand via `hylla install lsp:<name>` — jdtls, omnisharp, kotlin-language-server, solargraph, intelephense) / Tier C (system-LSP-if-present, grammar-walk fallback). Hylla DISTRIBUTION package bundles LSPs; Hylla GO BINARY stays single-static per hylla-project.md:122.
- **NEW §6.9** — **hierarchical-ID generation pattern**: ta-inspired (NOT ta-using); deterministic slug from headings (`<artifact_ref>/<file-path>/<section-slug-chain>/<paragraph-index>`); stable-slug-on-first-encounter for rename survival; `kind=section-rename` alias edges.
- **NEW §6.10** — **token-count-aware splitting**: configurable per consumer (default 500 tokens per paragraph max); cascade sentence-boundary → clause-boundary → word-boundary fallback.
- **§1.2.4** expanded with **three composable summary-policy rules**: (a) token-count floor (default 50; configurable via `summary_policy.token_floor`); (b) skip-for-in-code-prose by default for `DocstringBlock` / `CommentBlock` / `LicenseHeader` / `GoDoc-file-node` / `Pydoc` / `Rustdoc` / `Javadoc` (configurable via `summary_policy.in_code_prose`; concept-extraction + embedding still run); (c) per-kind override map (`summary_policy.per_kind`).
- **NEW §1.1.X invariant** — **LSP-required-from-day-one** for graph creation; tree-sitter alone cannot resolve cross-file references; cross-package dep edges require LSP-equivalent resolution.
- **NEW §1.1.X invariant** — **Hylla DISTRIBUTION bundles LSPs; Hylla GO BINARY stays single-static**; SQLite explicitly NOT used for config or graph data.

Source-of-truth input: `POLYGLOT_GDD_DESIGN_NOTES.md` Parts I, II, III + related XII.3 entries.

Deferred to later sub-drops within DROP_5 (NOT in 5.1 scope):

- Tuple sub-axes including kind/lang filter MCP arg surface → 5.2.
- §1.1.7 explicit kind-filter rule (depends on 5.1's kind taxonomy being defined first; the actual SPEC clause lands in 5.2 where tuple sub-axes are defined).
- LLM-driven concept extraction + bottom-up cascade + code-project docs ingest → 5.3.
- §4.11 docs↔code edges reframe → 5.3.
- §6.3 bottom-up topological cascade order → 5.3.
- GDD primitives expansion (file_write_mode, mode 3 named-future) → 5.4.
- Test-never-Hylla + linter/formatter responsibility model → 5.4.
- Config cascade + MCP config surface → 5.5.
- Concept canonical-ID registry + shadow implementation + algorithm registry deep detail → 5.6.

## Planner

Single droplet. DROP_5.1 is a markdown-only SPEC-amendment sub-drop; the entire scope is one SPEC.md diff authored by the builder in a single pass.

### Droplet 5.1.1 — SPEC.md amendments (polyglot tree-sitter foundation)

- **State:** `todo`
- **Paths:** `SPEC.md` (worktree root)
- **Packages:** — (markdown only; no Go packages)
- **Blocked by:** —

#### Acceptance criteria

Each bullet is yes/no verifiable by build-QA via direct SPEC.md read and/or the grep sentinels from SKETCH R3 §13.

- **5.1.1.A1 — §6.2 amended: 3-tier hierarchical catalog.** The existing 6-monolithic-kind taxonomy (Function / Type / Method / Import / Reference / Block) is replaced with the 3-tier hierarchical catalog (code-side + doc-side; tier 1 structural / tier 2 analysis-substrate / tier 3 opaque). Content-duplication invariant prose present: parent's `content` field INCLUDES the full text of its tier-2 and tier-3 children (using the literal token "INCLUDES" in uppercase — required by sentinel §13.9: `grep -E "parent's.{0,30}content.{0,30}INCLUDES" SPEC.md` returns ≥1 match). Kind-hierarchy resolution declared (Method is-a Function, etc.). §3.5 kind-registry clause present: `internal/core/kindregistry/` package named, adapter `init()` registration contract stated, `kindregistry.IsA()` queryability stated (sentinel §13.15: `grep -E 'kindregistry|kind.registry|kind registry' SPEC.md` returns ≥1 match in §6.2). Sources: SKETCH §3, design notes Part I.3.
- **5.1.1.A2 — §6.1 amended: LSP-required-from-day-one + tier-2 emission contract.** Per-language-adapter contract (Grammar / StructuralMapper / EnrichmentHooks / RefResolver) carries forward; new clauses added: LSP-required-from-day-one for graph-creation correctness (tree-sitter alone cannot resolve cross-file references; LSP-equivalent resolution required); grammar-walk-fallback noted as reduced-precision alternative; tier-2 emission contract stated (adapters MAY emit tier-2 nodes; tier-2 nodes carry `summary_required=false` flag; concept-tag inheritance from parent tier-1 node). Sentinel §13.7: `grep -E 'LSP-required-from-day-one' SPEC.md` returns ≥1 match. Sources: SKETCH §4, design notes Part III.2.
- **5.1.1.A3 — §6.5 amended: 12 MVP + 8 post-MVP language set.** Replaces the current "initial language set" prose (Go/Python/TypeScript/JavaScript/Rust only). New text enumerates 12 MVP languages (Go, TypeScript, JavaScript, Python, Rust, Java, C, C++, C#, Swift, Kotlin, Ruby) and 8 post-MVP languages (PHP, Scala, Elixir, Bash, Lua, Dart, Zig, Haskell) plus always-supported doc formats (Markdown, HTML, JSON, YAML, TOML, SQL, plain text). Sentinel §13.6: `grep -E '12 MVP languages' SPEC.md` returns ≥1 match. Sources: SKETCH §5, design notes Part III.1.
- **5.1.1.A4 — §6.6 amended: doc-format table + research-spike drop + never-use-ta-directly discipline.** Expands from markdown-only framing to: doc-format table (MVP: Markdown, HTML, RST, plain text; post-MVP: AsciiDoc, Org-mode, LaTeX, Jupyter Notebooks; deferred: PDF per existing §11.13); research-spike drop named as implementation-strategy gate before any doc-adapter ships; never-use-ta-directly discipline recorded explicitly. Sentinel §13.5: `grep -E 'NEVER USE ta DIRECTLY' SPEC.md` returns ≥1 match. Sources: SKETCH §6, design notes Part VI.2 + VI.5.
- **5.1.1.A5 — NEW §6.8: LSP shipping strategy (3-tier).** New section §6.8 added. Body contains: Tier A (Hylla-distribution-bundled by default — gopls, sourcekit-lsp, typescript-language-server, html-language-server, css-language-server, ruff; rust-analyzer and clangd subject to per-arch distribution-size budget), Tier B (Hylla-fetcher-installed on-demand via `hylla install lsp:<name>` — jdtls + JDK, omnisharp + .NET, kotlin-language-server, solargraph, intelephense), Tier C (system-LSP-if-present, grammar-walk fallback). Hylla DISTRIBUTION package bundles LSPs as sibling files; Hylla GO BINARY stays single-static. Sentinel §13.2: `grep -E '^### §6\.8' SPEC.md` matches; body contains "Tier A" / "Tier B" / "Tier C" / "Hylla-distribution-bundled" / "single-static". Sources: SKETCH §7, design notes Part III.3.
- **5.1.1.A6 — NEW §6.9: hierarchical-ID generation.** New section §6.9 added. Body contains: hierarchical-ID format (`<artifact_ref>/<file-path>/<section-slug-chain>/<paragraph-index>`); deterministic slug derivation from heading title; stable-slug-on-first-encounter for rename survival; `kind=section-rename` alias edges; same-title intra-file disambiguation via positional index suffix (first match → `overview`; second → `overview-2`). Section title or first sentence includes literal phrase "ta-inspired (NOT ta-using)" (sentinel §13.3: `grep -E '^### §6\.9' SPEC.md` matches; body contains "hierarchical-ID" + "stable-slug-on-first-encounter"). Sources: SKETCH §8, design notes Part II.
- **5.1.1.A7 — NEW §6.10: token-count-aware splitting cascade.** New section §6.10 added. Body contains: default 500-token max per paragraph (configurable); splitting cascade: sentence boundary → clause boundary → if still too large, KEEP THE PARAGRAPH INTACT and set `metadata.split_exhausted=true` + `metadata.split_token_count=<N>` on the existing Paragraph node (no new kind created — R3 C15 absorption); split siblings are indexed. Sentinel §13.4: `grep -E '^### §6\.10' SPEC.md` matches; body contains "token-count-aware" + "sentence boundary". Sentinel §13.16: `grep -E 'split_exhausted' SPEC.md` returns ≥1 match. Sources: SKETCH §9.
- **5.1.1.A8 — §1.2.4 amended: three composable summary-policy rules.** Current §1.2.4 text ("Token-cost-per-useful-result: rebuild MCP must measurably beat raw Grep…") is amended to add the three composable summary-policy rules in prose: (a) §1.2.4.1 token-count floor — nodes below default 50 tokens skip LLM summary call (configurable via `summary_policy.token_floor`); (b) §1.2.4.2 skip-for-in-code-prose by default — `DocstringBlock` / `CommentBlock` / `LicenseHeader` / `GoDoc-file-node` / `Pydoc` / `Rustdoc` / `Javadoc` skip their OWN dedicated LLM summary call by default; concept-tag extraction + embedding still run (configurable via `summary_policy.in_code_prose`); (c) §1.2.4.3 per-kind override — consumer config can override defaults per kind (`summary_policy.per_kind`); (d) tier-2 always-skip-summary regardless of token count (concept-tag inheritance from parent; per §14.4b lock). Cross-refs noted: tuple keypath syntax → 5.2; storage layer → 5.5. Sentinel §13.10: `grep -E '(token_floor|in_code_prose|per_kind)' SPEC.md` returns ≥3 distinct matches. Sources: SKETCH §10, design notes Part I.2.
- **5.1.1.A9 — NEW §1.1.11: LSP-required-from-day-one invariant.** New hard invariant §1.1.11 added under §1.1: "Tree-sitter alone cannot resolve cross-file references; cross-package dep edges + import-target resolution depend on LSP-equivalent semantic info. Falsifiable: a rebuild language-adapter drop that ships without LSP integration for languages where an LSP is available." Slot §1.1.11 pre-reserved in DROP_5 container PLAN.md. Sources: SKETCH §11, design notes Part III.2.
- **5.1.1.A10 — NEW §1.1.12: Hylla DISTRIBUTION bundles LSPs / GO BINARY stays single-static invariant.** New hard invariant §1.1.12 added: "Hylla DISTRIBUTION bundles LSPs; Hylla GO BINARY stays single-static. Per hylla-project.md:122 the Go binary tenet holds; the distribution package carries LSPs as sibling files. Falsifiable: a CGO dependency in the Hylla Go binary, OR an LSP binary embedded directly in the Go binary executable." Slot §1.1.12 pre-reserved in DROP_5 container PLAN.md. Sources: SKETCH §11.
- **5.1.1.A11 — NEW §1.1.13: no SQLite under any condition invariant.** New hard invariant §1.1.13 added: "Hylla does NOT use SQLite under any condition. No SQLite for config storage, no SQLite for graph data, no SQLite for on-disk caches, no SQLite for test fixtures, no SQLite for any other purpose. Storage is DGraph; ephemeral state is in-memory or filesystem-as-files. Falsifiable: any SQLite import (CGO `mattn/go-sqlite3` OR pure-Go `modernc.org/sqlite` OR pure-Go `ncruces/go-sqlite3`), `//go:embed` of a SQLite binary, OR a transitive SQLite dependency via `go.sum` anywhere in Hylla source." The literal phrase "SQLite explicitly NOT used" must appear in the invariant text (sentinel §13.8: `grep -E 'SQLite explicitly NOT used' SPEC.md` returns ≥1 match). Slot §1.1.13 pre-reserved in DROP_5 container PLAN.md. Sources: SKETCH §11, §14.6b.
- **5.1.1.A12 — `mage check` from `next/` exits 0.** Since SPEC.md is not in the `next/` Go build scope, this is trivially green. Sentinel §13.11. Sources: SKETCH §2.11 + §13.11.
- **5.1.1.A13 — Tree-shape: no SPEC §6 sub-headings deleted.** The diff is expansion only; no existing `##` or `###` heading lines are removed. `git diff SPEC.md | grep -E '^-## '` returns zero matches (sentinel §13.13). Sources: SKETCH §13.13 (F4 fix — regex matches unified diff format `-## ` not `- ## `).
- **5.1.1.A14 — No `v2`/successor framing in 5.1's SPEC additions.** All new SPEC text added by this droplet passes the existing worktree-root audit allow-list: no "v2", "version 2", "next-gen", "Hylla 2", "successor", "Mark II", "revision 2" in the added lines. Sources: SKETCH §13.14, memory `feedback_no_v2_naming.md`.
- **5.1.1.A15 — Cross-section coherence: no orphaned references; §1.1.11/12/13 match pre-reserved slots.** The new §1.1.X numbers (§1.1.11, §1.1.12, §1.1.13) match the pre-reserved slot table in DROP_5 container PLAN.md (§1.1.11 → LSP-required, §1.1.12 → distribution-bundles-LSPs, §1.1.13 → no-SQLite). Cross-references from §6.2 / §6.9 / §6.10 to §6.6 (never-use-ta-directly) are present and not orphaned. Forward-references to 5.2 (tuple keypath syntax) and 5.5 (config storage layer) in §1.2.4 prose are scoped as forward-references, not stale pointers. Sources: SKETCH §14.11.

## Notes

- **§1.1.11/12/13 slot availability confirmed.** Direct read of SPEC.md §1.1 (lines 15-27 in the file): §1.1.1 through §1.1.10 are enumerated; §1.2 starts on the next line. Slots §1.1.11, §1.1.12, §1.1.13 are available and match the pre-reservation table in DROP_5 container PLAN.md.
- **Single-droplet design per SKETCH §12.1.** The entire 5.1 scope is one SPEC.md diff. Builder writes all amendments in one pass. Build-QA falsification verifies section by section (SKETCH §14.1 trade-off: multi-droplet would add QA-failure-locality; mitigated by build-QA falsification's mandatory section-by-section walk).
- **Deferred items (explicitly out-of-scope per SKETCH §14.13–§14.16, NOT acceptance criteria):**
  - hylla-project.md SQLite hedge cleanup: DONE in hylla-planning repo during R3 (SKETCH §14.13). No action in this droplet.
  - LSP Tier-A specific bundle manifest (rust-analyzer/clangd size budget): deferred to LSP-shipping rebuild drop (SKETCH §14.14).
  - never-use-ta import-grep sentinel: deferred to first language-adapter drop (SKETCH §14.15). Discipline LOCK recorded in §6.6 SPEC text; sentinel enforcement arrives with first import-bearing drop.
  - Kind-registry Go package implementation: deferred to DROP_13 (first kind-emitting drop per SKETCH §14.16). 5.1 declares the registry's existence and contract in SPEC text only; no Go code in this drop.
- **Acceptance bullet A11 sentinel note.** The literal phrase "SQLite explicitly NOT used" must appear somewhere in §1.1.13 text (not just "does NOT use SQLite") per sentinel §13.8's exact grep pattern. Builder must include that phrase verbatim.
