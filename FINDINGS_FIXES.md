# Fang Fixes Investigation (Draft)

Start time: 2026-02-06T00:00:45Z
Scope: Identify system fixes for Fang ingest/enrichment/retrieval based on the rerun findings, and track investigations incrementally.

## Goals
- Pinpoint code locations causing docstring/summary accuracy issues.
- Enforce docstring-only external docs for summary prompts.
- Verify prompt truncation behavior against model context windows.
- Improve retrieval quality (keyword/hybrid) and graph nav dedupe.

## Investigation Checklist
- Validate external_docs sources (docstring vs gopls hover) and spot-check stored payloads.
- Trace prompt budget trimming behavior and confirm whether docstrings are truncated or dropped.
- Inspect graph-nav response shaping and dedupe behavior in the MCP tool output.
- Review prompt templates for example quality and rules enforcement.
- Identify fixes for non-GoDoc comments being treated as docstrings.

## Known Issues (from findings)
- Docstring accuracy labeling is inconsistent for accurate-but-brief docstrings (e.g., Execute, ErrorHandler, styleUsage).
- Non-GoDoc leading comments are treated as docstrings (evalCmds, isUsageError).
- `external_docs` stores large stdlib/third-party docstrings and prompts can include dependency-name-only placeholders; strict docstring-only policy is not enforced.
- Graph nav returns duplicates even while reporting dedupe counts.
- Keyword/hybrid recall for `Execute` is weak.

## Implementation Status (current)
- Verified_at_utc: 2026-02-07T06:36:06Z
- Checked_commit: 71b6070

| Proposed fix area | Status | Current code reality |
| --- | --- | --- |
| GoDoc-only docstring extraction | not_started | Structural ingest still stores any `decl.Doc` leading comment block. |
| Remove gopls hover for external docs | not_started | Hover method still exists; currently unused in ingest flow. |
| External symbol docstring mapping precision | not_started | Fallback lookup/mapping path still unchanged. |
| Docstring-only prompt external docs | not_started | Empty dependency placeholders still emitted/rendered. |
| Prompt examples/rules hardening | partial | Prompt instructions mention marker policy, but enforcement remains weak post-parse. |
| important_comments marker enforcement in guardrails | not_started | Filter checks source inclusion but not TODO/FIXME/DEPRECATED/WARNING/NOTE markers. |
| Graph-nav duplicate-safe payload contract | not_started | Tool still returns both raw recurse response and deduped results. |
| Retrieval regression harness (Hit@k/MRR) | not_started | No dedicated automated harness checked in. |
| Prompt budget truncation/failure artifacts | complete | Drop-only trimming and failure artifact flow are implemented. |
## Investigation Log (append-only)
- 2026-02-06: Initialized fixes doc and captured known issues from rerun findings.
- 2026-02-06: Confirmed external-doc flow in `internal/ingest/structural/service.go` uses `definitionDocstring` and stdlib docs (`StdlibDoc`) when available. `fileCache.ExternalDoc` (LSP hover) exists but is unused in `buildExternalRelations`, so hover payloads should not be entering `external_docs` via this path.
- 2026-02-06: `StdlibDoc` uses `go/doc` to extract stdlib docstrings (`internal/ingest/structural/stdlib_docs.go`), which can still be large but are docstrings, not hover text.
- 2026-02-06: Prompt budget trimming is implemented in `internal/ingest/enrichment/service.go` (`buildBlockPromptWithBudget`) using a 70% context-window cap and `tiktoken-go` counting. It progressively drops stdlib then third-party docstrings via `buildPromptExternalDocs` (`internal/ingest/enrichment/prompt_budget.go`). If still too large, it logs and writes a failure artifact.
- 2026-02-06: Block docstrings come directly from `decl.Doc` in `internal/ingest/structural/service.go`, which accepts any leading comment group. This explains non-GoDoc comments being treated as docstrings (e.g., `evalCmds`, `isUsageError`). Fix likely needs a stricter GoDoc heuristic (comment starts with identifier) before assigning `Docstring`.
- 2026-02-06: Prompt templates include an "External docstrings" section (`resources/prompts/blocks/*.tmpl`) and always render `ExternalDocs` entries. If the requirement becomes "only docstrings (no dependency-name-only placeholders)," this needs filtering to drop empty summaries from `ExternalDocs` before template render.
- 2026-02-06: `important_comments` filtering only checks that text appears verbatim in Source/Docstring (`filterImportantCommentsBySource`), so LLM can still emit non‑marker comments (e.g., plain docstring lines) as "note". Post‑filter should enforce marker presence (TODO/FIXME/DEPRECATED/WARNING/NOTE) to match the prompt rule.
- 2026-02-06: DQL spot-check for `github.com/charmbracelet/fang/Execute` shows `external_docs` are docstring text (stdlib + third-party), not gopls hover output. However, some selector keys appear to map to incorrect docstrings (e.g., `github.com/spf13/cobra/CompletionOptions` vs `.../DisableDefaultCmd`), indicating definition→docstring resolution can mis-associate for external symbols.
- 2026-02-06: Graph nav tool returns raw recurse payload plus deduped `results` and `dedupe` counts (`internal/cli/mcp_nav.go`, `internal/cli/mcp_tools.go`). Duplicates only exist in the raw `response`; if the client surfaces duplicates, it is likely consuming `response` instead of `results`.
- 2026-02-06: Prompt budget handling is drop-only, not partial truncation. `buildBlockPromptWithBudget` enforces 70% of context window (`internal/ingest/enrichment/prompt_budget.go`), dropping stdlib then third-party docstrings via `buildPromptExternalDocs` before failing; on failure it writes an artifact under `.hylla/logs/llm-failures` (`internal/ingest/enrichment/failure_artifact.go`). Context windows are defined in `resources/llm/structured_models.json`.
- 2026-02-06: `buildPromptExternalDocs` inserts dependency names with empty summaries, so prompts can include non-docstring entries even when docs are trimmed; templates render those IDs verbatim (`resources/prompts/blocks/*.tmpl`), which violates a strict docstring-only requirement unless filtered.
- 2026-02-06: Verified gopls hover does not feed node fields or edges. `fileCache.ExternalDoc` (hover) has no callers; LSP is only used for definition resolution (receiver IDs, dependency edges, external relation mapping). Hover output currently provides no system value and conflicts with docstring-only policy.

