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

<Filled by planner subagent in Phase 1 after SKETCH closes. The planner reads SKETCH.md + this scope + current SPEC.md + emits droplet 5.1.1 (single droplet — one SPEC.md diff) with paths, acceptance bullets, and blocked_by.>

## Notes

<Filled during planning. SKETCH.md captures pre-planner locked decisions; planner notes go here.>