## Proposed Fixes (draft)
- Enforce GoDoc-only docstring extraction in `internal/ingest/structural/service.go`: require doc comments to start with the identifier (or receiver-qualified identifier) before populating `Docstring`, otherwise leave empty. Apply to both block docstrings and `definitionDocstring` output to avoid non-GoDoc comments (e.g., `evalCmds`, `isUsageError`) being treated as docstrings.
- Remove gopls hover for external docs entirely; if a hover use case emerges, stop and discuss before re‑introducing. Rely exclusively on `definitionDocstring` + `StdlibDoc` for docstring‑only external docs. LSP should remain for definition resolution only.
- Fix external docstring mapping for selector keys: reduce or tighten `findDeclByName` fallback for external packages, or use type info to resolve field/method doc comments more precisely; add coverage in `internal/ingest/structural/service_test.go` for selector-level docstring correctness.
- Enforce docstring-only `ExternalDocs` in prompts by filtering out empty entries before rendering, or split dependency names into a separate section. Update `buildPromptExternalDocs` and/or `resources/prompts/blocks/*.tmpl` accordingly.
- Strengthen prompt examples in `resources/prompts/blocks/*.tmpl`: add examples that correctly label short-but-accurate docstrings as `accurate/partial`, and examples that reject `important_comments` without TODO/FIXME/DEPRECATED/WARNING/NOTE markers.
- Graph nav UX: return only deduped `results` (or add a toggle to omit raw `response`) and always include `dedupe` counts; update client callers to consume `results` to prevent duplicate nodes from appearing.
- Add a lightweight retrieval regression harness (Hit@k/MRR for a fixed target list) to quantify keyword/hybrid recall and catch regressions.

## Priority Order (recommended)
1. Enforce GoDoc-only docstring capture (high policy impact; low implementation scope).
2. Enforce docstring-only external-doc prompt payloads (remove empty dependency placeholders).
3. Remove hover-based external-doc path entirely; require discussion before any reintroduction.
4. Add marker enforcement for `important_comments` post-filter.
5. Tighten external symbol docstring mapping for selector keys and add targeted tests.
6. Lock graph-nav contract to deduped results by default.
7. Add retrieval regression metrics to prevent silent quality drift.
